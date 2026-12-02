//! Coda for Work 专属后端定义与逻辑：工作台模块包规格、最近工程列表规范化与 Work 路由判定辅助。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod projects;

use coda_core::update::ModuleSpec;

/// Coda for Work 前端模块包规格（与 `@coda/contracts/desktop` 的 `workbenchHostVersion = 5` 同步）。
pub const workbenchSpec: ModuleSpec<'static> = ModuleSpec {
    kind: "workbench",
    expectedHostVersion: 5,
    jsName: "workbench.js",
    cssName: "workbench.css",
};

fn matchesPrefix(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// 判定请求路径是否属于 Coda for Work 专属后端接口。
pub fn isWorkRoutePath(path: &str) -> bool {
    let normalized = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
    [
        "/api/workbench",
        "/api/nodes",
        "/api/ext",
        "/api/agents",
        "/api/teams",
        "/a2a",
    ]
    .into_iter()
    .any(|prefix| matchesPrefix(&normalized, prefix))
}
