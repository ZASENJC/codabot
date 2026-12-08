#![allow(non_upper_case_globals)]
use crate::{formatDiagnostics, sourceTypeFor, transpileTsModule};
use oxc::{
    allocator::Allocator,
    ast::ast::{
        BindingPattern, Declaration, ExportAllDeclaration, ExportDefaultDeclarationKind,
        ExportFromDeclaration, ImportDeclaration, ImportDeclarationSpecifier, ImportExpression,
        ImportMeta, ModuleExportName, Program, Statement, TSImportEqualsDeclaration,
    },
    ast_visit::{Visit, walk},
    parser::Parser,
    span::{GetSpan, SourceType, Span},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const policyEntry: &str = "policyAdapter.js";
const policyWhitelist: &[&str] = &[
    "src/index.ts",
    "src/characterCard.ts",
    "src/intent.ts",
    "src/intro.ts",
    "src/linkReview.ts",
    "src/memory.ts",
    "src/shell.ts",
];

struct PolicyImportScanner {
    imports: Vec<String>,
    allowParentDot: bool,
    error: Option<String>,
}

impl PolicyImportScanner {
    fn new(allowParentDot: bool) -> Self {
        Self {
            imports: Vec::new(),
            allowParentDot,
            error: None,
        }
    }

    fn fail(&mut self, msg: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(msg.into());
        }
    }

    fn checkSpecifier(&mut self, spec: &str) {
        let validPrefix = if self.allowParentDot {
            spec.starts_with("./") || spec.starts_with("../")
        } else {
            spec.starts_with("./")
        };
        if !validPrefix {
            self.fail(format!("只允许相对静态导入包内受控模块：{spec}"));
            return;
        }
        if spec.contains('\\') || spec.contains('\0') {
            self.fail(format!("模块导入路径无效：{spec}"));
            return;
        }
        self.imports.push(spec.to_owned());
    }
}

impl<'a> Visit<'a> for PolicyImportScanner {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        if self.error.is_some() {
            return;
        }
        if it.with_clause.is_some() {
            self.fail("内置策略不允许导入属性或编译期宏");
            return;
        }
        if it.import_kind.is_type() {
            return;
        }
        let Some(spec) = it.source.value.as_str() else {
            self.fail("内置策略导入路径不是有效 UTF-8 字符串");
            return;
        };
        self.checkSpecifier(spec);
    }

    fn visit_export_from_declaration(&mut self, it: &ExportFromDeclaration<'a>) {
        if self.error.is_some() {
            return;
        }
        if it.with_clause.is_some() {
            self.fail("内置策略不允许导入属性或编译期宏");
            return;
        }
        if it.export_kind.is_type() {
            return;
        }
        let Some(spec) = it.source.value.as_str() else {
            self.fail("内置策略导出源路径不是有效 UTF-8 字符串");
            return;
        };
        self.checkSpecifier(spec);
        walk::walk_export_from_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        if self.error.is_some() {
            return;
        }
        if it.with_clause.is_some() {
            self.fail("内置策略不允许导入属性或编译期宏");
            return;
        }
        if it.export_kind.is_type() {
            return;
        }
        let Some(spec) = it.source.value.as_str() else {
            self.fail("内置策略导出源路径不是有效 UTF-8 字符串");
            return;
        };
        self.checkSpecifier(spec);
    }

    fn visit_import_expression(&mut self, _it: &ImportExpression<'a>) {
        self.fail("内置策略不允许动态 import()");
    }

    fn visit_import_meta(&mut self, _it: &ImportMeta) {
        self.fail("内置策略不允许使用 import.meta");
    }

    fn visit_ts_import_equals_declaration(&mut self, _it: &TSImportEqualsDeclaration<'a>) {
        self.fail("内置策略不允许使用 import = require() 语法");
    }
}

fn moduleExportNameStr<'a>(name: &'a ModuleExportName<'a>) -> Option<&'a str> {
    match name {
        ModuleExportName::IdentifierName(id) => Some(id.name.as_str()),
        ModuleExportName::IdentifierReference(id) => Some(id.name.as_str()),
        ModuleExportName::StringLiteral(lit) => lit.value.as_str(),
    }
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

fn resolveWhitelistModule(
    importer: &str,
    spec: &str,
    allowed: &BTreeSet<String>,
) -> Result<String, String> {
    if !spec.starts_with("./") {
        return Err(format!(
            "内置策略只允许静态导入已登记的本包文件：{spec}"
        ));
    }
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
                    return Err(format!(
                        "内置策略相对导入越出包根目录：{spec}"
                    ));
                }
                stack.pop();
            }
            seg => stack.push(seg),
        }
    }
    let resolved = stack.join("/");
    if allowed.contains(&resolved) {
        return Ok(resolved);
    }
    Err(format!(
        "内置策略只允许静态导入已登记的本包文件：{spec}（{importer} -> {resolved}）"
    ))
}

fn scanImports(source: &str, relPath: &str, allowParentDot: bool) -> Result<Vec<String>, String> {
    let sourceType = sourceTypeFor(relPath)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, sourceType).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(formatDiagnostics(relPath, &parsed.diagnostics));
    }
    let mut scanner = PolicyImportScanner::new(allowParentDot);
    scanner.visit_program(&parsed.program);
    if let Some(error) = scanner.error {
        return Err(format!("{relPath}：{error}"));
    }
    Ok(scanner.imports)
}

struct Replacement {
    start: usize,
    end: usize,
    text: String,
}

fn rewriteModule(
    relPath: &str,
    js: &str,
    resolveTarget: &dyn Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(formatDiagnostics(relPath, &parsed.diagnostics));
    }
    let program: &Program<'_> = &parsed.program;
    let mut replacements: Vec<Replacement> = Vec::new();
    let mut exports: Vec<(String, String)> = Vec::new();
    let mut exportAlls: Vec<String> = Vec::new();
    let mut counter = 0usize;

    let loadExpr = |spec: &str| -> Result<String, String> {
        let target = resolveTarget(spec)?;
        Ok(format!(
            "__codaLoad({})",
            serde_json::to_string(&target).unwrap()
        ))
    };

    for stmt in &program.body {
        let span: Span = stmt.span();
        match stmt {
            Statement::ImportDeclaration(decl) => {
                if decl.import_kind.is_type() {
                    replacements.push(Replacement {
                        start: span.start as usize,
                        end: span.end as usize,
                        text: String::new(),
                    });
                    continue;
                }
                let spec = decl
                    .source
                    .value
                    .as_str()
                    .ok_or_else(|| format!("{relPath} 导入路径无效"))?;
                let targetExpr = loadExpr(spec)?;
                let mut code = String::new();
                if let Some(specifiers) = &decl.specifiers {
                    let runtimeSpecs: Vec<&ImportDeclarationSpecifier<'_>> = specifiers
                        .iter()
                        .filter(|item| match item {
                            ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                !s.import_kind.is_type()
                            }
                            _ => true,
                        })
                        .collect();
                    if runtimeSpecs.is_empty() {
                        code.push_str(&format!("{targetExpr};"));
                    } else {
                        counter += 1;
                        let ns = format!("__codaImp{counter}");
                        code.push_str(&format!("const {ns} = {targetExpr};"));
                        for item in runtimeSpecs {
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
                                        .ok_or_else(|| format!("{relPath} 导入符号名无效"))?;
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
                            counter += 1;
                            let name = format!("__codaDef{counter}");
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
                            counter += 1;
                            let name = format!("__codaDef{counter}");
                            code.push_str(&format!("const {name} = {inner};"));
                            exports.push(("default".to_owned(), name));
                        }
                    }
                    other => {
                        let exprSpan = other.span();
                        let inner = &js[exprSpan.start as usize..exprSpan.end as usize];
                        counter += 1;
                        let name = format!("__codaDef{counter}");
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
                if !decl.export_kind.is_type() {
                    for spec in &decl.specifiers {
                        if spec.export_kind.is_type() {
                            continue;
                        }
                        let local = moduleExportNameStr(&spec.local)
                            .ok_or_else(|| format!("{relPath} 导出符号名无效"))?
                            .to_owned();
                        let exported = moduleExportNameStr(&spec.exported)
                            .ok_or_else(|| format!("{relPath} 导出符号名无效"))?
                            .to_owned();
                        exports.push((exported, local));
                    }
                }
                replacements.push(Replacement {
                    start: span.start as usize,
                    end: span.end as usize,
                    text: String::new(),
                });
            }
            Statement::ExportFromDeclaration(decl) => {
                if decl.export_kind.is_type() {
                    replacements.push(Replacement {
                        start: span.start as usize,
                        end: span.end as usize,
                        text: String::new(),
                    });
                    continue;
                }
                let source = decl
                    .source
                    .value
                    .as_str()
                    .ok_or_else(|| format!("{relPath} 导出源路径无效"))?;
                let targetExpr = loadExpr(source)?;
                counter += 1;
                let ns = format!("__codaRe{counter}");
                let mut code = format!("const {ns} = {targetExpr};");
                for spec in &decl.specifiers {
                    if spec.export_kind.is_type() {
                        continue;
                    }
                    let local = moduleExportNameStr(&spec.local)
                        .ok_or_else(|| format!("{relPath} 导出符号名无效"))?;
                    let exported = moduleExportNameStr(&spec.exported)
                        .ok_or_else(|| format!("{relPath} 导出符号名无效"))?;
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
                if decl.export_kind.is_type() {
                    replacements.push(Replacement {
                        start: span.start as usize,
                        end: span.end as usize,
                        text: String::new(),
                    });
                    continue;
                }
                let source = decl
                    .source
                    .value
                    .as_str()
                    .ok_or_else(|| format!("{relPath} 导出源路径无效"))?;
                let targetExpr = loadExpr(source)?;
                if let Some(exported) = &decl.exported {
                    let name = moduleExportNameStr(exported)
                        .ok_or_else(|| format!("{relPath} 导出符号名无效"))?;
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

/// 打包 `@coda/bot` 受信入口 `policyAdapter.js` 及白名单内 `src/*.ts` 源码为单文件 ESM `botPolicy.js`。
/// 顶层仅具名导出 `policyVersion` 与 `callBot`，供 `coda-plugin-host` 在 QuickJS 内加载执行。
pub fn bundleBotPolicy(botRoot: &Path) -> Result<String, String> {
    let allowed: BTreeSet<String> = policyWhitelist.iter().map(|s| (*s).to_owned()).collect();
    let mut sources: BTreeMap<String, String> = BTreeMap::new();
    for rel in std::iter::once(policyEntry).chain(policyWhitelist.iter().copied()) {
        let full = botRoot.join(rel);
        let raw = fs::read_to_string(&full)
            .map_err(|e| format!("读取策略文件 {} 失败：{e}", full.display()))?;
        sources.insert(rel.to_owned(), raw);
    }

    let mut visited = BTreeSet::new();
    let mut ordered = Vec::new();
    let mut transpiled: BTreeMap<String, String> = BTreeMap::new();
    let mut queue = vec![policyEntry.to_owned()];

    while let Some(current) = queue.pop() {
        if !visited.insert(current.clone()) {
            continue;
        }
        let raw = sources
            .get(&current)
            .ok_or_else(|| format!("缺少策略文件：{current}"))?;
        let imports = scanImports(raw, &current, false)?;
        for spec in imports {
            let next = resolveWhitelistModule(&current, &spec, &allowed)?;
            if !visited.contains(&next) {
                queue.push(next);
            }
        }
        let js = transpileTsModule(raw, &current)?;
        transpiled.insert(current.clone(), js);
        ordered.push(current);
    }

    let mut factories = String::new();
    for relPath in &ordered {
        let key = serde_json::to_string(relPath).unwrap();
        let js = transpiled
            .get(relPath)
            .ok_or_else(|| format!("缺少转译产物：{relPath}"))?;
        let body = rewriteModule(relPath, js, &|spec| {
            resolveWhitelistModule(relPath, spec, &allowed)
        })?;
        factories.push_str(&format!(
            "__codaMods[{key}] = (__codaExp, __codaLoad) => {{\n{body}\n}};\n"
        ));
    }

    let bundle = format!(
        "const __codaMods = Object.create(null);\n\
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
const __codaEntry = __codaLoad({entryKey});\n\
export const policyVersion = __codaEntry.policyVersion;\n\
export function callBot(op, input) {{\n\
  return __codaEntry.callBot(op, input);\n\
}}\n",
        entryKey = serde_json::to_string(policyEntry).unwrap()
    );

    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &bundle, SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(formatDiagnostics("botPolicy.js", &parsed.diagnostics));
    }
    Ok(bundle)
}

fn normalizeEntryRel(entryRel: &str) -> Result<String, String> {
    if entryRel.is_empty() || entryRel.contains('\\') || entryRel.contains('\0') {
        return Err(format!("Worker 入口路径无效：{entryRel}"));
    }
    let mut stack: Vec<&str> = Vec::new();
    for part in entryRel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(format!("Worker 入口路径不允许包含 ..：{entryRel}"));
            }
            seg => stack.push(seg),
        }
    }
    if stack.first().copied() != Some("src") || stack.len() < 2 {
        return Err(format!("Worker 入口必须位于 src/ 目录内：{entryRel}"));
    }
    Ok(stack.join("/"))
}

fn resolveWorkerImport(
    workerRoot: &Path,
    srcCanon: &Path,
    importerRel: &str,
    spec: &str,
) -> Result<String, String> {
    if !(spec.starts_with("./") || spec.starts_with("../")) {
        return Err(format!(
            "Worker 打包只允许相对导入 src/ 内模块，禁止外部包或绝对导入：{spec}"
        ));
    }
    if spec.contains('\\') || spec.contains('\0') || spec.contains('?') || spec.contains('#') {
        return Err(format!("Worker 导入路径无效：{spec}"));
    }
    let baseDir = importerRel.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut stack: Vec<&str> = if baseDir.is_empty() {
        Vec::new()
    } else {
        baseDir.split('/').collect()
    };
    for part in spec.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if stack.len() <= 1 {
                    return Err(format!(
                        "Worker 相对导入越出 src/ 边界：{spec}（来源：{importerRel}）"
                    ));
                }
                stack.pop();
            }
            seg => stack.push(seg),
        }
    }
    if stack.first().copied() != Some("src") || stack.len() < 2 {
        return Err(format!(
            "Worker 相对导入越出 src/ 边界：{spec}（来源：{importerRel}）"
        ));
    }
    let joined = stack.join("/");
    let mut candidates: Vec<String> = Vec::new();
    if let Some(stem) = joined.strip_suffix(".js") {
        candidates.push(joined.clone());
        candidates.push(format!("{stem}.ts"));
    } else if let Some(stem) = joined.strip_suffix(".mjs") {
        candidates.push(joined.clone());
        candidates.push(format!("{stem}.mts"));
    } else if joined.ends_with(".ts") || joined.ends_with(".mts") {
        candidates.push(joined.clone());
    } else {
        candidates.push(format!("{joined}.ts"));
        candidates.push(format!("{joined}.mts"));
        candidates.push(format!("{joined}.js"));
        candidates.push(format!("{joined}.mjs"));
        candidates.push(format!("{joined}/index.ts"));
        candidates.push(format!("{joined}/index.mts"));
        candidates.push(format!("{joined}/index.js"));
        candidates.push(format!("{joined}/index.mjs"));
    }

    for cand in candidates {
        let full = workerRoot.join(&cand);
        if full.is_file() {
            let canon = fs::canonicalize(&full).map_err(|e| {
                format!("解析 Worker 模块路径失败（{}）：{e}", full.display())
            })?;
            if !canon.starts_with(srcCanon) {
                return Err(format!(
                    "Worker 模块路径越出 src/ 边界（禁止符号链接逃逸）：{cand}"
                ));
            }
            return Ok(cand);
        }
    }
    Err(format!(
        "找不到 Worker 导入模块：{spec}（来源：{importerRel}）"
    ))
}

fn collectModuleExports(
    relPath: &str,
    transpiled: &BTreeMap<String, String>,
    resolvedMap: &BTreeMap<(String, String), String>,
    visited: &mut BTreeSet<String>,
    includeDefault: bool,
    outNames: &mut BTreeSet<String>,
) -> Result<(), String> {
    if !visited.insert(relPath.to_owned()) {
        return Ok(());
    }
    let js = transpiled
        .get(relPath)
        .ok_or_else(|| format!("缺少转译产物：{relPath}"))?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, js, SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(formatDiagnostics(relPath, &parsed.diagnostics));
    }
    for stmt in &parsed.program.body {
        match stmt {
            Statement::ExportDefaultDeclaration(_) => {
                if includeDefault {
                    outNames.insert("default".to_owned());
                }
            }
            Statement::ExportDeclaration(decl) => match &decl.declaration {
                Declaration::VariableDeclaration(vars) => {
                    let mut names = Vec::new();
                    for d in &vars.declarations {
                        collectBindingNames(&d.id, &mut names);
                    }
                    for name in names {
                        if includeDefault || name != "default" {
                            outNames.insert(name);
                        }
                    }
                }
                Declaration::FunctionDeclaration(func) => {
                    if let Some(id) = &func.id {
                        let name = id.name.to_string();
                        if includeDefault || name != "default" {
                            outNames.insert(name);
                        }
                    }
                }
                Declaration::ClassDeclaration(class) => {
                    if let Some(id) = &class.id {
                        let name = id.name.to_string();
                        if includeDefault || name != "default" {
                            outNames.insert(name);
                        }
                    }
                }
                _ => {}
            },
            Statement::ExportNamedDeclaration(decl) if !decl.export_kind.is_type() => {
                for spec in &decl.specifiers {
                    if spec.export_kind.is_type() {
                        continue;
                    }
                    let exported = moduleExportNameStr(&spec.exported)
                        .ok_or_else(|| format!("{relPath} 导出符号名无效"))?;
                    if includeDefault || exported != "default" {
                        outNames.insert(exported.to_owned());
                    }
                }
            }
            Statement::ExportFromDeclaration(decl) if !decl.export_kind.is_type() => {
                for spec in &decl.specifiers {
                    if spec.export_kind.is_type() {
                        continue;
                    }
                    let exported = moduleExportNameStr(&spec.exported)
                        .ok_or_else(|| format!("{relPath} 导出符号名无效"))?;
                    if includeDefault || exported != "default" {
                        outNames.insert(exported.to_owned());
                    }
                }
            }
            Statement::ExportAllDeclaration(decl) if !decl.export_kind.is_type() => {
                if let Some(exported) = &decl.exported {
                    let name = moduleExportNameStr(exported)
                        .ok_or_else(|| format!("{relPath} 导出符号名无效"))?;
                    if includeDefault || name != "default" {
                        outNames.insert(name.to_owned());
                    }
                } else if let Some(spec) = decl.source.value.as_str()
                    && let Some(target) = resolvedMap.get(&(relPath.to_owned(), spec.to_owned()))
                {
                    collectModuleExports(
                        target,
                        transpiled,
                        resolvedMap,
                        visited,
                        false,
                        outNames,
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn isValidJsIdentifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let validStart = first.is_ascii_alphabetic() || first == '_' || first == '$';
    let validRest = chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    let reserved = matches!(
        name,
        "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "import"
            | "in"
            | "instanceof"
            | "new"
            | "null"
            | "return"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typeof"
            | "var"
            | "void"
            | "while"
            | "with"
            | "await"
            | "yield"
            | "let"
            | "static"
            | "implements"
            | "interface"
            | "package"
            | "private"
            | "protected"
            | "public"
    );
    validStart && validRest && !reserved
}

/// 从 `workerRoot.join(entryRel)`（如 `src/worker.ts`）递归打包受限 ESM Worker 为单文件标准 ESM 模块，
/// 并用 `oxc` 二次解析校验生成的整份 ESM 语法合法。
pub fn bundleWorkerEsm(workerRoot: &Path, entryRel: &str) -> Result<String, String> {
    let entryNorm = normalizeEntryRel(entryRel)?;
    let srcDir = workerRoot.join("src");
    let srcCanon = fs::canonicalize(&srcDir)
        .map_err(|e| format!("无法定位 Worker src 目录（{}）：{e}", srcDir.display()))?;
    let entryFull = workerRoot.join(&entryNorm);
    let entryCanon = fs::canonicalize(&entryFull)
        .map_err(|e| format!("无法读取 Worker 入口（{}）：{e}", entryFull.display()))?;
    if !entryCanon.starts_with(&srcCanon) {
        return Err(format!("Worker 入口越出 src/ 边界：{entryNorm}"));
    }

    let mut visited = BTreeSet::new();
    let mut ordered = Vec::new();
    let mut transpiled: BTreeMap<String, String> = BTreeMap::new();
    let mut resolvedMap: BTreeMap<(String, String), String> = BTreeMap::new();

    #[allow(clippy::too_many_arguments)]
    fn visitWorkerModule(
        current: &str,
        workerRoot: &Path,
        srcCanon: &Path,
        visited: &mut BTreeSet<String>,
        ordered: &mut Vec<String>,
        transpiled: &mut BTreeMap<String, String>,
        resolvedMap: &mut BTreeMap<(String, String), String>,
    ) -> Result<(), String> {
        if !visited.insert(current.to_owned()) {
            return Ok(());
        }
        let full = workerRoot.join(current);
        let raw = fs::read_to_string(&full)
            .map_err(|e| format!("读取 Worker 模块失败（{}）：{e}", full.display()))?;
        let imports = scanImports(&raw, current, true)?;
        for spec in imports {
            let next = resolveWorkerImport(workerRoot, srcCanon, current, &spec)?;
            resolvedMap.insert((current.to_owned(), spec), next.clone());
            visitWorkerModule(
                &next,
                workerRoot,
                srcCanon,
                visited,
                ordered,
                transpiled,
                resolvedMap,
            )?;
        }
        let js = transpileTsModule(&raw, current)?;
        transpiled.insert(current.to_owned(), js);
        ordered.push(current.to_owned());
        Ok(())
    }

    visitWorkerModule(
        &entryNorm,
        workerRoot,
        &srcCanon,
        &mut visited,
        &mut ordered,
        &mut transpiled,
        &mut resolvedMap,
    )?;

    let mut factories = String::new();
    for relPath in &ordered {
        let key = serde_json::to_string(relPath).unwrap();
        let js = transpiled
            .get(relPath)
            .ok_or_else(|| format!("缺少 Worker 转译产物：{relPath}"))?;
        let body = rewriteModule(relPath, js, &|spec| {
            resolvedMap
                .get(&(relPath.clone(), spec.to_owned()))
                .cloned()
                .ok_or_else(|| format!("未解析的 Worker 导入：{spec}（来源：{relPath}）"))
        })?;
        factories.push_str(&format!(
            "__codaMods[{key}] = (__codaExp, __codaLoad) => {{\n{body}\n}};\n"
        ));
    }

    let mut exportVisited = BTreeSet::new();
    let mut entryExports = BTreeSet::new();
    collectModuleExports(
        &entryNorm,
        &transpiled,
        &resolvedMap,
        &mut exportVisited,
        true,
        &mut entryExports,
    )?;

    let mut exportTail = String::new();
    if entryExports.remove("default") {
        exportTail.push_str("export default __codaEntry.default;\n");
    }
    let mut aliasIdx = 0usize;
    for name in entryExports {
        if isValidJsIdentifier(&name) {
            exportTail.push_str(&format!("export const {name} = __codaEntry.{name};\n"));
        } else {
            aliasIdx += 1;
            let lit = serde_json::to_string(&name).unwrap();
            exportTail.push_str(&format!(
                "const __codaExpAlias{aliasIdx} = __codaEntry[{lit}];\nexport {{ __codaExpAlias{aliasIdx} as {lit} }};\n"
            ));
        }
    }

    let bundle = format!(
        "const __codaMods = Object.create(null);\n\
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
const __codaEntry = __codaLoad({entryKey});\n\
{exportTail}",
        entryKey = serde_json::to_string(&entryNorm).unwrap()
    );

    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &bundle, SourceType::mjs()).parse();
    if !parsed.diagnostics.is_empty() {
        return Err(formatDiagnostics("worker.mjs", &parsed.diagnostics));
    }
    Ok(bundle)
}
