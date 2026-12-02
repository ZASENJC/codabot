use crate::{
    page::Approval,
    update::{Fault, command, helper_name, valid_transaction},
};
use serde::Deserialize;
use std::{
    ffi::OsStr,
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};
use tauri::AppHandle;

#[derive(Deserialize)]
pub struct Armed {
    transaction: String,
    helper: PathBuf,
}
pub struct Handoff {
    child: Child,
    input: ChildStdin,
    lines: mpsc::Receiver<String>,
    /// 頁面發起的更新必須持有主頁的退出批准；啟動時安裝尚無頁面與待保存的工作，為 `None`。
    approval: Option<Approval>,
}

impl Handoff {
    pub fn start(app: &AppHandle, arm: Armed, approval: Option<Approval>) -> Result<Self, Fault> {
        let path = arm.helper;
        let parent = path
            .parent()
            .ok_or_else(|| Fault::local("交易助手沒有父目錄"))?;
        if !valid_transaction(&arm.transaction)
            || !path.is_absolute()
            || path.file_name() != Some(OsStr::new(helper_name()))
            || parent.file_name() != Some(OsStr::new(&format!("tauri-{}", arm.transaction)))
        {
            return Err(Fault::local("交易助手回傳無效資訊"));
        }
        if let Some(approval) = &approval {
            approval.check(app)?;
        }
        let mut child = command(&path)
            .args(["run", &std::process::id().to_string()])
            .current_dir(parent)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let input = child.stdin.take().unwrap();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut out = BufReader::new(stdout);
            for _ in 0..2 {
                let mut line = String::new();
                if (&mut out).take(32).read_line(&mut line).is_err()
                    || line.is_empty()
                    || tx.send(line).is_err()
                {
                    break;
                }
            }
        });
        let error = thread::spawn(move || {
            BufReader::new(stderr)
                .lines()
                .map_while(Result::ok)
                .last()
                .unwrap_or_default()
        });
        let mut handoff = Self {
            child,
            input,
            lines: rx,
            approval,
        };
        let result = (|| -> Result<(), Fault> {
            if handoff
                .lines
                .recv_timeout(Duration::from_secs(120))
                .as_deref()
                != Ok("ready\n")
            {
                return Err(Fault::local("交易助手未回報 ready"));
            }
            if let Some(approval) = &handoff.approval {
                approval.check(app)?;
            }
            Ok(())
        })();
        if let Err(original) = result {
            handoff.cancel()?;
            let line = error.join().unwrap_or_default();
            return Err(serde_json::from_str(&line).unwrap_or(original));
        }
        Ok(handoff)
    }
    pub fn can_exit(&mut self, app: &AppHandle) -> io::Result<()> {
        if self.child.try_wait()?.is_some() {
            return Err(io::Error::other("交易助手已結束"));
        }
        match &self.approval {
            Some(approval) => approval.check(app),
            None => Ok(()),
        }
    }
    pub fn commit(&mut self) -> io::Result<()> {
        self.input.write_all(b"commit\n")?;
        self.input.flush()?;
        if self.lines.recv_timeout(Duration::from_secs(10)).as_deref() != Ok("armed\n") {
            return Err(io::Error::other("交易助手未回報 armed"));
        }
        Ok(())
    }
    pub fn cancel(&mut self) -> io::Result<()> {
        let _ = self.input.write_all(b"cancel\n");
        let _ = self.input.flush();
        let until = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < until {
            if self.child.try_wait()?.is_some() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(40));
        }
        self.child.kill()?;
        self.child.wait().map(|_| ())
    }
}
