//! v2 插件原生编译器：基于 `oxc` 实现 TS/JS AST 解析、安全扫描、去类型转译、
//! `src/` 内存依赖图打包与终产物双扫（对应 `packages/host/src/source.ts` 与 `packages/toolScaffold/src/backend.ts`）。
//!
//! 规则：
//! - 最多 256 个源文件，单文件 ≤ 4 MiB，总源码 ≤ 16 MiB，终产物单 ESM ≤ 4 MiB；
//! - 只允许 `@coda/host` 外部导入，禁止 `node:*`/`bun:*`/裸包/动态 `import()`/`import.meta`/
//!   导入属性（`with`/`assert`）/禁用宿主原语；
//! - ACT: 仅打包 `src/` 内存依赖图（不读取 `node_modules` 或磁盘外部配置），对多文件相对导入使用
//!   内联 ESM 实时绑定注册表，支持循环依赖、`export *`、`export default` 与 `.json`。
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
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(crate) const maxSourceFiles: usize = 256;
pub(crate) const maxSingleFileBytes: usize = 4 * 1024 * 1024;
pub(crate) const maxTotalSourceBytes: usize = 16 * 1024 * 1024;
pub(crate) const maxOutputBundleBytes: usize = 4 * 1024 * 1024;
const maxNestingDepth: usize = 2000;
const compilerStackBytes: usize = 64 * 1024 * 1024;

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

/// 在调用递归下降解析器前先以 O(n) 扫描拦截极端嵌套（跳过注释与单双引号字符串），防止栈溢出。
fn checkNestingDepth(source: &str, label: &str) -> Result<(), CompilerError> {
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

/// 在独立大栈线程（64 MiB）中执行 `oxc` 解析/转译/扫描，避免 tokio 工作线程栈溢出。
fn runOnLargeStack<T, F>(task: F) -> Result<T, CompilerError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CompilerError> + Send + 'static,
{
    let handle = std::thread::Builder::new()
        .name("coda-oxc".into())
        .stack_size(compilerStackBytes)
        .spawn(task)
        .map_err(|e| CompilerError::bad(format!("无法启动插件编译线程：{e}")))?;
    handle
        .join()
        .map_err(|_| CompilerError::bad("插件编译线程异常终止"))?
}

/// 校验普通 JS 脚本语法（用于可选的 `codaToolClient` 界面脚本，不依赖 Bun）。
pub(crate) fn validateJsSyntax(source: &str, label: &str) -> Result<(), CompilerError> {
    if source.len() > maxOutputBundleBytes {
        return Err(CompilerError::tooLarge(format!("{label} 超过 4 MiB 上限")));
    }
    checkNestingDepth(source, label)?;
    let ownedSource = source.to_owned();
    let ownedLabel = label.to_owned();
    runOnLargeStack(move || {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &ownedSource, SourceType::script()).parse();
        if !parsed.diagnostics.is_empty() {
            return Err(CompilerError::bad(formatDiagnostics(
                &ownedLabel,
                &parsed.diagnostics,
            )));
        }
        Ok(())
    })
}

fn scanOutputEsmInner(source: &str, label: &str) -> Result<(), CompilerError> {
    if source.len() > maxOutputBundleBytes {
        return Err(CompilerError::tooLarge(format!(
            "{label} 超过 4 MiB v2 单包上限"
        )));
    }
    checkNestingDepth(source, label)?;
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

/// 对最终单文件 v2 ESM 执行严格安全扫描与默认导出检查。
pub(crate) fn scanOutputEsm(source: &str, label: &str) -> Result<(), CompilerError> {
    if source.len() > maxOutputBundleBytes {
        return Err(CompilerError::tooLarge(format!(
            "{label} 超过 4 MiB v2 单包上限"
        )));
    }
    checkNestingDepth(source, label)?;
    let ownedSource = source.to_owned();
    let ownedLabel = label.to_owned();
    runOnLargeStack(move || scanOutputEsmInner(&ownedSource, &ownedLabel))
}

fn transpileAndScan(
    source: &str,
    relPath: &str,
) -> Result<(String, Vec<String>), CompilerError> {
    if source.len() > maxSingleFileBytes {
        return Err(CompilerError::tooLarge(format!(
            "{relPath} 超过单文件 4 MiB 上限"
        )));
    }
    checkNestingDepth(source, relPath)?;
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
    // 允许 TS 习惯的 `./foo.js` 指向同目录 `./foo.ts`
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

fn rewriteModuleForBundle(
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

/// 将 `src/index.ts` 及可选 `src/*` 内存源码编译并打包成单个符合 C2 契约的 ESM 脚本。
/// 在进入 `oxc` 前先预检嵌套深度，并在独立 64 MiB 栈线程执行。
pub(crate) fn compileV2Tool(
    entryCode: &str,
    extraFiles: &BTreeMap<String, String>,
) -> Result<String, CompilerError> {
    checkNestingDepth(entryCode, "src/index.ts")?;
    for (path, content) in extraFiles {
        if !path.ends_with(".json") {
            checkNestingDepth(content, path)?;
        }
    }
    let ownedEntry = entryCode.to_owned();
    let ownedExtra = extraFiles.clone();
    runOnLargeStack(move || compileV2ToolInner(&ownedEntry, &ownedExtra))
}

fn compileV2ToolInner(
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
        let (js, imports) = transpileAndScan(raw, &current)?;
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

    // 单文件快路径：无需打包器外壳，直接输出干净的 ESM。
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
                let body = rewriteModuleForBundle(relPath, js, &available, &mut usesHost)?;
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

    scanOutputEsmInner(&finalEsm, "bundle.tool.js")?;
    Ok(finalEsm)
}
