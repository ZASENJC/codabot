//! Worker-private temporary PCM storage. Native checks use in-memory blocks.
use std::cell::{Cell, RefCell};
thread_local! {
    static ENABLED:Cell<bool>=const{Cell::new(false)};
    static ERROR:RefCell<Option<String>>=const{RefCell::new(None)};
    static CACHE:RefCell<Vec<(u32,Vec<f32>)>>=const{RefCell::new(Vec::new())};
}
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch,js_namespace=globalThis,js_name=codaWriteBlock)]
    fn write_block(values: &[f32]) -> Result<u32, wasm_bindgen::JsValue>;
    #[wasm_bindgen(catch,js_namespace=globalThis,js_name=codaReadBlock)]
    fn read_block(id: u32, len: u32) -> Result<Vec<f32>, wasm_bindgen::JsValue>;
    #[wasm_bindgen(catch,js_namespace=globalThis,js_name=codaReleaseBlock)]
    fn release_block(id: u32) -> Result<(), wasm_bindgen::JsValue>;
}
pub fn enable() {
    ENABLED.with(|v| v.set(true));
}
pub fn enabled() -> bool {
    ENABLED.with(Cell::get)
}
pub fn has_error() -> bool {
    ERROR.with(|v| v.borrow().is_some())
}
pub fn check() -> Result<(), String> {
    ERROR.with(|v| match v.borrow().clone() {
        Some(e) => Err(e),
        None => Ok(()),
    })
}
fn failed() {
    ERROR.with(|v| {
        *v.borrow_mut() = Some("本机临时缓存不可用或空间不足，请清空工具后重新打开。".into())
    });
}
#[derive(Debug)]
pub struct DiskBlock {
    pub id: u32,
    pub len: usize,
}
impl Drop for DiskBlock {
    fn drop(&mut self) {
        CACHE.with(|c| c.borrow_mut().retain(|(id, _)| *id != self.id));
        #[cfg(target_arch = "wasm32")]
        let _ = release_block(self.id);
    }
}
pub fn write(values: &[f32]) -> Option<DiskBlock> {
    #[cfg(target_arch = "wasm32")]
    if enabled() {
        return match write_block(values) {
            Ok(id) => Some(DiskBlock {
                id,
                len: values.len(),
            }),
            Err(_) => {
                failed();
                None
            }
        };
    }
    let _ = values;
    None
}
pub fn read(block: &DiskBlock) -> Vec<f32> {
    #[cfg(target_arch = "wasm32")]
    if let Ok(values) = read_block(block.id, block.len as u32) {
        if values.len() == block.len {
            return values;
        }
    }
    failed();
    vec![0.0; block.len]
}
pub fn at(block: &DiskBlock, index: usize) -> f32 {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((id, data)) = cache.last() {
            if *id == block.id {
                return data[index];
            }
        }
        let data = if let Some(at) = cache.iter().position(|(id, _)| *id == block.id) {
            cache.remove(at).1
        } else {
            read(block)
        };
        let value = data[index];
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push((block.id, data));
        value
    })
}
