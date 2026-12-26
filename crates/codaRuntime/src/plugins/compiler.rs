//! v2 插件原生编译器：基于 `oxc` 实现 TS/JS AST 解析、安全扫描、去类型转译、
//! `src/` 内存依赖图打包与终产物双扫（对应 `packages/host/src/source.ts` 与 `packages/toolScaffold/src/backend.ts`）。
//!
//! 进程隔离边界：
//! - 所有不可信源码的 `oxc` 解析、语义分析、转译、代码生成与客户端脚本语法检查均在独立子进程中执行
//!   （复用 `std::env::current_exe()` + 隐藏参数 `--coda-plugin-compiler-worker`，清环境变量、参数数组启动、
//!   独占进程组/Job、限时 30 秒、取消即回收），即使极端递归导致栈溢出 abort，也只终止子进程，宿主进程保持存活并返回 400。
//! - 宿主进程内不直接调用 `oxc_parser`；`checkNestingDepth` 仅作为廉价快速拒绝优化，不作为安全边界依据。
//! - ACT: 仅打包 `src/` 内存依赖图（不读取 `node_modules` 或磁盘外部配置），对多文件相对导入使用
//!   内联 ESM 实时绑定注册表，支持循环依赖、`export *`、`export default` 与 `.json`。
use coda_kernel::embedded::CancellationToken;
use oxc::{
    allocator::Allocator,
    ast::ast::{
        BindingPattern, Declaration, ExportAllDeclaration, ExportDefaultDeclaration,
        ExportDefaultDeclarationKind, ExportFromDeclaration, ExportNamedDeclaration, Expression,
        IdentifierReference, ImportDeclaration, ImportDeclarationSpecifier, ImportExpression,
        ImportMeta, ModuleExportName, Program, Statement, StaticMemberExpression,
        TSImportEqualsDeclaration, TSInterfaceDeclaration, TSTypeAliasDeclaration,
        TSTypeAnnotation,
    },
    ast_visit::{Visit, walk},
    codegen::{Codegen, CodegenOptions},
    parser::Parser,
    semantic::SemanticBuilder,
    span::{GetSpan, SourceType, Span},
    transformer::{TransformOptions, Transformer},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    path::Path,
};

pub const compilerWorkerArg: &str = "--coda-plugin-compiler-worker";

pub(crate) const maxSourceFiles: usize = 256;
pub(crate) const maxSingleFileBytes: usize = 4 * 1024 * 1024;
pub(crate) const maxTotalSourceBytes: usize = 16 * 1024 * 1024;
pub(crate) const maxOutputBundleBytes: usize = 4 * 1024 * 1024;
const maxWorkerInputBytes: usize = 24 * 1024 * 1024;
const maxWorkerOutputBytes: usize = 6 * 1024 * 1024;
const maxNestingDepth: usize = 2000;

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
const workerTimeout: std::time::Duration = std::time::Duration::from_secs(30);

const deniedIdentifiers: &[&str] = &[
    "require",
    "process",
    "Bun",
    "Deno",
    "WebSocket",
    "XMLHttpRequest",
    "Worker",
    "SharedWorker",
    "fetch",
    "eval",
    "Function",
];

#[derive(Debug, Clone)]
pub(crate) struct CompilerError {
    pub status: i64,
    pub message: String,
}

impl CompilerError {
    pub(crate) fn bad(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            message: message.into(),
        }
    }

    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        Self {
            status: 409,
            message: message.into(),
        }
    }

    pub(crate) fn tooLarge(message: impl Into<String>) -> Self {
        Self {
            status: 413,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for CompilerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CompilerError {}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum WorkerRequest {
    CompileV2 {
        entryCode: String,
        extraFiles: BTreeMap<String, String>,
    },
    VerifyBundle {
        clientCode: Option<String>,
        scriptBody: String,
        label: String,
    },
    VerifyJsSyntax {
        source: String,
        label: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
enum WorkerResponse {
    Ok { code: Option<String> },
    Err { status: i64, message: String },
}

// ---------------------------------------------------------------------------
// 子进程工作模式入口（仅在独立子进程中执行 oxc）
// ---------------------------------------------------------------------------

/// 外壳 `main()` 最开头调用：若启动参数为隐藏编译工作模式，在子进程内读 stdin、执行 `oxc`
/// 编译/校验、写 stdout 并返回退出码，避免初始化 Tauri、单实例锁或日志系统。
pub fn tryRunCompilerWorker() -> Option<i32> {
    let mut args = std::env::args_os();
    let _exe = args.next();
    if args.next().as_deref() != Some(std::ffi::OsStr::new(compilerWorkerArg))
        || args.next().is_some()
    {
        return None;
    }
    let response = match executeWorkerStdin() {
        Ok(code) => WorkerResponse::Ok { code },
        Err(err) => WorkerResponse::Err {
            status: err.status,
            message: err.message,
        },
    };
    let mut stdout = std::io::stdout().lock();
    if let Ok(bytes) = serde_json::to_vec(&response) {
        let _ = stdout.write_all(&bytes);
        let _ = stdout.flush();
    }
    Some(0)
}

fn executeWorkerStdin() -> Result<Option<String>, CompilerError> {
    let mut raw = Vec::new();
    std::io::stdin()
        .take(maxWorkerInputBytes as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|_| CompilerError::bad("插件编译输入读取失败"))?;
    if raw.len() > maxWorkerInputBytes {
        return Err(CompilerError::tooLarge("插件编译输入超过上限"));
    }
    let request: WorkerRequest =
        serde_json::from_slice(&raw).map_err(|_| CompilerError::bad("插件编译请求格式无效"))?;
    match request {
        WorkerRequest::CompileV2 {
            entryCode,
            extraFiles,
        } => {
            let code = workerCompileV2(&entryCode, &extraFiles)?;
            Ok(Some(code))
        }
        WorkerRequest::VerifyBundle {
            clientCode,
            scriptBody,
            label,
        } => {
            if let Some(client) = clientCode {
                workerValidateJsSyntax(&client, "codaToolClient")?;
            }
            workerScanOutputEsm(&scriptBody, &label)?;
            Ok(None)
        }
        WorkerRequest::VerifyJsSyntax { source, label } => {
            workerValidateJsSyntax(&source, &label)?;
            Ok(None)
        }
    }
}

// ---------------------------------------------------------------------------
// 宿主侧异步入口（全部经独立子进程执行，宿主进程内不调用 oxc_parser）
// ---------------------------------------------------------------------------

/// 廉价括号嵌套预检：仅用于快速拒绝明显超深的普通括号输入，**不作为安全边界依据**；
/// 模板字符串/正则绕过或非括号深递归（如连续 `!`、`a.b.c...`）统一由独立子进程兜底隔离。
fn checkNestingDepthFast(source: &str, label: &str) -> Result<(), CompilerError> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut depth = 0usize;
    while i < len {
        let b = bytes[i];
        if b == b'/' && i + 1 < len {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(len);
                continue;
            }
        }
        if b == b'"' || b == b'\'' {
            let quote = b;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(len);
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        match b {
            b'(' | b'{' | b'[' => {
                depth += 1;
                if depth > maxNestingDepth {
                    return Err(CompilerError::bad(format!(
                        "{label} 括号或代码块嵌套深度超过上限（{maxNestingDepth}）"
                    )));
                }
            }
            b')' | b'}' | b']' => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

/// 将 `src/index.ts` 及可选 `src/*` 内存源码交由独立子进程编译并打包为单个 C2 ESM 脚本。
pub(crate) async fn compileV2Tool(
    entryCode: &str,
    extraFiles: &BTreeMap<String, String>,
    cancel: &CancellationToken,
) -> Result<String, CompilerError> {
    if entryCode.len() > maxSingleFileBytes {
        return Err(CompilerError::tooLarge("src/index.ts 超过单文件 4 MiB 上限"));
    }
    checkNestingDepthFast(entryCode, "src/index.ts")?;
    for (path, content) in extraFiles {
        if content.len() > maxSingleFileBytes {
            return Err(CompilerError::tooLarge(format!(
                "{path} 超过单文件 4 MiB 上限"
            )));
        }
        if !path.ends_with(".json") {
            checkNestingDepthFast(content, path)?;
        }
    }
    let request = WorkerRequest::CompileV2 {
        entryCode: entryCode.to_owned(),
        extraFiles: extraFiles.clone(),
    };
    runWorkerSubprocess(request, cancel)
        .await?
        .ok_or_else(|| CompilerError::bad("插件编译未返回有效脚本"))
}

/// 在独立子进程中校验可选 `codaToolClient` 语法并对最终单文件 v2 ESM 执行安全扫描。
pub(crate) async fn verifyV2Bundle(
    clientCode: Option<&str>,
    scriptBody: &str,
    label: &str,
    cancel: &CancellationToken,
) -> Result<(), CompilerError> {
    if let Some(client) = clientCode {
        if client.len() > maxOutputBundleBytes {
            return Err(CompilerError::tooLarge("codaToolClient 超过 4 MiB 上限"));
        }
        checkNestingDepthFast(client, "codaToolClient")?;
    }
    if scriptBody.len() > maxOutputBundleBytes {
        return Err(CompilerError::tooLarge(format!(
            "{label} 超过 4 MiB v2 单包上限"
        )));
    }
    checkNestingDepthFast(scriptBody, label)?;
    let request = WorkerRequest::VerifyBundle {
        clientCode: clientCode.map(str::to_owned),
        scriptBody: scriptBody.to_owned(),
        label: label.to_owned(),
    };
    let _ = runWorkerSubprocess(request, cancel).await?;
    Ok(())
}

/// 在独立子进程中校验任意前端 UMD 脚本（节点、文件扩展等）的 JS 语法，宿主进程内不直接调 oxc。
#[cfg_attr(not(feature = "work"), allow(dead_code))]
pub(crate) async fn verifyJsSyntax(
    source: &str,
    label: &str,
    cancel: &CancellationToken,
) -> Result<(), CompilerError> {
    if source.len() > 20 * 1024 * 1024 {
        return Err(CompilerError::tooLarge(format!("{label} 超过 20 MB 上限")));
    }
    let request = WorkerRequest::VerifyJsSyntax {
        source: source.to_owned(),
        label: label.to_owned(),
    };
    let _ = runWorkerSubprocess(request, cancel).await?;
    Ok(())
}

#[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
async fn runWorkerSubprocess(
    request: WorkerRequest,
    cancel: &CancellationToken,
) -> Result<Option<String>, CompilerError> {
    use coda_core::supervisor::processGroup;
    use std::process::Command;
    use std::time::{Duration, Instant};

    if cancel.is_cancelled() {
        return Err(CompilerError::conflict("插件编译已取消"));
    }
    let payload = serde_json::to_vec(&request)
        .map_err(|_| CompilerError::bad("插件编译请求序列化失败"))?;
    if payload.len() > maxWorkerInputBytes {
        return Err(CompilerError::tooLarge("插件编译输入超过上限"));
    }
    let exe = std::env::current_exe()
        .map_err(|_| CompilerError::bad("无法定位插件编译工作进程"))?;
    let (stdinReader, mut stdinWriter) =
        std::io::pipe().map_err(|_| CompilerError::bad("无法创建插件编译输入管道"))?;
    let (mut stdoutReader, stdoutWriter) =
        std::io::pipe().map_err(|_| CompilerError::bad("无法创建插件编译输出管道"))?;
    let (stderrReader, stderrWriter) =
        std::io::pipe().map_err(|_| CompilerError::bad("无法创建插件编译输出管道"))?;
    coda_core::diagnostics::forwardStderr("pluginCompiler", stderrReader);

    let mut command = Command::new(exe);
    #[cfg(target_os = "linux")]
    coda_core::linuxEnv::applyIsolatedWorkerEnv(&mut command);
    #[cfg(not(target_os = "linux"))]
    command.env_clear();
    command
        .arg(compilerWorkerArg)
        .stdin(stdinReader)
        .stdout(stdoutWriter)
        .stderr(stderrWriter);
    #[cfg(windows)]
    for key in ["SYSTEMROOT", "SystemRoot", "WINDIR"] {
        if let Some(val) = std::env::var_os(key) {
            command.env(key, val);
        }
    }

    #[cfg(unix)]
    struct Child(processGroup::ShellChild);
    #[cfg(windows)]
    struct Child(std::process::Child, processGroup::Group);
    #[cfg(windows)]
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.1.terminate();
            let _ = self.0.wait();
        }
    }
    impl Child {
        fn exited(&mut self) -> std::io::Result<bool> {
            #[cfg(unix)]
            {
                self.0.exited()
            }
            #[cfg(windows)]
            {
                Ok(self.0.try_wait()?.is_some())
            }
        }
        fn finish(self) -> std::io::Result<std::process::ExitStatus> {
            #[cfg(unix)]
            {
                self.0.finish()
            }
            #[cfg(windows)]
            {
                let mut this = self;
                this.1.terminate()?;
                this.0.wait()
            }
        }
    }

    let mut child = {
        #[cfg(unix)]
        {
            processGroup::ShellChild::spawn(&mut command)
                .map(Child)
                .map_err(|_| CompilerError::bad("无法启动插件编译子进程"))?
        }
        #[cfg(windows)]
        {
            processGroup::Group::spawn(&mut command)
                .map(|(c, g)| Child(c, g))
                .map_err(|_| CompilerError::bad("无法启动插件编译子进程"))?
        }
    };
    drop(command);

    // 独立读写线程防止大源码管道死锁；写完即关写端向子进程发 EOF。
    std::thread::spawn(move || {
        let _ = stdinWriter.write_all(&payload);
        let _ = stdinWriter.flush();
    });
    let (outTx, outRx) = tokio::sync::oneshot::channel::<(Vec<u8>, bool)>();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 16 * 1024];
        let mut truncated = false;
        loop {
            match stdoutReader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let keep = n.min(maxWorkerOutputBytes.saturating_sub(buf.len()));
                    buf.extend_from_slice(&chunk[..keep]);
                    if keep < n {
                        truncated = true;
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = outTx.send((buf, truncated));
    });

    let started = Instant::now();
    loop {
        if cancel.is_cancelled() {
            drop(child);
            return Err(CompilerError::conflict("插件编译已取消"));
        }
        if started.elapsed() >= workerTimeout {
            drop(child);
            return Err(CompilerError::bad("插件源码编译超时，可能存在过度复杂的结构"));
        }
        match child.exited() {
            Ok(true) => break,
            Ok(false) => tokio::time::sleep(Duration::from_millis(10)).await,
            Err(_) => {
                drop(child);
                return Err(CompilerError::bad("插件源码嵌套过深或无法解析"));
            }
        }
    }

    let status = tokio::task::spawn_blocking(move || child.finish())
        .await
        .map_err(|_| CompilerError::bad("插件源码嵌套过深或无法解析"))?
        .map_err(|_| CompilerError::bad("插件源码嵌套过深或无法解析"))?;

    if !status.success() {
        tracing::warn!(exitCode = ?status.code(), "插件编译进程异常退出");
        return Err(CompilerError::bad("插件源码嵌套过深或无法解析"));
    }

    let (stdout, truncated) = outRx
        .await
        .map_err(|_| CompilerError::bad("插件源码嵌套过深或无法解析"))?;
    if truncated {
        return Err(CompilerError::tooLarge("插件编译产物超过 4 MiB 上限"));
    }
    let response: WorkerResponse = serde_json::from_slice(&stdout)
        .map_err(|_| CompilerError::bad("插件源码嵌套过深或无法解析"))?;
    match response {
        WorkerResponse::Ok { code } => Ok(code),
        WorkerResponse::Err { status, message } => {
            let safeStatus = if (400..=499).contains(&status) {
                status
            } else {
                400
            };
            Err(CompilerError {
                status: safeStatus,
                message,
            })
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
async fn runWorkerSubprocess(
    _request: WorkerRequest,
    _cancel: &CancellationToken,
) -> Result<Option<String>, CompilerError> {
    Err(CompilerError::bad("当前平台不支持离线编译 v2 插件"))
}

// ---------------------------------------------------------------------------
// 以下全部函数仅在独立编译子进程（`executeWorkerStdin`）中调用
// ---------------------------------------------------------------------------

struct SecurityScanner {
    inputMode: bool,
    imports: Vec<String>,
    hasDefaultExport: bool,
    error: Option<String>,
}

impl SecurityScanner {
    fn new(inputMode: bool) -> Self {
        Self {
            inputMode,
            imports: Vec::new(),
            hasDefaultExport: false,
            error: None,
        }
    }

    fn fail(&mut self, msg: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(msg.into());
        }
    }

    fn checkSpecifier(&mut self, spec: &str) {
        if spec == "@coda/host" {
            self.imports.push(spec.to_owned());
            return;
        }
        if !self.inputMode {
            self.fail(format!("v2 产物不允许导入非宿主模块：{spec}"));
            return;
        }
        if !spec.starts_with("./") && !spec.starts_with("../") {
            self.fail(format!(
                "v2 源码仅允许导入 \"@coda/host\" 与 src/ 内相对模块，不支持：{spec}"
            ));
            return;
        }
        if spec.contains('\\') || spec.contains('\0') {
            self.fail(format!("相对导入路径无效：{spec}"));
            return;
        }
        self.imports.push(spec.to_owned());
    }
}

impl<'a> Visit<'a> for SecurityScanner {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        if self.error.is_some() {
            return;
        }
        if it.with_clause.is_some() {
            self.fail("v2 不允许导入属性或编译期宏（with / assert）");
            return;
        }
        if it.import_kind.is_type() {
            return;
        }
        let Some(spec) = it.source.value.as_str() else {
            self.fail("v2 导入路径不是有效 UTF-8 字符串");
            return;
        };
        self.checkSpecifier(spec);
    }

    fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
        if self.error.is_some() {
            return;
        }
        if it.export_kind.is_type() {
            return;
        }
        for spec in &it.specifiers {
            if !spec.export_kind.is_type() && moduleExportNameStr(&spec.exported) == Some("default")
            {
                self.hasDefaultExport = true;
            }
        }
        walk::walk_export_named_declaration(self, it);
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        if self.error.is_some() {
            return;
        }
        if it.with_clause.is_some() {
            self.fail("v2 不允许导入属性或编译期宏（with / assert）");
            return;
        }
        if it.export_kind.is_type() {
            return;
        }
        let Some(spec) = it.source.value.as_str() else {
            self.fail("v2 导出源路径不是有效 UTF-8 字符串");
            return;
        };
        self.checkSpecifier(spec);
        for item in &it.specifiers {
            if !item.export_kind.is_type() && moduleExportNameStr(&item.exported) == Some("default")
            {
                self.hasDefaultExport = true;
            }
        }
        walk::walk_export_from_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        if self.error.is_some() {
            return;
        }
        if it.with_clause.is_some() {
            self.fail("v2 不允许导入属性或编译期宏（with / assert）");
            return;
        }
        if it.export_kind.is_type() {
            return;
        }
        let Some(spec) = it.source.value.as_str() else {
            self.fail("v2 导出源路径不是有效 UTF-8 字符串");
            return;
        };
        self.checkSpecifier(spec);
    }

    fn visit_export_default_declaration(&mut self, it: &ExportDefaultDeclaration<'a>) {
        if self.error.is_some() {
            return;
        }
        self.hasDefaultExport = true;
        walk::walk_export_default_declaration(self, it);
    }

    fn visit_import_expression(&mut self, _it: &ImportExpression<'a>) {
        self.fail("v2 不允许动态 import()");
    }

    fn visit_import_meta(&mut self, _it: &ImportMeta) {
        self.fail("v2 不允许使用 import.meta 或元属性");
    }

    fn visit_ts_import_equals_declaration(&mut self, _it: &TSImportEqualsDeclaration<'a>) {
        self.fail("v2 不允许使用 import = require() 语法");
    }

    fn visit_ts_type_annotation(&mut self, _it: &TSTypeAnnotation<'a>) {}
    fn visit_ts_type_alias_declaration(&mut self, _it: &TSTypeAliasDeclaration<'a>) {}
    fn visit_ts_interface_declaration(&mut self, _it: &TSInterfaceDeclaration<'a>) {}

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if self.error.is_some() {
            return;
        }
        let name = it.name.as_str();
        if deniedIdentifiers.contains(&name) {
            self.fail(format!(
                "v2 不允许直接访问受限原语或全局对象：{name}（请通过 @coda/host 的 call 使用宿主能力）"
            ));
        }
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if self.error.is_some() {
            return;
        }
        if let Expression::Identifier(obj) = &it.object
            && matches!(obj.name.as_str(), "globalThis" | "window" | "self")
            && deniedIdentifiers.contains(&it.property.name.as_str())
        {
            self.fail(format!(
                "v2 不允许通过 {} 访问受限原语：{}",
                obj.name, it.property.name
            ));
            return;
        }
        walk::walk_static_member_expression(self, it);
    }
}

fn moduleExportNameStr<'a>(name: &'a ModuleExportName<'a>) -> Option<&'a str> {
    match name {
        ModuleExportName::IdentifierName(id) => Some(id.name.as_str()),
        ModuleExportName::IdentifierReference(id) => Some(id.name.as_str()),
        ModuleExportName::StringLiteral(lit) => lit.value.as_str(),
    }
}

fn formatDiagnostics(label: &str, diagnostics: &[oxc::diagnostics::OxcDiagnostic]) -> String {
    let items: Vec<String> = diagnostics
        .iter()
        .take(5)
        .map(|d| format!("{label}: {d}"))
        .collect();
    if items.is_empty() {
        format!("{label} 语法无效")
    } else {
        items.join("\n")
    }
}

fn sourceTypeFor(path: &str) -> Result<SourceType, CompilerError> {
    if path.ends_with(".ts") || path.ends_with(".mts") {
        Ok(SourceType::ts())
    } else if path.ends_with(".js") || path.ends_with(".mjs") {
        Ok(SourceType::mjs())
    } else {
        Err(CompilerError::bad(format!(
            "v2 仅支持 JavaScript/TypeScript ESM 与 JSON：{path}"
        )))
    }
}

fn workerValidateJsSyntax(source: &str, label: &str) -> Result<(), CompilerError> {
    if source.len() > maxOutputBundleBytes {
        return Err(CompilerError::tooLarge(format!("{label} 超过 4 MiB 上限")));
    }
    checkNestingDepthFast(source, label)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::script()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(CompilerError::bad(formatDiagnostics(
            label,
            &parsed.diagnostics,
        )));
    }
    Ok(())
}

fn workerScanOutputEsm(source: &str, label: &str) -> Result<(), CompilerError> {
    if source.len() > maxOutputBundleBytes {
        return Err(CompilerError::tooLarge(format!(
            "{label} 超过 4 MiB v2 单包上限"
        )));
    }
    checkNestingDepthFast(source, label)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(CompilerError::bad(formatDiagnostics(
            label,
            &parsed.diagnostics,
        )));
    }
    let mut scanner = SecurityScanner::new(false);
    scanner.visit_program(&parsed.program);
    if let Some(error) = scanner.error {
        return Err(CompilerError::bad(format!("{label}：{error}")));
    }
    if !scanner.hasDefaultExport {
        return Err(CompilerError::bad(
            "v2 工具插件必须默认导出（export default）包含 validateConfig 与 createTools 的 ToolPluginV2 对象",
        ));
    }
    Ok(())
}

fn workerTranspileAndScan(
    source: &str,
    relPath: &str,
) -> Result<(String, Vec<String>), CompilerError> {
    if source.len() > maxSingleFileBytes {
        return Err(CompilerError::tooLarge(format!(
            "{relPath} 超过单文件 4 MiB 上限"
        )));
    }
    checkNestingDepthFast(source, relPath)?;
    let sourceType = sourceTypeFor(relPath)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, sourceType).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(CompilerError::bad(formatDiagnostics(
            relPath,
            &parsed.diagnostics,
        )));
    }
    let mut scanner = SecurityScanner::new(true);
    scanner.visit_program(&parsed.program);
    if let Some(error) = scanner.error {
        return Err(CompilerError::bad(format!("{relPath}：{error}")));
    }
    let imports = scanner.imports;
    let mut program = parsed.program;
    if sourceType.is_typescript() {
        let semantic = SemanticBuilder::new().build(&program);
        if !semantic.diagnostics.is_empty() {
            return Err(CompilerError::bad(formatDiagnostics(
                relPath,
                &semantic.diagnostics,
            )));
        }
        let scoping = semantic.semantic.into_scoping();
        let options = TransformOptions::default();
        let transformed = Transformer::new(&allocator, Path::new(relPath), &options)
            .build_with_scoping(scoping, &mut program);
        if !transformed.diagnostics.is_empty() {
            return Err(CompilerError::bad(formatDiagnostics(
                relPath,
                &transformed.diagnostics,
            )));
        }
    }
    let code = Codegen::new()
        .with_options(CodegenOptions::default())
        .build(&program)
        .code;
    Ok((code, imports))
}

fn normalizeRelative(importer: &str, spec: &str) -> Result<String, CompilerError> {
    let baseDir = importer.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut stack: Vec<&str> = if baseDir.is_empty() {
        Vec::new()
    } else {
        baseDir.split('/').collect()
    };
    for part in spec.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if stack.is_empty() {
                    return Err(CompilerError::bad(format!(
                        "相对路径导入越出 src/ 目录：{spec}"
                    )));
                }
                stack.pop();
            }
            seg => stack.push(seg),
        }
    }
    if stack.first().copied() != Some("src") || stack.len() < 2 {
        return Err(CompilerError::bad(format!(
            "相对路径导入必须位于 src/ 目录内：{spec}"
        )));
    }
    Ok(stack.join("/"))
}

fn resolveModule(
    importer: &str,
    spec: &str,
    available: &BTreeMap<String, String>,
) -> Result<String, CompilerError> {
    let base = normalizeRelative(importer, spec)?;
    let candidates = [
        base.clone(),
        format!("{base}.ts"),
        format!("{base}.mts"),
        format!("{base}.js"),
        format!("{base}.mjs"),
        format!("{base}.json"),
        format!("{base}/index.ts"),
        format!("{base}/index.js"),
    ];
    for candidate in candidates {
        if available.contains_key(&candidate) {
            return Ok(candidate);
        }
    }
    if let Some(stem) = base.strip_suffix(".js") {
        let tsCandidate = format!("{stem}.ts");
        if available.contains_key(&tsCandidate) {
            return Ok(tsCandidate);
        }
    }
    if let Some(stem) = base.strip_suffix(".mjs") {
        let mtsCandidate = format!("{stem}.mts");
        if available.contains_key(&mtsCandidate) {
            return Ok(mtsCandidate);
        }
    }
    Err(CompilerError::bad(format!(
        "{importer} 导入的模块不存在：{spec}"
    )))
}

fn collectBindingNames(pattern: &BindingPattern<'_>, out: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(id) => out.push(id.name.to_string()),
        BindingPattern::ObjectPattern(obj) => {
            for prop in &obj.properties {
                collectBindingNames(&prop.value, out);
            }
            if let Some(rest) = &obj.rest {
                collectBindingNames(&rest.argument, out);
            }
        }
        BindingPattern::ArrayPattern(arr) => {
            for elem in arr.elements.iter().flatten() {
                collectBindingNames(elem, out);
            }
            if let Some(rest) = &arr.rest {
                collectBindingNames(&rest.argument, out);
            }
        }
        BindingPattern::AssignmentPattern(assign) => collectBindingNames(&assign.left, out),
    }
}

struct Replacement {
    start: usize,
    end: usize,
    text: String,
}

fn workerRewriteModule(
    relPath: &str,
    js: &str,
    available: &BTreeMap<String, String>,
    usesHost: &mut bool,
) -> Result<String, CompilerError> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(CompilerError::bad(formatDiagnostics(
            relPath,
            &parsed.diagnostics,
        )));
    }
    let program: &Program<'_> = &parsed.program;
    let mut replacements: Vec<Replacement> = Vec::new();
    let mut exports: Vec<(String, String)> = Vec::new();
    let mut exportAlls: Vec<String> = Vec::new();
    let mut defaultCounter = 0usize;

    let moduleExpr = |spec: &str, usesHost: &mut bool| -> Result<String, CompilerError> {
        if spec == "@coda/host" {
            *usesHost = true;
            Ok("__codaHost".to_owned())
        } else {
            let target = resolveModule(relPath, spec, available)?;
            Ok(format!("__codaLoad({})", serde_json::to_string(&target).unwrap()))
        }
    };

    for stmt in &program.body {
        let span: Span = stmt.span();
        match stmt {
            Statement::ImportDeclaration(decl) => {
                let spec = decl
                    .source
                    .value
                    .as_str()
                    .ok_or_else(|| CompilerError::bad("导入路径无效"))?;
                let targetExpr = moduleExpr(spec, usesHost)?;
                let mut code = String::new();
                if let Some(specifiers) = &decl.specifiers {
                    if specifiers.is_empty() {
                        code.push_str(&format!("{targetExpr};"));
                    } else {
                        defaultCounter += 1;
                        let ns = format!("__codaImp{defaultCounter}");
                        code.push_str(&format!("const {ns} = {targetExpr};"));
                        for item in specifiers {
                            match item {
                                ImportDeclarationSpecifier::ImportDefaultSpecifier(d) => {
                                    code.push_str(&format!(
                                        "const {} = {ns}.default;",
                                        d.local.name
                                    ));
                                }
                                ImportDeclarationSpecifier::ImportNamespaceSpecifier(n) => {
                                    code.push_str(&format!("const {} = {ns};", n.local.name));
                                }
                                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                    let imported = moduleExportNameStr(&s.imported)
                                        .ok_or_else(|| CompilerError::bad("导入符号名无效"))?;
                                    code.push_str(&format!(
                                        "const {} = {ns}[{}];",
                                        s.local.name,
                                        serde_json::to_string(imported).unwrap()
                                    ));
                                }
                            }
                        }
                    }
                } else {
                    code.push_str(&format!("{targetExpr};"));
                }
                replacements.push(Replacement {
                    start: span.start as usize,
                    end: span.end as usize,
                    text: code,
                });
            }
            Statement::ExportDefaultDeclaration(decl) => {
                let mut code = String::new();
                match &decl.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(func) => {
                        let inner = &js[func.span.start as usize..func.span.end as usize];
                        if let Some(id) = &func.id {
                            code.push_str(inner);
                            exports.push(("default".to_owned(), id.name.to_string()));
                        } else {
                            defaultCounter += 1;
                            let name = format!("__codaDef{defaultCounter}");
                            code.push_str(&format!("const {name} = {inner};"));
                            exports.push(("default".to_owned(), name));
                        }
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        let inner = &js[class.span.start as usize..class.span.end as usize];
                        if let Some(id) = &class.id {
                            code.push_str(inner);
                            exports.push(("default".to_owned(), id.name.to_string()));
                        } else {
                            defaultCounter += 1;
                            let name = format!("__codaDef{defaultCounter}");
                            code.push_str(&format!("const {name} = {inner};"));
                            exports.push(("default".to_owned(), name));
                        }
                    }
                    other => {
                        let exprSpan = other.span();
                        let inner = &js[exprSpan.start as usize..exprSpan.end as usize];
                        defaultCounter += 1;
                        let name = format!("__codaDef{defaultCounter}");
                        code.push_str(&format!("const {name} = ({inner});"));
                        exports.push(("default".to_owned(), name));
                    }
                }
                replacements.push(Replacement {
                    start: span.start as usize,
                    end: span.end as usize,
                    text: code,
                });
            }
            Statement::ExportDeclaration(decl) => {
                let innerDecl = &decl.declaration;
                let innerSpan = innerDecl.span();
                let innerCode = &js[innerSpan.start as usize..innerSpan.end as usize];
                match innerDecl {
                    Declaration::VariableDeclaration(vars) => {
                        let mut names = Vec::new();
                        for d in &vars.declarations {
                            collectBindingNames(&d.id, &mut names);
                        }
                        for name in names {
                            exports.push((name.clone(), name));
                        }
                    }
                    Declaration::FunctionDeclaration(func) => {
                        if let Some(id) = &func.id {
                            exports.push((id.name.to_string(), id.name.to_string()));
                        }
                    }
                    Declaration::ClassDeclaration(class) => {
                        if let Some(id) = &class.id {
                            exports.push((id.name.to_string(), id.name.to_string()));
                        }
                    }
                    _ => {}
                }
                replacements.push(Replacement {
                    start: span.start as usize,
                    end: span.end as usize,
                    text: innerCode.to_owned(),
                });
            }
            Statement::ExportNamedDeclaration(decl) => {
                for spec in &decl.specifiers {
                    let local = moduleExportNameStr(&spec.local)
                        .ok_or_else(|| CompilerError::bad("导出符号名无效"))?
                        .to_owned();
                    let exported = moduleExportNameStr(&spec.exported)
                        .ok_or_else(|| CompilerError::bad("导出符号名无效"))?
                        .to_owned();
                    exports.push((exported, local));
                }
                replacements.push(Replacement {
                    start: span.start as usize,
                    end: span.end as usize,
                    text: String::new(),
                });
            }
            Statement::ExportFromDeclaration(decl) => {
                let source = decl
                    .source
                    .value
                    .as_str()
                    .ok_or_else(|| CompilerError::bad("导出源路径无效"))?;
                let targetExpr = moduleExpr(source, usesHost)?;
                defaultCounter += 1;
                let ns = format!("__codaRe{defaultCounter}");
                let mut code = format!("const {ns} = {targetExpr};");
                for spec in &decl.specifiers {
                    let local = moduleExportNameStr(&spec.local)
                        .ok_or_else(|| CompilerError::bad("导出符号名无效"))?;
                    let exported = moduleExportNameStr(&spec.exported)
                        .ok_or_else(|| CompilerError::bad("导出符号名无效"))?;
                    code.push_str(&format!(
                        "Object.defineProperty(__codaExp, {}, {{ enumerable: true, get: () => {ns}[{}] }});",
                        serde_json::to_string(exported).unwrap(),
                        serde_json::to_string(local).unwrap()
                    ));
                }
                replacements.push(Replacement {
                    start: span.start as usize,
                    end: span.end as usize,
                    text: code,
                });
            }
            Statement::ExportAllDeclaration(decl) => {
                let source = decl
                    .source
                    .value
                    .as_str()
                    .ok_or_else(|| CompilerError::bad("导出源路径无效"))?;
                let targetExpr = moduleExpr(source, usesHost)?;
                if let Some(exported) = &decl.exported {
                    let name = moduleExportNameStr(exported)
                        .ok_or_else(|| CompilerError::bad("导出符号名无效"))?;
                    replacements.push(Replacement {
                        start: span.start as usize,
                        end: span.end as usize,
                        text: format!(
                            "Object.defineProperty(__codaExp, {}, {{ enumerable: true, value: {targetExpr} }});",
                            serde_json::to_string(name).unwrap()
                        ),
                    });
                } else {
                    exportAlls.push(targetExpr);
                    replacements.push(Replacement {
                        start: span.start as usize,
                        end: span.end as usize,
                        text: String::new(),
                    });
                }
            }
            _ => {}
        }
    }

    replacements.sort_by_key(|r| r.start);
    let mut out = String::with_capacity(js.len() + 256);
    for (exported, local) in &exports {
        out.push_str(&format!(
            "Object.defineProperty(__codaExp, {}, {{ enumerable: true, get: () => {local} }});\n",
            serde_json::to_string(exported).unwrap()
        ));
    }
    let mut cursor = 0usize;
    for rep in replacements {
        if rep.start > cursor {
            out.push_str(&js[cursor..rep.start]);
        }
        out.push_str(&rep.text);
        cursor = rep.end;
    }
    if cursor < js.len() {
        out.push_str(&js[cursor..]);
    }
    for star in exportAlls {
        out.push_str(&format!("\n__codaReexport(__codaExp, {star});"));
    }
    Ok(out)
}

fn workerCompileV2(
    entryCode: &str,
    extraFiles: &BTreeMap<String, String>,
) -> Result<String, CompilerError> {
    let mut available = BTreeMap::new();
    available.insert("src/index.ts".to_owned(), entryCode.to_owned());
    for (path, content) in extraFiles {
        available.insert(path.clone(), content.clone());
    }

    let mut visited = BTreeSet::new();
    let mut ordered = Vec::new();
    let mut transpiled: BTreeMap<String, String> = BTreeMap::new();
    let mut jsonModules: BTreeMap<String, String> = BTreeMap::new();
    let mut totalBytes = 0usize;
    let mut queue = vec!["src/index.ts".to_owned()];

    while let Some(current) = queue.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        if visited.len() > maxSourceFiles {
            return Err(CompilerError::tooLarge("v2 依赖图超出 256 个文件上限"));
        }
        let Some(raw) = available.get(&current) else {
            return Err(CompilerError::bad(format!("找不到源码文件：{current}")));
        };
        if raw.len() > maxSingleFileBytes {
            return Err(CompilerError::tooLarge(format!(
                "{current} 超过单文件 4 MiB 上限"
            )));
        }
        totalBytes = totalBytes.saturating_add(raw.len());
        if totalBytes > maxTotalSourceBytes {
            return Err(CompilerError::tooLarge("v2 源码总大小超过 16 MiB 上限"));
        }
        if current.ends_with(".json") {
            let parsed: serde_json::Value = serde_json::from_str(raw)
                .map_err(|e| CompilerError::bad(format!("{current} 不是有效 JSON：{e}")))?;
            jsonModules.insert(current.clone(), parsed.to_string());
            ordered.push(current);
            continue;
        }
        let (js, imports) = workerTranspileAndScan(raw, &current)?;
        for spec in imports {
            if spec == "@coda/host" {
                continue;
            }
            let next = resolveModule(&current, &spec, &available)?;
            if !visited.contains(&next) {
                queue.push(next);
            }
        }
        transpiled.insert(current.clone(), js);
        ordered.push(current);
    }

    let finalEsm = if ordered.len() == 1 {
        transpiled
            .remove("src/index.ts")
            .ok_or_else(|| CompilerError::bad("缺少入口文件 src/index.ts"))?
    } else {
        let mut usesHost = false;
        let mut factories = String::new();
        for relPath in &ordered {
            let key = serde_json::to_string(relPath).unwrap();
            if let Some(jsonLit) = jsonModules.get(relPath) {
                factories.push_str(&format!(
                    "__codaMods[{key}] = (__codaExp) => {{ __codaExp.default = {jsonLit}; }};\n"
                ));
            } else if let Some(js) = transpiled.get(relPath) {
                let body = workerRewriteModule(relPath, js, &available, &mut usesHost)?;
                factories.push_str(&format!(
                    "__codaMods[{key}] = (__codaExp, __codaLoad) => {{\n{body}\n}};\n"
                ));
            }
        }
        let hostImport = if usesHost {
            "import * as __codaHost from \"@coda/host\";\n"
        } else {
            ""
        };
        format!(
            "{hostImport}const __codaMods = Object.create(null);\n\
const __codaCache = Object.create(null);\n\
function __codaReexport(target, source) {{\n\
  for (const key of Object.keys(source)) {{\n\
    if (key === \"default\" || Object.prototype.hasOwnProperty.call(target, key)) continue;\n\
    Object.defineProperty(target, key, {{ enumerable: true, get: () => source[key] }});\n\
  }}\n\
}}\n\
function __codaLoad(id) {{\n\
  if (__codaCache[id]) return __codaCache[id];\n\
  const exp = Object.create(null);\n\
  __codaCache[id] = exp;\n\
  __codaMods[id](exp, __codaLoad);\n\
  return exp;\n\
}}\n\
{factories}\
const __codaEntry = __codaLoad(\"src/index.ts\");\n\
export default __codaEntry.default;\n"
        )
    };

    workerScanOutputEsm(&finalEsm, "bundle.tool.js")?;
    Ok(finalEsm)
}
