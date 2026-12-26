//! SSH 用户认证：ssh-agent、私钥文件、导入私钥、密码与 keyboard-interactive。
//! 明文凭据只在本模块与 [`SecretStore`] 之间流转，错误信息不含凭据。

use super::api::{AuthKind, Prompt};
use super::hosts::{HostRecord, HostStore};
#[cfg(target_os = "linux")]
use super::sshConfig;
use super::transport::ClientHandler;
use super::RemoteError;
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, decode_secret_key};
use russh::{MethodKind, MethodSet};
#[cfg(target_os = "linux")]
use std::os::unix::fs::FileTypeExt;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zeroize::Zeroizing;

/// 单次认证最多尝试的 agent 身份数（避免触发服务器的 `MaxAuthTries`）。
const maxAgentIdentities: usize = 6;
/// 连续「空提示」应答的上限，防止异常服务器造成死循环。
const maxEmptyRounds: usize = 8;

type SshHandle = Handle<ClientHandler>;

/// keyboard-interactive 提示（文字来自服务器，前端须标明）。
pub(super) struct KiPrompt {
    pub name: String,
    pub instructions: String,
    pub prompts: Vec<Prompt>,
}

pub(super) enum AuthStep {
    Authenticated,
    /// 需要用户作答；半认证会话由调用方保留。
    Prompt(KiPrompt),
}

fn authFailed() -> RemoteError {
    RemoteError::new(401, Some("AUTH_FAILED"), "认证失败：服务器拒绝了所提供的凭据")
}

fn authUnavailable(message: &str) -> RemoteError {
    RemoteError::unavailable("AUTH_UNAVAILABLE", message)
}

fn lostConnection(_: russh::Error) -> RemoteError {
    RemoteError::new(502, Some("CONNECT_FAILED"), "认证过程中连接已中断")
}

/// 按主机档案的认证方式认证；服务器要求交互时返回 [`AuthStep::Prompt`]。
pub(super) async fn authenticate(handle: &mut SshHandle, record: &HostRecord, store: &HostStore) -> Result<AuthStep, RemoteError> {
    match record.authKind {
        AuthKind::Password => passwordAuth(handle, record, store).await,
        AuthKind::Agent => agentAuth(handle, record).await,
        AuthKind::KeyFile | AuthKind::VaultKey => {
            let key = loadPrivateKey(record, store).await?;
            publicKeyAuth(handle, &record.username, key).await
        }
    }
}

/// 把一次主要认证的结果收敛：成功；`partial_success` 或（密钥类）服务器仍接受键盘交互时转入交互；否则失败。
async fn conclude(handle: &mut SshHandle, user: &str, result: AuthResult, allowFallback: bool) -> Result<AuthStep, RemoteError> {
    match result {
        AuthResult::Success => Ok(AuthStep::Authenticated),
        AuthResult::Failure { remaining_methods, partial_success } => {
            let interactive = remaining_methods.contains(&MethodKind::KeyboardInteractive);
            if interactive && (partial_success || allowFallback) {
                return kiStart(handle, user, None).await;
            }
            Err(authFailed())
        }
    }
}

async fn passwordAuth(handle: &mut SshHandle, record: &HostRecord, store: &HostStore) -> Result<AuthStep, RemoteError> {
    let user = record.username.as_str();
    let secret = match &record.vaultHandle {
        Some(h) => Some(store.loadSecret(h).await?),
        None => None,
    };
    let methods = match handle.authenticate_none(user).await.map_err(lostConnection)? {
        AuthResult::Success => return Ok(AuthStep::Authenticated),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods,
    };
    let interactive = methods.contains(&MethodKind::KeyboardInteractive);
    match secret {
        Some(password) if methods.contains(&MethodKind::Password) => {
            let result = handle.authenticate_password(user, password.as_str()).await.map_err(lostConnection)?;
            conclude(handle, user, result, false).await
        }
        Some(password) if interactive => kiStart(handle, user, Some(password)).await,
        None if interactive => kiStart(handle, user, None).await,
        None => Err(authUnavailable("该主机未保存密码，且服务器未提供键盘交互认证")),
        Some(_) => Err(authUnavailable("服务器不支持密码认证")),
    }
}

async fn publicKeyAuth(handle: &mut SshHandle, user: &str, key: PrivateKey) -> Result<AuthStep, RemoteError> {
    let hash = handle.best_supported_rsa_hash().await.map_err(lostConnection)?.flatten();
    let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
    let result = handle.authenticate_publickey(user, key).await.map_err(lostConnection)?;
    conclude(handle, user, result, true).await
}

async fn loadPrivateKey(record: &HostRecord, store: &HostStore) -> Result<PrivateKey, RemoteError> {
    let secret = match &record.vaultHandle {
        Some(h) => Some(store.loadSecret(h).await?),
        None => None,
    };
    let pem: Zeroizing<String> = match record.authKind {
        AuthKind::VaultKey => secret.clone().ok_or_else(|| authUnavailable("尚未导入私钥，请在主机设置中重新导入"))?,
        _ => readKeyFile(record.keyPath.as_deref()).await?,
    };
    // 口令仅用于「私钥文件」；导入的私钥必须无口令。
    let passphrase = (record.authKind == AuthKind::KeyFile).then_some(secret).flatten();
    let hadPassphrase = passphrase.is_some();
    // 解密口令保护的私钥有 KDF 开销，放到阻塞线程。
    let decoded = tokio::task::spawn_blocking(move || decode_secret_key(&pem, passphrase.as_deref().map(String::as_str)))
        .await
        .map_err(|_| authUnavailable("解析私钥失败"))?;
    decoded.map_err(|e| keyError(&e, hadPassphrase))
}

fn keyError(e: &russh::keys::Error, hadPassphrase: bool) -> RemoteError {
    match (e, hadPassphrase) {
        (russh::keys::Error::KeyIsEncrypted, false) => authUnavailable("私钥已加密，请在主机设置中保存私钥口令"),
        (_, true) => RemoteError::new(401, Some("AUTH_FAILED"), "私钥口令不正确，或私钥已损坏"),
        _ => authUnavailable("无法解析私钥，请确认格式受支持"),
    }
}

async fn readKeyFile(path: Option<&str>) -> Result<Zeroizing<String>, RemoteError> {
    let Some(path) = path.map(str::to_owned) else {
        return Err(authUnavailable("未设置私钥文件路径"));
    };
    let read = tokio::task::spawn_blocking(move || std::fs::read_to_string(path)).await;
    match read {
        Ok(Ok(text)) => Ok(Zeroizing::new(text)),
        _ => Err(authUnavailable("无法读取私钥文件，请检查路径与权限")),
    }
}

#[cfg(target_os = "linux")]
fn isUnixSocket(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.file_type().is_socket())
}

/// 收集 Linux 下的 ssh-agent 回退套接字（仅保留已存在且类型为 Unix domain socket 的路径）：
/// 先取 `~/.ssh/config` 只读解析出的 `IdentityAgent`，再按顺序尝试 Linux 桌面常见代理套接字。
#[cfg(target_os = "linux")]
fn collectFallbackAgentSockets(alias: &str, host: &str, skip: Option<&Path>) -> Vec<PathBuf> {
    let mut sockets = Vec::new();
    let mut pushIfSocket = |path: PathBuf| {
        if path.as_os_str().is_empty()
            || skip.is_some_and(|s| s == path.as_path())
            || sockets.contains(&path)
        {
            return;
        }
        if isUnixSocket(&path) {
            sockets.push(path);
        }
    };

    for configured in sshConfig::identityAgentsFromDisk(alias, host) {
        pushIfSocket(PathBuf::from(configured));
    }

    if let Some(runtimeDir) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        pushIfSocket(runtimeDir.join("gcr").join("ssh"));
        pushIfSocket(runtimeDir.join("keyring").join("ssh"));
        pushIfSocket(runtimeDir.join("ssh-agent.socket"));
        pushIfSocket(runtimeDir.join("gnupg").join("S.gpg-agent.ssh"));
    }
    if let Some(home) = std::env::home_dir() {
        pushIfSocket(home.join(".1password").join("agent.sock"));
    }

    sockets
}

async fn connectAgent(record: &HostRecord) -> Result<AgentClient<Box<dyn AgentStream + Send + Unpin>>, RemoteError> {
    #[cfg(target_os = "linux")]
    {
        let envSock = std::env::var_os("SSH_AUTH_SOCK").filter(|v| !v.is_empty());
        if envSock.is_some() {
            match AgentClient::connect_env().await {
                Ok(client) => return Ok(client.dynamic()),
                Err(err) => {
                    tracing::debug!(error = %err, "SSH_AUTH_SOCK 连接失败，尝试回退 ssh-agent 套接字");
                }
            }
        }
        let alias = record.alias.clone();
        let host = record.host.clone();
        let failedEnvPath = envSock.map(PathBuf::from);
        let candidates = tokio::task::spawn_blocking(move || {
            collectFallbackAgentSockets(&alias, &host, failedEnvPath.as_deref())
        })
        .await
        .unwrap_or_default();
        for socketPath in candidates {
            match AgentClient::connect_uds(socketPath.as_path()).await {
                Ok(client) => {
                    tracing::debug!(socket = %socketPath.display(), "已通过回退套接字连接 ssh-agent");
                    return Ok(client.dynamic());
                }
                Err(err) => {
                    tracing::debug!(socket = %socketPath.display(), error = %err, "回退 ssh-agent 套接字连接失败");
                }
            }
        }
        Err(authUnavailable("无法连接 ssh-agent：请确认已启动并设置 SSH_AUTH_SOCK，或桌面代理套接字可用"))
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = record;
        let client = AgentClient::connect_env().await.map_err(|_| authUnavailable("无法连接 ssh-agent：请确认已启动并设置 SSH_AUTH_SOCK"))?;
        Ok(client.dynamic())
    }
    #[cfg(windows)]
    {
        let _ = record;
        // Windows：优先 OpenSSH 命名管道（`SSH_AUTH_SOCK` 指向管道时用之，否则用默认管道），其次 Pageant。
        let pipe = std::env::var("SSH_AUTH_SOCK").ok().filter(|p| p.starts_with(r"\\.\pipe\")).unwrap_or_else(|| r"\\.\pipe\openssh-ssh-agent".to_owned());
        if let Ok(client) = AgentClient::connect_named_pipe(&pipe).await {
            return Ok(client.dynamic());
        }
        let client = AgentClient::connect_pageant().await.map_err(|_| authUnavailable("无法连接 ssh-agent（OpenSSH 管道与 Pageant 均不可用）"))?;
        Ok(client.dynamic())
    }
}

async fn agentAuth(handle: &mut SshHandle, record: &HostRecord) -> Result<AuthStep, RemoteError> {
    let mut agent = connectAgent(record).await?;
    if let Some(binding) = handle.agent_session_binding() {
        // 带目的地约束的身份需要会话绑定；agent 不支持该扩展时忽略，`forwarding=false`：绝不转发。
        let _ = agent.bind_session(binding, false).await;
    }
    let identities = agent.request_identities().await.map_err(|_| authUnavailable("无法从 ssh-agent 读取身份"))?;
    let keys: Vec<_> = identities
        .into_iter()
        .filter_map(|i| match i {
            AgentIdentity::PublicKey { key, .. } => Some(key),
            AgentIdentity::Certificate { .. } => None,
        })
        .take(maxAgentIdentities)
        .collect();
    if keys.is_empty() {
        return Err(authUnavailable("ssh-agent 中没有可用的密钥"));
    }
    let hash = handle.best_supported_rsa_hash().await.map_err(lostConnection)?.flatten();
    let user = record.username.as_str();
    let mut last = AuthResult::Failure { remaining_methods: MethodSet::empty(), partial_success: false };
    #[cfg(target_os = "linux")]
    {
        let mut hadAuthResponse = false;
        let mut hadSignError = false;
        for (index, key) in keys.into_iter().enumerate() {
            match handle.authenticate_publickey_with(user, key, hash, &mut agent).await {
                Ok(result) => {
                    hadAuthResponse = true;
                    match &result {
                        AuthResult::Success => {
                            last = result;
                            break;
                        }
                        AuthResult::Failure { partial_success: true, .. } => {
                            last = result;
                            break;
                        }
                        AuthResult::Failure { .. } => {
                            tracing::debug!(index, "ssh-agent 公钥被服务器拒绝，继续尝试下一把");
                            last = result;
                        }
                    }
                }
                Err(err) => {
                    hadSignError = true;
                    if matches!(err, russh::AgentAuthError::Send(_)) {
                        tracing::warn!(index, error = %err, "ssh-agent 公钥认证期间连接中断");
                        return Err(lostConnection(russh::Error::Disconnect));
                    }
                    tracing::warn!(index, error = %err, "ssh-agent 密钥签名或认证出错，跳过并继续尝试下一把");
                }
            }
        }
        if !hadAuthResponse && hadSignError {
            return Err(authUnavailable("ssh-agent 签名失败"));
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        for key in keys {
            last = handle.authenticate_publickey_with(user, key, hash, &mut agent).await.map_err(|_| authUnavailable("ssh-agent 签名失败"))?;
            match &last {
                AuthResult::Success => break,
                AuthResult::Failure { partial_success: true, .. } => break,
                AuthResult::Failure { .. } => {}
            }
        }
    }
    conclude(handle, user, last, true).await
}

/// 启动 keyboard-interactive。`auto` 为已保存的密码：服务器只问一个不回显的问题时自动作答。
async fn kiStart(handle: &mut SshHandle, user: &str, auto: Option<Zeroizing<String>>) -> Result<AuthStep, RemoteError> {
    let first = handle.authenticate_keyboard_interactive_start(user, None).await.map_err(lostConnection)?;
    kiDrive(handle, first, auto).await
}

/// 用户作答后继续（答案个数须与提示个数一致，由调用方校验）。
pub(super) async fn kiRespond(handle: &mut SshHandle, answers: Vec<String>) -> Result<AuthStep, RemoteError> {
    let next = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(lostConnection)?;
    kiDrive(handle, next, None).await
}

async fn kiDrive(handle: &mut SshHandle, first: KeyboardInteractiveAuthResponse, mut auto: Option<Zeroizing<String>>) -> Result<AuthStep, RemoteError> {
    let mut response = first;
    for _ in 0..maxEmptyRounds {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(AuthStep::Authenticated),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Err(authFailed()),
            KeyboardInteractiveAuthResponse::InfoRequest { name, instructions, prompts } => {
                let answers = autoAnswers(&prompts, &mut auto);
                let Some(answers) = answers else {
                    let prompts = prompts.into_iter().map(|p| Prompt { text: p.prompt, echo: p.echo }).collect();
                    return Ok(AuthStep::Prompt(KiPrompt { name, instructions, prompts }));
                };
                response = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(lostConnection)?;
            }
        }
    }
    Err(authFailed())
}

/// 无提示项时回空答案；仅有一个不回显提示且有已保存密码时自动作答（只用一次）；否则交给用户。
fn autoAnswers(prompts: &[russh::client::Prompt], auto: &mut Option<Zeroizing<String>>) -> Option<Vec<String>> {
    if prompts.is_empty() {
        return Some(Vec::new());
    }
    if prompts.len() == 1 && !prompts[0].echo {
        return auto.take().map(|p| vec![p.to_string()]);
    }
    None
}
