//! 發布工具：基線讀取與簽名核對與客戶端共用，不上傳任何資料。
#![allow(non_snake_case)]
use coda_core::update::{AppTarget, Feed, archiveLimit, inspectArchiveAnyApp, writePatch};
use serde::Deserialize;
use std::{
    env,
    error::Error,
    fs::File,
    io::{self, Read, Seek},
    path::Path,
};

#[derive(Deserialize)]
struct ArchiveIdentity {
    identifier: String,
}

fn resolveAppTarget(info: &[u8]) -> Result<AppTarget, Box<dyn Error>> {
    let parsed: ArchiveIdentity = serde_json::from_slice(info)?;
    if option_env!("CODA_APP_PRODUCT").is_some() || option_env!("CODA_APP_IDENTIFIER").is_some() {
        let configured = AppTarget::current()?;
        if parsed.identifier != configured.identifier() {
            return Err("來源 tar 內的應用識別碼與打包設定不符".into());
        }
        return Ok(configured);
    }
    Ok(AppTarget::fromIdentifier(&parsed.identifier)?)
}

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
    let (detectedApp, archive) = inspectArchiveAnyApp(&mut input, env::consts::OS)?;
    let app = resolveAppTarget(&archive.info)?;
    if app != detectedApp {
        return Err("來源 tar 頂層目錄與 version.json 應用識別碼不符".into());
    }
    input.rewind()?;
    let deltaArgs = match args.as_slice() {
        [_, _, base, version, hash, patch] => Some((
            base.as_str(),
            version.as_str(),
            hash.as_str(),
            patch.as_str(),
            tar.parent().ok_or("缺少暫存目錄")?,
        )),
        _ => None,
    };
    // 下載並驗簽上一版基線主要是網路耗時，與本機 zstd 壓縮完整包並行重疊執行。
    let (compressResult, fetchedBaseline) = std::thread::scope(|scope| {
        let fetch = deltaArgs.map(|(base, version, hash, _, scratchDir)| {
            let layout = archive.layout;
            let appRef = &app;
            scope.spawn(move || {
                let previous = Feed::checkForApp(base, "stable", version, Some(layout), appRef)
                    .map_err(|e| e.to_string())?;
                if previous.target().version() != version
                    || previous.target().hash() != hash
                    || previous.target().identifier() != appRef.identifier()
                {
                    return Err("建置中基線已改變，未產生補丁".to_owned());
                }
                previous.fullArchive(scratchDir).map_err(|e| e.to_string())
            })
        });
        let compressResult: Result<(), Box<dyn Error>> = (|| {
            let mut encoder = zstd::stream::write::Encoder::new(File::create_new(&args[1])?, 8)?;
            if io::copy(&mut (&mut input).take(archiveLimit + 1), &mut encoder)? != size {
                return Err("來源 tar 在封裝期間改變".into());
            }
            let compressed = encoder.finish()?;
            if compressed.metadata()?.len() > archiveLimit {
                return Err("完整壓縮包超過客戶端下載上限".into());
            }
            compressed.sync_all()?;
            Ok(())
        })();
        let fetched = fetch.map(|handle| {
            handle
                .join()
                .map_err(|_| "下載基線執行緒異常結束".to_owned())
                .and_then(|res| res)
        });
        (compressResult, fetched)
    });
    compressResult?;
    if let (Some((_, _, _, patch, _)), Some(baseline)) = (deltaArgs, fetchedBaseline) {
        let baseline = baseline?;
        let output = File::create_new(patch)?;
        writePatch(baseline.path(), tar, &output)?;
        output.sync_all()?;
    }
    Ok(())
}
