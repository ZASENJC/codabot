//! 可选远端助手包的下载（设计 §6.10，H2b）：主人在某台主机上选择「允许」后，本机若还没有当前版本的助手包，
//! 就从与前端模块包相同的更新源下载签名声明与各架构的静态二进制，逐项核对签名、大小与 SHA-256 后放入助手包目录。
//! 验签复用 `coda_core::update::verifyHarnessAgent`（与模块包同一信任根、独立的 `harnessAgent` 签名类型）；
//! 助手包目录由 `coda_harness::remote::helperStoreDir` 给出，本机读取端上传前还会再核对一遍。
use super::super::{update::workbenchSourceUrls, workbench::httpClient};
use coda_core::update::{VerifiedAgent, verifyHarnessAgent};
use coda_harness::remote::helperProtocol;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use url::Url;
use uuid::Uuid;

const signatureMax: usize = 16 * 1024;
const fileTimeout: Duration = Duration::from_secs(5 * 60);
const arches: [&str; 2] = ["linuxX64", "linuxArm64"];
static fetching: AtomicBool = AtomicBool::new(false);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn get(url: Url, limit: usize, sameOrigin: bool) -> Result<Vec<u8>, String> {
    let client = httpClient(sameOrigin).map_err(|_| "初始化下载客户端失败".to_owned())?;
    let response = client
        .get(url)
        .timeout(fileTimeout)
        .send()
        .await
        .map_err(|_| "下载远端助手失败，请检查网络后重试".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "下载远端助手失败：HTTP {}",
            response.status().as_u16()
        ));
    }
    let mut out = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|_| "下载远端助手连接中断".to_owned())?;
        if out.len().saturating_add(bytes.len()) > limit {
            return Err("远端助手文件大小超出签名声明".to_owned());
        }
        out.extend_from_slice(&bytes);
    }
    Ok(out)
}

/// 目录里已有同版本、签名有效的助手包。
fn alreadyInstalled(store: &Path, version: &str) -> bool {
    fs::read(store.join("harnessAgent.sig.json"))
        .ok()
        .and_then(|sig| verifyHarnessAgent(&sig, helperProtocol).ok())
        .is_some_and(|v| v.version() == version)
}

async fn download(
    base: &str,
    version: &str,
) -> Result<(Vec<u8>, VerifiedAgent, Vec<(&'static str, Vec<u8>)>), String> {
    let base = Url::parse(&format!("{}/", base.trim_end_matches('/')))
        .map_err(|_| "更新源地址无效".to_owned())?;
    let sigUrl = base
        .join(&format!("harnessAgent-{version}.sig.json"))
        .map_err(|_| "助手签名地址无效".to_owned())?;
    let signature = get(sigUrl, signatureMax, true).await?;
    let verified = verifyHarnessAgent(&signature, helperProtocol)
        .map_err(|e| format!("助手签名校验失败：{e}"))?;
    if verified.version() != version {
        return Err("助手签名版本与应用版本不一致".to_owned());
    }
    let mut files = Vec::new();
    for arch in arches {
        let Some((size, sha)) = verified.file(arch) else {
            continue;
        };
        let url = base
            .join(&format!("harnessAgent-{version}-{arch}"))
            .map_err(|_| "助手文件地址无效".to_owned())?;
        let bytes = get(url, size as usize, false).await?;
        if bytes.len() as u64 != size || hex(&Sha256::digest(&bytes)) != sha {
            return Err("助手文件与签名不一致".to_owned());
        }
        files.push((arch, bytes));
    }
    Ok((signature, verified, files))
}

fn writeFile(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = path.with_file_name(format!(".tmp-{}", Uuid::new_v4().simple()));
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// 二进制先于签名声明落盘：签名在场即表示本组文件完整。
fn install(
    store: &Path,
    signature: &[u8],
    files: &[(&'static str, Vec<u8>)],
) -> std::io::Result<()> {
    fs::create_dir_all(store)?;
    for (arch, bytes) in files {
        writeFile(&store.join(format!("harnessAgent-{arch}")), bytes)?;
    }
    writeFile(&store.join("harnessAgent.sig.json"), signature)
}

async fn fetchAll(store: PathBuf, version: String, urls: Vec<String>) -> Result<(), String> {
    if alreadyInstalled(&store, &version) {
        return Ok(());
    }
    let mut errors = Vec::new();
    for url in urls {
        match download(&url, &version).await {
            Ok((signature, _, files)) => {
                let store = store.clone();
                return tokio::task::spawn_blocking(move || install(&store, &signature, &files))
                    .await
                    .map_err(|_| "写入助手包失败".to_owned())?
                    .map_err(|_| "写入助手包失败".to_owned());
            }
            Err(e) => errors.push(e),
        }
    }
    Err(errors.join("；"))
}

/// 后台下载（同一时刻只跑一个）；失败只记在助手状态里（下次允许或使用时重试），不影响主流程。
pub(super) fn fetchInBackground(control: &super::Control, harnessDir: &Path) {
    let local = control.shell.updateInfo();
    if local.version.is_empty() || fetching.swap(true, Ordering::SeqCst) {
        return;
    }
    let urls = workbenchSourceUrls(&control.data, &local);
    let (store, version) = (
        coda_harness::remote::helperStoreDir(harnessDir),
        local.version,
    );
    tokio::spawn(async move {
        let _ = fetchAll(store, version, urls).await;
        fetching.store(false, Ordering::SeqCst);
    });
}
