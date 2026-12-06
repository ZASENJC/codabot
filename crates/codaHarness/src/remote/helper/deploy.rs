//! 助手的部署与启动：确认架构 → 启动前校验远端二进制 SHA-256 → 缺失或不符时经 SFTP 上传（临时名、改名、`chmod 0755`）→ 握手。
//! 校验与启动在同一条远端命令里完成（先算哈希、一致才 `exec`），上传完成后再启动一次；任何一步失败都返回原因，由调用方回退无代理方案。

use super::super::execStream::StreamClass;
use super::super::remoteShell::{cacheRootExpr, shellQuote};
use super::super::sftp::{Governor, Piece, writeFile};
use super::super::sweep::resolveRoot;
use super::super::sync::remoteScan::runSh;
use super::super::{RemoteError, RemoteHub};
use super::artifact::{Arch, Artifact, hex};
use super::protocolVersion;
use super::session::HelperSession;
use bytes::Bytes;
use russh_sftp::protocol::OpenFlags;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// 远端二进制固定文件名。
const binaryName: &str = "codaHarnessAgent";
const helloTimeout: Duration = Duration::from_secs(10);

/// 启动脚本退出码：文件不存在、哈希不符、缺少哈希工具。
const exitMissing: u32 = 96;
const exitMismatch: u32 = 97;
const exitNoHashTool: u32 = 98;

enum Launch {
    Ready(Arc<HelperSession>),
    NeedsDeploy,
    Failed(String),
}

/// 探测远端系统与架构。
pub(crate) async fn probeArch(hub: &RemoteHub, hostId: &str) -> Result<Arch, String> {
    let out = runSh(hub, hostId, "uname -sm 2>/dev/null\nexit 0\n", None, Duration::from_secs(20)).await.map_err(|e| e.message)?;
    Arch::fromUname(String::from_utf8_lossy(&out).trim()).ok_or_else(|| "远端不是受支持的 Linux x86_64 / aarch64".to_owned())
}

fn dirExpr(artifact: &Artifact) -> String {
    format!("{cacheRootExpr}/agent/{}", artifact.version)
}

/// 先校验哈希、一致才 `exec` 助手（`exec` 之后不留 shell 进程）。
fn launchScript(artifact: &Artifact) -> String {
    format!(
        "D=\"{dir}\"\nF=\"$D/{binaryName}\"\n[ -f \"$F\" ] || exit {exitMissing}\nif command -v sha256sum >/dev/null 2>&1; then H=$(sha256sum \"$F\" | cut -d' ' -f1)\nelif command -v shasum >/dev/null 2>&1; then H=$(shasum -a 256 \"$F\" | cut -d' ' -f1)\nelse exit {exitNoHashTool}; fi\n[ \"$H\" = {sha} ] || exit {exitMismatch}\ntouch \"$D\" 2>/dev/null\nexec \"$F\"\n",
        dir = dirExpr(artifact),
        sha = shellQuote(&artifact.sha256),
    )
}

async fn launch(hub: &RemoteHub, hostId: &str, artifact: &Artifact) -> Launch {
    let stream = match hub.connections.openStream(hostId, &launchScript(artifact), StreamClass::Watch, Duration::from_secs(3)).await {
        Ok(stream) => stream,
        Err(e) => return Launch::Failed(e.message),
    };
    let session = Arc::new(HelperSession::start(stream));
    match session.call(json!({"op": "hello"}), Vec::new(), helloTimeout).await {
        Ok(reply) => {
            let f = &reply.fields;
            let ok = f.get("protocol").and_then(|v| v.as_u64()) == Some(u64::from(protocolVersion)) && f.get("os").and_then(|v| v.as_str()) == Some("linux");
            if ok { Launch::Ready(session) } else { Launch::Failed("助手协议版本与本机不一致".to_owned()) }
        }
        Err(_) => match session.exitCode() {
            Some(Some(exitMissing | exitMismatch)) => Launch::NeedsDeploy,
            Some(Some(exitNoHashTool)) => Launch::Failed("远端缺少 sha256sum，无法校验助手".to_owned()),
            _ => Launch::Failed("助手启动失败".to_owned()),
        },
    }
}

fn uploadFailed(e: RemoteError) -> String {
    format!("上传助手失败：{}", e.message)
}

/// 把本机助手包上传到 `<缓存根>/agent/<版本>/`：临时名 → 改名 → `chmod 755`。
async fn upload(hub: &RemoteHub, hostId: &str, artifact: &Artifact) -> Result<(), String> {
    let path = artifact.path.clone();
    let data = tokio::task::spawn_blocking(move || std::fs::read(path)).await.map_err(|_| "读取任务异常".to_owned())?.map_err(|_| "无法读取本机助手包".to_owned())?;
    if hex(&Sha256::digest(&data)) != artifact.sha256 {
        return Err("本机助手包在上传前发生变化".to_owned());
    }
    let root = resolveRoot(hub, hostId).await.map_err(uploadFailed)?;
    let dir = format!("{root}/agent/{}", artifact.version);
    let temp = format!("{dir}/.upload-{}", uuid::Uuid::new_v4().simple());
    let prepare = format!("umask 077\nmkdir -p -- {}\nexit 0\n", shellQuote(&dir));
    runSh(hub, hostId, &prepare, None, Duration::from_secs(30)).await.map_err(uploadFailed)?;
    let link = hub.sftpLink(hostId).await.map_err(uploadFailed)?;
    let (tx, mut rx) = mpsc::channel(2);
    let size = data.len() as u64;
    let sha = artifact.sha256.clone();
    tokio::spawn(async move {
        let _ = tx.send(Piece::Data(Bytes::from(data))).await;
        let _ = tx.send(Piece::End { sha, size }).await;
    });
    let mut governor = Governor::new(|| false);
    writeFile(&link, &temp, OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE, Some(0o755), &mut rx, &mut governor, |_| {}).await.map_err(uploadFailed)?;
    let finish = format!("mv -f -- {temp} {final} && chmod 755 -- {final}\n", temp = shellQuote(&temp), final = shellQuote(&format!("{dir}/{binaryName}")));
    runSh(hub, hostId, &format!("{finish}exit $?\n"), None, Duration::from_secs(30)).await.map_err(uploadFailed)?;
    Ok(())
}

/// 启动助手：远端二进制可用则直接握手，缺失或被改动则上传后重试一次。
pub(crate) async fn start(hub: &RemoteHub, hostId: &str, artifact: &Artifact) -> Result<Arc<HelperSession>, String> {
    match launch(hub, hostId, artifact).await {
        Launch::Ready(session) => return Ok(session),
        Launch::Failed(reason) => return Err(reason),
        Launch::NeedsDeploy => {}
    }
    upload(hub, hostId, artifact).await?;
    match launch(hub, hostId, artifact).await {
        Launch::Ready(session) => Ok(session),
        Launch::NeedsDeploy => Err("上传后助手校验仍不一致".to_owned()),
        Launch::Failed(reason) => Err(reason),
    }
}
