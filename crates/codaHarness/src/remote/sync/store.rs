//! 绑定索引 `syncBindings/index.json`（原子写入）与每个绑定的目录布局（设计 §3.1）。

use super::super::RemoteError;
use super::super::syncApi::SyncBinding;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
struct IndexFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    bindings: Vec<SyncBinding>,
}

pub(crate) struct BindingStore {
    root: PathBuf,
    list: Mutex<Vec<SyncBinding>>,
}

impl BindingStore {
    pub(crate) fn load(harnessDir: &Path) -> Self {
        let root = harnessDir.join("syncBindings");
        let list = std::fs::read(root.join("index.json")).ok().and_then(|b| serde_json::from_slice::<IndexFile>(&b).ok()).map(|f| f.bindings).unwrap_or_default();
        Self { root, list: Mutex::new(list) }
    }

    /// 删除绑定后留存同步记录的目录（与 `syncBindings/` 同级）。
    pub(crate) fn recordDir(&self) -> PathBuf {
        self.root.with_file_name("syncRecords")
    }

    pub(crate) fn all(&self) -> Vec<SyncBinding> {
        self.list.lock().clone()
    }

    /// 插入或替换，并原子落盘。
    pub(crate) fn put(&self, binding: SyncBinding) -> Result<(), RemoteError> {
        let mut list = self.list.lock();
        match list.iter_mut().find(|b| b.bindingId == binding.bindingId) {
            Some(slot) => *slot = binding,
            None => list.push(binding),
        }
        self.write(&list)
    }

    pub(crate) fn remove(&self, bindingId: &str) -> Result<(), RemoteError> {
        let mut list = self.list.lock();
        list.retain(|b| b.bindingId != bindingId);
        self.write(&list)
    }

    fn write(&self, list: &[SyncBinding]) -> Result<(), RemoteError> {
        let fail = |_| RemoteError::new(500, None, "无法写入同步绑定索引");
        std::fs::create_dir_all(&self.root).map_err(fail)?;
        let mut value = serde_json::to_value(IndexFile { version: 1, bindings: list.to_vec() }).map_err(|_| RemoteError::new(500, None, "无法序列化同步绑定索引"))?;
        // 2026-12-10 之前的版本读索引时 `delivery` 是必填字段，缺了整份索引读不出来；照旧写一个常量，退回旧版本时绑定不丢（新版读入时忽略）
        if let Some(bindings) = value.get_mut("bindings").and_then(serde_json::Value::as_array_mut) {
            for binding in bindings.iter_mut().filter_map(serde_json::Value::as_object_mut) {
                binding.insert("delivery".to_owned(), serde_json::Value::from("mirror"));
            }
        }
        let bytes = serde_json::to_vec_pretty(&value).map_err(|_| RemoteError::new(500, None, "无法序列化同步绑定索引"))?;
        let temp = self.root.join(format!("index.json.{}.tmp", uuid::Uuid::new_v4().simple()));
        std::fs::write(&temp, bytes).map_err(fail)?;
        std::fs::rename(&temp, self.root.join("index.json")).map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            fail(e)
        })
    }

    pub(crate) fn bindingDir(&self, bindingId: &str) -> PathBuf {
        self.root.join(bindingId)
    }
}

/// 两个本机路径是否指向同一目录（按 `PathKey` 折叠大小写与规范化）。
pub(crate) fn sameDirectory(a: &str, b: &str) -> bool {
    use coda_core::storage::PathKey;
    match (PathKey::resolve(Path::new(a)), PathKey::resolve(Path::new(b))) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

/// `inner` 是否位于 `outer` 之内（含相等）。
pub(crate) fn containsDirectory(outer: &str, inner: &str) -> bool {
    use coda_core::storage::PathKey;
    match (PathKey::resolve(Path::new(outer)), PathKey::resolve(Path::new(inner))) {
        (Ok(x), Ok(y)) => x.isPrefixOf(&y),
        _ => inner.starts_with(outer),
    }
}
