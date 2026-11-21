use crate::{layout::Layout, window};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::AppHandle;

pub struct Backend {
    child: Mutex<Option<Child>>,
    input: Mutex<Option<Arc<Mutex<ChildStdin>>>>,
}

impl Backend {
    pub fn new() -> Self {
        Self {
            child: Mutex::new(None),
            input: Mutex::new(None),
        }
    }

    pub fn start(&self, app: &AppHandle, layout: Layout) -> io::Result<()> {
        let mut command = Command::new(&layout.bun);
        command
            .arg(layout.assets.join("sidecar.js"))
            .arg(&layout.install)
            .current_dir(&layout.root)
            .env_remove("CODA_UPDATE_TRANSACTION")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(debug_assertions)]
        for (key, name) in [("CODA_DATA_DIR", "data"), ("CODA_BOT_HOME", "bots")] {
            if std::env::var_os(key).is_none_or(|v| v.is_empty()) {
                command.env(key, layout.install.join(".tauriDev").join(name));
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn()?;
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let input = Arc::new(Mutex::new(child.stdin.take().unwrap()));
        // 弱參照只屬於這一代 Bun，不把晚到的回覆寫入下一代，也不阻止 stop 關閉 stdin。
        let reply = Arc::downgrade(&input);
        *self.input.lock().unwrap() = Some(input);
        *self.child.lock().unwrap() = Some(child);
        let key = uuid::Uuid::new_v4().to_string();
        self.send(json!({"type":"boot", "key":key, "pluginHost":1}))?;
        let handle = app.clone();
        thread::spawn(move || {
            // 子程序的 stdout 也可能收到套件輸出。只有帶啟動時經私管道交付的隨機前綴才是控制幀。
            let prefix = format!("{key} ");
            let mut line = Vec::new();
            let result = (|| -> io::Result<()> {
                let mut supervisor = coda_host::control::Supervisor::default();
                loop {
                    line.clear();
                    let count = (&mut stdout).take(65537).read_until(b'\n', &mut line)?;
                    if count == 0 {
                        break;
                    }
                    if !line.ends_with(b"\n") {
                        stdout.skip_until(b'\n')?;
                        continue;
                    }
                    if let Some(frame) = line.strip_prefix(prefix.as_bytes()) {
                        let frame: Value = serde_json::from_slice(frame)?;
                        if frame["type"] == "pluginHost" {
                            let answer = tauri::async_runtime::block_on(supervisor.handle(&frame));
                            if let Some(input) = reply.upgrade() {
                                Self::write(&input, &answer)?;
                            }
                            continue;
                        }
                        let event = serde_json::from_value(frame)?;
                        window::event(&handle, event).map_err(io::Error::other)?;
                    }
                }
                Ok(())
            })();
            if let Err(error) = result {
                eprintln!("桌面子程序連線失敗：{error}");
            }
            handle.exit(1);
        });
        Ok(())
    }

    pub fn send(&self, message: Value) -> io::Result<()> {
        let lock = self.input.lock().unwrap();
        let stdin = lock
            .as_ref()
            .ok_or_else(|| io::Error::other("桌面子程序尚未啟動"))?;
        Self::write(stdin, &message)
    }

    fn write(input: &Mutex<ChildStdin>, message: &Value) -> io::Result<()> {
        let mut stdin = input.lock().unwrap();
        serde_json::to_writer(&mut *stdin, message)?;
        stdin.write_all(b"\n")?;
        stdin.flush()
    }

    pub fn stop(&self) {
        self.input.lock().unwrap().take(); // EOF 也處理父程序異常退出。
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Err(_) => break,
                    _ => thread::sleep(Duration::from_millis(40)),
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
