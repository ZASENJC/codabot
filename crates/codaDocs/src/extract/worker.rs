//! 桌面端隔离抽取子进程（`--coda-doc-extract-worker`）、512 MiB 堆总量硬上限分配器与帧协议。
//!
//! 所有桌面不可信二进制文档解析（`anydoc` / `lopdf` / `pdf-inspector`）都在独立子进程内运行：
//! 按平台最小白名单隔离环境变量、限制 `RAYON_NUM_THREADS=2`、独占 Unix 进程组 / Windows Job Object、
//! 30 秒超时与取消强杀回收、单子进程 512 MiB 堆硬上限（超限退出码 74）、并发上限 2。

use crate::{
    error::DocError,
    extract::pdfProbe::{
        maxPdfDoiTextBytes, maxPdfProbeInputBytes, maxPdfRasterOutputBytes,
        maxPdfTextLayerOutputBytes, rasterizePdfPagesInWorker, workerOps,
    },
    format::{
        DocFormat, locateZipCentralDir, maxInputBytes, maxZipEntryUncompressedBytes,
        maxZipTotalUncompressedBytes, oleMagic, readLe16, readLe32,
    },
};
use anydoc::{ConvertError, Format};
use coda_core::supervisor::processGroup;
use std::{
    io::{Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    process::Command,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

/// 单个二进制/表格文档抽取后的 UTF-8 文本上限（4 MiB）。
pub const maxExtractedTextBytes: usize = 4 * 1024 * 1024;
/// 隐藏抽取子进程命令行参数。
pub const docExtractWorkerArg: &str = "--coda-doc-extract-worker";

const extractTimeout: Duration = Duration::from_secs(30);
/// 2 路并发 × 512 MiB 单子进程上限 = 最坏总内存峰值 ≤ 1 GiB。
const maxConcurrentExtractions: usize = 2;
pub(crate) const workerMemoryLimitBytes: usize = 512 * 1024 * 1024;
pub(crate) const workerOomExitCode: i32 = 74;
const maxWorkerNameBytes: usize = 16 * 1024;

const workerTagOk: u8 = 0;
const workerTagErr: u8 = 1;

static extractGate: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(maxConcurrentExtractions)));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkerOp {
    ExtractMarkdown = 0,
    PdfInspect = 1,
    PdfTextLayer = 2,
    PdfDoiProbe = 3,
    PdfRasterize = 4,
}

impl WorkerOp {
    fn fromTag(tag: u8) -> Option<Self> {
        Some(match tag {
            0 => Self::ExtractMarkdown,
            1 => Self::PdfInspect,
            2 => Self::PdfTextLayer,
            3 => Self::PdfDoiProbe,
            4 => Self::PdfRasterize,
            _ => return None,
        })
    }

    fn maxInputBytes(self) -> usize {
        match self {
            Self::ExtractMarkdown => maxInputBytes,
            Self::PdfInspect | Self::PdfTextLayer | Self::PdfDoiProbe | Self::PdfRasterize => {
                maxPdfProbeInputBytes
            }
        }
    }

    fn maxOutputBytes(self) -> usize {
        match self {
            Self::ExtractMarkdown => maxExtractedTextBytes + 4096,
            Self::PdfInspect => 4 * 1024 * 1024,
            Self::PdfTextLayer => maxPdfTextLayerOutputBytes + 4096,
            Self::PdfDoiProbe => maxPdfDoiTextBytes + 4096,
            Self::PdfRasterize => maxPdfRasterOutputBytes + 4096,
        }
    }

    fn requiresNonEmptyName(self) -> bool {
        matches!(self, Self::ExtractMarkdown | Self::PdfRasterize)
    }
}

// ---------------------------------------------------------------------------
// Worker 进程专用堆总量上限分配器包装（宿主进程中 limit == 0 零干预直通）
// ---------------------------------------------------------------------------

mod boundedAlloc {
    use super::workerOomExitCode;
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        sync::atomic::{AtomicUsize, Ordering},
    };

    static workerHeapLimit: AtomicUsize = AtomicUsize::new(0);
    static workerHeapUsed: AtomicUsize = AtomicUsize::new(0);

    /// 仅供 `coda-desktop` 桌面入口安装的全局分配器包装：
    /// - 宿主进程默认 `workerHeapLimit == 0`，仅执行一次 Relaxed 原子读后直通 `System`；
    /// - 仅在 `--coda-doc-extract-worker` 子进程入口调用 `enableWorkerHeapLimit` 后开启总量计数，
    ///   超限时直接 `_exit(74)` / `ExitProcess(74)` 终止子进程（无二次分配、不触发 SIGABRT 崩溃转储）。
    pub struct BoundedWorkerAlloc;

    impl BoundedWorkerAlloc {
        pub const fn new() -> Self {
            Self
        }
    }

    impl Default for BoundedWorkerAlloc {
        fn default() -> Self {
            Self::new()
        }
    }

    pub(crate) fn enableWorkerHeapLimit(limitBytes: usize) {
        workerHeapUsed.store(0, Ordering::Relaxed);
        workerHeapLimit.store(limitBytes, Ordering::Release);
    }

    #[cfg(feature = "session")]
    pub(crate) fn currentWorkerHeapBytes() -> usize {
        workerHeapUsed.load(Ordering::Relaxed)
    }

    #[inline(never)]
    fn exitWorkerOom() -> ! {
        #[cfg(unix)]
        unsafe {
            libc::_exit(workerOomExitCode);
        }
        #[cfg(windows)]
        unsafe {
            windows_sys::Win32::System::Threading::ExitProcess(workerOomExitCode as u32);
        }
    }

    #[inline]
    fn reserveBytes(size: usize) {
        let limit = workerHeapLimit.load(Ordering::Relaxed);
        if limit == 0 || size == 0 {
            return;
        }
        let mut cur = workerHeapUsed.load(Ordering::Relaxed);
        loop {
            let Some(next) = cur.checked_add(size) else {
                exitWorkerOom();
            };
            if next > limit {
                exitWorkerOom();
            }
            match workerHeapUsed.compare_exchange_weak(
                cur,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(actual) => cur = actual,
            }
        }
    }

    #[inline]
    fn releaseBytes(size: usize) {
        if workerHeapLimit.load(Ordering::Relaxed) == 0 || size == 0 {
            return;
        }
        let mut cur = workerHeapUsed.load(Ordering::Relaxed);
        while let Err(actual) = workerHeapUsed.compare_exchange_weak(
            cur,
            cur.saturating_sub(size),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            cur = actual;
        }
    }

    unsafe impl GlobalAlloc for BoundedWorkerAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            reserveBytes(layout.size());
            let ptr = unsafe { System.alloc(layout) };
            if ptr.is_null() {
                releaseBytes(layout.size());
            }
            ptr
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            reserveBytes(layout.size());
            let ptr = unsafe { System.alloc_zeroed(layout) };
            if ptr.is_null() {
                releaseBytes(layout.size());
            }
            ptr
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) };
            releaseBytes(layout.size());
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, newSize: usize) -> *mut u8 {
            let oldSize = layout.size();
            if newSize > oldSize {
                reserveBytes(newSize - oldSize);
            }
            let next = unsafe { System.realloc(ptr, layout, newSize) };
            if next.is_null() {
                if newSize > oldSize {
                    releaseBytes(newSize - oldSize);
                }
            } else if oldSize > newSize {
                releaseBytes(oldSize - newSize);
            }
            next
        }
    }
}

pub use boundedAlloc::BoundedWorkerAlloc;
#[cfg(feature = "session")]
pub(crate) use boundedAlloc::{currentWorkerHeapBytes, enableWorkerHeapLimit};

// ---------------------------------------------------------------------------
// ZIP 安全预检与 Worker 内文档抽取
// ---------------------------------------------------------------------------

fn isZipContainerFormat(format: Format) -> bool {
    matches!(
        format,
        Format::Docx
            | Format::Pptx
            | Format::Excel
            | Format::Odt
            | Format::Ods
            | Format::Odp
            | Format::Epub
    )
}

enum ZipCheckError {
    Encrypted,
    ResourceLimit,
    PathTraversal,
}

fn isUnsafeZipEntryName(nameBytes: &[u8]) -> bool {
    if nameBytes.contains(&0)
        || nameBytes.starts_with(b"/")
        || nameBytes.starts_with(b"\\")
        || (nameBytes.len() >= 2 && nameBytes[0].is_ascii_alphabetic() && nameBytes[1] == b':')
    {
        return true;
    }
    nameBytes
        .split(|&b| b == b'/' || b == b'\\')
        .any(|seg| seg == b"..")
}

fn inspectZipBounds(data: &[u8]) -> Result<(), ZipCheckError> {
    let cd = match locateZipCentralDir(data) {
        Ok(Some(cd)) => cd,
        Ok(None) => return Ok(()),
        Err(()) => return Err(ZipCheckError::ResourceLimit),
    };

    let mut pos = cd.start;
    let mut totalUncompressed = 0u64;
    for _ in 0..cd.count {
        if pos.checked_add(46).is_none_or(|v| v > cd.end) || readLe32(data, pos) != Some(0x0201_4b50)
        {
            return Ok(());
        }
        let Some(flags) = readLe16(data, pos + 8) else {
            return Ok(());
        };
        if flags & 0x0001 != 0 {
            return Err(ZipCheckError::Encrypted);
        }
        let Some(uncompressedRaw) = readLe32(data, pos + 24) else {
            return Ok(());
        };
        let uncompressed = u64::from(uncompressedRaw);
        let Some(nameLen) = readLe16(data, pos + 28).map(usize::from) else {
            return Ok(());
        };
        let Some(extraLen) = readLe16(data, pos + 30).map(usize::from) else {
            return Ok(());
        };
        let Some(commentLen) = readLe16(data, pos + 32).map(usize::from) else {
            return Ok(());
        };
        let Some(nameStart) = pos.checked_add(46) else {
            return Ok(());
        };
        let Some(nameEnd) = nameStart.checked_add(nameLen).filter(|&v| v <= cd.end) else {
            return Ok(());
        };
        let Some(next) = nameEnd
            .checked_add(extraLen)
            .and_then(|v| v.checked_add(commentLen))
            .filter(|&v| v <= cd.end)
        else {
            return Ok(());
        };
        if let Some(nameBytes) = data.get(nameStart..nameEnd)
            && isUnsafeZipEntryName(nameBytes)
        {
            return Err(ZipCheckError::PathTraversal);
        }

        if uncompressed != u64::from(u32::MAX) {
            if uncompressed > maxZipEntryUncompressedBytes {
                return Err(ZipCheckError::ResourceLimit);
            }
            totalUncompressed = totalUncompressed.saturating_add(uncompressed);
            if totalUncompressed > maxZipTotalUncompressedBytes {
                return Err(ZipCheckError::ResourceLimit);
            }
        }
        pos = next;
    }
    Ok(())
}

fn mapConvertError(name: &str, format: Format, err: ConvertError) -> DocError {
    match err {
        ConvertError::NeedsOcr { pages, .. } => {
            let reason = if pages.is_empty() {
                "此 PDF 包含需要 OCR 的页面，本地解析无法提取完整内容，请先进行 OCR 后重试"
                    .to_owned()
            } else {
                let list = pages
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "此 PDF 包含需要 OCR 的页面（{list}），本地解析无法提取完整内容，请先进行 OCR 后重试"
                )
            };
            DocError::docFailedCoded(name, "NEEDS_OCR", reason)
        }
        ConvertError::Encrypted => {
            DocError::docFailedCoded(name, "ENCRYPTED", "文档已加密，请先解除密码保护后重试")
        }
        ConvertError::Malformed { .. } => {
            DocError::docFailedCoded(name, "MALFORMED", "文档内容损坏或无法解析")
        }
        ConvertError::ResourceLimit { .. } => {
            DocError::docFailedCoded(name, "RESOURCE_LIMIT", "文档超过解析器的安全资源限制")
        }
        ConvertError::MissingPart { .. } => {
            DocError::docFailedCoded(name, "MISSING_PART", "文档缺少必要内容，无法完整解析")
        }
        ConvertError::Unsupported(detail) => {
            if format == Format::Pdf && detail.contains("no extractable text") {
                DocError::docFailedCoded(
                    name,
                    "SCANNED_PDF",
                    "此 PDF 疑似扫描件（未检测到可选中文字层），本地解析无法提取正文，请先进行 OCR 后重试",
                )
            } else {
                DocError::docFailedCoded(name, "UNSUPPORTED", "不支持此文档的实际格式")
            }
        }
        ConvertError::Io(_) => DocError::docFailed(name, "读取文档内容失败"),
        _ => DocError::docFailedCoded(name, "MALFORMED", "文档内容损坏或无法解析"),
    }
}

fn extractDocumentInWorker(
    name: &str,
    bytes: &[u8],
    fallbackFormat: Format,
) -> Result<Vec<u8>, DocError> {
    let format = Format::from_bytes(bytes).unwrap_or(fallbackFormat);
    let shouldCheckZip = (isZipContainerFormat(format) && !bytes.starts_with(&oleMagic))
        || (isZipContainerFormat(fallbackFormat) && !bytes.starts_with(&oleMagic));
    if shouldCheckZip {
        match inspectZipBounds(bytes) {
            Ok(()) => {}
            Err(ZipCheckError::Encrypted) => {
                return Err(DocError::docFailedCoded(
                    name,
                    "ENCRYPTED",
                    "文档已加密，请先解除密码保护后重试",
                ));
            }
            Err(ZipCheckError::ResourceLimit) => {
                return Err(DocError::docFailedCoded(
                    name,
                    "RESOURCE_LIMIT",
                    "文档超过解析器的安全资源限制",
                ));
            }
            Err(ZipCheckError::PathTraversal) => {
                return Err(DocError::docFailedCoded(
                    name,
                    "MALFORMED",
                    "文档包含非法路径条目，已拒绝解析",
                ));
            }
        }
    }

    let markdown =
        anydoc::to_markdown_bytes(bytes, format).map_err(|err| mapConvertError(name, format, err))?;
    if markdown.trim().is_empty() {
        if format == Format::Pdf {
            return Err(DocError::docFailedCoded(
                name,
                "SCANNED_PDF",
                "此 PDF 疑似扫描件（未检测到可选中文字层），本地解析无法提取正文，请先进行 OCR 后重试",
            ));
        }
        return Err(DocError::docFailedCoded(
            name,
            "EMPTY_CONTENT",
            "文档中未提取到可读文本",
        ));
    }
    if markdown.len() > maxExtractedTextBytes {
        return Err(DocError::docFailedCoded(
            name,
            "OUTPUT_TOO_LARGE",
            "提取文本超过安全长度上限",
        ));
    }
    Ok(markdown.into_bytes())
}

/// 外壳 `main()` 最开头调用：匹配隐藏抽取工作模式后立即启用 512 MiB 堆总量上限，
/// 从 stdin 读取二进制帧并执行文档抽取或 PDF 探测，写 stdout 后退出，不初始化 Tauri。
pub fn tryRunDocExtractWorker() -> Option<i32> {
    let mut args = std::env::args_os();
    let _exe = args.next();
    if args.next().as_deref() != Some(std::ffi::OsStr::new(docExtractWorkerArg))
        || args.next().is_some()
    {
        return None;
    }

    boundedAlloc::enableWorkerHeapLimit(workerMemoryLimitBytes);

    #[cfg(target_os = "linux")]
    unsafe {
        // 主程序动态链接 WebKitGTK/GTK3 且 glibc 多线程 arena 会预留大量虚拟地址空间，
        // 真实物理堆已由 BoundedWorkerAlloc 严格限制在 512 MiB，1536 MiB 虚存上限在 Linux 下会误杀合法大文档。
        #[cfg(target_pointer_width = "64")]
        let asLimit: libc::rlim_t = 4096 * 1024 * 1024;
        #[cfg(not(target_pointer_width = "64"))]
        let asLimit: libc::rlim_t = 1536 * 1024 * 1024;
        let limit = libc::rlimit {
            rlim_cur: asLimit,
            rlim_max: asLimit,
        };
        let _ = libc::setrlimit(libc::RLIMIT_AS, &limit);
    }

    let outcome = executeWorkerStdin();
    let mut stdout = std::io::stdout().lock();
    match outcome {
        Ok(payload) => {
            let _ = stdout.write_all(&[workerTagOk]);
            let _ = stdout.write_all(&payload);
        }
        Err(err) => {
            let encoded = serde_json::to_vec(&err).unwrap_or_else(|_| err.message.into_bytes());
            let _ = stdout.write_all(&[workerTagErr]);
            let _ = stdout.write_all(&encoded);
        }
    }
    let _ = stdout.flush();
    Some(0)
}

fn executeWorkerStdin() -> Result<Vec<u8>, DocError> {
    let mut stdin = std::io::stdin().lock();
    let mut header = [0u8; 10];
    stdin
        .read_exact(&mut header)
        .map_err(|_| DocError::bad("读取文档解析输入失败"))?;
    let op = WorkerOp::fromTag(header[0]).ok_or_else(|| DocError::bad("不支持的文档解析请求类型"))?;
    let auxTag = header[1];
    let nameLen = u32::from_le_bytes([header[2], header[3], header[4], header[5]]) as usize;
    let bytesLen = u32::from_le_bytes([header[6], header[7], header[8], header[9]]) as usize;
    if nameLen > maxWorkerNameBytes || (op.requiresNonEmptyName() && nameLen == 0) {
        return Err(DocError::bad("文档路径参数无效"));
    }
    if bytesLen == 0 {
        return Err(DocError::bad("文档不能为空"));
    }
    if bytesLen > op.maxInputBytes() {
        return Err(DocError::tooLarge(if matches!(op, WorkerOp::ExtractMarkdown) {
            "参考文档须为不超过 100 MB 的文件"
        } else {
            "PDF 文件大小无效或超过 150 MiB 上限"
        }));
    }

    let mut nameBuf = vec![0u8; nameLen];
    if nameLen > 0 {
        stdin
            .read_exact(&mut nameBuf)
            .map_err(|_| DocError::bad("读取文档路径参数失败"))?;
    }
    let name = String::from_utf8(nameBuf).map_err(|_| DocError::bad("文档路径参数无效"))?;

    let mut bytes = vec![0u8; bytesLen];
    stdin
        .read_exact(&mut bytes)
        .map_err(|_| DocError::docFailed(&name, "读取文档内容失败"))?;

    match catch_unwind(AssertUnwindSafe(|| match op {
        WorkerOp::ExtractMarkdown => {
            let format = DocFormat::fromTag(auxTag)
                .ok_or_else(|| DocError::bad("不支持此参考文件格式"))?
                .toAnydoc();
            extractDocumentInWorker(&name, &bytes, format)
        }
        WorkerOp::PdfInspect => workerOps::inspectPdfInWorker(&bytes),
        WorkerOp::PdfTextLayer => {
            let hint = (!name.is_empty()).then_some(name.as_str());
            workerOps::extractPdfTextLayerInWorker(&bytes, hint)
        }
        WorkerOp::PdfDoiProbe => workerOps::probePdfDoiTextInWorker(&bytes),
        WorkerOp::PdfRasterize => rasterizePdfPagesInWorker(bytes, &name),
    })) {
        Ok(res) => res,
        Err(_) => Err(DocError::docFailedCoded(
            if name.is_empty() { "PDF" } else { &name },
            "MALFORMED",
            "文档内容损坏或无法解析",
        )),
    }
}

// ---------------------------------------------------------------------------
// 宿主侧子进程调度（共享并发信号量 + 进程组隔离 + 取消/超时强杀）
// ---------------------------------------------------------------------------

#[cfg(unix)]
struct WorkerChild(processGroup::ShellChild);
#[cfg(windows)]
struct WorkerChild(std::process::Child, processGroup::Group);
#[cfg(windows)]
impl Drop for WorkerChild {
    fn drop(&mut self) {
        let _ = self.1.terminate();
        let _ = self.0.wait();
    }
}

impl WorkerChild {
    fn exited(&mut self) -> std::io::Result<bool> {
        #[cfg(unix)]
        {
            self.0.exited()
        }
        #[cfg(windows)]
        {
            Ok(self.0.try_wait()?.is_some())
        }
    }

    fn finish(self) -> std::io::Result<std::process::ExitStatus> {
        #[cfg(unix)]
        {
            self.0.finish()
        }
        #[cfg(windows)]
        {
            let mut this = self;
            this.1.terminate()?;
            this.0.wait()
        }
    }
}

struct SpawnedWorker {
    child: WorkerChild,
    outRx: std::sync::mpsc::Receiver<(Vec<u8>, bool)>,
}

fn spawnWorkerProcess(
    op: WorkerOp,
    auxTag: u8,
    name: &str,
    bytes: Vec<u8>,
) -> Result<SpawnedWorker, DocError> {
    if bytes.is_empty() {
        return Err(DocError::docFailed(
            if name.is_empty() { "文档" } else { name },
            "文档不能为空",
        ));
    }
    if bytes.len() > op.maxInputBytes() {
        return Err(DocError::tooLarge(if matches!(op, WorkerOp::ExtractMarkdown) {
            "参考文档须为不超过 100 MB 的文件"
        } else {
            "PDF 文件大小无效或超过 150 MiB 上限"
        }));
    }
    if name.len() > maxWorkerNameBytes || (op.requiresNonEmptyName() && name.is_empty()) {
        return Err(DocError::bad("文档路径参数无效"));
    }

    let exe = std::env::current_exe().map_err(|_| DocError::unavailable())?;
    let (stdinReader, mut stdinWriter) = std::io::pipe().map_err(|_| DocError::unavailable())?;
    let (mut stdoutReader, stdoutWriter) = std::io::pipe().map_err(|_| DocError::unavailable())?;
    let (stderrReader, stderrWriter) = std::io::pipe().map_err(|_| DocError::unavailable())?;
    coda_core::diagnostics::forwardStderr("docExtract", stderrReader);

    let mut command = Command::new(exe);
    #[cfg(target_os = "linux")]
    coda_core::linuxEnv::applyIsolatedWorkerEnv(&mut command);
    #[cfg(not(target_os = "linux"))]
    command.env_clear();
    command
        .arg(docExtractWorkerArg)
        .env("RAYON_NUM_THREADS", "2")
        .stdin(stdinReader)
        .stdout(stdoutWriter)
        .stderr(stderrWriter);
    #[cfg(windows)]
    for key in ["SYSTEMROOT", "SystemRoot", "WINDIR"] {
        if let Some(val) = std::env::var_os(key) {
            command.env(key, val);
        }
    }

    let child = {
        #[cfg(unix)]
        {
            processGroup::ShellChild::spawn(&mut command)
                .map(WorkerChild)
                .map_err(|_| DocError::unavailable())?
        }
        #[cfg(windows)]
        {
            processGroup::Group::spawn(&mut command)
                .map(|(c, g)| WorkerChild(c, g))
                .map_err(|_| DocError::unavailable())?
        }
    };
    drop(command);

    let mut header = [0u8; 10];
    header[0] = op as u8;
    header[1] = auxTag;
    header[2..6].copy_from_slice(&(name.len() as u32).to_le_bytes());
    header[6..10].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    let nameBytes = name.as_bytes().to_vec();

    std::thread::spawn(move || {
        if stdinWriter.write_all(&header).is_ok()
            && stdinWriter.write_all(&nameBytes).is_ok()
            && stdinWriter.write_all(&bytes).is_ok()
        {
            let _ = stdinWriter.flush();
        }
    });

    let maxOut = op.maxOutputBytes();
    let (outTx, outRx) = std::sync::mpsc::channel::<(Vec<u8>, bool)>();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 16 * 1024];
        let mut truncated = false;
        loop {
            match stdoutReader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let keep = n.min(maxOut.saturating_sub(buf.len()));
                    buf.extend_from_slice(&chunk[..keep]);
                    if keep < n {
                        truncated = true;
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let _ = outTx.send((buf, truncated));
    });

    Ok(SpawnedWorker { child, outRx })
}

fn decodeWorkerOutput(
    op: WorkerOp,
    name: &str,
    status: std::process::ExitStatus,
    raw: Vec<u8>,
    truncated: bool,
) -> Result<Vec<u8>, DocError> {
    let displayName = if name.is_empty() { "PDF" } else { name };
    if !status.success() {
        tracing::warn!(exitCode = ?status.code(), "文档解析进程异常退出");
    }
    if status.code() == Some(workerOomExitCode) {
        return Err(DocError::docFailedCoded(
            displayName,
            "RESOURCE_LIMIT",
            "文档超过解析器的安全资源限制",
        ));
    }
    if !status.success() {
        return Err(DocError::docFailedCoded(
            displayName,
            "MALFORMED",
            "文档内容损坏或无法解析",
        ));
    }
    if truncated {
        return Err(DocError::docFailedCoded(
            displayName,
            "OUTPUT_TOO_LARGE",
            "提取文本超过安全长度上限",
        ));
    }
    let (&tag, payload) = raw.split_first().ok_or_else(|| {
        DocError::docFailedCoded(displayName, "MALFORMED", "文档内容损坏或无法解析")
    })?;
    match tag {
        workerTagOk => {
            if matches!(op, WorkerOp::ExtractMarkdown) && payload.len() > maxExtractedTextBytes {
                return Err(DocError::docFailedCoded(
                    displayName,
                    "OUTPUT_TOO_LARGE",
                    "提取文本超过安全长度上限",
                ));
            }
            Ok(payload.to_vec())
        }
        workerTagErr => {
            if let Ok(err) = serde_json::from_slice::<DocError>(payload) {
                return Err(err);
            }
            let message = String::from_utf8(payload.to_vec())
                .unwrap_or_else(|_| format!("读取文档 {displayName} 失败：文档内容损坏或无法解析"));
            Err(DocError::bad(message))
        }
        _ => Err(DocError::docFailedCoded(
            displayName,
            "MALFORMED",
            "文档内容损坏或无法解析",
        )),
    }
}

fn timeoutError(name: &str) -> DocError {
    DocError::docFailedCoded(
        if name.is_empty() { "PDF" } else { name },
        "TIMEOUT",
        "文档解析超时，请缩小文档体积后重试",
    )
}

async fn acquirePermitAsync(
    name: &str,
    cancel: Option<&CancellationToken>,
) -> Result<OwnedSemaphorePermit, DocError> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(DocError::cancelled());
    }
    let acquire = tokio::time::timeout(
        extractTimeout,
        Arc::clone(&extractGate).acquire_owned(),
    );
    let res = match cancel {
        Some(token) => tokio::select! {
            biased;
            _ = token.cancelled() => return Err(DocError::cancelled()),
            res = acquire => res,
        },
        None => acquire.await,
    };
    res.map_err(|_| timeoutError(name))?
        .map_err(|_| DocError::unavailable())
}

fn acquirePermitBlocking(name: &str, deadline: Instant) -> Result<OwnedSemaphorePermit, DocError> {
    loop {
        if let Ok(permit) = Arc::clone(&extractGate).try_acquire_owned() {
            return Ok(permit);
        }
        if Instant::now() >= deadline {
            return Err(timeoutError(name));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) async fn runWorkerOpAsync(
    op: WorkerOp,
    auxTag: u8,
    name: &str,
    bytes: Vec<u8>,
    cancel: Option<&CancellationToken>,
) -> Result<Vec<u8>, DocError> {
    let deadline = Instant::now() + extractTimeout;
    let _permit = acquirePermitAsync(name, cancel).await?;
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(DocError::cancelled());
    }
    if Instant::now() >= deadline {
        return Err(timeoutError(name));
    }
    let mut spawned = spawnWorkerProcess(op, auxTag, name, bytes)?;

    loop {
        if cancel.is_some_and(CancellationToken::is_cancelled) {
            drop(spawned.child);
            return Err(DocError::cancelled());
        }
        if Instant::now() >= deadline {
            drop(spawned.child);
            return Err(timeoutError(name));
        }
        match spawned.child.exited() {
            Ok(true) => break,
            Ok(false) => tokio::time::sleep(Duration::from_millis(10)).await,
            Err(_) => {
                drop(spawned.child);
                return Err(DocError::docFailedCoded(
                    if name.is_empty() { "PDF" } else { name },
                    "MALFORMED",
                    "文档内容损坏或无法解析",
                ));
            }
        }
    }

    let child = spawned.child;
    let status = tokio::task::spawn_blocking(move || child.finish())
        .await
        .map_err(|_| DocError::docFailed(if name.is_empty() { "PDF" } else { name }, "文档内容损坏或无法解析"))?
        .map_err(|_| DocError::docFailed(if name.is_empty() { "PDF" } else { name }, "文档内容损坏或无法解析"))?;

    let remaining = deadline.saturating_duration_since(Instant::now());
    let outRx = spawned.outRx;
    let recv = tokio::task::spawn_blocking(move || outRx.recv_timeout(remaining))
        .await
        .map_err(|_| DocError::docFailed(if name.is_empty() { "PDF" } else { name }, "文档内容损坏或无法解析"))?;
    let (raw, truncated) = match recv {
        Ok(value) => value,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Err(timeoutError(name)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            return Err(DocError::docFailed(
                if name.is_empty() { "PDF" } else { name },
                "文档内容损坏或无法解析",
            ));
        }
    };

    decodeWorkerOutput(op, name, status, raw, truncated)
}

pub(crate) fn runWorkerOpBlocking(
    op: WorkerOp,
    auxTag: u8,
    name: &str,
    bytes: Vec<u8>,
) -> Result<Vec<u8>, DocError> {
    let deadline = Instant::now() + extractTimeout;
    let _permit = acquirePermitBlocking(name, deadline)?;
    let mut spawned = spawnWorkerProcess(op, auxTag, name, bytes)?;

    loop {
        if Instant::now() >= deadline {
            drop(spawned.child);
            return Err(timeoutError(name));
        }
        match spawned.child.exited() {
            Ok(true) => break,
            Ok(false) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => {
                drop(spawned.child);
                return Err(DocError::docFailedCoded(
                    if name.is_empty() { "PDF" } else { name },
                    "MALFORMED",
                    "文档内容损坏或无法解析",
                ));
            }
        }
    }

    let status = spawned.child.finish().map_err(|_| {
        DocError::docFailed(
            if name.is_empty() { "PDF" } else { name },
            "文档内容损坏或无法解析",
        )
    })?;

    let remaining = deadline.saturating_duration_since(Instant::now());
    let (raw, truncated) = match spawned.outRx.recv_timeout(remaining) {
        Ok(value) => value,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Err(timeoutError(name)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            return Err(DocError::docFailed(
                if name.is_empty() { "PDF" } else { name },
                "文档内容损坏或无法解析",
            ));
        }
    };

    decodeWorkerOutput(op, name, status, raw, truncated)
}

pub(super) async fn extractMarkdownAsync(
    name: &str,
    bytes: Vec<u8>,
    fallbackFormat: DocFormat,
    cancel: Option<&CancellationToken>,
) -> Result<String, DocError> {
    let raw = runWorkerOpAsync(
        WorkerOp::ExtractMarkdown,
        fallbackFormat.toTag(),
        name,
        bytes,
        cancel,
    )
    .await?;
    let text = String::from_utf8(raw)
        .map_err(|_| DocError::docFailedCoded(name, "MALFORMED", "文档内容损坏或无法解析"))?;
    if text.trim().is_empty() {
        return Err(DocError::docFailedCoded(
            name,
            "EMPTY_CONTENT",
            "文档中未提取到可读文本",
        ));
    }
    if text.len() > maxExtractedTextBytes {
        return Err(DocError::docFailedCoded(
            name,
            "OUTPUT_TOO_LARGE",
            "提取文本超过安全长度上限",
        ));
    }
    Ok(text)
}

pub(super) fn extractMarkdownBlocking(
    name: &str,
    bytes: Vec<u8>,
    fallbackFormat: DocFormat,
) -> Result<String, DocError> {
    let raw = runWorkerOpBlocking(
        WorkerOp::ExtractMarkdown,
        fallbackFormat.toTag(),
        name,
        bytes,
    )?;
    let text = String::from_utf8(raw)
        .map_err(|_| DocError::docFailedCoded(name, "MALFORMED", "文档内容损坏或无法解析"))?;
    if text.trim().is_empty() {
        return Err(DocError::docFailedCoded(
            name,
            "EMPTY_CONTENT",
            "文档中未提取到可读文本",
        ));
    }
    if text.len() > maxExtractedTextBytes {
        return Err(DocError::docFailedCoded(
            name,
            "OUTPUT_TOO_LARGE",
            "提取文本超过安全长度上限",
        ));
    }
    Ok(text)
}
