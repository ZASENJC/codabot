use std::cell::Cell;
thread_local! {
    static ENABLED:Cell<bool>=const{Cell::new(false)};
    static LAST:Cell<[usize;8]>=const{Cell::new([101;8])};
}
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace=globalThis,js_name=codaProgress)]
    fn notify(stage: &str, done: usize, total: usize);
}
pub fn enable() {
    ENABLED.with(|v| v.set(true));
    LAST.with(|v| v.set([101; 8]));
}
pub fn report(stage: &'static str, done: usize, total: usize) {
    if total == 0 || !ENABLED.with(Cell::get) {
        return;
    }
    let percent = ((done as u64 * 100) / total as u64).min(100) as usize;
    let index = match stage {
        "read" => 0,
        "decode" => 1,
        "resample" => 2,
        "encode" => 3,
        "edit" => 4,
        "transform" => 5,
        "spectrum" => 6,
        _ => 7,
    };
    let changed = LAST.with(|cell| {
        let mut values = cell.get();
        if values[index] != 101 && percent <= values[index] {
            false
        } else {
            values[index] = percent;
            cell.set(values);
            true
        }
    });
    if changed {
        #[cfg(target_arch = "wasm32")]
        notify(stage, done.min(total), total);
    }
}
