//! Headless development parent. Only starts the fixed, trusted source entry.
#![allow(non_snake_case, non_upper_case_globals)]
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use coda_host::control::{Supervisor, controlChannelMaxLineBytes};
use futures_util::StreamExt;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use std::{
    io,
    path::Path,
    process::{ExitCode, Stdio},
};
use tokio::{
    io::AsyncWriteExt,
    process::{ChildStdin, Command},
    sync::mpsc::{self, error::TrySendError},
};
use tokio_util::{
    bytes::BytesMut,
    codec::{Decoder, FramedRead, LinesCodec, LinesCodecError},
};

const controlWriterQueueCapacity: usize = 256;

struct ControlLineCodec(LinesCodec);

impl Decoder for ControlLineCodec {
    type Item = String;
    type Error = LinesCodecError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        loop {
            match self.0.decode(src) {
                Ok(item) => return Ok(item),
                Err(LinesCodecError::MaxLineLengthExceeded) => {
                    // LinesCodec 已標記 is_discarding = true；原地續讀以丟棄該超長行剩餘位元組，
                    // 避免 FramedRead 進入 has_errored 而在下次 poll 回傳 None 誤判子進程 EOF。
                    continue;
                }
                Err(err @ LinesCodecError::Io(_)) => return Err(err),
            }
        }
    }

    fn decode_eof(&mut self, buf: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        loop {
            match self.0.decode_eof(buf) {
                Ok(item) => return Ok(item),
                Err(LinesCodecError::MaxLineLengthExceeded) => continue,
                Err(err @ LinesCodecError::Io(_)) => return Err(err),
            }
        }
    }
}

async fn writeControlLine(input: &mut ChildStdin, line: &str) -> io::Result<()> {
    input.write_all(line.as_bytes()).await?;
    input.flush().await
}

fn enqueueControlLine(writerTx: &mpsc::Sender<String>, line: String) -> bool {
    match writerTx.try_send(line) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            eprintln!("control writer queue full; dropping outbound frame");
            true
        }
        Err(TrySendError::Closed(_)) => false,
    }
}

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
    writeControlLine(
        &mut input,
        &format!("{}\n", json!({"type":"boot","pluginHost":1,"key":key})),
    )
    .await?;
    let (writerTx, mut writerRx) = mpsc::channel::<String>(controlWriterQueueCapacity);
    let writerTask = tokio::spawn(async move {
        while let Some(line) = writerRx.recv().await {
            if let Err(err) = writeControlLine(&mut input, &line).await {
                if err.kind() != io::ErrorKind::BrokenPipe {
                    eprintln!("control pipe write error: {}", err.kind());
                }
                break;
            }
        }
    });
    let prefix = format!("{key} ");
    let mut lines = FramedRead::new(
        child.stdout.take().unwrap(),
        ControlLineCodec(LinesCodec::new_with_max_length(controlChannelMaxLineBytes)),
    );
    let (mut supervisor, mut outbound) = Supervisor::withBridges();
    let mut outboundOpen = true;
    let mut loopErr: Option<io::Error> = None;
    loop {
        tokio::select! {
            frame = outbound.recv(), if outboundOpen => {
                match frame {
                    Some(wireOut) => {
                        let Ok(encoded) = serde_json::to_string(&wireOut) else {
                            continue;
                        };
                        if !enqueueControlLine(&writerTx, format!("{encoded}\n")) {
                            break;
                        }
                    }
                    None => {
                        outboundOpen = false;
                    }
                }
            }
            nextLine = lines.next() => {
                let Some(lineResult) = nextLine else {
                    break;
                };
                let line = match lineResult {
                    Ok(line) => line,
                    Err(LinesCodecError::MaxLineLengthExceeded) => continue,
                    Err(LinesCodecError::Io(err)) => {
                        if err.kind() != io::ErrorKind::BrokenPipe {
                            loopErr = Some(err);
                        }
                        break;
                    }
                };
                if let Some(data) = line.strip_prefix(&prefix) {
                    let Ok(frame) = serde_json::from_str::<Value>(data) else {
                        continue;
                    };
                    if Supervisor::isBridgeFrame(&frame) {
                        let _ = supervisor.handleBridgeReply(&frame);
                    } else {
                        let reply = supervisor.handle(&frame).await;
                        if !enqueueControlLine(&writerTx, format!("{reply}\n")) {
                            break;
                        }
                    }
                } else if !line.contains(&key) {
                    // A damaged or interleaved control line must never become a log line.
                    println!("{line}");
                }
            }
        }
    }
    drop(writerTx);
    let _ = writerTask.await;
    drop(supervisor);
    let status = child.wait().await?;
    if let Some(err) = loopErr {
        return Err(err.into());
    }
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
