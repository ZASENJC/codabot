//! 同步引擎内部共用的小类型：条目种类、两端条目与时间工具。

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryKind {
    File,
    Link,
}

impl EntryKind {
    pub(crate) fn text(self) -> &'static str {
        match self {
            EntryKind::File => "file",
            EntryKind::Link => "link",
        }
    }
}

/// 一端看到的文件条目（本机或远端）。
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub kind: EntryKind,
    pub size: u64,
    /// 修改时间（Unix 毫秒）。
    pub mtimeMs: i64,
    pub mode: u32,
    pub linkTarget: Option<String>,
}

impl Entry {
    pub(crate) fn exec(&self) -> bool {
        self.mode & 0o111 != 0
    }
}

pub(crate) fn nowMs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 本机日期目录名（`YYYY-MM-DD`，按 UTC 日历，仅用于回收目录分组）。
pub(crate) fn dateDir(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// 1970-01-01 起的天数转公历年月日。
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
