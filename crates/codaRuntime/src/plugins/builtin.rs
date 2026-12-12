//! 原生工具的宿主契约和只读目录。具体工具由产品装配，运行时只消费本次注入的目录。
pub use super::builtinState::{isDisabled, isRemoved};
use super::{
    CallKind, PluginRuntime, PluginServices, TrustedContext, WorkspaceAccess, hostFailure,
    openPluginKv, toolAccess::ToolAccess,
};
use crate::{
    approval::CapabilityConfirmer,
    driver::UpdateSink,
    interactions::{CommittedAnswer, PageInteractions},
};
use coda_contracts::{HostFailure, KernelToolResult, ToolDescriptor};
use coda_core::credentials::Vault;
use coda_host::{BoxFuture, KvStore, VaultContext};
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value};
use std::{path::Path, sync::Arc, time::Duration};

/// 仅由本 crate 的产品装配层构造，复制句柄不会复制或重新注册工具。
#[derive(Clone, Copy)]
pub struct BuiltinCatalog(&'static [&'static dyn BuiltinToolPlugin]);

impl BuiltinCatalog {
    pub(crate) const fn new(plugins: &'static [&'static dyn BuiltinToolPlugin]) -> Self {
        Self(plugins)
    }

    pub fn all(self) -> &'static [&'static dyn BuiltinToolPlugin] {
        self.0
    }

    pub fn get(self, id: &str) -> Option<&'static dyn BuiltinToolPlugin> {
        self.0.iter().copied().find(|plugin| plugin.id() == id)
    }

    pub fn contains(self, id: &str) -> bool {
        self.get(id).is_some()
    }

    /// 每次都检查实际标记。未知名称、卸载、停用和读取失败均不可执行。
    pub fn isEnabled(self, dataRoot: &Path, id: &str) -> bool {
        self.contains(id)
            && matches!(isRemoved(dataRoot, id), Ok(false))
            && matches!(isDisabled(dataRoot, id), Ok(false))
    }
}

#[derive(Clone, Debug)]
pub struct BuiltinToolSpec {
    pub descriptor: ToolDescriptor,
    pub guidelines: Vec<String>,
    pub label: Option<String>,
    pub executionMode: Option<String>,
}

pub struct BuiltinToolOutput {
    pub result: KernelToolResult,
    pub answerProofs: Vec<CommittedAnswer>,
}

impl BuiltinToolOutput {
    pub fn fromResult(result: KernelToolResult) -> Self {
        Self {
            result,
            answerProofs: Vec::new(),
        }
    }
}

impl From<KernelToolResult> for BuiltinToolOutput {
    fn from(result: KernelToolResult) -> Self {
        Self::fromResult(result)
    }
}

pub struct BuiltinCallContext<'a> {
    pub pluginId: &'a str,
    pub trusted: &'a TrustedContext,
    pub config: &'a Map<String, Value>,
    pub dataRoot: &'a Path,
    pub profile: &'a str,
    pub services: &'a PluginServices,
    pub runtime: &'a Arc<PluginRuntime>,
    #[cfg_attr(
        not(any(feature = "bot", feature = "work", feature = "harness")),
        allow(dead_code)
    )]
    pub(crate) host: Option<&'a dyn ToolAccess>,
    pub model: Option<&'a Arc<crate::model::BoundModel>>,
    pub pages: Option<&'a Arc<PageInteractions>>,
    pub workspaceAccess: Option<&'a WorkspaceAccess>,
    pub callKind: CallKind,
    pub toolCallId: &'a str,
    /// 所属对话回合；后台与管理调用为空串。
    pub runId: &'a str,
    /// 回合结束时取消（后台与管理调用为永不取消的新令牌）。
    pub runEnd: CancellationToken,
    /// 回合安全护栏（后台与管理调用为 `None`）。
    pub turnGuard: Option<crate::approval::TurnGuard>,
    pub capabilityConfirmer: Option<&'a CapabilityConfirmer>,
    pub update: Option<&'a UpdateSink>,
    pub cancel: CancellationToken,
}

impl BuiltinCallContext<'_> {
    pub fn openKv(&self) -> Result<KvStore, HostFailure> {
        openKv(self.trusted, self.profile, self.pluginId, self.dataRoot)
    }

    pub fn openVault(&self) -> Result<VaultContext, HostFailure> {
        openVault(self.trusted, self.profile, self.pluginId)
    }

    pub fn openVaultStore(&self) -> Result<Vault, HostFailure> {
        openVaultStore(self.openVault()?)
    }

    pub fn emitUpdate(&self, partial: KernelToolResult) {
        if let Some(sink) = self.update {
            sink(partial);
        }
    }
}

pub struct BuiltinManageContext<'a> {
    pub pluginId: &'a str,
    pub trusted: &'a TrustedContext,
    pub config: &'a Map<String, Value>,
    pub configRevision: &'a str,
    pub dataRoot: &'a Path,
    pub profile: &'a str,
    pub services: &'a PluginServices,
    pub runtime: &'a Arc<PluginRuntime>,
    pub callKind: CallKind,
    pub callId: &'a str,
    pub cancel: CancellationToken,
}

impl BuiltinManageContext<'_> {
    pub fn openKv(&self) -> Result<KvStore, HostFailure> {
        openKv(self.trusted, self.profile, self.pluginId, self.dataRoot)
    }

    pub fn openVault(&self) -> Result<VaultContext, HostFailure> {
        openVault(self.trusted, self.profile, self.pluginId)
    }

    pub fn openVaultStore(&self) -> Result<Vault, HostFailure> {
        openVaultStore(self.openVault()?)
    }
}

/// 打开与原 QuickJS `kv.*` 完全同路径、同锁、同作用域的 `KvStore`。
fn openKv(
    trusted: &TrustedContext,
    profile: &str,
    pluginId: &str,
    dataRoot: &Path,
) -> Result<KvStore, HostFailure> {
    if trusted.restricted {
        return Err(hostFailure(403, "FORBIDDEN", "受限回合不允许访问插件存储"));
    }
    openPluginKv(
        &dataRoot.join("pluginKv"),
        profile,
        pluginId,
        pluginId,
        trusted.accountScope.as_deref(),
    )
}

/// 构造与原 QuickJS `secretStore.*` 同作用域的 `VaultContext`。
fn openVault(
    trusted: &TrustedContext,
    profile: &str,
    pluginId: &str,
) -> Result<VaultContext, HostFailure> {
    if trusted.restricted {
        return Err(hostFailure(403, "FORBIDDEN", "受限回合不允许访问凭据库"));
    }
    let account = trusted.accountScope.as_deref().unwrap_or("local");
    VaultContext::new(profile, pluginId, pluginId, account)
}

/// 打开底层 OS 钥匙串 `Vault` 实例（明文凭据绝不离开 Rust）。
fn openVaultStore(ctx: VaultContext) -> Result<Vault, HostFailure> {
    Vault::plugin(&ctx.profile, &ctx.principal, &ctx.instance, &ctx.account)
        .map_err(|err| hostFailure(i64::from(err.status()), err.code(), "凭据库不可用"))
}

pub trait BuiltinToolPlugin: Send + Sync + 'static {
    fn id(&self) -> &'static str;
    fn displayName(&self) -> &'static str;
    fn description(&self) -> &'static str;

    fn version(&self) -> &'static str {
        "0.0.1"
    }

    fn author(&self) -> &'static str {
        "Coda Bot"
    }

    fn repository(&self) -> &'static str {
        "https://github.com/ZASENJC/codabot"
    }

    fn license(&self) -> &'static str {
        "MIT"
    }

    fn readme(&self) -> &'static str {
        ""
    }

    fn prompt(&self) -> &'static str {
        ""
    }

    fn disabledOnFirstInstall(&self) -> bool {
        false
    }

    fn configComponent(&self) -> bool {
        false
    }

    fn components(&self) -> &'static [&'static str] {
        &[]
    }

    fn configRules(&self) -> Vec<Value> {
        Vec::new()
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        Ok(merged)
    }

    fn describeTools(&self, config: &Map<String, Value>) -> Vec<BuiltinToolSpec>;

    fn executionTimeout(&self, _toolName: &str) -> Duration {
        match self.id() {
            "askUser" => Duration::from_secs(1800),
            "ffmpeg" | "mediaGeneration" => Duration::from_secs(660),
            _ => Duration::from_secs(120),
        }
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>>;

    fn manage<'a>(
        &'a self,
        _ctx: BuiltinManageContext<'a>,
        _action: &'a str,
        _input: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async {
            Err(hostFailure(
                400,
                "INVALID_INPUT",
                "该内置工具不支持管理动作",
            ))
        })
    }
}

/// 递归提取 `configRules` 中的 `field` 与默认 `value`，并用 `saved` 逐字段覆盖（与 `installer::collectConfigRuleDefaults` 一致）。
pub fn mergeRuleDefaults(rules: &[Value], saved: Option<&Value>) -> Map<String, Value> {
    let mut merged = Map::new();
    fn visit(items: &[Value], defaults: &mut Map<String, Value>) {
        for item in items {
            let Some(rule) = item.as_object() else {
                continue;
            };
            if let Some(field) = rule.get("field").and_then(Value::as_str)
                && let Some(val) = rule.get("value")
            {
                defaults.insert(field.to_owned(), val.clone());
            }
            if let Some(children) = rule.get("children").and_then(Value::as_array) {
                visit(children, defaults);
            }
            if let Some(controls) = rule.get("control").and_then(Value::as_array) {
                for branch in controls {
                    if let Some(sub) = branch.get("rule").and_then(Value::as_array) {
                        visit(sub, defaults);
                    }
                }
            }
        }
    }
    visit(rules, &mut merged);
    if let Some(Value::Object(savedMap)) = saved {
        merged.extend(savedMap.clone());
    }
    merged
}
