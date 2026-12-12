//! v2 工具构建。先试加载，再根据实际导出项补全自动说明。
use super::*;

struct ToolSpec<'a> {
    prompt: &'a str,
    configRules: Vec<Value>,
    capabilities: HostCapabilities,
}

impl<'a> ToolSpec<'a> {
    fn parse(args: &'a Map<String, Value>) -> Result<Self, HostFailure> {
        let prompt = optionalStr(args, "prompt", 20_000)?
            .map(str::trim)
            .unwrap_or("");
        let configRules = validateConfigRules(args.get("configRules"))?;
        let capabilities: HostCapabilities = match args.get("capabilities") {
            Some(val) => serde_json::from_value(val.clone())
                .map_err(|_| badRequest("capabilities 不是有效的 v2 HostCapabilities 结构"))?,
            None => HostCapabilities::default(),
        };
        grant::validateUserCapabilities(&capabilities).map_err(forbidden)?;
        Ok(Self {
            prompt,
            configRules,
            capabilities,
        })
    }
}

impl BuildPackage<'_> {
    pub(super) async fn buildTool(
        &self,
        scope: &BuilderContext<'_>,
        access: &WorkspaceAccess,
        args: &Map<String, Value>,
        installation: ToolInstallation<'_>,
    ) -> Result<Value, HostFailure> {
        let name = self.name;
        let code = optionalStr(args, "code", 200_000)?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                badRequest("构建工具插件（kind=\"tool\"）需要提供 src/index.ts 源码参数 code")
            })?;
        let extraFiles = normalizeExtraFiles(args.get("files"), "src")?;
        let tool = ToolSpec::parse(args)?;
        let customReadme = optionalStr(args, "readme", 100_000)?;
        let mut readme = match customReadme {
            Some(raw) => validateSevenChapterReadme(raw)?,
            None => self.defaultReadme(&tool.configRules, None)?,
        };
        let compiledJs = compiler::compileV2Tool(code, &extraFiles, scope.cancel)
            .await
            .map_err(mapCompilerError)?;
        let mut bundledSource = self.bundleTool(&tool, &readme, &compiledJs)?;
        let initialConfig = match args.get("config") {
            Some(Value::Object(map)) => Some(map),
            Some(_) => return Err(badRequest("config 必须是对象")),
            None => None,
        };

        // 始终在独立子进程静态校验并在隔离 QuickJS 中试加载，保证产出包可直接加载运行。
        let dry = installer::dryRunV2Tool(
            &scope.runtime.config().dataRoot,
            name,
            &bundledSource,
            initialConfig,
            &BTreeSet::new(),
            scope.cancel,
        )
        .await
        .map_err(mapInstallerError)?;
        if customReadme.is_none() {
            readme = self.defaultReadme(&tool.configRules, Some(&dry.exportedTools))?;
            drop(bundledSource);
            bundledSource = self.bundleTool(&tool, &readme, &compiledJs)?;
        }
        drop(compiledJs);

        let installOutcome = if self.install {
            Some(
                self.installTool(scope, installation, &tool, &bundledSource, initialConfig)
                    .await?,
            )
        } else {
            None
        };

        let sourceDir = &self.sourceDir;
        let (packageJson, tsconfigJson, buildV2Ts) = self.scaffoldFiles(&tool);
        let artifactPath = format!("{sourceDir}/{name}.tool.js");
        let docPath = format!("{sourceDir}/readme.md");
        let mut wsEntries = BTreeMap::new();
        wsEntries.insert(
            format!("{sourceDir}/package.json"),
            packageJson.into_bytes(),
        );
        wsEntries.insert(
            format!("{sourceDir}/tsconfig.json"),
            tsconfigJson.into_bytes(),
        );
        wsEntries.insert(format!("{sourceDir}/buildV2.ts"), buildV2Ts.into_bytes());
        wsEntries.insert(docPath.clone(), readme.into_bytes());
        wsEntries.insert(
            format!("{sourceDir}/src/index.ts"),
            code.as_bytes().to_vec(),
        );
        for (rel, text) in extraFiles {
            wsEntries.insert(format!("{sourceDir}/{rel}"), text.into_bytes());
        }
        wsEntries.insert(artifactPath.clone(), bundledSource.into_bytes());
        self.writeSources(access, wsEntries, scope.cancel, "写入工作区插件源码被中断")
            .await?;

        let mut details = json!({
            "action": "build",
            "kind": "tool",
            "format": "v2",
            "name": name,
            "displayName": self.displayName,
            "version": self.version,
            "sourceDir": sourceDir,
            "docPath": docPath,
            "artifactPath": artifactPath,
            "exportedTools": dry.exportedTools,
            "installed": installOutcome.is_some(),
            "activationNote": if installOutcome.is_some() {
                "v2 工具插件已安装并启用，从下一条消息起即可直接调用。"
            } else {
                "已在当前工作区生成完整 v2 插件源码与 .tool.js 安装包（尚未安装到本机 Coda）。"
            }
        });
        if let Some(outcome) = installOutcome {
            details["enabled"] = json!(true);
            details["sha256"] = json!(outcome.sha256);
            details["grantedCapabilities"] =
                serde_json::to_value(&outcome.grantedCapabilities).unwrap_or_else(|_| json!({}));
            if let Some(saved) = outcome.savedConfig {
                details["savedConfig"] = redactSavedConfig(&saved, &tool.configRules);
            }
        }
        Ok(wrapResult(details))
    }

    async fn installTool(
        &self,
        scope: &BuilderContext<'_>,
        installation: ToolInstallation<'_>,
        tool: &ToolSpec<'_>,
        bundledSource: &str,
        initialConfig: Option<&Map<String, Value>>,
    ) -> Result<installer::InstallToolOutcome, HostFailure> {
        if !scope.isOwner || scope.restricted {
            return Err(forbidden("只有主人可以在本机安装工具插件"));
        }
        let confirmer = scope
            .capabilityConfirmer
            .ok_or_else(|| forbidden("当前宿主回合未提供主人能力确认通道"))?;
        let ownerApproval = confirmer
            .confirm(self.name, &tool.capabilities, scope.cancel)
            .await
            .map_err(forbidden)?;
        installer::installToolV2(
            installation,
            InstallToolRequest {
                name: self.name.to_owned(),
                source: bundledSource.to_owned(),
                force: self.force,
                guardBuiltin: true,
                initialConfig: initialConfig.cloned(),
                approvedCapabilities: tool.capabilities.clone(),
                ownerApproval,
                sourceLabel: "pluginBuilder".to_owned(),
            },
            scope.cancel,
        )
        .await
        .map_err(mapInstallerError)
    }

    fn defaultReadme(
        &self,
        configRules: &[Value],
        exportedTools: Option<&[ExportedToolInfo]>,
    ) -> Result<String, HostFailure> {
        let name = self.name;
        let displayName = self.displayName;
        let license = self.license;
        let repository = self.repository.as_deref();
        let pkgName = format!("@coda/tool-{}", toKebabSuffix(name));
        let toolSection = match exportedTools {
            Some(list) if !list.is_empty() => {
                let mut lines = vec![
                    format!("`createTools({{ config }})` 注册 {} 个工具：", list.len()),
                    String::new(),
                ];
                for tool in list {
                    lines.push(format!("- `{}`：{}", tool.name, tool.description.trim()));
                }
                lines.join("\n")
            }
            _ => format!(
                "`createTools({{ config }})` 默认导出 `{name}` v2 工具能力，输入参数通过 JSON Schema 严格校验后执行并返回结构化文本与 `details`。"
            ),
        };
        let configSection = configTable(configRules);
        let repoDisplay = repository
            .map(|r| format!("`{r}`"))
            .unwrap_or_else(|| "未指定（本地构建插件）".to_owned());

        validateSevenChapterReadme(&format!(
            "# {displayName}（`{pkgName}`）\n\n\
## 清单与标识\n\n\
| 字段 | 值 |\n\
| --- | --- |\n\
| `schemaVersion` / `apiVersion` | `2` / `2` |\n\
| `type` / `backend` | `\"tool\"` / `\"esm\"` |\n\
| `name` | `{}` |\n\
| 包名 | `{pkgName}` |\n\
| `displayName` | `{}` |\n\
| `version` | `{}` |\n\
| `author` | `{}` |\n\
| `repository` | `{}` |\n\
| `license` | `{}` |\n\
| `components` / `configComponent` | `[]` / `false` |\n\
| 构建产物与运行目录 | `plugins/{name}/{name}.tool.js` / `data/toolsV2/{name}.tool.js` |\n\n\
## 功能职责\n\n\
{}\n\n\
## 接口与能力\n\n\
{toolSection}\n\n\
## 配置规则\n\n\
{configSection}\n\n\
## 运行环境与边界\n\n\
- 在宿主隔离的 QuickJS v2 插件运行时执行，所有宿主能力仅经 `@coda/host` 且受主人安装时确认的能力授权约束。\n\
- 敏感配置项在管理接口与对外输出中自动脱敏。\n\n\
## 构建与开发\n\n\
源码保存在工作区 `plugins/{name}/`，可在对话中通过 `pluginBuilder` 重新构建与升级版本。\n\n\
## 仓库与许可\n\n\
- `repository`：{repoDisplay}\n\
- `license`：`{license}`\n",
            json!(name),
            json!(displayName),
            json!(self.version),
            json!(self.author),
            json!(repository.unwrap_or("")),
            json!(license),
            self.description.trim()
        ))
    }

    fn bundleTool(
        &self,
        tool: &ToolSpec<'_>,
        readme: &str,
        compiledJs: &str,
    ) -> Result<String, HostFailure> {
        let mut obj = Map::new();
        obj.insert("schemaVersion".into(), json!(2));
        obj.insert("apiVersion".into(), json!(2));
        obj.insert("type".into(), json!("tool"));
        obj.insert("backend".into(), json!("esm"));
        obj.insert("name".into(), json!(self.name));
        obj.insert("displayName".into(), json!(self.displayName));
        obj.insert("description".into(), json!(self.description));
        obj.insert("version".into(), json!(self.version));
        if !self.author.is_empty() {
            obj.insert("author".into(), json!(self.author));
        }
        if let Some(repo) = self.repository.as_deref() {
            obj.insert("repository".into(), json!(repo));
        }
        if !self.license.is_empty() {
            obj.insert("license".into(), json!(self.license));
        }
        obj.insert("readme".into(), json!(readme));
        obj.insert(
            "capabilities".into(),
            serde_json::to_value(&tool.capabilities)
                .map_err(|_| badRequest("capabilities 无法序列化"))?,
        );
        if !tool.prompt.is_empty() {
            obj.insert("prompt".into(), json!(tool.prompt));
        }
        obj.insert("components".into(), json!([]));
        obj.insert("configComponent".into(), json!(false));
        obj.insert("configRules".into(), Value::Array(tool.configRules.clone()));
        let encoded = serde_json::to_string(&Value::Object(obj))
            .map_err(|_| badRequest("插件清单序列化失败"))?
            .replace('/', "\\u002f");
        let header = format!("/*! codaTool:{encoded} */\n");
        if header.len().saturating_add(compiledJs.len()) > maxArtifactBytes {
            return Err(byStatus(413, "打包后的工具文件超过 20 MB 上限"));
        }
        let mut source = header;
        source.push_str(compiledJs);
        Ok(source)
    }

    fn scaffoldFiles(&self, tool: &ToolSpec<'_>) -> (String, String, String) {
        let pkgName = format!("@coda/tool-{}", toKebabSuffix(self.name));
        let packageJson = format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({
                "name": pkgName,
                "version": self.version,
                "license": self.license,
                "private": true,
                "type": "module",
                "scripts": {
                    "build:v2": "bun buildV2.ts",
                    "typecheck": "tsc"
                },
                "dependencies": {
                    "@coda/host": "workspace:*"
                },
                "devDependencies": {
                    "@coda/tools-scaffold": "workspace:*"
                }
            }))
            .unwrap()
        );
        let tsconfigJson = format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({
                "extends": "../../../tsconfig.base.json",
                "include": ["buildV2.ts", "src"]
            }))
            .unwrap()
        );
        let mut cfg = Map::new();
        cfg.insert("name".into(), json!(self.name));
        cfg.insert("displayName".into(), json!(self.displayName));
        cfg.insert("description".into(), json!(self.description));
        cfg.insert("entry".into(), json!("src/index.ts"));
        cfg.insert("outDir".into(), json!("../../../build/toolsV2"));
        cfg.insert(
            "capabilities".into(),
            serde_json::to_value(&tool.capabilities).unwrap_or_else(|_| json!({})),
        );
        if !tool.prompt.is_empty() {
            cfg.insert("prompt".into(), json!(tool.prompt));
        }
        if !self.author.is_empty() {
            cfg.insert("author".into(), json!(self.author));
        }
        if let Some(repo) = self.repository.as_deref() {
            cfg.insert("repository".into(), json!(repo));
        }
        if !tool.configRules.is_empty() {
            cfg.insert("configRules".into(), Value::Array(tool.configRules.clone()));
        }
        let buildV2Ts = format!(
            "import {{ createToolConfig }} from \"@coda/tools-scaffold\";\n\nawait createToolConfig({}, import.meta.url);\n",
            serde_json::to_string_pretty(&Value::Object(cfg)).unwrap()
        );
        (packageJson, tsconfigJson, buildV2Ts)
    }
}

fn configTable(configRules: &[Value]) -> String {
    let mut ruleRows = Vec::new();
    for item in configRules {
        if let Some(rule) = item.as_object()
            && let (Some(field), Some(kind)) = (
                rule.get("field").and_then(Value::as_str),
                rule.get("type").and_then(Value::as_str),
            )
        {
            let sensitive = rule.get("sensitive") == Some(&Value::Bool(true))
                || rule
                    .get("props")
                    .and_then(Value::as_object)
                    .and_then(|p| p.get("type"))
                    .and_then(Value::as_str)
                    == Some("password");
            let defaultLabel = if sensitive {
                "`\"\"`（敏感凭据脱敏保存）".to_owned()
            } else {
                let rawVal = rule.get("value").unwrap_or(&Value::Null);
                format!("`{}`", escapeCell(&rawVal.to_string()))
            };
            let title = rule.get("title").and_then(Value::as_str).unwrap_or(field);
            let info = rule
                .get("info")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(escapeCell)
                .unwrap_or_else(|| {
                    if sensitive {
                        "敏感配置项，对外输出自动脱敏".into()
                    } else {
                        "按插件配置规则校验".into()
                    }
                });
            ruleRows.push(format!(
                "| `{}` | `{}` | `{}` | {} | {} |",
                escapeCell(field),
                escapeCell(kind),
                escapeCell(title),
                defaultLabel,
                info
            ));
        }
    }
    if ruleRows.is_empty() {
        "本工具无外部表单配置项（`configRules: []`）。".to_owned()
    } else {
        let mut lines = vec![
            "| 字段 (`field`) | 控件类型 (`type`) | 标题 (`title`) | 默认值 (`value`) | 校验与说明 |"
                .to_owned(),
            "| --- | --- | --- | --- | --- |".to_owned(),
        ];
        lines.extend(ruleRows);
        lines.join("\n")
    }
}

fn stripMarkdownCodeFences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut inFence: Option<&str> = None;
    for line in input.lines() {
        let trimmed = line.trim_start();
        if let Some(fence) = inFence {
            if trimmed.starts_with(fence) {
                inFence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            inFence = Some("```");
            continue;
        }
        if trimmed.starts_with("~~~") {
            inFence = Some("~~~");
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn validateSevenChapterReadme(readme: &str) -> Result<String, HostFailure> {
    let trimmed = readme.trim();
    if trimmed.is_empty() {
        return Err(badRequest("工具插件 readme.md 不能为空"));
    }
    if trimmed.encode_utf16().count() > 200_000 {
        return Err(badRequest("工具插件 readme.md 不能超过 200000 个字符"));
    }
    let plain = stripMarkdownCodeFences(trimmed);
    let mut headings = BTreeSet::new();
    for line in plain.lines() {
        if let Some(rest) = line.strip_prefix("##")
            && rest.starts_with(char::is_whitespace)
        {
            let title = rest.trim();
            if !title.is_empty() {
                headings.insert(title.to_owned());
            }
        }
    }
    let missing: Vec<&str> = requiredChapters
        .iter()
        .copied()
        .filter(|chapter| !headings.contains(*chapter))
        .collect();
    if !missing.is_empty() {
        let joined = missing
            .iter()
            .map(|c| format!("## {c}"))
            .collect::<Vec<_>>()
            .join("、");
        return Err(badRequest(format!(
            "工具插件 readme.md 缺少规范要求的标准章节：{joined}"
        )));
    }
    Ok(format!("{trimmed}\n"))
}

fn toKebabSuffix(camel: &str) -> String {
    let mut out = String::with_capacity(camel.len() + 8);
    let chars: Vec<char> = camel.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase()
            && i > 0
            && (chars[i - 1].is_ascii_lowercase() || chars[i - 1].is_ascii_digit())
        {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn escapeCell(value: &str) -> String {
    value
        .replace('|', "\\|")
        .replace(['\r', '\n'], " ")
        .trim()
        .to_owned()
}
