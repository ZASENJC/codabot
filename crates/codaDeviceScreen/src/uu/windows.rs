use super::{Node, Observation, Role, controllerNames, maxDepth, maxNodes};
use crate::{display, window};
use std::{
    process::Child,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
            Performance::*,
        },
        UI::Accessibility::*,
    },
    core::{Interface, Result, w},
};

const mainProcess: &str = "GameViewer.exe";
/// 被控时负责截屏和注入鼠标的后台进程。
const serverProcess: &str = "GameViewerServer.exe";
/// 连续这么多次采样都在编码，才算有人连入。
const encodingSamples: u32 = 3;
/// 画面静止时编码会停，期间仍视为连着。
///
/// ACT: UU 收在托盘时没有其他断开信号，宁可晚撤屏，也不在用户静读时搬走窗口。真机测出 UU 静止时的编码间隔后再调整。
const encodingHold: Duration = Duration::from_secs(300);
/// 目标应用无响应时单次读取的最长等待毫秒数。
const timeout: u32 = 1000;

/// 开始观测，每 0.5 秒回调一次。Windows 不需要读取日志的子进程。
pub fn watch(report: impl Fn(Observation) + Send + 'static) -> Option<Child> {
    std::thread::spawn(move || {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let reader = Reader::new().inspect_err(|e| tracing::warn!("无法读取 UU 界面：{}", e.message())).ok();
        let mut encoder = Encoder::open().inspect_err(|e| tracing::warn!("无法读取编码状态：{}", e.message())).ok();
        let mut slow = Observation::default();
        let mut server = None;
        for tick in (0..4u8).cycle() {
            // 遍历进程和界面较慢，每 2 秒一次。
            if tick == 0 {
                let processes = window::processes();
                let find = |name: &str| {
                    processes.iter().find(|process| process.name.eq_ignore_ascii_case(name)).map(|process| process.id)
                };
                let main = find(mainProcess);
                server = find(serverProcess);
                slow.running = main.is_some() || server.is_some();
                slow.controllers = main
                    .zip(reader.as_ref())
                    .and_then(|(pid, reader)| reader.readTree(pid).ok())
                    .map(|tree| controllerNames(&tree))
                    .unwrap_or_default();
            }
            if tick % 2 == 0 {
                let encoding = encoder.as_mut().is_some_and(|encoder| encoder.active(server));
                // UU 收在托盘时读不到控制设备列表，靠编码活动判断。
                slow.present = !slow.controllers.is_empty() || encoding;
            }
            report(Observation { streaming: display::underPointer(), ..slow.clone() });
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    None
}

struct Reader {
    automation: IUIAutomation,
    request: IUIAutomationCacheRequest,
}

impl Reader {
    /// 一次取回整棵界面树，避免逐个元素往返。
    fn new() -> Result<Self> {
        unsafe {
            let automation: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            automation.SetConnectionTimeout(timeout)?;
            automation.SetTransactionTimeout(timeout)?;
            let automation: IUIAutomation = automation.cast()?;
            let request = automation.CreateCacheRequest()?;
            for property in [UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_AutomationIdPropertyId] {
                request.AddProperty(property)?;
            }
            request.SetTreeScope(TreeScope_Subtree)?;
            request.SetTreeFilter(&automation.RawViewCondition()?)?;
            Ok(Self { automation, request })
        }
    }

    fn readTree(&self, pid: u32) -> Result<Vec<Node>> {
        let mut budget = maxNodes;
        window::visible()
            .into_iter()
            .filter(|&window| window::pidOf(window) == pid)
            .map(|window| self.readWindow(window, &mut budget))
            .collect()
    }

    fn readWindow(&self, window: HWND, budget: &mut usize) -> Result<Node> {
        readNode(&unsafe { self.automation.ElementFromHandleBuildCache(window, &self.request)? }, 0, budget)
    }
}

/// 超出上限时整棵作废。
fn readNode(element: &IUIAutomationElement, depth: usize, budget: &mut usize) -> Result<Node> {
    if depth >= maxDepth || *budget == 0 {
        return Err(windows::core::Error::empty());
    }
    *budget -= 1;
    unsafe {
        let kind = element.CachedControlType()?;
        let id = element.CachedAutomationId().unwrap_or_default().to_string();
        let mut children = Vec::new();
        // 没有子元素时返回空指针，按出错处理。
        if let Ok(items) = element.GetCachedChildren() {
            for index in 0..items.Length()? {
                children.push(readNode(&items.GetElement(index)?, depth + 1, budget)?);
            }
        }
        if id == "ControllerInfoView" {
            // 新版界面把每台设备直接放在这一层，归成一个列表。
            let (rows, mut others): (Vec<_>, Vec<_>) =
                children.into_iter().partition(|child| child.role == Role::Row);
            others.push(Node { role: Role::Table, text: None, children: rows });
            children = others;
        }
        let role = match kind {
            _ if id == "ControllerInfoView.ControllerItemWidget" => Role::Row,
            UIA_TableControlTypeId | UIA_DataGridControlTypeId | UIA_ListControlTypeId => Role::Table,
            UIA_DataItemControlTypeId | UIA_ListItemControlTypeId => Role::Row,
            _ => Role::Other,
        };
        let text = (kind == UIA_TextControlTypeId)
            .then(|| element.CachedName().unwrap_or_default().to_string().trim().to_owned());
        Ok(Node { role, text, children })
    }
}

/// 显卡视频编码引擎的占用，按进程统计。
struct Encoder {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    process: Option<u32>,
    streak: u32,
    lastActive: Option<Instant>,
}

fn check(status: u32) -> Result<()> {
    if status == 0 { Ok(()) } else { Err(windows::core::HRESULT(status as i32).into()) }
}

impl Encoder {
    fn open() -> Result<Self> {
        let (mut query, mut counter) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
        unsafe {
            check(PdhOpenQueryW(None, 0, &mut query))?;
            check(PdhAddEnglishCounterW(query, w!("\\GPU Engine(*)\\Utilization Percentage"), 0, &mut counter))?;
        }
        Ok(Self { query, counter, process: None, streak: 0, lastActive: None })
    }

    /// 每秒调用一次。进程更换后重新判定。
    fn active(&mut self, process: Option<u32>) -> bool {
        if self.process != process {
            (self.process, self.streak, self.lastActive) = (process, 0, None);
        }
        let encoding = process.is_some_and(|pid| self.encoding(pid).unwrap_or(false));
        self.streak = if encoding { self.streak + 1 } else { 0 };
        if self.streak >= encodingSamples || encoding && self.lastActive.is_some() {
            self.lastActive = Some(Instant::now());
        }
        if self.lastActive.is_some_and(|at| at.elapsed() > encodingHold) {
            self.lastActive = None;
        }
        self.lastActive.is_some()
    }

    fn encoding(&self, pid: u32) -> Result<bool> {
        let (mut size, mut count) = (0, 0);
        let format = PDH_FMT_DOUBLE;
        unsafe {
            check(PdhCollectQueryData(self.query))?;
            let needed = PdhGetFormattedCounterArrayW(self.counter, format, &mut size, &mut count, None);
            if needed != PDH_MORE_DATA {
                return check(needed).map(|()| false);
            }
            // 名称字符串紧跟在数组之后，按总字节数分配。
            let length = (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>());
            let mut items = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); length];
            let buffer = Some(items.as_mut_ptr());
            check(PdhGetFormattedCounterArrayW(self.counter, format, &mut size, &mut count, buffer))?;
            let prefix = format!("pid_{pid}_");
            Ok(items[..count as usize].iter().any(|item| {
                item.FmtValue.Anonymous.doubleValue > 0.0
                    && item.szName.to_string().is_ok_and(|name| {
                        name.starts_with(&prefix) && name.ends_with("engtype_VideoEncode")
                    })
            }))
        }
    }
}
