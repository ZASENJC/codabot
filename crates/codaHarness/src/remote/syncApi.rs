//! H2a 远端文件栏与工作树镜像同步的路由类型，与 `packages/contracts/src/harnessRemote.ts` 逐字段对应。

use super::api::UploadStatus;
use serde::{Deserialize, Serialize};

// ---- 远端文件栏（设计 §6.9） ----

/// 单次列目录最多返回的条目数，超出时 `truncated`。
pub const fileListMax: usize = 5000;
/// 文本预览上限；图片预览上限为 [`imagePreviewMax`]。
pub const textPreviewMax: u64 = 1 << 20;
pub const imagePreviewMax: u64 = 8 << 20;
/// 拖出到本机的合计上限，超出时改为「下载到…」。
pub const stageBytesMax: u64 = 50 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemoteFileKind {
    File,
    Dir,
    Symlink,
    Other,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFileEntry {
    pub name: String,
    pub kind: RemoteFileKind,
    pub size: u64,
    /// Unix 秒。
    pub mtime: i64,
    /// 权限位（如 `0o755`）。
    pub mode: u32,
    /// 符号链接的指向（原样，不解析）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileListRequest {
    /// 绝对路径或以 `~` 开头；缺省为主机默认目录，再缺省为家目录。
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub showHidden: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFileList {
    pub hostId: String,
    /// 解析后的绝对路径。
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub entries: Vec<RemoteFileEntry>,
    /// 超过 [`fileListMax`] 被截断。
    pub truncated: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FilePreviewRequest {
    pub path: String,
}

/// 单次 `files/stat` 最多查询的路径数。
pub const fileStatMax: usize = 64;

/// `files/stat`：批量查询路径是否存在及其类型，供远程终端把输出里的文件路径识别为可点开的链接。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileStatRequest {
    /// 绝对路径、`~/` 开头或相对家目录的路径，最多 [`fileStatMax`] 个。
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStatItem {
    /// 归一后的绝对路径；输入不合法时原样返回。
    pub path: String,
    /// 跟随符号链接后的类型；不存在、无权访问或输入不合法时缺省。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<RemoteFileKind>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStatResult {
    /// 与请求的 `paths` 逐项对应。
    pub items: Vec<FileStatItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PreviewKind {
    Text,
    Image,
    Binary,
    TooLarge,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePreview {
    pub path: String,
    pub kind: PreviewKind,
    pub size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// 图片内容（base64）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dataBase64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    pub truncated: bool,
}

/// 从本机拖到文件栏某个目录：上传本机文件或目录（递归，跳过符号链接）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileUploadRequest {
    /// 远端目标目录（绝对路径或以 `~` 开头）。
    pub dir: String,
    pub localPaths: Vec<String>,
    /// 同名时覆盖；为 `false` 时同名项列入 `skipped`（`exists`），由界面确认后再带 `true` 重发。
    #[serde(default)]
    pub overwrite: bool,
    /// 进度事件 `files.progress` 的操作标识（前端生成）。
    #[serde(default)]
    pub opId: Option<String>,
}

/// 「下载到…」：把远端文件或目录保存到本机目录。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileDownloadRequest {
    pub paths: Vec<String>,
    pub localDir: String,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub opId: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransferItem {
    pub localPath: String,
    pub remotePath: String,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FileSkipReason {
    Exists,
    NotFound,
    Unsupported,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileSkip {
    /// 被跳过的源路径（上传为本机路径，下载为远端路径）。
    pub path: String,
    pub reason: FileSkipReason,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransferResult {
    pub done: Vec<FileTransferItem>,
    pub skipped: Vec<FileSkip>,
}

/// 拖出：先下载到本机拖拽缓存 `<data>/harness/dragCache/<stageId>/`，再由宿主发起系统拖拽。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileStageRequest {
    pub paths: Vec<String>,
    #[serde(default)]
    pub opId: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStage {
    pub stageId: String,
    /// 缓存中的本机路径，交给 `startFileDrag`。
    pub localPaths: Vec<String>,
    pub bytes: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileMkdirRequest {
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileDeleteRequest {
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDeleteResult {
    pub deleted: Vec<String>,
}

// ---- 工作树镜像同步（设计 §3.1～§3.3、§6） ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncLanding {
    /// 方式 A：新建或指定独立本地目录。
    Dedicated,
    /// 方式 B：绑定到当前已打开的工作区。
    Current,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncFilterMode {
    Gitignore,
    All,
    Custom,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncFilter {
    pub mode: SyncFilterMode,
    /// 跟随 `.gitignore` 时仍同步 `.env*`。
    #[serde(default)]
    pub syncEnv: bool,
    /// 同步 `.memory/`（默认隔离）。
    #[serde(default)]
    pub syncMemory: bool,
    /// 自定义模式的规则（`.gitignore` 语法）。
    #[serde(default)]
    pub rules: Vec<String>,
    /// 例外：强制同步（`.gitignore` 语法）。
    #[serde(default)]
    pub forceInclude: Vec<String>,
    /// 例外：排除同步（`.gitignore` 语法）。
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// 熔断阈值（设计 §6.4）；`enabled: false` 关闭熔断（分支切换暂停不受影响）。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncLimits {
    pub enabled: bool,
    pub addFiles: u32,
    pub addBytes: u64,
    pub deleteFiles: u32,
    /// 删除占已跟踪文件的比例上限（0～1）。
    pub deleteRatio: f64,
}

impl Default for SyncLimits {
    fn default() -> Self {
        Self { enabled: true, addFiles: 2000, addBytes: 500 << 20, deleteFiles: 200, deleteRatio: 0.05 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BuildPreset {
    /// 新建时可留空，由宿主生成。
    #[serde(default)]
    pub presetId: String,
    pub name: String,
    /// 在本机工作区执行的命令（经左侧 Harness 对话与 `reviewToolCall()`，不由同步引擎直接执行）。
    pub command: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncDelivery {
    /// H2a：远端 → 本机单向镜像，本机改动进入「待推回」。
    Mirror,
    /// H2b：实时双向同步，本机改动自动推到远端；由单写者令牌标明当前预期的写入方，非写者一侧的写入照常同步但记为越权写。
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncSide {
    Local,
    Remote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncDirection {
    Pull,
    Push,
}

pub fn defaultWriter() -> SyncSide {
    SyncSide::Remote
}

/// `syncBindings/index.json` 中的一条绑定。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBinding {
    pub bindingId: String,
    pub hostId: String,
    /// 远端绝对路径。
    pub remotePath: String,
    /// 本机绝对路径。
    pub localDirectory: String,
    pub landing: SyncLanding,
    pub filter: SyncFilter,
    #[serde(default)]
    pub limits: SyncLimits,
    pub delivery: SyncDelivery,
    /// 单写者令牌（实时双向模式的预期写入方；旧绑定缺省为远端）。
    #[serde(default = "defaultWriter")]
    pub writer: SyncSide,
    #[serde(default)]
    pub buildPresets: Vec<BuildPreset>,
    /// 连接恢复后自动继续同步。
    #[serde(default)]
    pub autoResume: bool,
    /// Unix 毫秒。
    pub createdAt: i64,
    /// 远端仓库的主工作树：第一次切换工作树时记下（`remotePath` 始终是当前同步的工作树），
    /// 当前工作树被删除后仍能据此列出工作树并切回。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repoRoot: Option<String>,
    /// 工作树工程的来历（设计 §3.4、`H-D22`）：经 Harness 新建或打开的工作树工程才有，归档只对它们开放。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktreeOf: Option<SyncWorktreeOrigin>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncWorktreeOrigin {
    /// 本机主工作树（本机不是 git 仓库时为来源工程目录）：工作树工程放在它旁边的 `<目录名>.worktrees/<name>/`。
    pub localMain: String,
    /// 远端主工作树：远端工作树同样放在它旁边（远端 CLI 自建在别处的照常接受）。
    pub remoteMain: String,
    /// 两端一致的目录名，取自分支名。
    pub name: String,
    /// 本机是否为 git 工作树（否则为普通目录，只靠同步落文件）。
    pub localGit: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncInitial {
    /// 以远端为准覆盖本机差异（被覆盖的本机版本先入回收目录）。
    Remote,
    /// 以本机为准覆盖远端差异（被覆盖的远端版本先入远端回收目录）。
    Local,
    /// 双向合并：只有一端有的补到另一端，两端不同的进入冲突列表。
    Merge,
    /// 按 git 对齐（远端同步目录是 git 工作树、或同一对目录留有旧绑定的同步记录时的默认）：按两端 git 与同步记录判断哪一端较新，
    /// 本机的旧版本直接更新为远端版本，只有本机改动的留在「待推回」，两端都改了的才进入冲突；首次对齐不改动远端。
    Git,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncBindingInput {
    pub hostId: String,
    pub remotePath: String,
    pub localDirectory: String,
    pub landing: SyncLanding,
    pub filter: SyncFilter,
    #[serde(default)]
    pub limits: Option<SyncLimits>,
    /// 预检 `needsChoice` 时必填；一方为空或两端一致时可省略（按单向补齐）。
    #[serde(default)]
    pub initial: Option<SyncInitial>,
    #[serde(default)]
    pub buildPresets: Vec<BuildPreset>,
    #[serde(default)]
    pub autoResume: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncBindingPatch {
    #[serde(default)]
    pub filter: Option<SyncFilter>,
    #[serde(default)]
    pub limits: Option<SyncLimits>,
    #[serde(default)]
    pub buildPresets: Option<Vec<BuildPreset>>,
    #[serde(default)]
    pub autoResume: Option<bool>,
    /// 切换同步方式；镜像 → 实时双向会先跑一次同步屏障，把待推回改动推完。
    #[serde(default)]
    pub delivery: Option<SyncDelivery>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncState {
    /// 首次镜像进行中。
    Initializing,
    /// 正在传输一批改动。
    Syncing,
    /// 已一致，等待新改动。
    Idle,
    Paused,
    /// 主机未连接。
    Offline,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncPauseKind {
    /// 熔断（单批新增 / 变更或删除过多）。
    Burst,
    /// 任一端 `.git/HEAD` 变化。
    Head,
    /// 主人手动暂停。
    User,
    /// 目录被其他 Coda App 的同步绑定占用。
    Lock,
    /// 大小写或 Unicode 形式冲突等需要主人处理的情况。
    Attention,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncBurstKind {
    Add,
    Delete,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBurst {
    /// 触发熔断的一侧：远端改动（拉取）或本机改动（实时双向模式下的推送）。
    pub side: SyncSide,
    pub kind: SyncBurstKind,
    pub files: u32,
    pub bytes: u64,
    /// 样本路径（最多 20 条）。
    pub samples: Vec<String>,
    /// 改动集中所在的目录（能归纳时）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHead {
    pub commit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncHeadChange {
    pub side: SyncSide,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<GitHead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<GitHead>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPause {
    pub kind: SyncPauseKind,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub burst: Option<SyncBurst>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<SyncHeadChange>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCounts {
    pub tracked: u32,
    pub pendingPush: u32,
    pub pendingReview: u32,
    pub conflicts: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTransfer {
    pub direction: SyncDirection,
    pub files: u32,
    pub bytes: u64,
    pub doneBytes: u64,
    pub rateBps: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etaMs: Option<u64>,
}

/// 非写者一侧的一次写入（越权写）样本。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOverreachSample {
    pub relPath: String,
    pub kind: SyncChangeKind,
    /// 发生写入的一侧（非当前写者）。
    pub side: SyncSide,
    pub at: i64,
}

/// 自上次交接写者以来的越权写统计。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOverreach {
    pub count: u32,
    /// 最近的样本（最多 20 条，新的在后）。
    pub samples: Vec<SyncOverreachSample>,
}

/// 一次自动合并记录（两端改动不重叠，已三方合并）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncMergeEntry {
    pub relPath: String,
    pub at: i64,
    /// 合并结果相对合并前本机版本新增、删除的行数。
    pub added: u32,
    pub removed: u32,
}

/// 自动合并统计（自本次运行起）。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncMerges {
    pub count: u32,
    /// 最近的记录（最多 20 条，新的在后）。
    pub recent: Vec<SyncMergeEntry>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub binding: SyncBinding,
    pub hostAlias: String,
    pub state: SyncState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause: Option<SyncPause>,
    pub counts: SyncCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transfer: Option<SyncTransfer>,
    /// Unix 毫秒。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lastSyncAt: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localHead: Option<GitHead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteHead: Option<GitHead>,
    /// 远端有而本机没有的提交数（可经 `historyPull` 回流）。
    pub newRemoteCommits: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 实时双向模式下的越权写统计（镜像模式恒为空）。
    pub overreach: SyncOverreach,
    /// 两端同时改动且不重叠时的自动合并记录。
    pub merges: SyncMerges,
    /// 写者在本机而远端终端正在工作：界面提示「把写者交回远端？」（不会自动交回）。
    pub handBackHint: bool,
    /// 远端仓库的工作树（随 `HEAD` 检查刷新；非 git 目录或尚未检查时为空）。
    pub worktrees: Vec<SyncWorktree>,
}

/// 远端仓库的一个工作树（`git worktree list` 的一项，裸仓库不列）。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SyncWorktree {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// 主工作树（仓库根目录）。
    pub main: bool,
    /// 当前同步的就是它。
    pub current: bool,
    /// 绑定后才出现、尚未切换过去也未忽略的工作树。
    pub isNew: bool,
    pub locked: bool,
    /// 目录已不存在（等待 `git worktree prune`），不能切换。
    pub prunable: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncWorktreeList {
    pub bindingId: String,
    pub worktrees: Vec<SyncWorktree>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncWorktreeSwitchRequest {
    /// 目标工作树的远端绝对路径（取自工作树列表）。
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncWorktreeDismissRequest {
    pub paths: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncGitFollowOutcome {
    /// 本机 `HEAD` 已指向与远端同名的分支，且与远端工作树同一提交。
    Branch,
    /// 本机同名分支与远端不一致（或远端本身是分离状态）：没动本机分支，`HEAD` 分离在远端提交上。
    Detached,
    /// 没有跟随（本机不是 git 仓库、取入远端提交失败等）。
    Skipped,
}

/// 切换后本机 git 的跟随结果：只移动 `HEAD`、分支引用与暂存区，从不改动工作区文件。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncGitFollow {
    pub outcome: SyncGitFollowOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub message: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncWorktreeSwitchResult {
    pub status: SyncStatus,
    /// 从新工作树落到本机（新增或覆盖）的文件数。
    pub pulled: u32,
    /// 新工作树里没有、已从本机移入回收目录的文件数。
    pub deleted: u32,
    /// 内容与本机一致、按远端摘要核对后无需传输的文件数。
    pub unchanged: u32,
    pub git: SyncGitFollow,
}

/// `POST /sync/bindings/:bindingId/worktreeProject`：在新工作树中开发（`branch`），或把已有的远端工作树开成工程（`path`），二选一。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncWorktreeProjectRequest {
    /// 已有的远端工作树（来自工作树列表）。
    #[serde(default)]
    pub path: Option<String>,
    /// 新工作树检出的分支：远端已有就检出它，没有就新建。
    #[serde(default)]
    pub branch: Option<String>,
    /// 新建分支时基于的分支或提交，缺省为当前同步工作树的 `HEAD`。
    #[serde(default)]
    pub base: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncWorktreeProjectSource {
    /// 同步界面。
    Ui,
    /// 左侧对话的 `vpsWorktreeOpen` / `vpsWorktreeArchive`（主人已在授权卡上允许）。
    Tool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncWorktreeProjectResult {
    /// 新工程的同步绑定（首轮同步在后台进行）。
    pub status: SyncStatus,
    pub localDirectory: String,
    pub remotePath: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// 远端是否新建了分支（否则检出的是已有分支或已有工作树）。
    pub createdBranch: bool,
    /// 远端是否新建了工作树（否则打开的是已有工作树）。
    pub createdWorktree: bool,
    /// 本机的检出方式：`branch` 检出同名分支，`detached` 分离在同一提交，`skipped` 本机不是 git 仓库、只靠同步落文件。
    pub git: SyncGitFollow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncArchiveScope {
    /// 只归档本机：停止同步、删除本机工作树，远端工作树保留。
    Local,
    /// 两端归档：远端工作树一并删除（未提交改动先存入 git stash）。
    Both,
}

/// `POST /sync/bindings/:bindingId/archive`。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncArchiveRequest {
    pub scope: SyncArchiveScope,
    /// 两端归档且远端工作树有未提交改动时须为 `true`（主人已确认先存入 git stash）。
    #[serde(default)]
    pub stashRemote: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncArchiveResult {
    pub scope: SyncArchiveScope,
    pub localDirectory: String,
    pub remotePath: String,
    /// 两端都保留的分支。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// 并入主工程会话列表的会话数。
    pub sessions: u32,
    /// 没有同步到远端、移入归档目录保留的本机文件数（构建缓存目录除外）。
    pub keptFiles: u32,
    /// 本机归档目录（在主工程的 `.agent/archive/worktrees/` 下）；没有需要保留的内容时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archiveDirectory: Option<String>,
    /// 远端未提交改动存入的 git stash 说明（两端归档且有改动时）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteStash: Option<String>,
    /// 远端工作树是否已删除。
    pub remoteRemoved: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncPreflightRequest {
    pub hostId: String,
    pub remotePath: String,
    pub localDirectory: String,
    pub landing: SyncLanding,
    /// 预检按此过滤规则统计差异；缺省为跟随 `.gitignore`。
    #[serde(default)]
    pub filter: Option<SyncFilter>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SidePreflight {
    pub exists: bool,
    pub empty: bool,
    pub isGit: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<GitHead>,
    /// `git status` 中的改动文件数。
    pub dirtyFiles: u32,
    /// 过滤后的文件数与字节数。
    pub files: u32,
    pub bytes: u64,
    /// `uname -s` / `uname -m`（远端）或本机平台。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncRelation {
    BothEmpty,
    LocalEmpty,
    RemoteEmpty,
    Identical,
    /// 两端是同一提交的 git 仓库，只有工作区改动不同。
    SameCommit,
    /// 两端是 git 仓库但 `HEAD` 不同：建议先经 `git bundle` 对齐历史。
    DifferentCommit,
    /// 两端非空且内容不同（非 git 或无法按提交比较）。
    Diverged,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDifferences {
    pub onlyLocal: u32,
    pub onlyRemote: u32,
    pub differing: u32,
    /// 样本路径（最多 20 条）。
    pub samples: Vec<String>,
    /// 内容不同的文件里属于本机未提交改动的：选「以远端为准」会覆盖它们（旧版本进回收目录）。
    pub localDirty: SyncDirtyOverlap,
    /// 内容不同的文件里属于远端未提交改动的：选「以本地为准」会覆盖它们（旧版本进远端回收目录）。
    pub remoteDirty: SyncDirtyOverlap,
}

/// 按 git 对齐的预计结果（预检时算出；开启时按当时的两端重新判定）。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncGitAlign {
    /// 本机是 git 仓库时的 `HEAD`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localHead: Option<GitHead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteHead: Option<GitHead>,
    /// 对齐后本机 git 跟到远端提交（本机 `HEAD` 是远端 `HEAD` 的祖先且不同）。
    pub follow: bool,
    /// 本机 git 有远端没有的提交（或两端分叉）：本机 git 不跟随，这些提交改过的文件可能列为冲突。
    pub localAhead: bool,
    /// 两端一致的文件数。
    pub same: u32,
    /// 从远端更新：本机缺少或是远端历史里的旧版本。
    pub pull: u32,
    /// 远端已删除、本机仍是远端历史里的旧版本：删除本机文件（先进回收目录）。
    pub delete: u32,
    /// 只有本机改了（或只在本机）：保留本机版本，列入「待推回」。
    pub keep: u32,
    /// 两端都改了：先尝试三方自动合并，合并不了进入冲突列表（本机保留本机版本）。
    pub conflict: u32,
    /// 以上结果中按旧绑定留存的同步记录判断的文件数。
    pub byRecord: u32,
    /// 用到的同步记录留存时间（旧绑定删除时，毫秒）；没有记录为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recordAt: Option<i64>,
    pub samples: SyncGitAlignSamples,
}

/// 各类的样本路径（每类最多 6 条）。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncGitAlignSamples {
    pub pull: Vec<String>,
    pub delete: Vec<String>,
    pub keep: Vec<String>,
    pub conflict: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDirtyOverlap {
    pub count: u32,
    /// 样本路径（最多 8 条）。
    pub samples: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPreflight {
    pub local: SidePreflight,
    pub remote: SidePreflight,
    pub relation: SyncRelation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub differences: Option<SyncDifferences>,
    /// 两端非空且有差异、又不能按 git 对齐：必须三选一（`SyncInitial`）。
    pub needsChoice: bool,
    /// 远端是 git 工作树（本机不是 git 仓库，或与远端同源）：开启时按 git 对齐，这里是预计结果。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gitAlign: Option<SyncGitAlign>,
    /// 目录已被另一个 Coda App 的同步绑定占用（App 名）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lockedBy: Option<String>,
    /// 目录已有本 App 的同步绑定。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub existingBindingId: Option<String>,
    /// 风险提示（如全量直同步时两端系统或架构不同、大小写不敏感文件系统上的同名文件）。
    pub warnings: Vec<String>,
    /// 方式 A 的建议目录（`~/CodaRemote/<hostAlias>/<远端目录名>`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestedLocalDirectory: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncChangeKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncChange {
    pub relPath: String,
    pub kind: SyncChangeKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Unix 毫秒。
    pub at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncReviewCategory {
    /// 可执行配置（`package.json`、`build.rs`、`.cargo/config*` 等）。
    Exec,
    /// Agent 指令文件（`AGENTS.md`、`CLAUDE.md`、`.claude/**` 等）。
    Agent,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReviewItem {
    pub relPath: String,
    pub category: SyncReviewCategory,
    pub kind: SyncChangeKind,
    pub at: i64,
    /// 远端是否已提交这份内容（远端工作区与 `HEAD` 一致且仍是落地时的内容）；只在列出待审时查，查不到时省略。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed: Option<bool>,
}

/// 待推回（本机改动）与待审（远端改动命中信任门清单）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPending {
    pub pushes: Vec<SyncChange>,
    pub reviews: Vec<SyncReviewItem>,
    pub truncated: bool,
    /// 远端当前 `HEAD`（待审项按「已提交 / 未提交」分组时给出）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteHead: Option<GitHead>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncHandoffRequest {
    /// 镜像模式：`remote`（默认）拉齐远端最新改动后推回本机待推回改动；`local` 只拉齐并核对一致（「同步并在本地构建」）。
    /// 实时双向模式：把 `to` 设为写者（默认 `remote`），两端排空并核对一致后才交接。
    #[serde(default)]
    pub to: Option<SyncSide>,
    #[serde(default)]
    pub timeoutMs: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncConflictReason {
    /// 本机待推回的文件在远端也被改动。
    BothModified,
    /// 一端改动、另一端删除。
    ModifiedDeleted,
    /// 大小写不敏感文件系统上仅大小写不同的两个文件。
    CaseCollision,
    /// Unicode NFC / NFD 形式不同但显示相同的文件名。
    UnicodeCollision,
    /// 本机系统不允许的文件名（如 Windows 保留名）。
    InvalidName,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConflict {
    pub relPath: String,
    pub reason: SyncConflictReason,
    pub at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localSize: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteSize: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncHandoffResult {
    pub pushed: u32,
    pub pulled: u32,
    /// 屏障后两端哈希核对一致。
    pub verified: bool,
    /// 存在未决冲突时不覆写，列出冲突。
    pub conflicts: Vec<SyncConflict>,
    pub durationMs: u64,
    /// 交接后的写者（实时双向模式下仅在核对一致且无冲突时才会变更）。
    pub writer: SyncSide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncPauseAction {
    /// 熔断：照常同步这一批。
    Continue,
    /// 熔断：把 `rules` 加入排除规则后继续。
    Exclude,
    /// 熔断（远端侧）：撤销本批并保持暂停。搁置的批次整批不同步：远端新增不拉取，远端删除在本机保留并记入待推回。
    Undo,
    /// 分支切换：以远端为准继续镜像。
    PreferRemote,
    /// 分支切换：以本机为准（本机差异进入待推回）。
    PreferLocal,
    StayPaused,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncResolvePauseRequest {
    pub action: SyncPauseAction,
    #[serde(default)]
    pub rules: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncConflictAction {
    KeepLocal,
    TakeRemote,
    /// 主人已手动合并完成（以本机当前内容为准）。
    Resolved,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncResolveConflictRequest {
    pub relPath: String,
    pub action: SyncConflictAction,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncApproveRequest {
    #[serde(default)]
    pub relPaths: Vec<String>,
    /// 一次确认全部待审项。
    #[serde(default)]
    pub all: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncDiffSource {
    Review,
    Conflict,
    Push,
}

/// 查冲突两端的来历（至多 30 个路径）。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncConflictOriginsRequest {
    pub relPaths: Vec<String>,
}

/// 一个提交（远端仓库里）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncCommitRef {
    pub commit: String,
    /// 提交时间（毫秒）。
    pub at: i64,
    pub subject: String,
}

/// 远端该文件最近若干个提交版本里与本机版本最接近的一个。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncClosestVersion {
    pub commit: SyncCommitRef,
    /// 与本机版本相差的行数（增加与删除合计，0 为完全相同）。
    pub changedLines: u32,
    /// 比对过的提交版本数。
    pub compared: u32,
}

/// 冲突两端的来历：供界面标出两端的修改时间、远端是否已提交，以及本机版本像远端哪个提交。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConflictOrigin {
    pub relPath: String,
    /// 本机文件的修改时间（毫秒；从远端同步来的文件即当时的落地时间）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub localAt: Option<i64>,
    /// 远端文件的修改时间。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteAt: Option<i64>,
    /// 远端是 git 仓库时：远端文件已提交（已跟踪且与 `HEAD` 一致）为 `true`，有未提交改动或未跟踪为 `false`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteCommitted: Option<bool>,
    /// 远端最近改动该文件的提交。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteCommit: Option<SyncCommitRef>,
    /// 远端当前分支。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remoteBranch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closest: Option<SyncClosestVersion>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncDiffRequest {
    pub relPath: String,
    pub source: SyncDiffSource,
}

/// 文本对比的两侧（各截至 256 KiB）；二进制只给大小。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncDiff {
    pub relPath: String,
    pub beforeLabel: String,
    pub afterLabel: String,
    pub binary: bool,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncTrashReason {
    Overwrite,
    Delete,
    /// 首次初始化按所选方向覆盖。
    Initial,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTrashBatch {
    pub batchId: String,
    pub side: SyncSide,
    pub at: i64,
    pub reason: SyncTrashReason,
    pub files: u32,
    pub bytes: u64,
    pub samples: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncRestoreRequest {
    pub batchId: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRestoreResult {
    pub restored: u32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncHistoryRequest {
    pub direction: SyncDirection,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncHistoryResult {
    pub commits: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// 拉取后本机 git 已跟到远端提交（本机落后时）；本机有远端没有的提交时为 `false`，只取入不跟随。推回时恒为 `false`。
    pub followed: bool,
    pub message: String,
}

/// 文件栏传输进度（`files.progress`）。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileProgress {
    pub hostId: String,
    pub opId: String,
    pub name: String,
    pub done: u64,
    pub total: u64,
    pub status: UploadStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
