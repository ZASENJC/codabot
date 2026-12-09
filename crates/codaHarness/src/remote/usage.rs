//! 远程主机外部 CLI 账号额度查询（`agy` 与 `claudeCode`）。
//!
//! - `agy`：经 SSH 短命令通道执行公开子命令 `agy usage --json`，不干扰运行中的终端、不触碰凭据；
//! - `claudeCode`：经 `claude auth status --json` 读取非隐私订阅档位（绝不读邮箱/凭据），
//!   并在运行中且空闲的 Claude Code 终端上按需执行 `/usage` 读屏后按 `Esc` 关闭；
//!   终端忙碌、未打开或遇限流时优雅降级返回内存缓存快照与清晰提示。

use super::api::{Adapter, AgentState, ControlView, TerminalStatus};
use super::remoteExec::ExecOptions;
use super::remoteShell::shellQuote;
use super::tmux::shWrap;
use super::{RemoteError, RemoteHub};
use crate::quota::{
    AccountQuota, ClaudeAuthMeta, classifyAgyUsageError, nowMs, parseAgyUsageJson,
    parseClaudeAuthStatus, parseClaudeUsageScreen,
};
use std::sync::Arc;
use std::time::Duration;

const usageCacheTtlMs: i64 = 30_000;
const agyExecTimeout: Duration = Duration::from_secs(18);
const claudeAuthTimeout: Duration = Duration::from_secs(10);
const beginMarker: &str = "__CODA_USAGE_BEGIN__";
const notFoundMarker: &str = "__CODA_CLI_NOT_FOUND__";

/// 与 `ptyChannel` 保持一致，先经用户登录且交互式 shell 载入 rc（nvm / fnm / volta / 代理 / 自定义环境变量），
/// 再切回 POSIX `/bin/sh` 执行固定片段，并用标记行剥离 rc 输出或无作业控制告警。
fn binExecScript(binary: &str, args: &str) -> String {
    let inner = format!(
        "PATH=\"$PATH:$HOME/.local/bin:$HOME/.antigravity/bin:$HOME/.bun/bin:$HOME/.npm-global/bin:$HOME/.volta/bin:/usr/local/bin:/opt/homebrew/bin\"; \
export PATH; \
if ! command -v {binary} >/dev/null 2>&1; then printf '{notFoundMarker}\\n' >&2; exit 127; fi; \
printf '\\n{beginMarker}\\n'; \
printf '\\n{beginMarker}\\n' >&2; \
exec {binary} {args}"
    );
    format!(
        "export CODA_USAGE_INNER={inner}\n\
sh=\"${{SHELL:-/bin/sh}}\"\n\
case \"${{sh##*/}}\" in\n\
  csh|tcsh) exec /bin/sh -c \"$CODA_USAGE_INNER\" ;;\n\
  sh|dash|ash) exec /bin/sh -l -c \"$CODA_USAGE_INNER\" ;;\n\
esac\n\
exec \"$sh\" -l -i -c '/bin/sh -c \"$CODA_USAGE_INNER\"' </dev/null",
        inner = shellQuote(&inner),
    )
}

fn afterBeginMarker(text: &str) -> &str {
    text.rsplit_once(beginMarker)
        .map_or(text, |(_, tail)| tail.trim_start_matches(['\r', '\n']))
}

impl RemoteHub {
    /// `GET /hosts/:hostId/usage?adapter=agy|claudeCode[&terminalId=...][&force=1]`
    pub async fn hostUsage(
        self: &Arc<Self>,
        hostId: &str,
        adapter: Adapter,
        terminalId: Option<&str>,
        force: bool,
    ) -> Result<AccountQuota, RemoteError> {
        if !matches!(adapter, Adapter::Agy | Adapter::ClaudeCode) {
            return Err(RemoteError::bad("仅支持查询 Antigravity（agy）与 Claude Code 账号额度"));
        }
        self.hosts.get(hostId).await?;
        if self.connections.epoch(hostId).is_none() {
            return Err(RemoteError::conflict("NOT_CONNECTED", "远程主机未连接"));
        }

        let cacheKey = (hostId.to_owned(), adapter);
        if !force
            && let Some(mut snap) = self.usageCache.lock().get(&cacheKey).cloned()
            && !snap.groups.is_empty()
            && nowMs().saturating_sub(snap.fetchedAt) < usageCacheTtlMs
        {
            snap.cached = true;
            return Ok(snap);
        }

        let _guard = self.usageLock.lock().await;
        if !force
            && let Some(mut snap) = self.usageCache.lock().get(&cacheKey).cloned()
            && !snap.groups.is_empty()
            && nowMs().saturating_sub(snap.fetchedAt) < usageCacheTtlMs
        {
            snap.cached = true;
            return Ok(snap);
        }

        match adapter {
            Adapter::Agy => self.fetchRemoteAgyUsage(hostId, &cacheKey).await,
            Adapter::ClaudeCode => self.fetchRemoteClaudeUsage(hostId, terminalId, &cacheKey).await,
            _ => unreachable!(),
        }
    }

    async fn fetchRemoteAgyUsage(
        &self,
        hostId: &str,
        cacheKey: &(String, Adapter),
    ) -> Result<AccountQuota, RemoteError> {
        let cmd = shWrap(&binExecScript("agy", "usage --json"));
        let opts = ExecOptions {
            timeout: agyExecTimeout,
            maxOutput: 256 * 1024,
            stdin: None,
        };
        let out = self.connections.exec(hostId, &cmd, opts).await?;
        let rawStderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let rawStdout = out.stdoutText();
        if out.exitStatus == Some(127) || rawStderr.contains(notFoundMarker) {
            tracing::warn!(host = hostId, "远端主机未检测到 agy CLI");
            return Err(RemoteError::unavailable(
                "AGY_NOT_FOUND",
                "远端主机未检测到 Antigravity CLI（agy）",
            ));
        }
        let stderr = afterBeginMarker(&rawStderr);
        let stdout = afterBeginMarker(&rawStdout);
        if !out.success() {
            let (code, message) = classifyAgyUsageError(stderr, stdout);
            tracing::warn!(host = hostId, exit = ?out.exitStatus, code, "远端 agy usage 返回失败");
            if code == "ACP_AUTH_REQUIRED" {
                self.usageCache.lock().remove(cacheKey);
                return Err(RemoteError::new(401, Some(code), message));
            }
            let status = if code == "AGY_USAGE_UNSUPPORTED" { 503 } else { 502 };
            return Err(RemoteError::new(status, Some(code), message));
        }
        let quota = parseAgyUsageJson(stdout, "tui:agy", None).map_err(|msg| {
            let (code, fallback) = classifyAgyUsageError(stderr, stdout);
            tracing::warn!(host = hostId, code, "远端 agy usage 输出解析失败");
            if code == "ACP_AUTH_REQUIRED" {
                RemoteError::new(401, Some(code), fallback)
            } else {
                RemoteError::new(502, Some("USAGE_FAILED"), msg)
            }
        })?;
        if !quota.groups.is_empty() {
            self.usageCache.lock().insert(cacheKey.clone(), quota.clone());
        }
        Ok(quota)
    }

    async fn probeRemoteClaudeAuth(&self, hostId: &str) -> Result<ClaudeAuthMeta, RemoteError> {
        let cmd = shWrap(&binExecScript("claude", "auth status --json"));
        let opts = ExecOptions {
            timeout: claudeAuthTimeout,
            maxOutput: 64 * 1024,
            stdin: None,
        };
        let out = self.connections.exec(hostId, &cmd, opts).await?;
        let rawStderr = String::from_utf8_lossy(&out.stderr);
        if out.exitStatus == Some(127) || rawStderr.contains(notFoundMarker) {
            tracing::warn!(host = hostId, "远端主机未检测到 claude CLI");
            return Err(RemoteError::unavailable(
                "CLAUDE_NOT_FOUND",
                "远端主机未检测到 Claude Code（claude）",
            ));
        }
        let rawStdout = out.stdoutText();
        Ok(parseClaudeAuthStatus(afterBeginMarker(&rawStdout)))
    }

    fn isIdleEmptyHuman(term: &super::terminal::Terminal) -> bool {
        term.status() != TerminalStatus::Ended
            && term.agentView().adapter == Adapter::ClaudeCode
            && matches!(term.controlView(), ControlView::Human)
            && term.agentView().state == AgentState::Idle
            && term
                .observe(Adapter::ClaudeCode)
                .prompt
                .is_some_and(|p| p.empty)
    }

    fn pickClaudeTerminal(&self, hostId: &str, preferredId: Option<&str>) -> Option<String> {
        let preferred = preferredId
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|id| self.terminals.find(id))
            .filter(|t| {
                t.hostId() == hostId
                    && t.status() != TerminalStatus::Ended
                    && t.agentView().adapter == Adapter::ClaudeCode
            });

        if let Some(term) = &preferred
            && Self::isIdleEmptyHuman(term)
        {
            return Some(term.terminalId().to_owned());
        }

        let hostTerms = self.terminals.ofHost(hostId);
        // 账号额度按远端主机共享：当前会话终端忙碌时，可复用同主机上其他空闲且输入框为空的 CC 终端
        if let Some(idleTerm) = hostTerms.iter().find(|t| Self::isIdleEmptyHuman(t)) {
            return Some(idleTerm.terminalId().to_owned());
        }

        if let Some(term) = preferred {
            return Some(term.terminalId().to_owned());
        }

        hostTerms
            .iter()
            .find(|t| t.status() != TerminalStatus::Ended && t.agentView().adapter == Adapter::ClaudeCode)
            .map(|t| t.terminalId().to_owned())
    }

    fn fallbackClaudeCached(
        &self,
        cacheKey: &(String, Adapter),
        auth: &ClaudeAuthMeta,
        reason: String,
    ) -> AccountQuota {
        if let Some(mut cached) = self.usageCache.lock().get(cacheKey).cloned()
            && !cached.groups.is_empty()
        {
            if auth.tier.is_some() {
                cached.tier = auth.tier.clone();
            }
            if auth.authMethod.is_some() {
                cached.authMethod = auth.authMethod.clone();
            }
            cached.cached = true;
            cached.notice = Some(format!("{reason}；以下为上次缓存"));
            return cached;
        }
        AccountQuota {
            source: "tui:claudeCode".to_owned(),
            tier: auth.tier.clone(),
            authMethod: auth.authMethod.clone(),
            description: None,
            notice: Some(reason),
            groups: Vec::new(),
            rawLines: Vec::new(),
            fetchedAt: nowMs(),
            cached: false,
        }
    }

    async fn fetchRemoteClaudeUsage(
        self: &Arc<Self>,
        hostId: &str,
        terminalId: Option<&str>,
        cacheKey: &(String, Adapter),
    ) -> Result<AccountQuota, RemoteError> {
        let auth = match self.probeRemoteClaudeAuth(hostId).await {
            Ok(meta) => meta,
            Err(err) if err.code == Some("CLAUDE_NOT_FOUND") => return Err(err),
            Err(_) => ClaudeAuthMeta::default(),
        };

        if auth.loggedIn == Some(false) {
            self.usageCache.lock().remove(cacheKey);
            return Ok(AccountQuota {
                source: "tui:claudeCode".to_owned(),
                tier: auth.tier,
                authMethod: auth.authMethod,
                description: None,
                notice: Some("远端 Claude Code 尚未登录，请先在终端完成登录".to_owned()),
                groups: Vec::new(),
                rawLines: Vec::new(),
                fetchedAt: nowMs(),
                cached: false,
            });
        }

        let Some(chosenId) = self.pickClaudeTerminal(hostId, terminalId) else {
            return Ok(self.fallbackClaudeCached(
                cacheKey,
                &auth,
                "读取 Claude Code 额度需远端有运行中且空闲的终端；发出消息或续接会话空闲后可点击刷新".to_owned(),
            ));
        };

        match self.queryClaudeUsage(&chosenId).await {
            Ok(screen) => {
                let parsed = parseClaudeUsageScreen(&screen, auth.tier.clone(), auth.authMethod.clone());
                if !parsed.groups.is_empty() {
                    self.usageCache.lock().insert(cacheKey.clone(), parsed.clone());
                    return Ok(parsed);
                }
                if let Some(notice) = parsed.notice.clone() {
                    return Ok(self.fallbackClaudeCached(cacheKey, &auth, notice));
                }
                Ok(parsed)
            }
            Err(err) => Ok(self.fallbackClaudeCached(cacheKey, &auth, err.message)),
        }
    }

    pub(crate) fn clearHostUsageCache(&self, hostId: &str) {
        self.usageCache.lock().retain(|(h, _), _| h != hostId);
    }
}
