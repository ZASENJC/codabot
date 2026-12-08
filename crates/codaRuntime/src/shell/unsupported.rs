//! 手机本机（Android）不提供终端与后台服务：保留与桌面同名的入口，供共用代码编译。
//! `descriptor()` 在这些平台返回 `None`，`bash` 工具不会登记，下面的入口只在异常调用时返回明确错误。
#![allow(non_snake_case)]

use super::ShellRequest;
use serde_json::Value;
use std::io;

const unsupportedText: &str = "手机本机不提供终端";

pub fn runShell(
    _request: ShellRequest<'_>,
    _cancelled: impl Fn() -> bool,
    _onUpdate: Option<&mut dyn FnMut(Value)>,
) -> io::Result<Value> {
    Err(io::Error::new(io::ErrorKind::Unsupported, unsupportedText))
}

pub mod services {
    use serde_json::{Value, json};
    use std::{
        io,
        path::{Path, PathBuf},
    };

    /// 服务归属：与桌面同形，手机上没有任何服务挂在它下面。
    #[derive(Clone, PartialEq, Eq, Hash, Debug)]
    pub struct Owner {
        pub workspace: PathBuf,
        pub file: String,
    }

    pub fn start(
        _owner: &Owner,
        _command: &str,
        _cwd: &Path,
        _shellPath: Option<&Path>,
        _cancelled: impl Fn() -> bool,
    ) -> io::Result<Value> {
        Err(io::Error::new(io::ErrorKind::Unsupported, super::unsupportedText))
    }

    pub fn read(_owner: &Owner, _id: Option<&str>) -> Value {
        json!({ "services": [] })
    }

    pub fn stop(_owner: &Owner, _id: &str) -> Option<Value> {
        None
    }

    pub fn stopTool(_owner: &Owner, id: &str) -> Value {
        json!({ "id": id, "stopped": false, "error": super::unsupportedText })
    }

    pub fn stopAll(_owner: &Owner) {}

    pub fn list(_owner: &Owner) -> Value {
        Value::Array(Vec::new())
    }

    pub fn runningSessions(_workspace: &Path) -> Vec<String> {
        Vec::new()
    }

    pub fn view(_owner: &Owner, _id: &str) -> Option<Value> {
        None
    }
}
