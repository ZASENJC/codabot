use super::{
    AppTarget, Error, Layout, Result, VerifiedRelease, inspectArchiveForApp, json, platformArch,
    verifyReleaseForApp, version,
};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, BufReader, Read, Seek, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
use url::Url;

// 避免任意更新源填滿磁碟；超過差分記憶體預算的合法舊版只走完整包。
pub const archiveLimit: u64 = 1024 * 1024 * 1024;
const prefixLimit: u64 = 384 * 1024 * 1024;

pub struct Feed {
    base: Url,
    prefix: String,
    app: AppTarget,
    agent: ureq::Agent,
    target: VerifiedRelease,
    manifest: Vec<u8>,
    signature: Vec<u8>,
}

fn get(
    agent: &ureq::Agent,
    base: &Url,
    name: &str,
    limit: u64,
) -> Result<(ureq::BodyReader<'static>, Option<u64>)> {
    let mut url = base
        .join(name)
        .map_err(|_| Error::Configuration("更新來源網址無效"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    if !name.ends_with(".patch") {
        url.query_pairs_mut()
            .append_pair("transaction", &stamp.to_string());
    }
    let budget = Duration::from_secs(if limit <= 65536 { 30 } else { 900 });
    let started = std::time::Instant::now();
    let mut hops = 0;
    let response = loop {
        let remaining = budget
            .checked_sub(started.elapsed())
            .filter(|d| !d.is_zero())
            .ok_or(Error::Unavailable("更新來源逾時"))?;
        let response = agent
            .get(url.as_str())
            .header("Accept-Encoding", "identity")
            .config()
            .timeout_global(Some(remaining))
            .build()
            .call()
            .map_err(|_| Error::Unavailable("無法連線更新來源"))?;
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            break response;
        }
        let next = response
            .headers()
            .get("location")
            .and_then(|h| h.to_str().ok())
            .and_then(|s| url.join(s).ok())
            .ok_or(Error::Conflict("更新來源回傳無效轉址"))?;
        // GitHub 的已配置 releases/latest/download 備源實際從其固定 HTTPS 資產 CDN 出檔。
        let github = base.as_str().trim_end_matches('/')
            == option_env!("CODA_DESKTOP_UPDATE_GITHUB_URL")
                .unwrap_or("")
                .trim_end_matches('/')
            && base.origin().ascii_serialization() == "https://github.com"
            && base.path().ends_with("/releases/latest/download/")
            && next.origin().ascii_serialization()
                == "https://release-assets.githubusercontent.com";
        if hops == 5
            || !next.username().is_empty()
            || next.password().is_some()
            || next.fragment().is_some()
            || (next.origin() != base.origin() && !github)
        {
            return Err(Error::Conflict("不接受跨更新來源轉址"));
        }
        hops += 1;
        url = next;
    };
    if !response.status().is_success() {
        return Err(Error::InvalidDocument("更新來源未提供所需檔案"));
    }
    let body = response.into_body();
    let total = body.content_length().filter(|&size| size > 0);
    if total.is_some_and(|size| size > limit) {
        return Err(Error::InvalidDocument("更新檔案超過大小限制"));
    }
    Ok((body.into_with_config().limit(limit).reader(), total))
}

impl Feed {
    /// 由擁有者選中的來源檢查 Tauri 清單。宿主應在背景執行，不能阻塞 UI。
    pub fn check(
        baseUrl: &str,
        channel: &str,
        installedVersion: &str,
        localLayout: Option<Layout>,
    ) -> Result<Self> {
        let app = AppTarget::current()?;
        Self::checkForApp(baseUrl, channel, installedVersion, localLayout, &app)
    }

    /// 依指定應用身分與產品前綴檢查 Tauri 更新清單。
    pub fn checkForApp(
        baseUrl: &str,
        channel: &str,
        installedVersion: &str,
        localLayout: Option<Layout>,
        app: &AppTarget,
    ) -> Result<Self> {
        if !matches!(channel, "stable" | "canary") || baseUrl.len() > 2048 {
            return Err(Error::Configuration("更新渠道或來源無效"));
        }
        let base = Url::parse(&format!("{}/", baseUrl.trim_end_matches('/')))
            .map_err(|_| Error::Configuration("更新來源網址無效"))?;
        if !matches!(base.scheme(), "https" | "http")
            || !base.has_host()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(Error::Configuration("更新來源不是有效的 HTTP(S) 目錄"));
        }
        let (platform, arch) = platformArch()?;
        let prefix = app.updatePrefix(channel, platform, arch);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .https_only(base.scheme() == "https")
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(30)))
            .build()
            .into();
        let read = |suffix: &str, limit| -> Result<Vec<u8>> {
            let mut bytes = Vec::new();
            get(&agent, &base, &format!("{prefix}{suffix}"), limit)?
                .0
                .read_to_end(&mut bytes)
                .map_err(|_| Error::InvalidDocument("更新文件過大或傳輸中斷"))?;
            Ok(bytes)
        };
        let manifest = read("update.json", 65536)?;
        let signature = read("update.sig.json", 16384)?;
        let target = verifyReleaseForApp(
            &manifest,
            &signature,
            channel,
            installedVersion,
            localLayout,
            app,
        )?;
        if !target.archive().starts_with(&prefix) {
            return Err(Error::Conflict("Tauri 清單引用了其他世代的歸檔"));
        }
        Ok(Self {
            base,
            prefix,
            app: app.clone(),
            agent,
            target,
            manifest,
            signature,
        })
    }

    pub fn target(&self) -> &VerifiedRelease {
        &self.target
    }
    pub fn documents(&self) -> (&[u8], &[u8]) {
        (&self.manifest, &self.signature)
    }

    /// 建置機亦使用這個入口取得同平台上一版的已驗完整 tar，不信任來源提供的基線。
    pub fn fullArchive(&self, directory: &Path) -> Result<NamedTempFile> {
        self.fullWithProgress(directory, &mut |_, _, _| {})
    }
    fn fullWithProgress(
        &self,
        directory: &Path,
        progress: &mut impl FnMut(&str, u64, Option<u64>),
    ) -> Result<NamedTempFile> {
        progress("downloading-full-bundle", 0, None);
        let (compressed, total) = get(&self.agent, &self.base, self.target.archive(), archiveLimit)?;
        if total.is_some() {
            progress("download-progress", 0, total);
        }
        let output = expand(
            BufReader::new(Counted::new(compressed, total, progress)),
            None,
            directory,
        )?;
        progress("decompressing", 0, None);
        self.verifyFile(output.path())?;
        Ok(output)
    }

    fn verifyFile(&self, path: &Path) -> Result<File> {
        let mut archive = regular(path)?;
        self.target.verifyTar(&mut archive)?;
        archive.rewind()?;
        let info = archiveInfo(&mut archive, &self.app)?;
        if info.version != self.target.version()
            || info.hash != self.target.hash()
            || info.channel != self.target.release.channel
            || info.layout != self.target.layout()
        {
            return Err(Error::Conflict("歸檔內的安裝資訊與簽名不符"));
        }
        archive.rewind()?;
        Ok(archive)
    }

    // self-extraction 的根由外殼從目前安裝位置推得，不能從頁面或更新源傳入。
    pub fn prepare(&self, cache: &Path, localHash: &str) -> Result<Prepared> {
        self.prepareWithProgress(cache, localHash, &mut |_, _, _| {})
    }
    pub fn prepareWithProgress(
        &self,
        cache: &Path,
        localHash: &str,
        progress: &mut impl FnMut(&str, u64, Option<u64>),
    ) -> Result<Prepared> {
        if !validHash(localHash) {
            return Err(Error::Configuration("本機構建標識無效"));
        }
        fs::create_dir_all(cache)?;
        if !fs::symlink_metadata(cache)?.is_dir() {
            return Err(Error::Conflict("更新快取不是一般目錄"));
        }
        let path = cache.join(format!("{}.tar", self.target.hash()));
        if path.try_exists()? && self.verifyFile(&path).is_ok() {
            return Ok(Prepared { path });
        }
        let patch = self.patchArchive(cache, localHash, progress);
        let archive = match patch {
            Ok(file) => file,
            // 不改本機舊基線；中繼損壞、缺補丁或走不通時，仍用本次已確認的來源、版本與摘要下載完整包。
            Err(_) => self.fullWithProgress(cache, progress)?,
        };
        archive.as_file().sync_all()?;
        archive
            .persist(&path)
            .map_err(|error| Error::Io(error.error))?;
        Ok(Prepared { path })
    }

    fn patchArchive(
        &self,
        cache: &Path,
        localHash: &str,
        progress: &mut impl FnMut(&str, u64, Option<u64>),
    ) -> Result<NamedTempFile> {
        let mut current = localHash.to_owned();
        let mut baseline = cache.join(format!("{current}.tar"));
        let mut previous = None;
        let mut visited = HashSet::new();
        for _ in 0..8 {
            if !visited.insert(current.clone()) {
                break;
            }
            let prefix = readPrefix(&baseline)?;
            progress("downloading-patch", 0, None);
            let (compressed, total) = get(
                &self.agent,
                &self.base,
                &format!("{}{current}.patch", self.prefix),
                archiveLimit,
            )?;
            if total.is_some() {
                progress("download-progress", 0, total);
            }
            let file = expand(
                BufReader::new(Counted::new(compressed, total, progress)),
                Some(&prefix),
                cache,
            )?;
            progress("applying-patch", 0, None);
            let info = archiveInfo(regular(file.path())?, &self.app)?;
            if info.channel != self.target.release.channel || info.layout != self.target.layout() {
                return Err(Error::Conflict("補丁渠道或布局版本不符"));
            }
            if info.hash == self.target.hash() {
                self.verifyFile(file.path())?;
                return Ok(file);
            }
            current = info.hash;
            baseline = file.path().to_owned();
            previous.replace(file);
        }
        Err(Error::Conflict("補丁鏈未達已簽目標"))
    }
}

struct Counted<'a, R, F> {
    reader: R,
    received: u64,
    total: Option<u64>,
    last: u64,
    report: &'a mut F,
}
impl<'a, R, F> Counted<'a, R, F> {
    fn new(reader: R, total: Option<u64>, report: &'a mut F) -> Self {
        Self {
            reader,
            received: 0,
            total,
            last: 0,
            report,
        }
    }
}
impl<R: Read, F: FnMut(&str, u64, Option<u64>)> Read for Counted<'_, R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.reader.read(buf)?;
        self.received += n as u64;
        if self.received - self.last >= 256 * 1024 || (n == 0 && self.last != self.received) {
            self.last = self.received;
            (self.report)("download-progress", self.received, self.total);
        }
        Ok(n)
    }
}

pub struct Prepared {
    path: PathBuf,
}
impl Prepared {
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// 重新驗同一個檔案描述元，並歸零供安裝器使用，避免驗完又開啟別的檔案。
    pub fn open(&self, feed: &Feed) -> Result<File> {
        feed.verifyFile(&self.path)
    }
}

fn validHash(hash: &str) -> bool {
    !hash.is_empty() && hash.len() <= 64 && hash.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn regular(path: &Path) -> Result<File> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(Error::Conflict("更新歸檔不是一般檔案"));
    }
    Ok(File::open(path)?)
}

fn readPrefix(path: &Path) -> Result<Vec<u8>> {
    let mut file = regular(path)?;
    let size = file.metadata()?.len();
    if size == 0 || size > prefixLimit {
        return Err(Error::Conflict("舊基線大小超過差分上限"));
    }
    let mut prefix = Vec::with_capacity(size as usize);
    (&mut file).take(prefixLimit + 1).read_to_end(&mut prefix)?;
    if prefix.len() as u64 != size {
        return Err(Error::Conflict("舊基線在讀取時發生變化"));
    }
    Ok(prefix)
}

fn expand(
    reader: impl io::BufRead,
    prefix: Option<&[u8]>,
    directory: &Path,
) -> Result<NamedTempFile> {
    let mut decoder = if let Some(prefix) = prefix {
        zstd::stream::read::Decoder::with_ref_prefix(reader, prefix)?
    } else {
        zstd::stream::read::Decoder::with_buffer(reader)?
    };
    decoder.window_log_max(28)?;
    let mut output = NamedTempFile::new_in(directory)?;
    let size = io::copy(&mut decoder.take(archiveLimit + 1), &mut output)?;
    if size == 0 || size > archiveLimit {
        return Err(Error::InvalidDocument("解壓後的更新大小無效"));
    }
    Ok(output)
}

/// 僅 Tauri 前綴使用標準 zstd 前綴差分；Electrobun 橋接版之前的 TRDIFF10 補丁不改。
pub fn writePatch(oldTar: &Path, newTar: &Path, output: impl Write) -> Result<()> {
    // 超過差分記憶體預算時，這一跳保留獨立 zstd 幀；客戶端會改讀同一已簽完整包。
    let prefix = if regular(oldTar)?.metadata()?.len() > prefixLimit {
        Vec::new()
    } else {
        readPrefix(oldTar)?
    };
    let mut encoder = zstd::stream::write::Encoder::with_ref_prefix(output, 8, &prefix)?;
    encoder.window_log(28)?;
    encoder.long_distance_matching(true)?;
    io::copy(&mut regular(newTar)?, &mut encoder)?;
    encoder.finish()?;
    Ok(())
}

#[derive(Deserialize)]
struct RawArchiveInfo {
    identifier: String,
    channel: String,
    version: String,
    hash: String,
    updateTrack: String,
}

struct ArchiveInfo {
    channel: String,
    version: String,
    hash: String,
    layout: Layout,
}

fn archiveInfo(tar: impl Read, app: &AppTarget) -> Result<ArchiveInfo> {
    // 布局版本與該布局的必需檔案（現行布局的 sidecar.js、原生布局的宿主與靜態資源）由 inspectArchiveForApp 核對。
    let archive = inspectArchiveForApp(tar, std::env::consts::OS, app)?;
    let info: RawArchiveInfo = json(&archive.info, 65536)?;
    if info.updateTrack == "tauri"
        && info.identifier == app.identifier()
        && validHash(&info.hash)
        && version(&info.version).is_some()
    {
        Ok(ArchiveInfo {
            channel: info.channel,
            version: info.version,
            hash: info.hash,
            layout: archive.layout,
        })
    } else {
        Err(Error::Conflict("Tauri 更新歸檔的安裝資訊不正確"))
    }
}
