//! 宿主对插件能力的授予。清单只是申请，不因文件头或安装成功放行。
use coda_contracts::HostCapabilities;

/// 取得发行身份（随包同名文件字节完全一致）的内置插件授予其申请的全部能力；
/// 其他插件在 N2-D 的安装授权记录落地前一律不授予任何能力，交集为空。
/// ACT: 用户逐项授权的记录与界面属于 N2-D；这里不提供旁路。
pub(super) fn granted(declared: &HostCapabilities, builtin: bool) -> HostCapabilities {
    if builtin {
        declared.clone()
    } else {
        HostCapabilities::default()
    }
}
