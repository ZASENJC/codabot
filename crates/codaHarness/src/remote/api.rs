//! 远程 VPS 路由与事件流的序列化类型，与 `packages/contracts/src/harnessRemote.ts` 逐字段对应（改动须两边同步）。

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    Agent,
    KeyFile,
    VaultKey,
    Password,
}

/// 主机档案（非机密字段）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostView {
    pub hostId: String,
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub authKind: AuthKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyPath: Option<String>,
    pub hasSecret: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defaultRemoteDir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// 新增主机（`secret` 只写，交由 [`super::SecretStore`] 存入钥匙串）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostInput {
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub authKind: AuthKind,
    #[serde(default)]
    pub keyPath: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub defaultRemoteDir: Option<String>,
}

/// 修改主机（字段缺省表示保持原值）。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostPatch {
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub authKind: Option<AuthKind>,
    #[serde(default)]
    pub keyPath: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub defaultRemoteDir: Option<String>,
    #[serde(default)]
    pub clearSecret: bool,
    #[serde(default)]
    pub forgetFingerprint: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionStatus {
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostState {
    pub hostId: String,
    pub status: ConnectionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub sessionsUsed: u32,
    pub sessionsLimit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rttMs: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostList {
    pub hosts: Vec<HostView>,
    pub states: Vec<HostState>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportEntry {
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyPath: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxyJump: Option<String>,
    pub exists: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub entries: Vec<ImportEntry>,
    pub unsupported: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportRequest {
    #[serde(default)]
    pub aliases: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectRequest {
    #[serde(default)]
    pub trustFingerprint: Option<String>,
    #[serde(default)]
    pub attemptId: Option<String>,
    #[serde(default)]
    pub answers: Option<Vec<String>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub text: String,
    pub echo: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KnownHostsMatch {
    Match,
    Mismatch,
    Absent,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum ConnectResult {
    Connected {
        host: HostState,
    },
    #[serde(rename_all = "camelCase")]
    HostKeyUntrusted {
        keyType: String,
        fingerprint: String,
        knownHosts: KnownHostsMatch,
    },
    #[serde(rename_all = "camelCase")]
    Prompt {
        attemptId: String,
        name: String,
        instructions: String,
        prompts: Vec<Prompt>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Launch {
    Shell,
    ClaudeCode,
    Codex,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Persistence {
    #[default]
    Plain,
    Tmux,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalStatus {
    Starting,
    Running,
    Ended,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalView {
    pub terminalId: String,
    pub hostId: String,
    pub title: String,
    pub launch: Launch,
    pub persistence: Persistence,
    pub cols: u16,
    pub rows: u16,
    pub status: TerminalStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exitCode: Option<u32>,
    pub createdAt: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenTerminal {
    pub hostId: String,
    pub launch: Launch,
    #[serde(default)]
    pub persistence: Persistence,
    #[serde(default)]
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalList {
    pub terminals: Vec<TerminalView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputOrigin {
    Key,
    Paste,
    Mouse,
    Focus,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputEncoding {
    #[default]
    Utf8,
    Binary,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalInput {
    pub inputSeq: u64,
    pub origin: InputOrigin,
    #[serde(default)]
    pub encoding: InputEncoding,
    pub data: String,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputAck {
    pub applied: u64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Resize {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Subscribe {
    pub terminals: Vec<String>,
    #[serde(default)]
    pub sync: bool,
}

/// `GET /events` 的 NDJSON 事件。
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type")]
pub enum Event {
    #[serde(rename = "hello", rename_all = "camelCase")]
    Hello { streamId: String },
    #[serde(rename = "term.snapshot", rename_all = "camelCase")]
    TermSnapshot {
        terminalId: String,
        seq: u64,
        cols: u16,
        rows: u16,
        /// base64
        data: String,
    },
    #[serde(rename = "term.output", rename_all = "camelCase")]
    TermOutput {
        terminalId: String,
        seq: u64,
        /// base64
        data: String,
    },
    #[serde(rename = "term.state")]
    TermState { terminal: TerminalView },
    #[serde(rename = "term.removed", rename_all = "camelCase")]
    TermRemoved { terminalId: String },
    #[serde(rename = "host.state")]
    HostState { state: HostState },
}
