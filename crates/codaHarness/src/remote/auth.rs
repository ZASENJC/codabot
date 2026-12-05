//! SSH 用户认证：ssh-agent、私钥文件、导入私钥、密码与 keyboard-interactive。
//! 明文凭据只在本模块与 [`SecretStore`] 之间流转，错误信息不含凭据。

use super::api::{AuthKind, Prompt};
use super::hosts::{HostRecord, HostStore};
use super::transport::ClientHandler;
use super::RemoteError;
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::agent::AgentIdentity;
use russh::keys::agent::client::{AgentClient, AgentStream};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, decode_secret_key};
use russh::{MethodKind, MethodSet};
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

async fn connectAgent() -> Result<AgentClient<Box<dyn AgentStream + Send + Unpin>>, RemoteError> {
    #[cfg(unix)]
    {
        let client = AgentClient::connect_env().await.map_err(|_| authUnavailable("无法连接 ssh-agent：请确认已启动并设置 SSH_AUTH_SOCK"))?;
        Ok(client.dynamic())
    }
    #[cfg(windows)]
    {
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
    let mut agent = connectAgent().await?;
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
    for key in keys {
        last = handle.authenticate_publickey_with(user, key, hash, &mut agent).await.map_err(|_| authUnavailable("ssh-agent 签名失败"))?;
        match &last {
            AuthResult::Success => break,
            AuthResult::Failure { partial_success: true, .. } => break,
            AuthResult::Failure { .. } => {}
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
