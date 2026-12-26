//! 桌面文档会话子进程（`--coda-doc-session-worker`）实现与宿主 IPC 客户端。
//!
//! 隔离约束与 `--coda-doc-extract-worker` 一致：
//! - 按平台最小白名单隔离环境变量（保留 `RAYON_NUM_THREADS=2` 与运行必需的系统/字体目录变量）；
//! - `BoundedWorkerAlloc` 512 MiB 堆总量硬上限（超限直接 `_exit(74)` / `ExitProcess(74)`）；
//! - `coda_core::supervisor::processGroup` 独占进程组 / Job Object，退出或超时整组回收；
//! - 长度前缀帧协议（`CDS1` + JSON 头 + 可选二进制负载），支持取消帧、2 秒心跳与 30 秒看门狗；
//! - 序列化保存经 stdout 分块帧流式输出，子进程不直接写工作区文件。

use crate::{
    container::{PatchPlan, ZipPackage, inspectCfbf, normalizeOpcPartName},
    error::DocError,
    format::{DocFormat, oleMagic},
    ooxml::{
        ContentTypes, DocProps, DocPropsPatch, applyDocPropsPatchToPlan, readDocProps,
        validateSafeXml,
    },
    sandbox::docSessionWorkerArg,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
#[cfg(not(target_os = "ios"))]
use crate::extract::worker::{
    currentWorkerHeapBytes, enableWorkerHeapLimit, workerMemoryLimitBytes, workerOomExitCode,
};
#[cfg(not(target_os = "ios"))]
use coda_core::supervisor::processGroup;
#[cfg(not(target_os = "ios"))]
use std::process::Command;

type FrameWriter = Box<dyn Write + Send>;

/// iOS 没有独立的子进程，无法单独统计会话的堆用量。
#[cfg(target_os = "ios")]
fn currentWorkerHeapBytes() -> usize {
    0
}

const frameMagic: &[u8; 4] = b"CDS1";
const maxFrameHeaderBytes: usize = 4 * 1024 * 1024;
const maxFramePayloadBytes: usize = 64 * 1024 * 1024;
#[cfg(not(target_os = "ios"))]
const maxSessionFileBytes: u64 = 256 * 1024 * 1024;
#[cfg(all(feature = "pdf", not(target_os = "ios")))]
const maxTransformFileBytes: usize = 128 * 1024 * 1024;
#[cfg(all(feature = "pdf", not(target_os = "ios")))]
const maxTransformTotalBytes: usize = 256 * 1024 * 1024;
#[cfg(all(feature = "pdf", target_os = "ios"))]
const maxTransformFileBytes: usize = 32 * 1024 * 1024;
#[cfg(all(feature = "pdf", target_os = "ios"))]
const maxTransformTotalBytes: usize = 64 * 1024 * 1024;
/// iOS 与应用共用内存，没有子进程的堆上限兜底，只接受较小的文档。
#[cfg(target_os = "ios")]
const maxSessionFileBytes: u64 = 32 * 1024 * 1024;
const maxAssetReadBytes: usize = 32 * 1024 * 1024;
const serializeChunkBytes: usize = 1024 * 1024;
const heartbeatInterval: Duration = Duration::from_secs(2);
const watchdogTimeout: Duration = Duration::from_secs(30);
const defaultTileSize: u32 = 512;

/// 子进程可重放的编辑操作（覆盖通用 `setDocProps` 与各格式 `word.*` / `excel.*` 操作）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "camelCase")]
pub enum WorkerReplayOp {
    SetDocProps(DocPropsPatch),
    Custom(Value),
}

/// 打开会话时的扩展参数（密码仅保存在内存，不落盘、不记日志）。
#[derive(Debug, Clone, Default)]
pub struct WorkerOpenOptions {
    pub hintName: Option<String>,
    pub readOnly: bool,
    pub readOnlyReason: Option<String>,
    pub password: Option<String>,
    pub fontCachePath: Option<String>,
    pub revision: Option<String>,
}

/// 跨文件 PDF 合并单个源描述（由宿主校验路径权限后传给 512 MiB 隔离子进程）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerPdfMergeSource {
    pub filePath: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub pages: Option<Vec<u32>>,
}

/// 跨文件 PDF 重写操作（均在 `--coda-doc-session-worker` 512 MiB 隔离进程内执行，禁止宿主进程直接解析 PDF）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum WorkerPdfTransformSpec {
    /// 从当前已打开 PDF 会话提取单组页码（自动复用会话工作字节与内存密码）。
    ExtractFromSession { pages: Vec<u32> },
    /// 从宿主已校验的磁盘路径提取单组页码。
    ExtractFromFile {
        filePath: String,
        #[serde(default)]
        password: Option<String>,
        pages: Vec<u32>,
    },
    /// 合并多份宿主已校验的 PDF 文件。
    MergeFiles { sources: Vec<WorkerPdfMergeSource> },
}

/// 宿主发往会话子进程的请求帧头。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum WorkerRequest {
    Open {
        reqId: u64,
        filePath: String,
        #[serde(default)]
        hintName: Option<String>,
        #[serde(default)]
        readOnly: bool,
        #[serde(default)]
        readOnlyReason: Option<String>,
        #[serde(default)]
        password: Option<String>,
        #[serde(default)]
        fontCachePath: Option<String>,
        #[serde(default)]
        revision: Option<String>,
    },
    /// 将底层数据源切换到新路径（例如首次编辑切到会话快照，或保存后切到新快照），可选重置并重放操作日志。
    RebindSource {
        reqId: u64,
        filePath: String,
        #[serde(default)]
        resetPlan: bool,
        #[serde(default)]
        replayOps: Vec<WorkerReplayOp>,
    },
    ReadRange {
        reqId: u64,
        #[serde(default)]
        range: Value,
        #[serde(default)]
        binary: bool,
    },
    ReadAsset {
        reqId: u64,
        assetId: String,
    },
    RenderTile {
        reqId: u64,
        page: u32,
        zoom: f32,
        dpr: u8,
        tileX: u32,
        tileY: u32,
        #[serde(default)]
        preview: bool,
        #[serde(default)]
        format: Option<String>,
    },
    RenderPagePng {
        reqId: u64,
        page: u32,
        dpi: f32,
        maxEdgePx: u32,
    },
    Search {
        reqId: u64,
        query: String,
        #[serde(default)]
        regex: bool,
        #[serde(default)]
        caseSensitive: bool,
        #[serde(default)]
        maxHits: usize,
    },
    Inspect {
        reqId: u64,
    },
    Patch {
        reqId: u64,
        #[serde(default)]
        ops: Vec<WorkerReplayOp>,
    },
    /// 仅重放给定操作序列（用于撤销 / 重做或从快照重建内存补丁计划；大批量操作经二进制负载传输）。
    Replay {
        reqId: u64,
        #[serde(default)]
        ops: Vec<WorkerReplayOp>,
    },
    Serialize {
        reqId: u64,
        #[serde(default)]
        targetFormat: Option<String>,
        #[serde(default)]
        saveMode: Option<String>,
        #[serde(default)]
        acceptLossy: bool,
    },
    Export {
        reqId: u64,
        targetFormat: String,
    },
    PdfTransform {
        reqId: u64,
        spec: WorkerPdfTransformSpec,
    },
    Cancel {
        reqId: u64,
    },
    Shutdown {
        reqId: u64,
    },
}

impl WorkerRequest {
    fn reqId(&self) -> u64 {
        match self {
            Self::Open { reqId, .. }
            | Self::RebindSource { reqId, .. }
            | Self::ReadRange { reqId, .. }
            | Self::ReadAsset { reqId, .. }
            | Self::RenderTile { reqId, .. }
            | Self::RenderPagePng { reqId, .. }
            | Self::Search { reqId, .. }
            | Self::Inspect { reqId }
            | Self::Patch { reqId, .. }
            | Self::Replay { reqId, .. }
            | Self::Serialize { reqId, .. }
            | Self::Export { reqId, .. }
            | Self::PdfTransform { reqId, .. }
            | Self::Cancel { reqId }
            | Self::Shutdown { reqId } => *reqId,
        }
    }
}

/// 会话子进程发回宿主的帧头。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum WorkerFrame {
    Heartbeat {
        reqId: u64,
        heapBytes: u64,
    },
    Chunk {
        reqId: u64,
        seq: u64,
        heapBytes: u64,
    },
    Ok {
        reqId: u64,
        data: Value,
        heapBytes: u64,
    },
    Err {
        reqId: u64,
        error: DocError,
        heapBytes: u64,
    },
}

/// `Serialize` 写出模式（整包原子替换、PDF 增量尾段追加或无变更跳过落盘）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkerSerializeMode {
    Full,
    Append,
    Unchanged,
}

/// `Serialize` 返回给宿主的序列化结果元数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerSerializeOutcome {
    pub totalBytes: u64,
    pub mode: WorkerSerializeMode,
}

/// `Open` 返回给宿主的文档元信息与能力摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerOpenOutput {
    pub format: String,
    pub kind: String,
    pub sizeBytes: u64,
    pub tileSize: u32,
    pub canPreview: bool,
    pub canEditInPlace: bool,
    pub canExport: Vec<String>,
    pub canSearch: bool,
    pub readOnlyReason: Option<String>,
    pub roundtripBlockers: Vec<String>,
    pub partCount: usize,
    #[serde(default)]
    pub pageCount: Option<u32>,
    #[serde(default)]
    pub encrypted: bool,
    pub docProps: DocProps,
    pub heapBytes: u64,
}

/// `RenderTile` / `RenderPagePng` 返回给宿主的光栅图二进制及元数据。
#[derive(Debug, Clone)]
pub struct WorkerRenderTileOutput {
    pub width: u32,
    pub height: u32,
    pub contentType: String,
    pub revision: String,
    pub bytes: Vec<u8>,
}

/// `Patch` / `Replay` 返回给宿主的更新摘要。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerPatchOutput {
    pub affected: Vec<String>,
    pub docProps: DocProps,
    pub heapBytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recalc: Option<Value>,
}

/// `ReadAsset` 返回给宿主的内嵌资源二进制及类型。
#[derive(Debug, Clone)]
pub struct WorkerReadAssetOutput {
    pub contentType: String,
    pub bytes: Vec<u8>,
}

/// 宿主调用会话子进程失败原因（区分业务错误、取消与子进程异常退出）。
#[derive(Debug)]
pub enum WorkerCallError {
    Doc(DocError),
    Crashed { oom: bool, detail: String },
}

impl WorkerCallError {
    pub fn intoDocError(self) -> DocError {
        match self {
            Self::Doc(err) => err,
            Self::Crashed { oom: true, .. } => DocError::new(
                400,
                "RESOURCE_LIMIT",
                "文档超出会话子进程 512 MiB 内存上限",
            ),
            Self::Crashed { oom: false, .. } => DocError::unavailableRetry(1000),
        }
    }
}

// ---------------------------------------------------------------------------
// 长度前缀帧编解码
// ---------------------------------------------------------------------------

fn writeFrame<T: Serialize>(
    writer: &mut dyn Write,
    header: &T,
    payload: &[u8],
) -> io::Result<()> {
    let headerBytes = serde_json::to_vec(header)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    if headerBytes.len() > maxFrameHeaderBytes || payload.len() > maxFramePayloadBytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "帧体积超过协议上限",
        ));
    }
    writer.write_all(frameMagic)?;
    writer.write_all(&(headerBytes.len() as u32).to_le_bytes())?;
    writer.write_all(&headerBytes)?;
    writer.write_all(&(payload.len() as u32).to_le_bytes())?;
    if !payload.is_empty() {
        writer.write_all(payload)?;
    }
    writer.flush()
}

fn readFrame<T: DeserializeOwned>(
    reader: &mut dyn Read,
    maxPayload: usize,
) -> io::Result<Option<(T, Vec<u8>)>> {
    let mut magic = [0u8; 4];
    if !readExactOrEof(reader, &mut magic)? {
        return Ok(None);
    }
    if &magic != frameMagic {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "无效的文档会话帧魔数",
        ));
    }
    let mut lenBuf = [0u8; 4];
    reader.read_exact(&mut lenBuf)?;
    let headerLen = u32::from_le_bytes(lenBuf) as usize;
    if headerLen == 0 || headerLen > maxFrameHeaderBytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "文档会话帧头长度超限",
        ));
    }
    let mut headerBytes = vec![0u8; headerLen];
    reader.read_exact(&mut headerBytes)?;
    let header: T = serde_json::from_slice(&headerBytes)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;

    reader.read_exact(&mut lenBuf)?;
    let payloadLen = u32::from_le_bytes(lenBuf) as usize;
    if payloadLen > maxPayload.min(maxFramePayloadBytes) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "文档会话帧负载长度超限",
        ));
    }
    let mut payload = vec![0u8; payloadLen];
    if payloadLen > 0 {
        reader.read_exact(&mut payload)?;
    }
    Ok(Some((header, payload)))
}

fn readExactOrEof(reader: &mut dyn Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(false);
                }
                return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// 子进程入口（--coda-doc-session-worker）
// ---------------------------------------------------------------------------

#[cfg(target_os = "ios")]
pub fn tryRunDocSessionWorker() -> Option<i32> {
    None
}

/// 外壳 `main()` 最开头调用：匹配 `--coda-doc-session-worker` 后立即启用 512 MiB 堆总量上限，
/// 运行常驻会话帧循环直到宿主关闭 stdin 或发送 `Shutdown`，不初始化 Tauri。
#[cfg(not(target_os = "ios"))]
pub fn tryRunDocSessionWorker() -> Option<i32> {
    let mut args = std::env::args_os();
    let _exe = args.next();
    if args.next().as_deref() != Some(std::ffi::OsStr::new(docSessionWorkerArg))
        || args.next().is_some()
    {
        return None;
    }

    enableWorkerHeapLimit(workerMemoryLimitBytes);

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

    runSessionWorkerLoop(io::stdin(), Box::new(io::stdout()));
    Some(0)
}

struct ActiveDocState {
    filePath: PathBuf,
    hintName: Option<String>,
    formatTag: String,
    kind: String,
    readOnly: bool,
    readOnlyReason: Option<String>,
    package: Option<ZipPackage<File>>,
    contentTypes: Option<ContentTypes>,
    plan: PatchPlan,
    docProps: DocProps,
    roundtripBlockers: Vec<String>,
    sizeBytes: u64,
    #[cfg(feature = "pdf")]
    pdfSession: Option<crate::pdf::PdfSession>,
    #[cfg(feature = "word")]
    wordSession: Option<crate::word::WordSession>,
    #[cfg(feature = "excel")]
    excelSession: Option<crate::excel::WorkbookSession>,
    #[cfg(feature = "ppt")]
    pptSession: Option<crate::ppt::PptSession>,
    #[allow(dead_code)]
    fontCachePath: Option<PathBuf>,
}

fn runSessionWorkerLoop(mut stdin: impl Read + Send + 'static, stdout: FrameWriter) {
    let stdout = Arc::new(Mutex::new(stdout));
    let activeReqId = Arc::new(AtomicU64::new(0));
    let cancelledReqId = Arc::new(AtomicU64::new(0));
    let activeCancelFlag = Arc::new(AtomicBool::new(false));
    let stopFlag = Arc::new(AtomicBool::new(false));

    // 心跳线程：长请求执行期间每 2 秒发送进度心跳与实时堆用量
    let hbStdout = Arc::clone(&stdout);
    let hbActiveReq = Arc::clone(&activeReqId);
    let hbStop = Arc::clone(&stopFlag);
    let hbHandle = std::thread::spawn(move || {
        let mut elapsed = Duration::ZERO;
        while !hbStop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(200));
            let reqId = hbActiveReq.load(Ordering::Acquire);
            if reqId == 0 {
                elapsed = Duration::ZERO;
                continue;
            }
            elapsed += Duration::from_millis(200);
            if elapsed >= heartbeatInterval {
                elapsed = Duration::ZERO;
                let frame = WorkerFrame::Heartbeat {
                    reqId,
                    heapBytes: currentWorkerHeapBytes() as u64,
                };
                if let Ok(mut out) = hbStdout.lock() {
                    let _ = writeFrame(&mut *out, &frame, &[]);
                }
            }
        }
    });

    // stdin 读帧线程：即时响应 Cancel 并实时触发活跃请求取消标志，其它请求连同二进制负载入队顺序执行
    let (reqTx, reqRx) = mpsc::channel::<(WorkerRequest, Vec<u8>)>();
    let cancelForReader = Arc::clone(&cancelledReqId);
    let activeForReader = Arc::clone(&activeReqId);
    let flagForReader = Arc::clone(&activeCancelFlag);
    std::thread::spawn(move || {
        while let Ok(Some((req, payload))) =
            readFrame::<WorkerRequest>(&mut stdin, maxFramePayloadBytes)
        {
            if let WorkerRequest::Cancel { reqId } = req {
                cancelForReader.store(reqId, Ordering::Release);
                if activeForReader.load(Ordering::Acquire) == reqId {
                    flagForReader.store(true, Ordering::Release);
                }
                continue;
            }
            if reqTx.send((req, payload)).is_err() {
                break;
            }
        }
    });

    let mut state: Option<ActiveDocState> = None;
    for (req, payload) in reqRx {
        let reqId = req.reqId();
        let isShutdown = matches!(req, WorkerRequest::Shutdown { .. });
        activeCancelFlag.store(false, Ordering::Release);
        activeReqId.store(reqId, Ordering::Release);
        if cancelledReqId.load(Ordering::Acquire) == reqId {
            activeCancelFlag.store(true, Ordering::Release);
        }

        let reply = catch_unwind(AssertUnwindSafe(|| {
            handleWorkerRequest(
                &mut state,
                req,
                payload,
                &stdout,
                &cancelledReqId,
                &activeCancelFlag,
            )
        }));

        activeReqId.store(0, Ordering::Release);
        activeCancelFlag.store(false, Ordering::Release);
        let heapBytes = currentWorkerHeapBytes() as u64;

        let writeRes = match reply {
            Ok(Ok((data, payload))) => {
                let frame = WorkerFrame::Ok {
                    reqId,
                    data,
                    heapBytes,
                };
                stdout
                    .lock()
                    .map_err(|_| io::Error::other("stdout lock poisoned"))
                    .and_then(|mut out| writeFrame(&mut *out, &frame, &payload))
            }
            Ok(Err(error)) => {
                let frame = WorkerFrame::Err {
                    reqId,
                    error,
                    heapBytes,
                };
                stdout
                    .lock()
                    .map_err(|_| io::Error::other("stdout lock poisoned"))
                    .and_then(|mut out| writeFrame(&mut *out, &frame, &[]))
            }
            Err(_) => {
                let frame = WorkerFrame::Err {
                    reqId,
                    error: DocError::new(400, "MALFORMED", "文档解析异常终止，文档可能已损坏"),
                    heapBytes,
                };
                stdout
                    .lock()
                    .map_err(|_| io::Error::other("stdout lock poisoned"))
                    .and_then(|mut out| writeFrame(&mut *out, &frame, &[]))
            }
        };

        if writeRes.is_err() || isShutdown {
            break;
        }
    }

    stopFlag.store(true, Ordering::Release);
    let _ = hbHandle.join();
}

fn decodeOpsFromPayloadOrHeader(
    headerOps: Vec<WorkerReplayOp>,
    payload: Vec<u8>,
) -> Result<Vec<WorkerReplayOp>, DocError> {
    if !payload.is_empty() {
        serde_json::from_slice(&payload)
            .map_err(|_| DocError::bad("解析文档操作负载失败"))
    } else {
        Ok(headerOps)
    }
}

fn handleWorkerRequest(
    state: &mut Option<ActiveDocState>,
    req: WorkerRequest,
    payload: Vec<u8>,
    stdout: &Arc<Mutex<FrameWriter>>,
    cancelledReqId: &Arc<AtomicU64>,
    activeCancelFlag: &Arc<AtomicBool>,
) -> Result<(Value, Vec<u8>), DocError> {
    match req {
        WorkerRequest::Open {
            filePath,
            hintName,
            readOnly,
            readOnlyReason,
            password,
            fontCachePath,
            revision,
            ..
        } => {
            let (newState, output) = openDocumentState(
                Path::new(&filePath),
                WorkerOpenOptions {
                    hintName,
                    readOnly,
                    readOnlyReason,
                    password,
                    fontCachePath,
                    revision,
                },
            )?;
            *state = Some(newState);
            let val = serde_json::to_value(&output)
                .map_err(|_| DocError::bad("序列化文档打开结果失败"))?;
            Ok((val, Vec::new()))
        }
        WorkerRequest::RebindSource {
            filePath,
            resetPlan,
            replayOps,
            ..
        } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            let ops = decodeOpsFromPayloadOrHeader(replayOps, payload)?;
            rebindDocumentSource(doc, Path::new(&filePath), resetPlan, &ops)?;
            let out = WorkerPatchOutput {
                affected: vec!["docProps".to_owned()],
                docProps: doc.docProps.clone(),
                heapBytes: currentWorkerHeapBytes() as u64,
                recalc: None,
            };
            let val =
                serde_json::to_value(&out).map_err(|_| DocError::bad("序列化会话重绑结果失败"))?;
            Ok((val, Vec::new()))
        }
        WorkerRequest::ReadRange { range, binary, .. } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            buildReadRangeValue(doc, &range, binary)
        }
        WorkerRequest::ReadAsset { assetId, .. } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            let (contentType, bytes) = readAssetFromState(doc, &assetId)?;
            Ok((
                json!({
                    "contentType": contentType,
                    "sizeBytes": bytes.len(),
                }),
                bytes,
            ))
        }
        WorkerRequest::RenderTile {
            page,
            zoom,
            dpr,
            tileX,
            tileY,
            preview,
            format,
            ..
        } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            renderTileFromState(
                doc,
                page,
                zoom,
                dpr,
                tileX,
                tileY,
                preview,
                format.as_deref(),
                activeCancelFlag,
            )
        }
        WorkerRequest::RenderPagePng {
            page,
            dpi,
            maxEdgePx,
            ..
        } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            renderPagePngFromState(doc, page, dpi, maxEdgePx, activeCancelFlag)
        }
        WorkerRequest::Search {
            query,
            regex,
            caseSensitive,
            maxHits,
            ..
        } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            let val = searchDocumentInState(doc, &query, regex, caseSensitive, maxHits)?;
            Ok((val, Vec::new()))
        }
        WorkerRequest::Inspect { .. } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            let val = inspectDocumentInState(doc);
            Ok((val, Vec::new()))
        }
        WorkerRequest::Patch { ops, .. } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            if doc.readOnly {
                return Err(DocError::forbidden(
                    doc.readOnlyReason
                        .clone()
                        .unwrap_or_else(|| "当前文档为只读模式，无法修改".to_owned()),
                ));
            }
            let resolvedOps = decodeOpsFromPayloadOrHeader(ops, payload)?;
            let affected = applyWorkerOps(doc, &resolvedOps)?;
            let recalc = extractRecalcSummary(doc);
            let out = WorkerPatchOutput {
                affected,
                docProps: doc.docProps.clone(),
                heapBytes: currentWorkerHeapBytes() as u64,
                recalc,
            };
            let val =
                serde_json::to_value(&out).map_err(|_| DocError::bad("序列化文档修补结果失败"))?;
            Ok((val, Vec::new()))
        }
        WorkerRequest::Replay { ops, .. } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            let resolvedOps = decodeOpsFromPayloadOrHeader(ops, payload)?;
            #[cfg(feature = "pdf")]
            if let Some(pdf) = doc.pdfSession.as_mut() {
                let committed = toCommittedPdfOps(&resolvedOps)?;
                pdf.replayOps(&committed)?;
                syncPdfDocProps(doc);
                let out = WorkerPatchOutput {
                    affected: vec!["pdf:replayed".to_owned()],
                    docProps: doc.docProps.clone(),
                    heapBytes: currentWorkerHeapBytes() as u64,
                    recalc: None,
                };
                let val = serde_json::to_value(&out)
                    .map_err(|_| DocError::bad("序列化日志重放结果失败"))?;
                return Ok((val, Vec::new()));
            }
            doc.plan = PatchPlan::default();
            if let Some(pkg) = doc.package.as_mut() {
                doc.docProps = readDocProps(pkg)?;
            }
            #[cfg(feature = "word")]
            if doc.wordSession.is_some() {
                doc.wordSession = Some(crate::word::WordSession::openFromPath(
                    &doc.filePath,
                    &doc.formatTag,
                )?);
            }
            #[cfg(feature = "excel")]
            if doc.excelSession.is_some() {
                doc.excelSession = Some(crate::excel::WorkbookSession::openFromPath(
                    &doc.filePath,
                    &doc.formatTag,
                    doc.hintName.as_deref(),
                )?);
            }
            #[cfg(feature = "ppt")]
            if doc.pptSession.is_some() {
                doc.pptSession = Some(crate::ppt::PptSession::open(
                    &doc.filePath,
                    &doc.formatTag,
                    doc.readOnly,
                    doc.readOnlyReason.clone(),
                    doc.fontCachePath.as_deref(),
                )?);
            }
            let affected = applyWorkerOps(doc, &resolvedOps)?;
            let recalc = extractRecalcSummary(doc);
            let out = WorkerPatchOutput {
                affected,
                docProps: doc.docProps.clone(),
                heapBytes: currentWorkerHeapBytes() as u64,
                recalc,
            };
            let val =
                serde_json::to_value(&out).map_err(|_| DocError::bad("序列化日志重放结果失败"))?;
            Ok((val, Vec::new()))
        }
        WorkerRequest::Serialize {
            reqId,
            targetFormat,
            saveMode,
            acceptLossy,
        } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            #[allow(unused_mut)]
            let mut writer = StdoutChunkWriter {
                reqId,
                stdout: Arc::clone(stdout),
                cancelledReqId: Arc::clone(cancelledReqId),
                buf: Vec::with_capacity(serializeChunkBytes),
                seq: 0,
                totalBytes: 0,
                cancelled: false,
            };

            #[cfg(feature = "pdf")]
            if let Some(pdf) = doc.pdfSession.as_ref() {
                let docSaveMode = match saveMode.as_deref() {
                    Some("saveAs") => crate::session::DocSaveMode::SaveAs,
                    _ => crate::session::DocSaveMode::InPlace,
                };
                match pdf.prepareSavePayload(docSaveMode, acceptLossy)? {
                    crate::pdf::PdfSavePayload::Unchanged => {
                        return Ok((
                            json!({ "totalBytes": 0, "serializeMode": "unchanged" }),
                            Vec::new(),
                        ));
                    }
                    crate::pdf::PdfSavePayload::AppendTail(tail) => {
                        writer
                            .write_all(&tail)
                            .map_err(|_| DocError::bad("流式输出 PDF 增量尾段失败"))?;
                        writer.finishRemaining()?;
                        if writer.cancelled {
                            return Err(DocError::cancelled());
                        }
                        return Ok((
                            json!({ "totalBytes": writer.totalBytes, "serializeMode": "append" }),
                            Vec::new(),
                        ));
                    }
                    crate::pdf::PdfSavePayload::FullFile(full) => {
                        writer
                            .write_all(&full)
                            .map_err(|_| DocError::bad("流式输出完整 PDF 文档失败"))?;
                        writer.finishRemaining()?;
                        if writer.cancelled {
                            return Err(DocError::cancelled());
                        }
                        return Ok((
                            json!({ "totalBytes": writer.totalBytes, "serializeMode": "full" }),
                            Vec::new(),
                        ));
                    }
                }
            }
            #[cfg(not(feature = "pdf"))]
            let _ = (&saveMode, acceptLossy);
            #[cfg(not(any(feature = "word", feature = "excel", feature = "ppt")))]
            let _ = &targetFormat;

            #[cfg(feature = "word")]
            if let Some(word) = doc.wordSession.as_ref() {
                let targetIsDocx = targetFormat
                    .as_deref()
                    .is_some_and(|t| t.trim().trim_start_matches('.').eq_ignore_ascii_case("docx"));
                if let Some(pkg) = doc.package.as_mut() {
                    let mut mergedPlan = if word.parsedDocx.is_some() {
                        word.buildPatchPlan(pkg)?
                    } else {
                        PatchPlan::default()
                    };
                    for (k, (name, bytes)) in &doc.plan.parts {
                        mergedPlan.parts.insert(k.clone(), (name.clone(), bytes.clone()));
                    }
                    for k in &doc.plan.remove {
                        mergedPlan.remove.insert(k.clone());
                    }
                    let needStripMacros = targetIsDocx
                        && (doc.formatTag.eq_ignore_ascii_case("docm")
                            || doc.formatTag.eq_ignore_ascii_case("dotx"));
                    if needStripMacros {
                        let patched = pkg
                            .writePatchedTo(&mergedPlan, io::Cursor::new(Vec::new()))?
                            .into_inner();
                        let stripped = crate::word::compat::stripDocmMacros(&patched)?;
                        writer
                            .write_all(&stripped)
                            .map_err(|_| DocError::bad("流式输出去宏 Word 文档失败"))?;
                        writer.finishRemaining()?;
                        if writer.cancelled {
                            return Err(DocError::cancelled());
                        }
                        return Ok((json!({ "totalBytes": writer.totalBytes }), Vec::new()));
                    }
                    let mut finished = pkg.writePatchedToStream(&mergedPlan, writer)?;
                    finished.finishRemaining()?;
                    if finished.cancelled {
                        return Err(DocError::cancelled());
                    }
                    return Ok((json!({ "totalBytes": finished.totalBytes }), Vec::new()));
                } else {
                    let bytes = word.serializeToBytes(targetFormat.as_deref())?;
                    writer
                        .write_all(&bytes)
                        .map_err(|_| DocError::bad("流式输出 Word 文档失败"))?;
                    writer.finishRemaining()?;
                    if writer.cancelled {
                        return Err(DocError::cancelled());
                    }
                    return Ok((json!({ "totalBytes": writer.totalBytes }), Vec::new()));
                }
            }

            #[cfg(feature = "excel")]
            if let Some(excel) = doc.excelSession.as_mut() {
                let bytes = excel.serializeForTarget(targetFormat.as_deref())?;
                // 若会话中修改过 OOXML docProps（存于 doc.plan），在最终 ZIP 输出上合并写回
                if !doc.plan.isEmpty() && bytes.starts_with(b"PK\x03\x04") {
                    let mut outPkg = ZipPackage::open(io::Cursor::new(bytes))?;
                    let mut finished = outPkg.writePatchedToStream(&doc.plan, writer)?;
                    finished.finishRemaining()?;
                    if finished.cancelled {
                        return Err(DocError::cancelled());
                    }
                    return Ok((json!({ "totalBytes": finished.totalBytes }), Vec::new()));
                }
                writer
                    .write_all(&bytes)
                    .map_err(|_| DocError::bad("流式输出电子表格失败"))?;
                writer.finishRemaining()?;
                if writer.cancelled {
                    return Err(DocError::cancelled());
                }
                return Ok((json!({ "totalBytes": writer.totalBytes }), Vec::new()));
            }

            #[cfg(feature = "ppt")]
            if let Some(ppt) = doc.pptSession.as_mut() {
                let mut finished = ppt.serializeToWriterForTarget(targetFormat.as_deref(), writer)?;
                finished.finishRemaining()?;
                if finished.cancelled {
                    return Err(DocError::cancelled());
                }
                return Ok((json!({ "totalBytes": finished.totalBytes }), Vec::new()));
            }

            let pkg = doc.package.as_mut().ok_or_else(|| {
                DocError::new(400, "UNSUPPORTED", "当前文档格式暂不支持原位写回保存")
            })?;
            let mut finished = pkg.writePatchedToStream(&doc.plan, writer)?;
            finished.finishRemaining()?;
            if finished.cancelled {
                return Err(DocError::cancelled());
            }
            Ok((json!({ "totalBytes": finished.totalBytes }), Vec::new()))
        }
        WorkerRequest::Export {
            reqId,
            targetFormat,
        } => {
            let doc = state
                .as_mut()
                .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
            #[allow(unused_mut)]
            let mut writer = StdoutChunkWriter {
                reqId,
                stdout: Arc::clone(stdout),
                cancelledReqId: Arc::clone(cancelledReqId),
                buf: Vec::with_capacity(serializeChunkBytes),
                seq: 0,
                totalBytes: 0,
                cancelled: false,
            };
            #[cfg(feature = "word")]
            if let Some(word) = doc.wordSession.as_ref() {
                let normalizedTarget = targetFormat
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                #[cfg(feature = "pdf")]
                if normalizedTarget == "pdf" {
                    let mut assets = std::collections::BTreeMap::new();
                    for (k, (_, _, raw)) in &word.newMedia {
                        assets.insert(k.clone(), raw.clone());
                    }
                    if let Some(parsed) = word.parsedDocx.as_ref() {
                        for (k, (_, _, raw)) in &parsed.mediaByAssetId {
                            assets.entry(k.clone()).or_insert_with(|| raw.clone());
                        }
                    }
                    let opts = crate::pdf::PdfExportOptions {
                        title: doc.docProps.title.clone(),
                        author: doc.docProps.creator.clone(),
                        subject: doc.docProps.subject.clone(),
                        keywords: doc.docProps.keywords.clone(),
                        ..Default::default()
                    };
                    let bytes = crate::pdf::buildPdfFromWordIr(
                        &word.ir,
                        doc.docProps.title.as_deref(),
                        &assets,
                        &opts,
                    )?;
                    writer
                        .write_all(&bytes)
                        .map_err(|_| DocError::bad("导出 Word 为 PDF 失败"))?;
                    writer.finishRemaining()?;
                    if writer.cancelled {
                        return Err(DocError::cancelled());
                    }
                    return Ok((
                        json!({ "totalBytes": writer.totalBytes, "contentType": "application/pdf" }),
                        Vec::new(),
                    ));
                }
                let bytes = word.serializeToBytes(Some(&targetFormat))?;
                writer
                    .write_all(&bytes)
                    .map_err(|_| DocError::bad("导出 Word 文档失败"))?;
                writer.finishRemaining()?;
                if writer.cancelled {
                    return Err(DocError::cancelled());
                }
                let mime = match normalizedTarget.as_str() {
                    "md" | "markdown" => "text/markdown; charset=utf-8",
                    "rtf" => "application/rtf",
                    _ => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                };
                return Ok((
                    json!({ "totalBytes": writer.totalBytes, "contentType": mime }),
                    Vec::new(),
                ));
            }
            #[cfg(feature = "excel")]
            if let Some(excel) = doc.excelSession.as_mut() {
                let normalizedTarget = targetFormat
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                #[cfg(feature = "pdf")]
                if normalizedTarget == "pdf" {
                    let opts = crate::pdf::PdfExportOptions {
                        title: doc.docProps.title.clone(),
                        author: doc.docProps.creator.clone(),
                        subject: doc.docProps.subject.clone(),
                        keywords: doc.docProps.keywords.clone(),
                        ..Default::default()
                    };
                    let bytes = crate::pdf::buildPdfFromWorkbook(&mut excel.model, None, &opts)?;
                    writer
                        .write_all(&bytes)
                        .map_err(|_| DocError::bad("导出电子表格为 PDF 失败"))?;
                    writer.finishRemaining()?;
                    if writer.cancelled {
                        return Err(DocError::cancelled());
                    }
                    return Ok((
                        json!({ "totalBytes": writer.totalBytes, "contentType": "application/pdf" }),
                        Vec::new(),
                    ));
                }
                let (mime, bytes) = excel.exportAs(&targetFormat)?;
                writer
                    .write_all(&bytes)
                    .map_err(|_| DocError::bad("导出电子表格失败"))?;
                writer.finishRemaining()?;
                if writer.cancelled {
                    return Err(DocError::cancelled());
                }
                return Ok((
                    json!({ "totalBytes": writer.totalBytes, "contentType": mime }),
                    Vec::new(),
                ));
            }
            #[cfg(feature = "ppt")]
            if let Some(ppt) = doc.pptSession.as_mut() {
                let (mime, bytes) = ppt.export(&targetFormat)?;
                writer
                    .write_all(&bytes)
                    .map_err(|_| DocError::bad("导出 PPT 演示文稿失败"))?;
                writer.finishRemaining()?;
                if writer.cancelled {
                    return Err(DocError::cancelled());
                }
                return Ok((
                    json!({ "totalBytes": writer.totalBytes, "contentType": mime }),
                    Vec::new(),
                ));
            }
            #[cfg(feature = "pdf")]
            if let Some(pdf) = doc.pdfSession.as_ref() {
                let normalizedTarget = targetFormat
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                if normalizedTarget == "pdf" {
                    let bytes = if pdf.needsFullRewrite() {
                        pdf.exportUnencryptedRewrite()?
                    } else {
                        (*pdf.workingPdfBytes()).clone()
                    };
                    writer
                        .write_all(&bytes)
                        .map_err(|_| DocError::bad("导出 PDF 文档失败"))?;
                    writer.finishRemaining()?;
                    if writer.cancelled {
                        return Err(DocError::cancelled());
                    }
                    return Ok((
                        json!({ "totalBytes": writer.totalBytes, "contentType": "application/pdf" }),
                        Vec::new(),
                    ));
                }
            }
            let _ = (&doc, &targetFormat, &mut writer);
            Err(DocError::new(
                400,
                "UNSUPPORTED",
                format!("当前文档会话暂不支持导出为 {targetFormat}"),
            ))
        }
        WorkerRequest::PdfTransform { reqId, spec } => {
            #[allow(unused_mut)]
            let mut writer = StdoutChunkWriter {
                reqId,
                stdout: Arc::clone(stdout),
                cancelledReqId: Arc::clone(cancelledReqId),
                buf: Vec::with_capacity(serializeChunkBytes),
                seq: 0,
                totalBytes: 0,
                cancelled: false,
            };
            #[cfg(feature = "pdf")]
            {
                let outBytes = match spec {
                    WorkerPdfTransformSpec::ExtractFromSession { pages } => {
                        let doc = state
                            .as_ref()
                            .ok_or_else(|| DocError::notFound("文档会话尚未打开"))?;
                        let pdf = doc.pdfSession.as_ref().ok_or_else(|| {
                            DocError::new(400, "UNSUPPORTED", "当前会话不是 PDF 文档")
                        })?;
                        let working = pdf.workingPdfBytes();
                        crate::pdf::extractPagesToNewPdf(&working, pdf.password(), &pages)?
                    }
                    WorkerPdfTransformSpec::ExtractFromFile {
                        filePath,
                        password,
                        pages,
                    } => {
                        let srcBytes =
                            readFileBoundedForTransform(Path::new(&filePath), maxTransformFileBytes)?;
                        let res = crate::pdf::extractPagesToNewPdf(
                            &srcBytes,
                            password.as_deref().unwrap_or(""),
                            &pages,
                        )?;
                        drop(srcBytes);
                        res
                    }
                    WorkerPdfTransformSpec::MergeFiles { sources } => {
                        if sources.len() < 2 || sources.len() > 64 {
                            return Err(DocError::bad("合并源 PDF 数量须在 2–64 之间"));
                        }
                        struct LoadedMergeSource {
                            bytes: Vec<u8>,
                            password: Option<String>,
                            pages: Option<Vec<u32>>,
                        }
                        let mut loaded: Vec<LoadedMergeSource> = Vec::with_capacity(sources.len());
                        let mut totalBytes = 0usize;
                        for src in sources {
                            let bytes = readFileBoundedForTransform(
                                Path::new(&src.filePath),
                                maxTransformFileBytes,
                            )?;
                            totalBytes = totalBytes.saturating_add(bytes.len());
                            if totalBytes > maxTransformTotalBytes {
                                return Err(DocError::tooLarge(format!(
                                    "合并源 PDF 总大小超过 {} MiB 上限",
                                    maxTransformTotalBytes / (1024 * 1024)
                                )));
                            }
                            loaded.push(LoadedMergeSource {
                                bytes,
                                password: src.password,
                                pages: src.pages,
                            });
                        }
                        let refs: Vec<crate::pdf::MergePdfSource<'_>> = loaded
                            .iter()
                            .map(|item| crate::pdf::MergePdfSource {
                                bytes: item.bytes.as_slice(),
                                password: item.password.as_deref(),
                                pages: item.pages.as_deref(),
                            })
                            .collect();
                        let res = crate::pdf::mergePdfDocuments(&refs)?;
                        drop(loaded);
                        res
                    }
                };
                writer
                    .write_all(&outBytes)
                    .map_err(|_| DocError::bad("流式输出转换后的 PDF 失败"))?;
                drop(outBytes);
                writer.finishRemaining()?;
                if writer.cancelled {
                    return Err(DocError::cancelled());
                }
                Ok((
                    json!({ "totalBytes": writer.totalBytes, "contentType": "application/pdf" }),
                    Vec::new(),
                ))
            }
            #[cfg(not(feature = "pdf"))]
            {
                let _ = (&state, &spec, &mut writer);
                Err(DocError::new(
                    400,
                    "UNSUPPORTED",
                    "当前构建未启用原生 PDF 引擎",
                ))
            }
        }
        WorkerRequest::Cancel { .. } => Ok((json!({ "cancelled": true }), Vec::new())),
        WorkerRequest::Shutdown { .. } => Ok((json!({ "shutdown": true }), Vec::new())),
    }
}

#[cfg(feature = "pdf")]
fn readFileBoundedForTransform(path: &Path, maxBytes: usize) -> Result<Vec<u8>, DocError> {
    let mut file = File::open(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            DocError::notFound("源 PDF 文件不存在")
        } else {
            DocError::forbidden(format!("无法读取源 PDF 文件：{e}"))
        }
    })?;
    if let Ok(meta) = file.metadata()
        && meta.len() > maxBytes as u64
    {
        return Err(DocError::tooLarge(format!(
            "源 PDF 文件超过 {} MiB 处理上限",
            maxBytes / (1024 * 1024)
        )));
    }
    let mut buf = Vec::new();
    let mut limited = (&mut file).take((maxBytes as u64).saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|e| DocError::bad(format!("读取源 PDF 文件失败：{e}")))?;
    if buf.len() > maxBytes {
        return Err(DocError::tooLarge(format!(
            "源 PDF 文件超过 {} MiB 处理上限",
            maxBytes / (1024 * 1024)
        )));
    }
    Ok(buf)
}

fn openDocumentState(
    path: &Path,
    opts: WorkerOpenOptions,
) -> Result<(ActiveDocState, WorkerOpenOutput), DocError> {
    let hintName = opts.hintName;
    let forceReadOnly = opts.readOnly;
    let forceReadOnlyReason = opts.readOnlyReason;
    let password = opts.password.unwrap_or_default();
    let fontCachePath = opts.fontCachePath;
    let revision = opts.revision.unwrap_or_else(|| "rev:0".to_owned());
    let meta = std::fs::metadata(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            DocError::notFound("文档不存在或已被移除")
        } else {
            DocError::bad("无法读取文档元数据")
        }
    })?;
    if !meta.is_file() {
        return Err(DocError::bad("目标路径不是普通文件"));
    }
    let sizeBytes = meta.len();
    if sizeBytes == 0 {
        return Err(DocError::bad("文档为空，无法打开"));
    }
    if sizeBytes > maxSessionFileBytes {
        return Err(DocError::tooLarge(format!(
            "文档体积超过 {} MiB 安全上限",
            maxSessionFileBytes / (1024 * 1024)
        )));
    }

    let mut head = [0u8; 4096];
    let headLen = {
        let mut f = File::open(path).map_err(|_| DocError::bad("打开文档文件失败"))?;
        f.read(&mut head)
            .map_err(|_| DocError::bad("读取文档头部失败"))?
    };
    let headSlice = &head[..headLen];

    let nameForExt = hintName
        .as_deref()
        .or_else(|| path.file_name().and_then(|s| s.to_str()))
        .unwrap_or("");
    let ext = Path::new(nameForExt)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let docFmt = DocFormat::fromExtension(&ext);
    let isOle = headSlice.starts_with(&oleMagic);
    let isZipMagic =
        headSlice.starts_with(b"PK\x03\x04") || headSlice.starts_with(b"PK\x05\x06");
    let isPdfMagic = headSlice.starts_with(b"%PDF-");

    let (formatTag, kind) = classifyFormat(&ext, docFmt, isPdfMagic);

    // 1. OLE2 / CFBF（含加密 OOXML 外壳与旧版 doc / xls / ppt）
    if isOle {
        let file = File::open(path).map_err(|_| DocError::bad("打开文档失败"))?;
        let cfbf = inspectCfbf(file)?;
        if cfbf.isEncryptedOoxml {
            return Err(DocError::encrypted("文档已加密，请先解除密码保护后重试"));
        }
        let reason = forceReadOnlyReason
            .or_else(|| Some("旧版二进制 Office 格式仅支持只读查看，请先转换为新版格式".to_owned()));
        #[cfg(feature = "word")]
        let (wordSession, mut canSearch, mut canExport, blockers) = if kind == "word" {
            match crate::word::WordSession::openFromPath(path, &formatTag) {
                Ok(ws) => {
                    let b = ws.ir.roundtripBlockers.clone();
                    #[allow(unused_mut)]
                    let mut exports = vec!["docx".to_owned(), "md".to_owned()];
                    #[cfg(feature = "pdf")]
                    exports.push("pdf".to_owned());
                    (Some(ws), true, exports, b)
                }
                Err(_) => (None, false, Vec::new(), Vec::new()),
            }
        } else {
            (None, false, Vec::new(), Vec::new())
        };
        #[cfg(not(feature = "word"))]
        let (mut canSearch, mut canExport, blockers) = (false, Vec::new(), Vec::new());

        #[cfg(feature = "excel")]
        let excelSession = if kind == "excel" {
            match crate::excel::WorkbookSession::openFromPath(path, &formatTag, hintName.as_deref())
            {
                Ok(es) => {
                    canSearch = true;
                    canExport = vec!["xlsx".to_owned(), "csv".to_owned(), "tsv".to_owned()];
                    #[cfg(feature = "pdf")]
                    canExport.push("pdf".to_owned());
                    Some(es)
                }
                Err(_) => None,
            }
        } else {
            None
        };
        #[cfg(not(feature = "excel"))]
        let _ = (&mut canSearch, &mut canExport);

        #[cfg(feature = "ppt")]
        let (pptSession, olePageCount) = if kind == "ppt" {
            match crate::ppt::PptSession::open(
                path,
                &formatTag,
                true,
                reason.clone(),
                fontCachePath.as_deref().map(Path::new),
            ) {
                Ok(ps) => {
                    canSearch = true;
                    canExport = ps.canExportFormats();
                    let count = Some(ps.slideCount());
                    (Some(ps), count)
                }
                Err(_) => (None, None),
            }
        } else {
            (None, None)
        };
        #[cfg(not(feature = "ppt"))]
        let olePageCount: Option<u32> = None;

        let state = ActiveDocState {
            filePath: path.to_path_buf(),
            hintName,
            formatTag: formatTag.clone(),
            kind: kind.clone(),
            readOnly: true,
            readOnlyReason: reason.clone(),
            package: None,
            contentTypes: None,
            plan: PatchPlan::default(),
            docProps: DocProps::default(),
            roundtripBlockers: blockers.clone(),
            sizeBytes,
            #[cfg(feature = "pdf")]
            pdfSession: None,
            #[cfg(feature = "word")]
            wordSession,
            #[cfg(feature = "excel")]
            excelSession,
            #[cfg(feature = "ppt")]
            pptSession,
            fontCachePath: fontCachePath.as_deref().map(PathBuf::from),
        };
        let out = WorkerOpenOutput {
            format: formatTag,
            kind,
            sizeBytes,
            tileSize: defaultTileSize,
            canPreview: true,
            canEditInPlace: false,
            canExport,
            canSearch,
            readOnlyReason: reason,
            roundtripBlockers: blockers,
            partCount: cfbf.rootStreams.len(),
            pageCount: olePageCount,
            encrypted: false,
            docProps: DocProps::default(),
            heapBytes: currentWorkerHeapBytes() as u64,
        };
        return Ok((state, out));
    }

    // 2. ZIP / OOXML / ODF / EPUB 容器
    let expectsZip = isZipMagic
        || matches!(
            ext.as_str(),
            "docx"
                | "docm"
                | "dotx"
                | "xlsx"
                | "xlsm"
                | "xltx"
                | "xlsb"
                | "pptx"
                | "pptm"
                | "ppsx"
                | "ppsm"
                | "potx"
                | "odt"
                | "ods"
                | "odp"
                | "epub"
        );
    if expectsZip {
        let file = File::open(path).map_err(|_| DocError::bad("打开文档容器失败"))?;
        let mut pkg = ZipPackage::open(file)?;

        let contentTypes = if let Some(ctXml) = pkg.readEntry("[Content_Types].xml")? {
            Some(ContentTypes::parse(&ctXml)?)
        } else {
            None
        };
        if let Some(rootRels) = pkg.readEntry("_rels/.rels")? {
            validateSafeXml(&rootRels)?;
        }

        let isEditableOoxml = matches!(
            ext.as_str(),
            "docx" | "docm" | "dotx" | "xlsx" | "xlsm" | "xltx" | "pptx" | "pptm" | "ppsx" | "ppsm" | "potx"
        );
        #[allow(unused_mut)]
        let mut docProps = if isEditableOoxml
            || matches!(ext.as_str(), "pptm" | "ppsx" | "ppsm")
        {
            readDocProps(&mut pkg)?
        } else {
            DocProps::default()
        };

        let partCount = pkg.entries().len();
        #[cfg(feature = "word")]
        let (wordSession, wordBlockers, mut zipCanSearch, mut zipCanExport) =
            if matches!(ext.as_str(), "docx" | "docm" | "dotx" | "odt") || kind == "word" {
                let ws = crate::word::WordSession::openFromPath(path, &formatTag)?;
                let b = ws.ir.roundtripBlockers.clone();
                #[allow(unused_mut)]
                let mut exports = vec!["docx".to_owned(), "md".to_owned(), "rtf".to_owned()];
                #[cfg(feature = "pdf")]
                exports.push("pdf".to_owned());
                (Some(ws), b, true, exports)
            } else {
                (None, Vec::new(), false, Vec::new())
            };
        #[cfg(not(feature = "word"))]
        let (wordBlockers, mut zipCanSearch, mut zipCanExport) = (Vec::new(), false, Vec::new());

        #[cfg(feature = "excel")]
        let (excelSession, excelReadOnly, excelReadOnlyReason) =
            if matches!(ext.as_str(), "xlsx" | "xlsm" | "xltx" | "xlsb" | "ods") || kind == "excel"
            {
                let es = crate::excel::WorkbookSession::openFromPath(
                    path,
                    &formatTag,
                    hintName.as_deref(),
                )?;
                let ro = es.isReadOnlyFormat();
                let roReason = es.readOnlyReason();
                zipCanSearch = true;
                zipCanExport = vec!["xlsx".to_owned(), "csv".to_owned(), "tsv".to_owned()];
                #[cfg(feature = "pdf")]
                zipCanExport.push("pdf".to_owned());
                (Some(es), ro, roReason)
            } else {
                (None, false, None)
            };
        #[cfg(not(feature = "excel"))]
        let (excelReadOnly, excelReadOnlyReason): (bool, Option<String>) = {
            let _ = (&mut zipCanSearch, &mut zipCanExport);
            (false, None)
        };

        #[cfg(feature = "ppt")]
        let (pptSession, pptReadOnly, pptReadOnlyReason, zipPageCount) =
            if matches!(ext.as_str(), "pptx" | "pptm" | "ppsx" | "ppsm" | "potx" | "odp")
                || kind == "ppt"
            {
                let ps = crate::ppt::PptSession::open(
                    path,
                    &formatTag,
                    forceReadOnly,
                    forceReadOnlyReason.clone(),
                    fontCachePath.as_deref().map(Path::new),
                )?;
                let ro = !ps.canEditInPlace();
                let roReason = ps.readOnlyReason();
                let count = Some(ps.slideCount());
                docProps.slides = count;
                zipCanSearch = true;
                zipCanExport = ps.canExportFormats();
                (Some(ps), ro, roReason, count)
            } else {
                (None, false, None, None)
            };
        #[cfg(not(feature = "ppt"))]
        let (pptReadOnly, pptReadOnlyReason, zipPageCount): (bool, Option<String>, Option<u32>) =
            (false, None, None);

        let (readOnly, readOnlyReason) = if forceReadOnly {
            (true, forceReadOnlyReason)
        } else if excelReadOnly {
            (true, excelReadOnlyReason)
        } else if pptReadOnly {
            (true, pptReadOnlyReason)
        } else if !isEditableOoxml {
            (
                true,
                Some("当前容器格式在现阶段仅支持只读查看或另存为新版格式".to_owned()),
            )
        } else {
            (false, pptReadOnlyReason)
        };

        let state = ActiveDocState {
            filePath: path.to_path_buf(),
            hintName,
            formatTag: formatTag.clone(),
            kind: kind.clone(),
            readOnly,
            readOnlyReason: readOnlyReason.clone(),
            package: Some(pkg),
            contentTypes,
            plan: PatchPlan::default(),
            docProps: docProps.clone(),
            roundtripBlockers: wordBlockers.clone(),
            sizeBytes,
            #[cfg(feature = "pdf")]
            pdfSession: None,
            #[cfg(feature = "word")]
            wordSession,
            #[cfg(feature = "excel")]
            excelSession,
            #[cfg(feature = "ppt")]
            pptSession,
            fontCachePath: fontCachePath.as_deref().map(PathBuf::from),
        };
        let out = WorkerOpenOutput {
            format: formatTag,
            kind,
            sizeBytes,
            tileSize: defaultTileSize,
            canPreview: true,
            canEditInPlace: !readOnly,
            canExport: zipCanExport,
            canSearch: zipCanSearch,
            readOnlyReason,
            roundtripBlockers: wordBlockers,
            partCount,
            pageCount: zipPageCount,
            encrypted: false,
            docProps,
            heapBytes: currentWorkerHeapBytes() as u64,
        };
        return Ok((state, out));
    }

    // 3. PDF
    if isPdfMagic || matches!(docFmt, Some(DocFormat::Pdf)) {
        if !isPdfMagic {
            return Err(DocError::new(
                400,
                "MALFORMED",
                "PDF 文件头无效，文档内容可能已损坏",
            ));
        }
        #[cfg(feature = "pdf")]
        {
            let readOnlyReason = if forceReadOnly {
                forceReadOnlyReason
            } else {
                None
            };
            let rawBytes = std::fs::read(path).map_err(|_| DocError::bad("读取 PDF 文件失败"))?;
            let fontCache = fontCachePath.as_deref().map(Path::new);
            let pdfSession = crate::pdf::PdfSession::openBytes(
                Arc::new(rawBytes),
                &password,
                revision,
                defaultTileSize,
                fontCache,
            )?;
            let pageCount = pdfSession.pageCount();
            let encrypted = pdfSession.isEncrypted();
            let info = pdfSession.docInfo();
            let docProps = DocProps {
                title: info.title,
                creator: info.author,
                subject: info.subject,
                keywords: info.keywords,
                description: None,
                lastModifiedBy: None,
                created: None,
                modified: None,
                application: info.producer.or(info.creator),
                company: None,
                pages: Some(pageCount),
                words: None,
                slides: None,
            };
            let state = ActiveDocState {
                filePath: path.to_path_buf(),
                hintName,
                formatTag: "pdf".to_owned(),
                kind: "pdf".to_owned(),
                readOnly: forceReadOnly,
                readOnlyReason: readOnlyReason.clone(),
                package: None,
                contentTypes: None,
                plan: PatchPlan::default(),
                docProps: docProps.clone(),
                roundtripBlockers: Vec::new(),
                sizeBytes,
                pdfSession: Some(pdfSession),
                #[cfg(feature = "word")]
                wordSession: None,
                #[cfg(feature = "excel")]
                excelSession: None,
                #[cfg(feature = "ppt")]
                pptSession: None,
                fontCachePath: fontCachePath.as_deref().map(PathBuf::from),
            };
            let out = WorkerOpenOutput {
                format: "pdf".to_owned(),
                kind: "pdf".to_owned(),
                sizeBytes,
                tileSize: defaultTileSize,
                canPreview: true,
                canEditInPlace: !forceReadOnly,
                canExport: vec!["pdf".to_owned()],
                canSearch: true,
                readOnlyReason,
                roundtripBlockers: Vec::new(),
                partCount: 0,
                pageCount: Some(pageCount),
                encrypted,
                docProps,
                heapBytes: currentWorkerHeapBytes() as u64,
            };
            return Ok((state, out));
        }
        #[cfg(not(feature = "pdf"))]
        {
            let _ = (&password, &fontCachePath, &revision);
            let reason = forceReadOnlyReason
                .or_else(|| Some("当前构建未启用原生 PDF 引擎".to_owned()));
            let state = ActiveDocState {
                filePath: path.to_path_buf(),
                hintName,
                formatTag: "pdf".to_owned(),
                kind: "pdf".to_owned(),
                readOnly: true,
                readOnlyReason: reason.clone(),
                package: None,
                contentTypes: None,
                plan: PatchPlan::default(),
                docProps: DocProps::default(),
                roundtripBlockers: Vec::new(),
                sizeBytes,
                #[cfg(feature = "word")]
                wordSession: None,
                #[cfg(feature = "excel")]
                excelSession: None,
                #[cfg(feature = "ppt")]
                pptSession: None,
                fontCachePath: fontCachePath.as_deref().map(PathBuf::from),
            };
            let out = WorkerOpenOutput {
                format: "pdf".to_owned(),
                kind: "pdf".to_owned(),
                sizeBytes,
                tileSize: defaultTileSize,
                canPreview: false,
                canEditInPlace: false,
                canExport: Vec::new(),
                canSearch: false,
                readOnlyReason: reason,
                roundtripBlockers: Vec::new(),
                partCount: 0,
                pageCount: None,
                encrypted: false,
                docProps: DocProps::default(),
                heapBytes: currentWorkerHeapBytes() as u64,
            };
            return Ok((state, out));
        }
    }

    // 4. 其它纯文本类表格/富文本格式（csv / rtf / 非 OLE 伪装 .doc）
    if matches!(docFmt, Some(DocFormat::Csv | DocFormat::Rtf | DocFormat::Doc)) {
        #[cfg(feature = "word")]
        if matches!(docFmt, Some(DocFormat::Rtf | DocFormat::Doc)) {
            let ws = crate::word::WordSession::openFromPath(path, &formatTag)?;
            let isRo = forceReadOnly || ws.isReadOnlyFormat();
            let reason = if forceReadOnly {
                forceReadOnlyReason
            } else if ws.isReadOnlyFormat() {
                Some("旧版 .doc（二进制或 HTML 伪装）仅支持只读预览，请另存为 .docx 后编辑".to_owned())
            } else {
                None
            };
            let blockers = ws.ir.roundtripBlockers.clone();
            let state = ActiveDocState {
                filePath: path.to_path_buf(),
                hintName,
                formatTag: formatTag.clone(),
                kind: "word".to_owned(),
                readOnly: isRo,
                readOnlyReason: reason.clone(),
                package: None,
                contentTypes: None,
                plan: PatchPlan::default(),
                docProps: DocProps::default(),
                roundtripBlockers: blockers.clone(),
                sizeBytes,
                #[cfg(feature = "pdf")]
                pdfSession: None,
                #[cfg(feature = "word")]
                wordSession: Some(ws),
                #[cfg(feature = "excel")]
                excelSession: None,
                #[cfg(feature = "ppt")]
                pptSession: None,
                fontCachePath: fontCachePath.as_deref().map(PathBuf::from),
            };
            #[allow(unused_mut)]
            let mut wordExports = vec!["docx".to_owned(), "md".to_owned(), "rtf".to_owned()];
            #[cfg(feature = "pdf")]
            wordExports.push("pdf".to_owned());
            let out = WorkerOpenOutput {
                format: formatTag,
                kind: "word".to_owned(),
                sizeBytes,
                tileSize: defaultTileSize,
                canPreview: true,
                canEditInPlace: !isRo,
                canExport: wordExports,
                canSearch: true,
                readOnlyReason: reason,
                roundtripBlockers: blockers,
                partCount: 0,
                pageCount: None,
                encrypted: false,
                docProps: DocProps::default(),
                heapBytes: currentWorkerHeapBytes() as u64,
            };
            return Ok((state, out));
        }

        #[cfg(feature = "excel")]
        if matches!(docFmt, Some(DocFormat::Csv)) || matches!(ext.as_str(), "csv" | "tsv") {
            let es = crate::excel::WorkbookSession::openFromPath(
                path,
                &formatTag,
                hintName.as_deref(),
            )?;
            let state = ActiveDocState {
                filePath: path.to_path_buf(),
                hintName,
                formatTag: formatTag.clone(),
                kind: "excel".to_owned(),
                readOnly: forceReadOnly,
                readOnlyReason: if forceReadOnly { forceReadOnlyReason.clone() } else { None },
                package: None,
                contentTypes: None,
                plan: PatchPlan::default(),
                docProps: DocProps::default(),
                roundtripBlockers: Vec::new(),
                sizeBytes,
                #[cfg(feature = "pdf")]
                pdfSession: None,
                #[cfg(feature = "word")]
                wordSession: None,
                excelSession: Some(es),
                #[cfg(feature = "ppt")]
                pptSession: None,
                fontCachePath: fontCachePath.as_deref().map(PathBuf::from),
            };
            #[allow(unused_mut)]
            let mut csvExports = vec!["xlsx".to_owned(), "csv".to_owned(), "tsv".to_owned()];
            #[cfg(feature = "pdf")]
            csvExports.push("pdf".to_owned());
            let out = WorkerOpenOutput {
                format: formatTag,
                kind: "excel".to_owned(),
                sizeBytes,
                tileSize: defaultTileSize,
                canPreview: true,
                canEditInPlace: !forceReadOnly,
                canExport: csvExports,
                canSearch: true,
                readOnlyReason: if forceReadOnly { forceReadOnlyReason } else { None },
                roundtripBlockers: Vec::new(),
                partCount: 0,
                pageCount: None,
                encrypted: false,
                docProps: DocProps::default(),
                heapBytes: currentWorkerHeapBytes() as u64,
            };
            return Ok((state, out));
        }

        let reason = forceReadOnlyReason.or_else(|| Some("当前格式仅支持只读查看".to_owned()));
        let state = ActiveDocState {
            filePath: path.to_path_buf(),
            hintName,
            formatTag: formatTag.clone(),
            kind: kind.clone(),
            readOnly: true,
            readOnlyReason: reason.clone(),
            package: None,
            contentTypes: None,
            plan: PatchPlan::default(),
            docProps: DocProps::default(),
            roundtripBlockers: Vec::new(),
            sizeBytes,
            #[cfg(feature = "pdf")]
            pdfSession: None,
            #[cfg(feature = "word")]
            wordSession: None,
            #[cfg(feature = "excel")]
            excelSession: None,
            #[cfg(feature = "ppt")]
            pptSession: None,
            fontCachePath: fontCachePath.as_deref().map(PathBuf::from),
        };
        let out = WorkerOpenOutput {
            format: formatTag,
            kind,
            sizeBytes,
            tileSize: defaultTileSize,
            canPreview: true,
            canEditInPlace: false,
            canExport: Vec::new(),
            canSearch: false,
            readOnlyReason: reason,
            roundtripBlockers: Vec::new(),
            partCount: 0,
            pageCount: None,
            encrypted: false,
            docProps: DocProps::default(),
            heapBytes: currentWorkerHeapBytes() as u64,
        };
        return Ok((state, out));
    }

    Err(DocError::new(
        400,
        "UNSUPPORTED",
        "不支持在文档会话中打开该文件格式",
    ))
}

fn classifyFormat(ext: &str, fmt: Option<DocFormat>, isPdfMagic: bool) -> (String, String) {
    if isPdfMagic {
        return ("pdf".to_owned(), "pdf".to_owned());
    }
    let formatTag = if !ext.is_empty() {
        ext.to_owned()
    } else {
        match fmt {
            Some(DocFormat::Docx) => "docx".to_owned(),
            Some(DocFormat::Doc) => "doc".to_owned(),
            Some(DocFormat::Excel) => "xlsx".to_owned(),
            Some(DocFormat::Pptx) => "pptx".to_owned(),
            Some(DocFormat::Ppt) => "ppt".to_owned(),
            Some(DocFormat::Pdf) => "pdf".to_owned(),
            Some(DocFormat::Odt) => "odt".to_owned(),
            Some(DocFormat::Ods) => "ods".to_owned(),
            Some(DocFormat::Odp) => "odp".to_owned(),
            Some(DocFormat::Rtf) => "rtf".to_owned(),
            Some(DocFormat::Epub) => "epub".to_owned(),
            Some(DocFormat::Csv) => "csv".to_owned(),
            None => "unknown".to_owned(),
        }
    };
    let kind = match fmt {
        Some(DocFormat::Doc | DocFormat::Docx | DocFormat::Odt | DocFormat::Rtf) => "word",
        Some(DocFormat::Excel | DocFormat::Ods | DocFormat::Csv) => "excel",
        Some(DocFormat::Ppt | DocFormat::Pptx | DocFormat::Odp) => "ppt",
        Some(DocFormat::Pdf) => "pdf",
        _ => "other",
    };
    (formatTag, kind.to_owned())
}

fn rebindDocumentSource(
    doc: &mut ActiveDocState,
    newPath: &Path,
    resetPlan: bool,
    replayOps: &[WorkerReplayOp],
) -> Result<(), DocError> {
    if doc.package.is_some() {
        let file = File::open(newPath).map_err(|_| DocError::bad("打开文档快照失败"))?;
        let mut pkg = ZipPackage::open(file)?;
        let contentTypes = if let Some(ctXml) = pkg.readEntry("[Content_Types].xml")? {
            Some(ContentTypes::parse(&ctXml)?)
        } else {
            None
        };
        let props = readDocProps(&mut pkg)?;
        doc.package = Some(pkg);
        doc.contentTypes = contentTypes;
        if resetPlan {
            doc.plan = PatchPlan::default();
            doc.docProps = props;
        }
    }
    doc.filePath = newPath.to_path_buf();
    if let Ok(meta) = std::fs::metadata(newPath) {
        doc.sizeBytes = meta.len();
    }
    #[cfg(feature = "pdf")]
    if resetPlan && let Some(pdf) = doc.pdfSession.as_mut() {
        let raw = std::fs::read(newPath).map_err(|_| DocError::bad("读取 PDF 快照失败"))?;
        let newRev = format!("sha256:{}", sha256HexBytes(&raw));
        pdf.commitSavedState(Arc::new(raw), newRev)?;
        syncPdfDocProps(doc);
    }
    #[cfg(feature = "word")]
    if resetPlan && doc.wordSession.is_some() {
        doc.wordSession = Some(crate::word::WordSession::openFromPath(
            newPath,
            &doc.formatTag,
        )?);
    }
    #[cfg(feature = "excel")]
    if resetPlan && doc.excelSession.is_some() {
        doc.excelSession = Some(crate::excel::WorkbookSession::openFromPath(
            newPath,
            &doc.formatTag,
            doc.hintName.as_deref(),
        )?);
    }
    #[cfg(feature = "ppt")]
    if let Some(ppt) = doc.pptSession.as_mut() {
        if resetPlan {
            doc.pptSession = Some(crate::ppt::PptSession::open(
                newPath,
                &doc.formatTag,
                doc.readOnly,
                doc.readOnlyReason.clone(),
                doc.fontCachePath.as_deref(),
            )?);
        } else {
            ppt.rebindSource(newPath)?;
        }
    }
    if !replayOps.is_empty() {
        let _ = applyWorkerOps(doc, replayOps)?;
    }
    Ok(())
}

fn applyWorkerOps(doc: &mut ActiveDocState, ops: &[WorkerReplayOp]) -> Result<Vec<String>, DocError> {
    #[cfg(feature = "pdf")]
    if let Some(pdf) = doc.pdfSession.as_mut() {
        let committed = toCommittedPdfOps(ops)?;
        let affected = pdf.applyOps(&committed)?;
        syncPdfDocProps(doc);
        return Ok(affected);
    }
    let mut affected = Vec::new();
    for op in ops {
        match op {
            WorkerReplayOp::SetDocProps(patch) => {
                #[cfg(feature = "ppt")]
                if let Some(ppt) = doc.pptSession.as_mut() {
                    use crate::session::DocSession as _;
                    let changed = ppt.applyOps(&[crate::session::CommittedOp::SetDocProps(
                        patch.clone(),
                    )])?;
                    doc.docProps = ppt.docProps();
                    for item in changed {
                        if !affected.contains(&item) {
                            affected.push(item);
                        }
                    }
                    continue;
                }
                let pkg = doc.package.as_mut().ok_or_else(|| {
                    DocError::new(400, "UNSUPPORTED", "当前文档格式不支持编辑文档属性")
                })?;
                let updated = applyDocPropsPatchToPlan(pkg, patch, &mut doc.plan)?;
                doc.docProps = updated;
                if !affected.iter().any(|s| s == "docProps") {
                    affected.push("docProps".to_owned());
                }
            }
            WorkerReplayOp::Custom(val) => {
                let opName = val.get("op").and_then(Value::as_str).unwrap_or("");
                #[cfg(feature = "word")]
                if opName.starts_with("word.") {
                    let word = doc.wordSession.as_mut().ok_or_else(|| {
                        DocError::new(400, "UNSUPPORTED", "当前会话不是 Word 文档")
                    })?;
                    let wordOp: crate::word::ir::WordOp = serde_json::from_value(val.clone())
                        .map_err(|e| DocError::bad(format!("无效的 Word 编辑操作：{e}")))?;
                    let changed = word.applyOp(&wordOp)?;
                    for item in changed {
                        if !affected.contains(&item) {
                            affected.push(item);
                        }
                    }
                    continue;
                }
                #[cfg(feature = "excel")]
                if opName.starts_with("excel.") {
                    let excel = doc.excelSession.as_mut().ok_or_else(|| {
                        DocError::new(400, "UNSUPPORTED", "当前会话不是电子表格文档")
                    })?;
                    let excelOp: crate::excel::ExcelOp = serde_json::from_value(val.clone())
                        .map_err(|e| DocError::bad(format!("无效的电子表格操作：{e}")))?;
                    let changed = excel.applyOp(&excelOp)?;
                    for item in changed {
                        if !affected.contains(&item) {
                            affected.push(item);
                        }
                    }
                    continue;
                }
                #[cfg(feature = "ppt")]
                if opName.starts_with("ppt.") {
                    let ppt = doc.pptSession.as_mut().ok_or_else(|| {
                        DocError::new(400, "UNSUPPORTED", "当前会话不是 PPT 演示文稿")
                    })?;
                    let changed = ppt.applyPptOp(val)?;
                    doc.docProps = ppt.docProps();
                    for item in changed {
                        if !affected.contains(&item) {
                            affected.push(item);
                        }
                    }
                    continue;
                }
                let _ = opName;
                return Err(DocError::new(
                    400,
                    "UNSUPPORTED",
                    format!("当前文档会话不支持操作：{opName}"),
                ));
            }
        }
    }
    Ok(affected)
}

#[cfg(feature = "pdf")]
fn toCommittedPdfOps(ops: &[WorkerReplayOp]) -> Result<Vec<crate::session::CommittedOp>, DocError> {
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        match op {
            WorkerReplayOp::SetDocProps(patch) => {
                out.push(crate::session::CommittedOp::SetDocProps(patch.clone()));
            }
            WorkerReplayOp::Custom(val) => {
                let opName = val.get("op").and_then(Value::as_str).unwrap_or("");
                if !opName.starts_with("pdf.") {
                    return Err(DocError::new(
                        400,
                        "UNSUPPORTED",
                        format!("PDF 文档会话不支持操作：{opName}"),
                    ));
                }
                out.push(crate::session::CommittedOp::Custom(val.clone()));
            }
        }
    }
    Ok(out)
}

#[cfg(feature = "pdf")]
fn syncPdfDocProps(doc: &mut ActiveDocState) {
    if let Some(ref pdf) = doc.pdfSession {
        let info = pdf.docInfo();
        let pageCount = pdf.pageCount();
        doc.docProps = DocProps {
            title: info.title,
            creator: info.author,
            subject: info.subject,
            keywords: info.keywords,
            description: None,
            lastModifiedBy: None,
            created: None,
            modified: None,
            application: info.producer.or(info.creator),
            company: None,
            pages: Some(pageCount),
            words: None,
            slides: None,
        };
    }
}

#[cfg(feature = "pdf")]
fn sha256HexBytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    const hexChars: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for &b in &digest {
        out.push(hexChars[(b >> 4) as usize] as char);
        out.push(hexChars[(b & 0x0f) as usize] as char);
    }
    out
}

fn extractRecalcSummary(doc: &ActiveDocState) -> Option<Value> {
    #[cfg(feature = "excel")]
    if let Some(ref excel) = doc.excelSession {
        return Some(excel.lastRecalcSummary());
    }
    let _ = doc;
    None
}

fn buildReadRangeValue(
    doc: &mut ActiveDocState,
    range: &Value,
    binary: bool,
) -> Result<(Value, Vec<u8>), DocError> {
    #[cfg(feature = "pdf")]
    if let Some(ref mut pdf) = doc.pdfSession {
        return Ok((pdf.readRange(range)?, Vec::new()));
    }
    #[cfg(feature = "word")]
    if let Some(ref word) = doc.wordSession {
        let section = range
            .get("section")
            .or_else(|| range.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("wordBlocks");
        if section != "docProps" && section != "parts" {
            return Ok((word.readRange(range)?, Vec::new()));
        }
    }
    #[cfg(feature = "excel")]
    if let Some(ref mut excel) = doc.excelSession {
        let section = range
            .get("kind")
            .or_else(|| range.get("section"))
            .and_then(Value::as_str)
            .unwrap_or("excelMeta");
        if section != "docProps" && section != "parts" {
            return excel.readRange(range, binary);
        }
    }
    #[cfg(feature = "ppt")]
    if let Some(ref mut ppt) = doc.pptSession {
        let section = range
            .get("section")
            .or_else(|| range.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("meta");
        if section != "docProps" && section != "parts" {
            use crate::session::DocSession as _;
            return Ok((ppt.readRange(range)?, Vec::new()));
        }
    }
    let _ = binary;

    let section = range
        .get("section")
        .or_else(|| range.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("docProps");
    let parts: Vec<Value> = if section == "parts" || section == "summary" {
        doc.package
            .as_ref()
            .map(|pkg| {
                pkg.entries()
                    .iter()
                    .take(256)
                    .map(|e| {
                        json!({
                            "path": e.originalName,
                            "compressedSize": e.compressedSize,
                            "uncompressedSize": e.uncompressedSize,
                            "crc32": e.crc32,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    Ok((
        json!({
            "kind": doc.kind,
            "format": doc.formatTag,
            "section": section,
            "docProps": doc.docProps,
            "partCount": doc.package.as_ref().map_or(0, |p| p.entries().len()),
            "modifiedParts": doc.plan.modifiedCount(),
            "parts": parts,
            "hintName": doc.hintName,
            "roundtripBlockers": doc.roundtripBlockers,
        }),
        Vec::new(),
    ))
}

#[allow(clippy::too_many_arguments)]
fn renderTileFromState(
    doc: &mut ActiveDocState,
    page: u32,
    zoom: f32,
    dpr: u8,
    tileX: u32,
    tileY: u32,
    preview: bool,
    format: Option<&str>,
    cancelFlag: &AtomicBool,
) -> Result<(Value, Vec<u8>), DocError> {
    #[cfg(feature = "pdf")]
    if let Some(ref mut pdf) = doc.pdfSession {
        let fmt = format.and_then(crate::render::TileFormat::parse);
        let tile = pdf.renderTile(page, zoom, dpr, tileX, tileY, preview, fmt, cancelFlag)?;
        return Ok((
            json!({
                "width": tile.width,
                "height": tile.height,
                "contentType": tile.contentType,
                "revision": tile.revision,
            }),
            tile.bytes,
        ));
    }
    #[cfg(feature = "ppt")]
    if let Some(ref mut ppt) = doc.pptSession {
        let (width, height, contentType, revision, bytes) =
            ppt.renderTile(page, zoom, dpr, tileX, tileY, preview, format)?;
        return Ok((
            json!({
                "width": width,
                "height": height,
                "contentType": contentType,
                "revision": revision,
            }),
            bytes,
        ));
    }
    let _ = (doc, page, zoom, dpr, tileX, tileY, preview, format, cancelFlag);
    Err(DocError::new(
        400,
        "UNSUPPORTED",
        "当前文档格式不支持 Tile 渲染",
    ))
}

fn renderPagePngFromState(
    doc: &mut ActiveDocState,
    page: u32,
    dpi: f32,
    maxEdgePx: u32,
    cancelFlag: &AtomicBool,
) -> Result<(Value, Vec<u8>), DocError> {
    #[cfg(feature = "pdf")]
    if let Some(ref mut pdf) = doc.pdfSession {
        let (width, height, pngBytes) = pdf.renderPagePng(page, dpi, maxEdgePx, cancelFlag)?;
        return Ok((
            json!({
                "width": width,
                "height": height,
                "contentType": "image/png",
                "revision": "",
            }),
            pngBytes,
        ));
    }
    #[cfg(feature = "ppt")]
    if let Some(ref mut ppt) = doc.pptSession {
        let (width, height, pngBytes) = ppt.renderPagePng(page, dpi, maxEdgePx)?;
        return Ok((
            json!({
                "width": width,
                "height": height,
                "contentType": "image/png",
                "revision": "",
            }),
            pngBytes,
        ));
    }
    let _ = (doc, page, dpi, maxEdgePx, cancelFlag);
    Err(DocError::new(
        400,
        "UNSUPPORTED",
        "当前文档格式不支持页面光栅图渲染",
    ))
}

fn searchDocumentInState(
    doc: &mut ActiveDocState,
    query: &str,
    regex: bool,
    caseSensitive: bool,
    maxHits: usize,
) -> Result<Value, DocError> {
    #[cfg(feature = "pdf")]
    if let Some(ref mut pdf) = doc.pdfSession {
        let res = pdf.search(&crate::pdf::PdfSearchOptions {
            query: query.to_owned(),
            regex,
            caseSensitive,
            maxHits: if maxHits == 0 { 200 } else { maxHits },
        })?;
        return serde_json::to_value(res).map_err(|_| DocError::bad("序列化搜索结果失败"));
    }
    #[cfg(feature = "word")]
    if let Some(ref word) = doc.wordSession {
        return word.search(query, regex, caseSensitive, if maxHits == 0 { 200 } else { maxHits });
    }
    #[cfg(feature = "excel")]
    if let Some(ref mut excel) = doc.excelSession {
        return excel.search(query, regex, caseSensitive, if maxHits == 0 { 200 } else { maxHits });
    }
    #[cfg(feature = "ppt")]
    if let Some(ref mut ppt) = doc.pptSession {
        let hits = ppt.search(
            query,
            regex,
            caseSensitive,
            if maxHits == 0 { 200 } else { maxHits },
        )?;
        let count = hits.len();
        return Ok(json!({
            "query": query,
            "totalHits": count,
            "hits": hits,
        }));
    }
    let _ = (doc, query, regex, caseSensitive, maxHits);
    Err(DocError::new(
        400,
        "UNSUPPORTED",
        "当前文档格式暂不支持全文检索",
    ))
}

fn inspectDocumentInState(doc: &mut ActiveDocState) -> Value {
    #[cfg(feature = "pdf")]
    if let Some(ref mut pdf) = doc.pdfSession {
        return pdf.inspectSummary();
    }
    #[cfg(feature = "word")]
    if let Some(ref word) = doc.wordSession {
        let mut summary = word.inspectSummary();
        if let Some(obj) = summary.as_object_mut() {
            obj.insert("format".to_owned(), json!(doc.formatTag));
            obj.insert("sizeBytes".to_owned(), json!(doc.sizeBytes));
            obj.insert("docProps".to_owned(), json!(doc.docProps));
        }
        return summary;
    }
    #[cfg(feature = "excel")]
    if let Some(ref mut excel) = doc.excelSession {
        let mut summary = excel.inspectSummary();
        if let Some(obj) = summary.as_object_mut() {
            obj.insert("sizeBytes".to_owned(), json!(doc.sizeBytes));
            obj.insert("docProps".to_owned(), json!(doc.docProps));
        }
        return summary;
    }
    #[cfg(feature = "ppt")]
    if let Some(ref mut ppt) = doc.pptSession
        && let Ok(mut summary) = ppt.inspect()
    {
        if let Some(obj) = summary.as_object_mut() {
            obj.insert("sizeBytes".to_owned(), json!(doc.sizeBytes));
        }
        return summary;
    }
    json!({
        "kind": doc.kind,
        "format": doc.formatTag,
        "sizeBytes": doc.sizeBytes,
        "docProps": doc.docProps,
        "partCount": doc.package.as_ref().map_or(0, |p| p.entries().len()),
        "roundtripBlockers": doc.roundtripBlockers,
    })
}

fn isBlockedAssetExtensionOrDeclared(path: &str, declaredCt: Option<&str>) -> bool {
    let lowerPath = path.to_ascii_lowercase();
    let blockedExt = [
        ".svg", ".svgz", ".html", ".htm", ".xhtml", ".mhtml", ".xml", ".xsl", ".xslt", ".js",
        ".mjs", ".cjs", ".css", ".swf",
    ]
    .iter()
    .any(|ext| lowerPath.ends_with(ext));
    if blockedExt {
        return true;
    }
    if let Some(ct) = declaredCt {
        let lowerCt = ct.to_ascii_lowercase();
        if lowerCt.contains("svg")
            || lowerCt.contains("html")
            || lowerCt.contains("xml")
            || lowerCt.contains("javascript")
            || lowerCt.contains("ecmascript")
        {
            return true;
        }
    }
    false
}

/// 严格白名单推断返回给浏览器的安全媒体 `Content-Type`，绝不直接透传文档内自声明的 `[Content_Types].xml`。
fn safeAssetContentType(path: &str, bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "image/png";
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "image/jpeg";
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return "image/gif";
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return "image/webp";
    }
    if bytes.starts_with(b"BM") {
        return "image/bmp";
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return "image/tiff";
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "emf" => "image/x-emf",
        "wmf" => "image/x-wmf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

fn containsDangerousMarkupPrefix(bytes: &[u8]) -> bool {
    let withoutBom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let prefix: Vec<u8> = withoutBom
        .iter()
        .copied()
        .skip_while(|b| b.is_ascii_whitespace())
        .take(512)
        .collect();
    let lower = String::from_utf8_lossy(&prefix).to_ascii_lowercase();
    if lower.starts_with("<?xml")
        || lower.starts_with("<!doctype")
        || lower.starts_with("<svg")
        || lower.starts_with("<html")
        || lower.starts_with("<head")
        || lower.starts_with("<body")
        || lower.starts_with("<script")
        || lower.starts_with("<iframe")
        || lower.starts_with("<!--")
    {
        return true;
    }
    // 防注释/声明后紧跟 SVG 或 HTML 标记
    ["<svg", "<html", "<script", "<!doctype html", "<!doctype svg", "<iframe"]
        .iter()
        .any(|needle| lower.contains(needle))
}

fn readAssetFromState(
    doc: &mut ActiveDocState,
    assetId: &str,
) -> Result<(String, Vec<u8>), DocError> {
    #[cfg(feature = "word")]
    if let Some(ref word) = doc.wordSession
        && let Some((mime, bytes)) = word.readAsset(assetId)
    {
        return Ok((mime, bytes));
    }
    #[cfg(feature = "ppt")]
    if let Some(ref ppt) = doc.pptSession {
        let normalized = normalizeOpcPartName(assetId)?;
        let declaredCt = doc
            .contentTypes
            .as_ref()
            .and_then(|c| c.contentTypeFor(&normalized));
        if isBlockedAssetExtensionOrDeclared(&normalized, declaredCt) {
            return Err(DocError::forbidden(
                "出于安全限制，不允许直接读取内嵌 SVG、HTML 或脚本类资源",
            ));
        }
        let (_hintMime, bytes) = ppt.readAsset(assetId)?;
        if bytes.len() > maxAssetReadBytes {
            return Err(DocError::tooLarge("文档内嵌资源超过 32 MiB 读取上限"));
        }
        if containsDangerousMarkupPrefix(&bytes) {
            return Err(DocError::forbidden(
                "检测到受限的内嵌标记语言资源（SVG / HTML / XML），已拒绝返回",
            ));
        }
        let contentType = safeAssetContentType(&normalized, &bytes).to_owned();
        return Ok((contentType, bytes));
    }

    let normalized = normalizeOpcPartName(assetId)?;
    let declaredCt = doc
        .contentTypes
        .as_ref()
        .and_then(|c| c.contentTypeFor(&normalized));
    if isBlockedAssetExtensionOrDeclared(&normalized, declaredCt) {
        return Err(DocError::forbidden(
            "出于安全限制，不允许直接读取内嵌 SVG、HTML 或脚本类资源",
        ));
    }
    let pkg = doc
        .package
        .as_mut()
        .ok_or_else(|| DocError::notFound("当前文档不包含可读取的内嵌资源"))?;
    let bytes = pkg
        .readEntryBounded(&normalized, maxAssetReadBytes)?
        .ok_or_else(|| DocError::notFound("指定的文档内嵌资源不存在"))?;
    if containsDangerousMarkupPrefix(&bytes) {
        return Err(DocError::forbidden(
            "检测到受限的内嵌标记语言资源（SVG / HTML / XML），已拒绝返回",
        ));
    }
    let contentType = safeAssetContentType(&normalized, &bytes).to_owned();
    Ok((contentType, bytes))
}

/// 将 `ZipPackage::writePatchedToStream` 产出的字节流按 256 KiB 分块经 stdout 帧发回宿主。
struct StdoutChunkWriter {
    reqId: u64,
    stdout: Arc<Mutex<FrameWriter>>,
    cancelledReqId: Arc<AtomicU64>,
    buf: Vec<u8>,
    seq: u64,
    totalBytes: u64,
    cancelled: bool,
}

impl StdoutChunkWriter {
    fn flushChunk(&mut self) -> io::Result<()> {
        if self.cancelledReqId.load(Ordering::Acquire) == self.reqId {
            self.cancelled = true;
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        if self.buf.is_empty() {
            return Ok(());
        }
        let frame = WorkerFrame::Chunk {
            reqId: self.reqId,
            seq: self.seq,
            heapBytes: currentWorkerHeapBytes() as u64,
        };
        let mut out = self
            .stdout
            .lock()
            .map_err(|_| io::Error::other("stdout lock poisoned"))?;
        writeFrame(&mut *out, &frame, &self.buf)?;
        self.totalBytes += self.buf.len() as u64;
        self.seq += 1;
        self.buf.clear();
        Ok(())
    }

    fn finishRemaining(&mut self) -> Result<(), DocError> {
        self.flushChunk().map_err(|_| {
            if self.cancelled {
                DocError::cancelled()
            } else {
                DocError::bad("发送文档保存流失败")
            }
        })
    }
}

impl Write for StdoutChunkWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.cancelledReqId.load(Ordering::Acquire) == self.reqId {
            self.cancelled = true;
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let mut offset = 0usize;
        while offset < data.len() {
            let room = serializeChunkBytes.saturating_sub(self.buf.len());
            if room == 0 {
                self.flushChunk()?;
                continue;
            }
            let take = room.min(data.len() - offset);
            self.buf.extend_from_slice(&data[offset..offset + take]);
            offset += take;
            if self.buf.len() >= serializeChunkBytes {
                self.flushChunk()?;
            }
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushChunk()
    }
}

// ---------------------------------------------------------------------------
// 宿主侧会话子进程客户端
// ---------------------------------------------------------------------------

#[cfg(all(unix, not(target_os = "ios")))]
struct SessionChild(processGroup::ShellChild);
/// iOS 在进程内的线程运行会话。关闭输入管道后线程做完手上的请求自行结束，结果不再被读取。
#[cfg(target_os = "ios")]
struct SessionChild;

/// 进程内的单向字节通道。系统管道的对端关闭后再写会触发 SIGPIPE，iOS 应用会因此直接退出。
#[cfg(target_os = "ios")]
fn memoryPipe() -> (MemoryReader, MemoryWriter) {
    let (tx, rx) = mpsc::sync_channel(8);
    (MemoryReader { rx, chunk: Vec::new(), offset: 0 }, MemoryWriter(tx))
}

#[cfg(target_os = "ios")]
struct MemoryWriter(mpsc::SyncSender<Vec<u8>>);

#[cfg(target_os = "ios")]
impl Write for MemoryWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if !data.is_empty() {
            self.0
                .send(data.to_vec())
                .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(target_os = "ios")]
struct MemoryReader {
    rx: mpsc::Receiver<Vec<u8>>,
    chunk: Vec<u8>,
    offset: usize,
}

#[cfg(target_os = "ios")]
impl Read for MemoryReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.offset == self.chunk.len() {
            // 写端全部释放即为流结束。
            let Ok(next) = self.rx.recv() else { return Ok(0) };
            self.chunk = next;
            self.offset = 0;
        }
        let count = out.len().min(self.chunk.len() - self.offset);
        out[..count].copy_from_slice(&self.chunk[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}
#[cfg(windows)]
struct SessionChild(std::process::Child, processGroup::Group);
#[cfg(windows)]
impl Drop for SessionChild {
    fn drop(&mut self) {
        let _ = self.1.terminate();
        let _ = self.0.wait();
    }
}

#[cfg(not(target_os = "ios"))]
impl SessionChild {
    fn id(&self) -> u32 {
        #[cfg(unix)]
        {
            self.0.id()
        }
        #[cfg(windows)]
        {
            self.0.id()
        }
    }

    fn finish(self) -> io::Result<std::process::ExitStatus> {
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

enum WorkerIncoming {
    Frame(WorkerFrame, Vec<u8>),
    Closed,
}

/// 单个文档会话对应的常驻隔离工作进程句柄。
pub struct SessionWorkerClient {
    child: Option<SessionChild>,
    stdin: Mutex<FrameWriter>,
    rx: mpsc::Receiver<WorkerIncoming>,
    nextReqId: AtomicU64,
    lastHeapBytes: AtomicU64,
    pid: u32,
}

impl SessionWorkerClient {
    #[cfg(target_os = "ios")]
    pub fn spawn() -> Result<Self, DocError> {
        let (stdinReader, stdinWriter) = memoryPipe();
        let (stdoutReader, stdoutWriter) = memoryPipe();
        std::thread::Builder::new()
            .name("docSession".into())
            // 与主线程默认栈一致，避免解析深层结构时溢出。
            .stack_size(8 * 1024 * 1024)
            .spawn(move || runSessionWorkerLoop(stdinReader, Box::new(stdoutWriter)))
            .map_err(|_| DocError::unavailable())?;
        Ok(Self::attach(SessionChild, 0, Box::new(stdinWriter), stdoutReader))
    }

    #[cfg(not(target_os = "ios"))]
    pub fn spawn() -> Result<Self, DocError> {
        let exe = std::env::current_exe().map_err(|_| DocError::unavailable())?;
        let (stdinReader, stdinWriter) = io::pipe().map_err(|_| DocError::unavailable())?;
        let (stdoutReader, stdoutWriter) = io::pipe().map_err(|_| DocError::unavailable())?;
        let (stderrReader, stderrWriter) = io::pipe().map_err(|_| DocError::unavailable())?;
        coda_core::diagnostics::forwardStderr("docSession", stderrReader);

        let mut command = Command::new(exe);
        #[cfg(target_os = "linux")]
        coda_core::linuxEnv::applyIsolatedWorkerEnv(&mut command);
        #[cfg(not(target_os = "linux"))]
        command.env_clear();
        command
            .arg(docSessionWorkerArg)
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
                    .map(SessionChild)
                    .map_err(|_| DocError::unavailable())?
            }
            #[cfg(windows)]
            {
                processGroup::Group::spawn(&mut command)
                    .map(|(c, g)| SessionChild(c, g))
                    .map_err(|_| DocError::unavailable())?
            }
        };
        drop(command);
        let pid = child.id();
        Ok(Self::attach(child, pid, Box::new(stdinWriter), stdoutReader))
    }

    fn attach(
        child: SessionChild,
        pid: u32,
        stdinWriter: FrameWriter,
        mut stdoutReader: impl Read + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<WorkerIncoming>();
        std::thread::spawn(move || {
            loop {
                match readFrame::<WorkerFrame>(&mut stdoutReader, maxFramePayloadBytes) {
                    Ok(Some((frame, payload))) => {
                        if tx.send(WorkerIncoming::Frame(frame, payload)).is_err() {
                            break;
                        }
                    }
                    Ok(None) | Err(_) => {
                        let _ = tx.send(WorkerIncoming::Closed);
                        break;
                    }
                }
            }
        });

        Self {
            child: Some(child),
            stdin: Mutex::new(stdinWriter),
            rx,
            nextReqId: AtomicU64::new(1),
            lastHeapBytes: AtomicU64::new(0),
            pid,
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn lastHeapBytes(&self) -> u64 {
        self.lastHeapBytes.load(Ordering::Relaxed)
    }

    /// 报告底层会话子进程句柄是否仍存活（取消或流错误导致强杀后返回 `false`）。
    pub fn isAlive(&self) -> bool {
        self.child.is_some()
    }

    fn allocReqId(&self) -> u64 {
        self.nextReqId.fetch_add(1, Ordering::Relaxed)
    }

    fn sendFrame(&self, req: &WorkerRequest, payload: &[u8]) -> Result<(), WorkerCallError> {
        let mut stdin = self.stdin.lock().map_err(|_| WorkerCallError::Crashed {
            oom: false,
            detail: "会话子进程输入通道锁异常".to_owned(),
        })?;
        writeFrame(&mut *stdin, req, payload).map_err(|_| WorkerCallError::Crashed {
            oom: false,
            detail: "文档会话子进程已断开连接".to_owned(),
        })
    }

    fn executeRequest<F>(
        &mut self,
        req: WorkerRequest,
        cancel: Option<&CancellationToken>,
        onChunk: F,
    ) -> Result<(Value, Vec<u8>), WorkerCallError>
    where
        F: FnMut(&[u8]) -> Result<(), DocError>,
    {
        self.executeRequestWithPayload(req, &[], cancel, onChunk)
    }

    fn executeRequestWithPayload<F>(
        &mut self,
        req: WorkerRequest,
        payload: &[u8],
        cancel: Option<&CancellationToken>,
        mut onChunk: F,
    ) -> Result<(Value, Vec<u8>), WorkerCallError>
    where
        F: FnMut(&[u8]) -> Result<(), DocError>,
    {
        let reqId = req.reqId();
        self.sendFrame(&req, payload)?;

        let mut lastActivity = Instant::now();
        loop {
            if cancel.is_some_and(CancellationToken::is_cancelled) {
                let _ = self.sendFrame(&WorkerRequest::Cancel { reqId }, &[]);
                // 取消后立即终结子进程，避免在途写操作导致子进程与宿主 opLog 失步
                self.killNow();
                return Err(WorkerCallError::Doc(DocError::cancelled()));
            }
            if lastActivity.elapsed() >= watchdogTimeout {
                self.killNow();
                return Err(WorkerCallError::Crashed {
                    oom: false,
                    detail: "文档会话子进程超过 30 秒无心跳响应，已强制回收".to_owned(),
                });
            }

            match self.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(WorkerIncoming::Frame(frame, payload)) => match frame {
                    WorkerFrame::Heartbeat {
                        reqId: id,
                        heapBytes,
                    } if id == reqId => {
                        self.lastHeapBytes.store(heapBytes, Ordering::Relaxed);
                        lastActivity = Instant::now();
                    }
                    WorkerFrame::Chunk {
                        reqId: id,
                        heapBytes,
                        ..
                    } if id == reqId => {
                        self.lastHeapBytes.store(heapBytes, Ordering::Relaxed);
                        lastActivity = Instant::now();
                        if let Err(err) = onChunk(&payload) {
                            let _ = self.sendFrame(&WorkerRequest::Cancel { reqId }, &[]);
                            self.killNow();
                            return Err(WorkerCallError::Doc(err));
                        }
                    }
                    WorkerFrame::Ok {
                        reqId: id,
                        data,
                        heapBytes,
                    } if id == reqId => {
                        self.lastHeapBytes.store(heapBytes, Ordering::Relaxed);
                        return Ok((data, payload));
                    }
                    WorkerFrame::Err {
                        reqId: id,
                        error,
                        heapBytes,
                    } if id == reqId => {
                        self.lastHeapBytes.store(heapBytes, Ordering::Relaxed);
                        return Err(WorkerCallError::Doc(error));
                    }
                    _ => {
                        // 忽略迟到的旧请求心跳或帧
                    }
                },
                Ok(WorkerIncoming::Closed) => {
                    let oom = self.reapAndCheckOom();
                    return Err(WorkerCallError::Crashed {
                        oom,
                        detail: if oom {
                            "文档会话子进程超出 512 MiB 堆上限退出".to_owned()
                        } else {
                            "文档会话子进程意外退出".to_owned()
                        },
                    });
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let oom = self.reapAndCheckOom();
                    return Err(WorkerCallError::Crashed {
                        oom,
                        detail: "文档会话子进程输出流中断".to_owned(),
                    });
                }
            }
        }
    }

    pub fn open(
        &mut self,
        filePath: &Path,
        opts: WorkerOpenOptions,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerOpenOutput, WorkerCallError> {
        let reqId = self.allocReqId();
        let (data, _) = self.executeRequest(
            WorkerRequest::Open {
                reqId,
                filePath: filePath.to_string_lossy().into_owned(),
                hintName: opts.hintName,
                readOnly: opts.readOnly,
                readOnlyReason: opts.readOnlyReason,
                password: opts.password,
                fontCachePath: opts.fontCachePath,
                revision: opts.revision,
            },
            cancel,
            |_| Ok(()),
        )?;
        serde_json::from_value(data)
            .map_err(|_| WorkerCallError::Doc(DocError::bad("解析文档打开结果失败")))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn renderTile(
        &mut self,
        page: u32,
        zoom: f32,
        dpr: u8,
        tileX: u32,
        tileY: u32,
        preview: bool,
        format: Option<String>,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerRenderTileOutput, WorkerCallError> {
        let reqId = self.allocReqId();
        let (data, bytes) = self.executeRequest(
            WorkerRequest::RenderTile {
                reqId,
                page,
                zoom,
                dpr,
                tileX,
                tileY,
                preview,
                format,
            },
            cancel,
            |_| Ok(()),
        )?;
        let width = data.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let height = data.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        let contentType = data
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream")
            .to_owned();
        let revision = data
            .get("revision")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        Ok(WorkerRenderTileOutput {
            width,
            height,
            contentType,
            revision,
            bytes,
        })
    }

    pub fn renderPagePng(
        &mut self,
        page: u32,
        dpi: f32,
        maxEdgePx: u32,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerRenderTileOutput, WorkerCallError> {
        let reqId = self.allocReqId();
        let (data, bytes) = self.executeRequest(
            WorkerRequest::RenderPagePng {
                reqId,
                page,
                dpi,
                maxEdgePx,
            },
            cancel,
            |_| Ok(()),
        )?;
        let width = data.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let height = data.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        Ok(WorkerRenderTileOutput {
            width,
            height,
            contentType: "image/png".to_owned(),
            revision: String::new(),
            bytes,
        })
    }

    pub fn search(
        &mut self,
        query: &str,
        regex: bool,
        caseSensitive: bool,
        maxHits: usize,
        cancel: Option<&CancellationToken>,
    ) -> Result<Value, WorkerCallError> {
        let reqId = self.allocReqId();
        let (data, _) = self.executeRequest(
            WorkerRequest::Search {
                reqId,
                query: query.to_owned(),
                regex,
                caseSensitive,
                maxHits,
            },
            cancel,
            |_| Ok(()),
        )?;
        Ok(data)
    }

    pub fn inspect(&mut self, cancel: Option<&CancellationToken>) -> Result<Value, WorkerCallError> {
        let reqId = self.allocReqId();
        let (data, _) = self.executeRequest(WorkerRequest::Inspect { reqId }, cancel, |_| Ok(()))?;
        Ok(data)
    }

    pub fn rebindSource(
        &mut self,
        filePath: &Path,
        resetPlan: bool,
        replayOps: Vec<WorkerReplayOp>,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerPatchOutput, WorkerCallError> {
        let reqId = self.allocReqId();
        let payload = if replayOps.is_empty() {
            Vec::new()
        } else {
            serde_json::to_vec(&replayOps)
                .map_err(|_| WorkerCallError::Doc(DocError::bad("序列化重放操作失败")))?
        };
        let (data, _) = self.executeRequestWithPayload(
            WorkerRequest::RebindSource {
                reqId,
                filePath: filePath.to_string_lossy().into_owned(),
                resetPlan,
                replayOps: Vec::new(),
            },
            &payload,
            cancel,
            |_| Ok(()),
        )?;
        serde_json::from_value(data)
            .map_err(|_| WorkerCallError::Doc(DocError::bad("解析会话重绑结果失败")))
    }

    pub fn readRange(
        &mut self,
        range: Value,
        cancel: Option<&CancellationToken>,
    ) -> Result<Value, WorkerCallError> {
        let (data, _) = self.readRangeWithBinary(range, false, cancel)?;
        Ok(data)
    }

    pub fn readRangeWithBinary(
        &mut self,
        range: Value,
        binary: bool,
        cancel: Option<&CancellationToken>,
    ) -> Result<(Value, Vec<u8>), WorkerCallError> {
        let reqId = self.allocReqId();
        self.executeRequest(
            WorkerRequest::ReadRange {
                reqId,
                range,
                binary,
            },
            cancel,
            |_| Ok(()),
        )
    }

    pub fn readAsset(
        &mut self,
        assetId: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerReadAssetOutput, WorkerCallError> {
        let reqId = self.allocReqId();
        let (data, bytes) = self.executeRequest(
            WorkerRequest::ReadAsset {
                reqId,
                assetId: assetId.to_owned(),
            },
            cancel,
            |_| Ok(()),
        )?;
        let contentType = data
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream")
            .to_owned();
        Ok(WorkerReadAssetOutput { contentType, bytes })
    }

    pub fn patch(
        &mut self,
        ops: Vec<WorkerReplayOp>,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerPatchOutput, WorkerCallError> {
        let reqId = self.allocReqId();
        let payload = serde_json::to_vec(&ops)
            .map_err(|_| WorkerCallError::Doc(DocError::bad("序列化编辑操作失败")))?;
        let (data, _) = self.executeRequestWithPayload(
            WorkerRequest::Patch {
                reqId,
                ops: Vec::new(),
            },
            &payload,
            cancel,
            |_| Ok(()),
        )?;
        serde_json::from_value(data)
            .map_err(|_| WorkerCallError::Doc(DocError::bad("解析文档编辑结果失败")))
    }

    pub fn replay(
        &mut self,
        ops: Vec<WorkerReplayOp>,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerPatchOutput, WorkerCallError> {
        let reqId = self.allocReqId();
        let payload = serde_json::to_vec(&ops)
            .map_err(|_| WorkerCallError::Doc(DocError::bad("序列化重放操作失败")))?;
        let (data, _) = self.executeRequestWithPayload(
            WorkerRequest::Replay {
                reqId,
                ops: Vec::new(),
            },
            &payload,
            cancel,
            |_| Ok(()),
        )?;
        serde_json::from_value(data)
            .map_err(|_| WorkerCallError::Doc(DocError::bad("解析日志重放结果失败")))
    }

    /// 流式接收子进程写出的文档字节流（完整包或 PDF 增量尾段）并写入 `output`。
    pub fn serializeToWriter<W: Write>(
        &mut self,
        output: &mut W,
        targetFormat: Option<&str>,
        saveMode: Option<&str>,
        acceptLossy: bool,
        cancel: Option<&CancellationToken>,
    ) -> Result<WorkerSerializeOutcome, WorkerCallError> {
        let reqId = self.allocReqId();
        let mut written = 0u64;
        let (data, _) = self.executeRequest(
            WorkerRequest::Serialize {
                reqId,
                targetFormat: targetFormat.map(str::to_owned),
                saveMode: saveMode.map(str::to_owned),
                acceptLossy,
            },
            cancel,
            |chunk| {
                output
                    .write_all(chunk)
                    .map_err(|_| DocError::bad("写入保存暂存文件失败"))?;
                written += chunk.len() as u64;
                Ok(())
            },
        )?;
        output
            .flush()
            .map_err(|_| WorkerCallError::Doc(DocError::bad("刷新保存暂存文件失败")))?;
        let reported = data.get("totalBytes").and_then(Value::as_u64).unwrap_or(written);
        let mode = match data.get("serializeMode").and_then(Value::as_str) {
            Some("append") => WorkerSerializeMode::Append,
            Some("unchanged") => WorkerSerializeMode::Unchanged,
            _ => WorkerSerializeMode::Full,
        };
        Ok(WorkerSerializeOutcome {
            totalBytes: reported.max(written),
            mode,
        })
    }

    /// 流式导出当前会话到目标格式字节流并返回 `(contentType, bytes)`。
    pub fn exportToBytes(
        &mut self,
        targetFormat: &str,
        cancel: Option<&CancellationToken>,
    ) -> Result<(String, Vec<u8>), WorkerCallError> {
        let reqId = self.allocReqId();
        let mut out = Vec::new();
        let (data, _) = self.executeRequest(
            WorkerRequest::Export {
                reqId,
                targetFormat: targetFormat.to_owned(),
            },
            cancel,
            |chunk| {
                if out.len().saturating_add(chunk.len()) > 128 * 1024 * 1024 {
                    return Err(DocError::tooLarge("导出文档超过 128 MiB 安全上限"));
                }
                out.extend_from_slice(chunk);
                Ok(())
            },
        )?;
        let contentType = data
            .get("contentType")
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream")
            .to_owned();
        Ok((contentType, out))
    }

    /// 在 512 MiB 隔离会话子进程内执行跨文件 PDF 提取/拆分/合并并流式收回结果字节。
    pub fn transformPdfToBytes(
        &mut self,
        spec: WorkerPdfTransformSpec,
        cancel: Option<&CancellationToken>,
    ) -> Result<Vec<u8>, WorkerCallError> {
        let reqId = self.allocReqId();
        let mut out = Vec::new();
        let _ = self.executeRequest(
            WorkerRequest::PdfTransform { reqId, spec },
            cancel,
            |chunk| {
                if out.len().saturating_add(chunk.len()) > 256 * 1024 * 1024 {
                    return Err(DocError::tooLarge("转换输出 PDF 超过 256 MiB 安全上限"));
                }
                out.extend_from_slice(chunk);
                Ok(())
            },
        )?;
        Ok(out)
    }

    #[cfg(target_os = "ios")]
    fn reapAndCheckOom(&mut self) -> bool {
        self.child = None;
        false
    }

    #[cfg(not(target_os = "ios"))]
    fn reapAndCheckOom(&mut self) -> bool {
        let Some(child) = self.child.take() else {
            return false;
        };
        match child.finish() {
            Ok(status) => {
                if !status.success() {
                    tracing::warn!(
                        pid = self.pid,
                        exitCode = ?status.code(),
                        "文档会话子进程异常退出"
                    );
                }
                status.code() == Some(workerOomExitCode)
            }
            Err(_) => false,
        }
    }

    #[cfg(target_os = "ios")]
    fn killNow(&mut self) {
        self.child = None;
    }

    #[cfg(not(target_os = "ios"))]
    fn killNow(&mut self) {
        if let Some(child) = self.child.take() {
            let _ = child.finish();
        }
    }

    pub fn shutdown(mut self) {
        let reqId = self.allocReqId();
        let _ = self.sendFrame(&WorkerRequest::Shutdown { reqId }, &[]);
        self.killNow();
    }
}

impl Drop for SessionWorkerClient {
    fn drop(&mut self) {
        self.killNow();
    }
}
