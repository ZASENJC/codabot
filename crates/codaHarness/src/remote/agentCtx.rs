//! 每个终端的适配器运行状态：最近一次观察、对话框稳定计时、已定位的会话记录、行哈希环与手动识别的记账。

use super::adapter::Observation;
use super::transcript::TranscriptRef;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// 行哈希环容量（`sinceFrameSeq` 只需要最近几次读屏的基线）。
const ringCapacity: usize = 24;

pub(crate) struct AgentCtx {
    /// 以 `--session-id` 启动或接回受管 tmux 时已知的 Claude Code 会话 id。
    pub sessionId: Option<String>,
    /// 单飞定位锁：同时到达的 `conversationPage` 与 `transcriptTail` 复用同一次定位，不撞节流返回 `404`。
    pub(crate) locateLock: tokio::sync::Mutex<()>,
    state: Mutex<CtxState>,
    tick: watch::Sender<u64>,
}

#[derive(Default)]
struct CtxState {
    /// 当前适配器开始的时刻：「启动中」只在刚启动的一小段时间内成立。
    since: Option<Instant>,
    /// 已识别态短暂失配（Ink 全屏重绘中间帧）的起始时刻：宽限期内保持原状态，不闪烁「状态未知」。
    unrecognizedSince: Option<Instant>,
    /// 屏幕顶分隔线上最近一次观测到的会话名（用于发现 `/rename` / `/clear`）。
    lastScreenTitle: Option<String>,
    obs: Option<Observation>,
    dialogSince: Option<(String, Instant)>,
    transcript: Option<TranscriptRef>,
    /// 已交给 Harness 的会话记录位置（文件，偏移）：下一次等待从这里接着读，不漏掉两次调用之间写入的回复。
    delivered: Option<(String, u64)>,
    lastLocate: Option<Instant>,
    /// 正在读会话记录里的工作目录与标题；`workAgain`：读的过程中又有请求，读完再读一次。
    workReading: bool,
    workAgain: bool,
    workRelocate: bool,
    rows: VecDeque<(u64, Vec<u64>)>,
    /// 适配器是由进程探测从 `generic` 切换来的。
    manual: bool,
    /// 探测的起始屏幕版本与时间。
    lastProbe: Option<Instant>,
    lastProbeFrame: u64,
    probeEmpty: u32,
}

fn hashRow(row: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    row.hash(&mut h);
    h.finish()
}

impl AgentCtx {
    pub(crate) fn new(sessionId: Option<String>) -> Self {
        Self {
            sessionId,
            locateLock: tokio::sync::Mutex::new(()),
            state: Mutex::new(CtxState { since: Some(Instant::now()), ..CtxState::default() }),
            tick: watch::channel(0).0,
        }
    }

    /// 适配器状态变化通知（值为单调递增的计数）。
    pub(crate) fn watch(&self) -> watch::Receiver<u64> {
        self.tick.subscribe()
    }

    pub(crate) fn observation(&self) -> Option<Observation> {
        self.state.lock().obs.clone()
    }

    /// 发布一次（已去抖的）观察结果，并更新对话框稳定计时。
    pub(crate) fn publish(&self, obs: Observation) {
        {
            let mut st = self.state.lock();
            let fp = obs.dialog.as_ref().map(|d| d.fingerprint.clone());
            match (&fp, &st.dialogSince) {
                (Some(new), Some((old, _))) if new == old => {}
                (Some(new), _) => st.dialogSince = Some((new.clone(), Instant::now())),
                (None, _) => st.dialogSince = None,
            }
            st.obs = Some(obs);
        }
        self.tick.send_modify(|n| *n += 1);
    }

    /// 当前对话框已稳定显示的时长；没有对话框为 `None`。
    pub(crate) fn dialogStableFor(&self) -> Option<Duration> {
        self.state.lock().dialogSince.as_ref().map(|(_, at)| at.elapsed())
    }

    pub(crate) fn transcript(&self) -> Option<TranscriptRef> {
        self.state.lock().transcript.clone()
    }

    pub(crate) fn setTranscript(&self, tr: Option<TranscriptRef>) {
        self.state.lock().transcript = tr;
    }

    /// 同一会话记录文件上已交给 Harness 的位置。
    pub(crate) fn deliveredFor(&self, path: &str) -> Option<u64> {
        self.state.lock().delivered.as_ref().filter(|(p, _)| p == path).map(|(_, offset)| *offset)
    }

    /// 记下已交给 Harness 的位置；`keep` 时只在该文件尚无记录时写入。
    pub(crate) fn markDelivered(&self, path: &str, offset: u64, keep: bool) {
        let mut st = self.state.lock();
        if keep && st.delivered.as_ref().is_some_and(|(p, _)| p == path) {
            return;
        }
        st.delivered = Some((path.to_owned(), offset));
    }

    /// 两次定位之间至少间隔 `gap`：到时返回 `true` 并记下本次。
    pub(crate) fn locateDue(&self, gap: Duration) -> bool {
        let mut st = self.state.lock();
        if st.lastLocate.is_some_and(|at| at.elapsed() < gap) {
            return false;
        }
        st.lastLocate = Some(Instant::now());
        true
    }

    /// 请求读工作目录与会话标题：已有读取在进行时只记下「读完再读一次」并返回 `false`（状态来回跳时请求合并，不并发读远端文件）。
    pub(crate) fn beginWorkRead(&self, relocate: bool) -> bool {
        let mut st = self.state.lock();
        if st.workReading {
            st.workAgain = true;
            st.workRelocate |= relocate;
            return false;
        }
        st.workReading = true;
        st.workRelocate = false;
        true
    }

    /// 一次读取结束：期间又有请求时返回 `Some(relocate)`，由调用方接着再读一次。
    pub(crate) fn endWorkRead(&self) -> Option<bool> {
        let mut st = self.state.lock();
        if std::mem::take(&mut st.workAgain) {
            return Some(std::mem::take(&mut st.workRelocate));
        }
        st.workReading = false;
        st.workRelocate = false;
        None
    }

    /// 适配器刚切换（或终端刚创建）：重新计时「启动中」。
    pub(crate) fn restart(&self) {
        let mut st = self.state.lock();
        st.since = Some(Instant::now());
        st.unrecognizedSince = None;
        st.lastScreenTitle = None;
    }

    /// 本帧已成功识别屏幕特征：清除短暂失配计时。
    pub(crate) fn noteRecognized(&self) {
        self.state.lock().unrecognizedSince = None;
    }

    /// 记录并查询当前连续未识别屏幕特征的时长。
    pub(crate) fn unrecognizedElapsed(&self) -> Duration {
        let mut st = self.state.lock();
        let since = *st.unrecognizedSince.get_or_insert_with(Instant::now);
        since.elapsed()
    }

    /// 更新屏幕顶分隔线上观测到的会话名；有变化时返回 `true`。
    pub(crate) fn updateScreenTitle(&self, next: Option<&str>) -> bool {
        let mut st = self.state.lock();
        if st.lastScreenTitle.as_deref() == next {
            return false;
        }
        st.lastScreenTitle = next.map(str::to_owned);
        true
    }

    /// 当前适配器已运行多久。
    pub(crate) fn age(&self) -> Duration {
        self.state.lock().since.map_or(Duration::MAX, |at| at.elapsed())
    }

    pub(crate) fn isManual(&self) -> bool {
        self.state.lock().manual
    }

    pub(crate) fn setManual(&self, manual: bool) {
        let mut st = self.state.lock();
        st.manual = manual;
        if !manual {
            st.transcript = None;
        }
    }

    /// 进程探测的节流：画面有变化且距上次探测满 `gap`（空手而归越多间隔越长，至多 10 秒）。
    /// `Ok` 表示现在可以探测并记下本次；`Err(剩余时间)` 表示被节流，到时应再试一次。
    pub(crate) fn probeDue(&self, frameSeq: u64, gap: Duration) -> Result<(), Option<Duration>> {
        let mut st = self.state.lock();
        if st.lastProbeFrame == frameSeq {
            return Err(None);
        }
        let wait = (gap * (1 + st.probeEmpty.min(4))).min(Duration::from_secs(10));
        if let Some(left) = st.lastProbe.and_then(|at| wait.checked_sub(at.elapsed())).filter(|l| !l.is_zero()) {
            return Err(Some(left));
        }
        st.lastProbe = Some(Instant::now());
        st.lastProbeFrame = frameSeq;
        Ok(())
    }

    pub(crate) fn probeResult(&self, found: bool) {
        let mut st = self.state.lock();
        st.probeEmpty = if found { 0 } else { st.probeEmpty + 1 };
    }

    /// 记录这一屏每行的哈希，供 `sinceFrameSeq` 比对。
    pub(crate) fn recordRows(&self, frameSeq: u64, rows: &[&str]) {
        let mut st = self.state.lock();
        if st.rows.back().is_some_and(|(seq, _)| *seq == frameSeq) {
            return;
        }
        st.rows.push_back((frameSeq, rows.iter().map(|r| hashRow(r)).collect()));
        while st.rows.len() > ringCapacity {
            st.rows.pop_front();
        }
    }

    /// 相对 `since` 变化了的行号；环里没有不晚于 `since` 的基线时返回 `None`（调用方按整屏处理）。
    pub(crate) fn changedSince(&self, since: u64, rows: &[&str]) -> Option<Vec<usize>> {
        let st = self.state.lock();
        let (_, base) = st.rows.iter().rev().find(|(seq, _)| *seq <= since)?;
        Some((0..rows.len().max(base.len())).filter(|i| base.get(*i).copied() != rows.get(*i).map(|r| hashRow(r))).collect())
    }
}
