//! Headless development parent. Only starts the fixed, trusted source entry.
#![allow(non_snake_case)]
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use coda_host::control::Supervisor;
use futures_util::StreamExt;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use std::{
    io,
    path::Path,
    process::{ExitCode, Stdio},
};
use tokio::{io::AsyncWriteExt, process::Command};
use tokio_util::codec::{FramedRead, LinesCodec};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let mut secret = [0; 32];
    SystemRandom::new()
        .fill(&mut secret)
        .map_err(|_| io::Error::other("Random source unavailable"))?;
    let key = URL_SAFE_NO_PAD.encode(secret);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/server");
    let mut child = Command::new("bun")
        .arg("src/supervised.ts")
        .current_dir(root)
        .env("NODE_ENV", "dev")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(format!("{}\n", json!({"type":"boot","pluginHost":1,"key":key})).as_bytes())
        .await?;
    let prefix = format!("{key} ");
    let mut lines = FramedRead::new(
        child.stdout.take().unwrap(),
        LinesCodec::new_with_max_length(256 * 1024),
    );
    let mut supervisor = Supervisor::default();
    while let Some(line) = lines.next().await {
        let line = line?;
        if let Some(data) = line.strip_prefix(&prefix) {
            let frame: Value = serde_json::from_str(data)?;
            let reply = supervisor.handle(&frame).await;
            input.write_all(format!("{reply}\n").as_bytes()).await?;
        } else if !line.contains(&key) {
            // A damaged or interleaved control line must never become a log line.
            println!("{line}");
        }
    }
    drop(supervisor);
    Ok(if child.wait().await?.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
