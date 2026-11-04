mod archive;
mod block_store;
mod codecs;
mod decode;
pub mod dsp;
mod progress;
mod resample;
mod samples;
mod spectrum;
mod stretch;
use dsp::{Edit, Pcm};
use std::rc::Rc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct AudioProject {
    sources: Vec<Rc<Pcm>>,
    current: Rc<Pcm>,
    last_edit: Option<Edit>,
}
#[wasm_bindgen]
impl AudioProject {
    pub fn enable_storage() {
        block_store::enable();
    }
    pub fn enable_progress() {
        progress::enable();
    }
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Result<AudioProject, JsValue> {
        Self::from_bytes(bytes).map_err(|e| JsValue::from_str(&e))
    }
    pub fn spectrum(&self, size: usize, logarithmic: bool) -> Result<String, JsValue> {
        let result = spectrum::analyze(&self.current, size, logarithmic)
            .map_err(|e| JsValue::from_str(&e))?;
        block_store::check().map_err(|e| JsValue::from_str(&e))?;
        serde_json::to_string(&result).map_err(|_| JsValue::from_str("频谱结果无效。"))
    }
    #[cfg(target_arch = "wasm32")]
    pub fn from_reader(length: u32) -> Result<AudioProject, JsValue> {
        let pcm = Rc::new(
            decode::decode_source(decode::BrowserSource::new(length))
                .map_err(|e| JsValue::from_str(&e))?,
        );
        Ok(Self {
            sources: vec![pcm.clone()],
            current: pcm,
            last_edit: None,
        })
    }
    #[cfg(target_arch = "wasm32")]
    pub fn add_reader(&mut self, length: u32) -> Result<usize, JsValue> {
        let pcm = decode::decode_source(decode::BrowserSource::new(length))
            .map_err(|e| JsValue::from_str(&e))?;
        self.add_pcm(pcm).map_err(|e| JsValue::from_str(&e))
    }
    pub fn formats() -> String {
        serde_json::to_string(codecs::FORMATS).unwrap_or_default()
    }
    pub fn summary(&self) -> Result<String, JsValue> {
        let mut summary = self.current.summary();
        if let Some(Edit::Fade {
            seconds,
            fade_in,
            curve,
        }) = &self.last_edit
        {
            summary.envelope = self.current.fade_envelope(*seconds, *fade_in, *curve);
        }
        block_store::check().map_err(|e| JsValue::from_str(&e))?;
        serde_json::to_string(&summary).map_err(|_| JsValue::from_str("音频摘要无效。"))
    }
    pub fn add(&mut self, bytes: Vec<u8>) -> Result<usize, JsValue> {
        let pcm = decode::decode(bytes).map_err(|e| JsValue::from_str(&e))?;
        self.add_pcm(pcm).map_err(|e| JsValue::from_str(&e))
    }
    pub fn render(&mut self, edits: &str) -> Result<(), JsValue> {
        self.render_inner(edits).map_err(|e| JsValue::from_str(&e))
    }
    pub fn preview(&self) -> Result<Vec<u8>, JsValue> {
        codecs::preview(&self.current).map_err(|e| JsValue::from_str(&e))
    }
    pub fn export(&self, options: &str) -> Result<Vec<u8>, JsValue> {
        self.export_inner(options)
            .map_err(|e| JsValue::from_str(&e))
    }
    pub fn split(&self, seconds: f64, second: bool) -> Result<Vec<u8>, JsValue> {
        let frame = dsp::frame_at(&self.current, seconds).map_err(|e| JsValue::from_str(&e))?;
        if frame == 0 || frame == self.current.frames() {
            return Err(JsValue::from_str("分割点必须在音频内部。"));
        }
        let at = frame * self.current.channels;
        let range = if second {
            at..self.current.samples.len()
        } else {
            0..at
        };
        let pcm = Pcm {
            rate: self.current.rate,
            channels: self.current.channels,
            samples: self.current.samples.slice(range),
        };
        codecs::preview(&pcm).map_err(|e| JsValue::from_str(&e))
    }
}
impl AudioProject {
    fn add_pcm(&mut self, pcm: Pcm) -> Result<usize, String> {
        if self.sources.len() >= 16 {
            return Err("最多拼接 16 个文件。".into());
        }
        if self.sources.iter().map(|s| s.samples.len()).sum::<usize>() + pcm.samples.len()
            > dsp::MAX_SAMPLES
        {
            return Err("拼接素材合计超过 256 MiB。".into());
        }
        self.sources.push(Rc::new(pcm));
        Ok(self.sources.len() - 1)
    }
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, String> {
        let pcm = Rc::new(decode::decode(bytes)?);
        Ok(Self {
            sources: vec![pcm.clone()],
            current: pcm,
            last_edit: None,
        })
    }
    pub fn render_inner(&mut self, edits: &str) -> Result<(), String> {
        let edits: Vec<Edit> = serde_json::from_str(edits).map_err(|_| "剪辑参数无效。")?;
        if edits.len() > 100 {
            return Err("最多保留 100 步操作，请导出后重新打开。".into());
        }
        if edits.is_empty() {
            self.current = self.sources[0].clone();
            self.last_edit = None;
            return Ok(());
        }
        let mut pcm = self.sources[0].as_ref().clone();
        let sources = self.sources.iter().map(Rc::as_ref).collect::<Vec<_>>();
        for edit in &edits {
            dsp::apply(&mut pcm, edit, &sources)?;
        }
        self.current = Rc::new(pcm);
        self.last_edit = edits.last().cloned();
        Ok(())
    }
    pub fn export_inner(&self, options: &str) -> Result<Vec<u8>, String> {
        let options: codecs::Options =
            serde_json::from_str(options).map_err(|_| "导出参数无效。")?;
        let bytes = codecs::encode(&self.current, &options)?;
        block_store::check()?;
        Ok(bytes)
    }
}



#[wasm_bindgen]
pub struct AudioArchive {
    files: Vec<(String, Vec<u8>)>,
}
#[wasm_bindgen]
impl AudioArchive {
    #[wasm_bindgen(constructor)]
    pub fn new() -> AudioArchive {
        Self { files: Vec::new() }
    }
    pub fn add(&mut self, name: String, bytes: Vec<u8>) -> Result<(), JsValue> {
        if self.files.len() >= 16
            || self.files.iter().map(|(_, b)| b.len()).sum::<usize>() + bytes.len()
                > 128 * 1024 * 1024
        {
            return Err(JsValue::from_str("打包结果超过数量或内存限制。"));
        }
        if name.is_empty() || name.len() > 512 || name.contains(['/', '\\']) {
            return Err(JsValue::from_str("下载文件名无效。"));
        }
        self.files.push((name, bytes));
        Ok(())
    }
    pub fn finish(&self) -> Result<Vec<u8>, JsValue> {
        archive::zip(&self.files).ok_or_else(|| JsValue::from_str("打包失败，请分别下载文件。"))
    }
}
impl Default for AudioArchive {
    fn default() -> Self {
        Self::new()
    }
}


