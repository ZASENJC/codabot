//! 發布工具：基線讀取與簽名核對與客戶端共用，不上傳任何資料。
#![allow(non_snake_case)]
use coda_core::update::{Feed, archiveLimit, inspectArchive, writePatch};
use std::{
    env,
    error::Error,
    fs::File,
    io::{self, Read, Seek},
    path::Path,
};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !matches!(args.len(), 2 | 6) {
        return Err(
            "pack <新 tar> <輸出 .tar.zst> [<來源> <舊版本> <舊 hash> <輸出 .patch>]".into(),
        );
    }
    let tar = Path::new(&args[0]);
    let mut input = File::open(tar)?;
    let size = input.metadata()?.len();
    if !(1..=archiveLimit).contains(&size) {
        return Err("來源 tar 超過客戶端完整包上限或為空".into());
    }
    let archive = inspectArchive(&mut input, env::consts::OS)?;
    input.rewind()?;
    let mut encoder = zstd::stream::write::Encoder::new(File::create_new(&args[1])?, 8)?;
    if io::copy(&mut (&mut input).take(archiveLimit + 1), &mut encoder)? != size {
        return Err("來源 tar 在封裝期間改變".into());
    }
    let compressed = encoder.finish()?;
    if compressed.metadata()?.len() > archiveLimit {
        return Err("完整壓縮包超過客戶端下載上限".into());
    }
    compressed.sync_all()?;
    if let [_, _, base, version, hash, patch] = args.as_slice() {
        let previous = Feed::check(base, "stable", version, Some(archive.layout))?;
        if previous.target().version() != version || previous.target().hash() != hash {
            return Err("建置中基線已改變，未產生補丁".into());
        }
        let baseline = previous.fullArchive(tar.parent().ok_or("缺少暫存目錄")?)?;
        let output = File::create_new(patch)?;
        writePatch(baseline.path(), tar, &output)?;
        output.sync_all()?;
    }
    Ok(())
}
