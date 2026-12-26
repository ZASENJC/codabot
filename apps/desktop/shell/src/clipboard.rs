#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(not(target_os = "linux"))]
mod nativeClipboard {
    use arboard::{Clipboard, Error};
    use serde_json::Value;
    use std::sync::Mutex;

    // Windows 不允许并行打开：保留单个实例并串行访问。
    // ACT: macOS / Windows 暂只承接文字读写；图片剪贴板需要时启用 arboard 的 image-data 再补。
    static shared: Mutex<Option<Clipboard>> = Mutex::new(None);

    fn withClipboard(
        keepOnError: bool,
        run: impl FnOnce(&mut Clipboard) -> Result<Value, Error>,
    ) -> Result<Value, String> {
        let mut slot = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut clipboard = match slot.take() {
            Some(clipboard) => clipboard,
            None => Clipboard::new().map_err(|err| err.to_string())?,
        };
        let result = run(&mut clipboard);
        // 写入出错时丢弃实例、下次重建，避免失效的系统连接一直卡住；
        // 读取出错保留实例，以免本进程托管的已复制内容随之丢失。
        if result.is_ok() || keepOnError {
            *slot = Some(clipboard);
        }
        result.map_err(|err| err.to_string())
    }

    pub fn readText() -> Result<Option<String>, String> {
        let value = withClipboard(true, |clipboard| match clipboard.get_text() {
            Ok(text) => Ok(Value::String(text)),
            Err(Error::ContentNotAvailable) => Ok(Value::Null),
            Err(err) => Err(err),
        })?;
        Ok(value.as_str().map(str::to_owned))
    }

    pub fn writeText(text: &str) -> Result<(), String> {
        withClipboard(false, |clipboard| {
            clipboard.set_text(text).map(|()| Value::Null)
        })?;
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
pub use nativeClipboard::{readText, writeText};

#[cfg(target_os = "linux")]
mod linuxClipboard {
    use gdk_pixbuf::prelude::PixbufLoaderExt;
    use std::{cell::RefCell, time::Duration};
    use tauri::AppHandle;

    const mainThreadTimeout: Duration = Duration::from_secs(5);
    type ReplySlot<T> = RefCell<Option<tokio::sync::oneshot::Sender<Result<T, String>>>>;

    async fn awaitMainResult<T>(
        rx: tokio::sync::oneshot::Receiver<Result<T, String>>,
    ) -> Result<T, String> {
        match tokio::time::timeout(mainThreadTimeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("系统剪贴板主线程通道已关闭".to_owned()),
            Err(_) => Err("系统剪贴板操作超时".to_owned()),
        }
    }

    async fn runOnMain<T, F>(app: &AppHandle, task: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(task());
        })
        .map_err(|err| format!("调度系统剪贴板主线程操作失败：{err}"))?;
        awaitMainResult(rx).await
    }

    async fn requestOnMain<T, F>(app: &AppHandle, start: F) -> Result<T, String>
    where
        T: Send + 'static,
        F: FnOnce(gtk::Clipboard, ReplySlot<T>) + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let txSlot = RefCell::new(Some(tx));
            match defaultClipboard() {
                Ok(clipboard) => start(clipboard, txSlot),
                Err(err) => {
                    if let Some(sender) = txSlot.borrow_mut().take() {
                        let _ = sender.send(Err(err));
                    }
                }
            }
        })
        .map_err(|err| format!("调度系统剪贴板主线程操作失败：{err}"))?;
        awaitMainResult(rx).await
    }

    fn defaultClipboard() -> Result<gtk::Clipboard, String> {
        let display = gdk::Display::default()
            .ok_or_else(|| "无法获取图形显示连接（DISPLAY / WAYLAND_DISPLAY）".to_owned())?;
        gtk::Clipboard::default(&display).ok_or_else(|| "无法访问系统剪贴板".to_owned())
    }

    pub async fn readText(app: &AppHandle) -> Result<Option<String>, String> {
        // 使用非阻塞回调 `request_text`，绝不调用嵌套 `gtk_main()` 的 `wait_for_text`，
        // 避免对方剪贴板持有进程无响应时冻结整个桌面主线程。
        requestOnMain(app, |clipboard, txSlot| {
            clipboard.request_text(move |_, text| {
                if let Some(tx) = txSlot.borrow_mut().take() {
                    let _ = tx.send(Ok(text.map(str::to_owned)));
                }
            });
        })
        .await
    }

    pub async fn writeText(app: &AppHandle, text: String) -> Result<(), String> {
        runOnMain(app, move || {
            let clipboard = defaultClipboard()?;
            clipboard.set_text(&text);
            clipboard.store();
            Ok(())
        })
        .await
    }

    pub async fn readImage(app: &AppHandle) -> Result<Option<Vec<u8>>, String> {
        // 使用非阻塞回调 `request_image`，避免 `wait_for_image` 嵌套主循环阻塞 UI。
        requestOnMain(app, |clipboard, txSlot| {
            clipboard.request_image(move |_, pixbuf| {
                let result = match pixbuf {
                    None => Ok(None),
                    Some(pixbuf) => pixbuf
                        .save_to_bufferv("png", &[])
                        .map(Some)
                        .map_err(|err| format!("编码剪贴板图片为 PNG 失败：{err}")),
                };
                if let Some(tx) = txSlot.borrow_mut().take() {
                    let _ = tx.send(result);
                }
            });
        })
        .await
    }

    pub async fn writeImage(app: &AppHandle, png: Vec<u8>) -> Result<(), String> {
        if png.is_empty() {
            return Err("图片数据为空".to_owned());
        }
        runOnMain(app, move || {
            let loader = gdk_pixbuf::PixbufLoader::with_type("png")
                .map_err(|err| format!("初始化 PNG 图片解码器失败：{err}"))?;
            if let Err(err) = loader.write(&png) {
                let _ = loader.close();
                return Err(format!("解析剪贴板图片失败：{err}"));
            }
            loader
                .close()
                .map_err(|err| format!("完成解析剪贴板图片失败：{err}"))?;
            let pixbuf = loader
                .pixbuf()
                .ok_or_else(|| "未能从图片数据解码出有效像素图像".to_owned())?;
            let clipboard = defaultClipboard()?;
            clipboard.set_image(&pixbuf);
            clipboard.store();
            Ok(())
        })
        .await
    }
}

#[cfg(target_os = "linux")]
pub use linuxClipboard::{readImage, readText, writeImage, writeText};
