//! 长时流式 `exec`（同步引擎使用，设计 §6.5、§6.12）：标准输出以流式事件送出、可选标准输入、取消安全。
//! 读取任务只做「读通道 → 无界队列」，始终立即取走数据，绝不因下游慢而堵住整条连接的读循环（§6.12「不能靠慢读限速」）；
//! 限速只靠调用方控制请求量、打包段与并行通道数。

use super::RemoteError;
use bytes::Bytes;
use russh::client::Msg;
use russh::{Channel, ChannelMsg, ChannelWriteHalf};
use std::sync::Arc;
use tokio::sync::{OwnedSemaphorePermit, mpsc};

/// 流式通道的类别：各有独立的并发配额，不挤占终端、SFTP 与短命令。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StreamClass {
    /// 常驻的改动监听。
    Watch,
    /// 批量传输（打包流、历史回流）。
    Bulk,
    /// 中栏会话记录跟读（`tail -F`，设计 harnessTermViewDesign §4.3）。
    Tail,
}

/// 流上的一个事件。
pub(crate) enum StreamItem {
    Stdout(Bytes),
    Stderr,
    /// 远端退出码（被信号结束时为 `None`）；随后队列关闭。
    Exit(Option<u32>),
}

/// 一条运行中的流式命令；丢弃即关闭通道（取消安全）。
pub(crate) struct ExecStream {
    pub(crate) items: mpsc::UnboundedReceiver<StreamItem>,
    write: Arc<ChannelWriteHalf<Msg>>,
    _permit: OwnedSemaphorePermit,
}

impl ExecStream {
    pub(crate) fn start(channel: Channel<Msg>, permit: OwnedSemaphorePermit, command: String) -> Self {
        let (read, write) = channel.split();
        let write = Arc::new(write);
        let (tx, rx) = mpsc::unbounded_channel();
        let starter = write.clone();
        tokio::spawn(async move {
            let mut read = read;
            if starter.exec(true, command).await.is_err() {
                let _ = tx.send(StreamItem::Exit(None));
                return;
            }
            let mut exit = None;
            while let Some(msg) = read.wait().await {
                match msg {
                    ChannelMsg::Data { data } => {
                        if tx.send(StreamItem::Stdout(Bytes::copy_from_slice(&data))).is_err() {
                            break;
                        }
                    }
                    ChannelMsg::ExtendedData { ext: 1, .. } => {
                        let _ = tx.send(StreamItem::Stderr);
                    }
                    ChannelMsg::ExitStatus { exit_status } => exit = Some(exit_status),
                    ChannelMsg::Close => break,
                    _ => {}
                }
            }
            let _ = tx.send(StreamItem::Exit(exit));
        });
        Self { items: rx, write, _permit: permit }
    }

    /// 取下标准输入写端，供另一个任务并发写入（读写分离，避免双向流互相等待）。
    pub(crate) fn input(&self) -> StreamInput {
        StreamInput { write: self.write.clone() }
    }
}

/// 可克隆的标准输入写端。
#[derive(Clone)]
pub(crate) struct StreamInput {
    write: Arc<ChannelWriteHalf<Msg>>,
}

impl StreamInput {
    pub(crate) async fn write(&self, data: Bytes) -> Result<(), RemoteError> {
        self.write.data_bytes(data).await.map_err(|_| RemoteError::new(502, Some("CONNECT_FAILED"), "写入远端命令输入失败"))
    }

    pub(crate) async fn finish(&self) {
        let _ = self.write.eof().await;
    }
}

impl Drop for ExecStream {
    fn drop(&mut self) {
        let write = self.write.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                // 先 EOF 再 close：远端进程读到标准输入结束即可自行收尾
                let _ = write.eof().await;
                let _ = write.close().await;
            });
        }
    }
}
