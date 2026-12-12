//! 技能构建。安装可选，工作区源码与归档使用同一批规范化内容。
use super::*;

impl BuildPackage<'_> {
    pub(super) async fn buildSkill(
        &self,
        scope: &BuilderContext<'_>,
        access: &WorkspaceAccess,
        args: &Map<String, Value>,
    ) -> Result<Value, HostFailure> {
        let name = self.name;
        let sourceDir = &self.sourceDir;
        let instructions = optionalStr(args, "instructions", 100_000)?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                badRequest("构建技能包（kind=\"skill\"）需要提供流程规范正文参数 instructions")
            })?;
        let mut extraRefs = normalizeExtraFiles(args.get("references"), "references")?;
        let mut markdown = self.skillMarkdown(instructions)?;
        let mut zipBytes = self.packSkill(&markdown, &extraRefs)?;
        let skillScope = optionalStr(args, "skillScope", 16)?.unwrap_or("global");
        if !matches!(skillScope, "global" | "workspace") {
            return Err(badRequest("skillScope 必须是 \"global\" 或 \"workspace\""));
        }
        let installed = self.install;
        if installed {
            let force = self.force;
            let cancel = scope.cancel.clone();
            if skillScope == "workspace" {
                let access = access.clone();
                let name = name.to_owned();
                let version = self.version.clone();
                (markdown, extraRefs) = tokio::task::spawn_blocking(move || {
                    installWorkspaceSkill(
                        &access, &name, &version, &markdown, &extraRefs, force, &cancel,
                    )?;
                    Ok::<_, HostFailure>((markdown, extraRefs))
                })
                .await
                .map_err(|_| upstream("工作区技能安装被中断"))??;
            } else {
                if !scope.isOwner {
                    return Err(forbidden("只有主人可以在本机安装全局技能插件"));
                }
                let cfg = scope.runtime.config();
                let dataRoot = cfg.dataRoot.clone();
                let productBundle = cfg.productBundle.clone();
                let builtinDir = cfg.builtinDir.clone();
                let fileName = format!("{name}.zip");
                zipBytes = tokio::task::spawn_blocking(move || {
                    installer::installGlobalSkill(
                        &dataRoot,
                        productBundle.as_deref(),
                        builtinDir.as_deref(),
                        &fileName,
                        &zipBytes,
                        force,
                        true,
                        &cancel,
                    )
                    .map_err(mapInstallerError)?;
                    Ok::<_, HostFailure>(zipBytes)
                })
                .await
                .map_err(|_| upstream("全局技能安装被中断"))??;
            }
        }

        let artifactPath = format!("{sourceDir}/{name}.skill.zip");
        let docPath = format!("{sourceDir}/SKILL.md");
        let mut wsEntries = BTreeMap::new();
        wsEntries.insert(docPath.clone(), markdown.into_bytes());
        for (rel, text) in extraRefs {
            wsEntries.insert(format!("{sourceDir}/{rel}"), text.into_bytes());
        }
        wsEntries.insert(artifactPath.clone(), zipBytes);
        self.writeSources(access, wsEntries, scope.cancel, "写入工作区技能源码被中断")
            .await?;

        let mut details = json!({
            "action": "build",
            "kind": "skill",
            "name": name,
            "displayName": self.displayName,
            "version": self.version,
            "sourceDir": sourceDir,
            "docPath": docPath,
            "artifactPath": artifactPath,
            "installed": installed,
            "activationNote": if installed {
                "技能包已安装启用，当前会话立即生效。"
            } else {
                "已在当前工作区生成完整 SKILL.md 源码与 .skill.zip 安装包（尚未安装到本机 Coda）。"
            }
        });
        if installed {
            details["enabled"] = json!(true);
            details["skillScope"] = json!(skillScope);
        }
        Ok(wrapResult(details))
    }

    fn packSkill(
        &self,
        markdown: &str,
        extraRefs: &BTreeMap<String, String>,
    ) -> Result<Vec<u8>, HostFailure> {
        let name = self.name;
        let mut zipEntries = BTreeMap::new();
        let mut totalBytes = markdown.len();
        zipEntries.insert(format!("{name}/SKILL.md"), markdown.as_bytes().to_vec());
        for (rel, text) in extraRefs {
            totalBytes = totalBytes.saturating_add(text.len());
            if totalBytes > maxArtifactBytes {
                return Err(byStatus(413, "技能资源总大小超过 20 MB 上限"));
            }
            zipEntries.insert(format!("{name}/{rel}"), text.as_bytes().to_vec());
        }
        let zipBytes = installer::packZip(&zipEntries).map_err(mapInstallerError)?;
        if zipBytes.len() > maxArtifactBytes {
            return Err(byStatus(413, "技能压缩包超过 20 MB 上限"));
        }
        installer::unpackZip(&zipBytes, maxArtifactBytes, installer::maxArchiveEntries)
            .map_err(mapInstallerError)?;
        Ok(zipBytes)
    }

    fn skillMarkdown(&self, instructions: &str) -> Result<String, HostFailure> {
        let name = self.name;
        let description = self.description;
        let license = self.license;
        if !validSkillName(name) {
            return Err(badRequest("技能名称无效"));
        }
        if description.trim().is_empty() || description.encode_utf16().count() > 1024 {
            return Err(badRequest("技能 description 必须为 1 至 1024 字符"));
        }
        let normalized = instructions
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let trimmed = normalized.trim();
        let body = if let Some(rest) = trimmed.strip_prefix("---\n") {
            if let Some(end) = rest.find("\n---") {
                let yamlHeader = &rest[..end];
                if yamlHeader
                    .lines()
                    .any(|line| line.trim_start().starts_with("github:"))
                {
                    return Err(badRequest(
                        "技能 frontmatter 中的旧 github 字段已移除，请改用 repository",
                    ));
                }
                rest[end + 4..].trim()
            } else {
                trimmed
            }
        } else {
            trimmed
        };
        if body.is_empty() {
            return Err(badRequest("技能 instructions 正文不能为空"));
        }
        let mut lines = vec![
            "---".to_owned(),
            format!("name: {name}"),
            format!("description: {}", json!(description.trim())),
            "metadata:".to_owned(),
            format!("  version: {}", json!(self.version)),
            format!("  displayName: {}", json!(self.displayName.trim())),
        ];
        if !self.author.is_empty() {
            lines.push(format!("  author: {}", json!(self.author)));
        }
        if let Some(repo) = self.repository.as_deref() {
            lines.push(format!("  repository: {}", json!(repo)));
        }
        lines.push(format!("  license: {}", json!(license)));
        lines.push("---".to_owned());
        lines.push(String::new());
        lines.push(body.to_owned());
        lines.push(String::new());
        let markdown = lines.join("\n");
        if markdown.encode_utf16().count() > 200_000 {
            return Err(badRequest("技能 SKILL.md 总长度不能超过 200000 字符"));
        }
        Ok(markdown)
    }
}
