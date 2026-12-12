//! 采集线程只读最终目标。所有网络与解码反馈由会话线程按秒合并，不能由客户端直接指定码率。
use crate::protocol::VideoFeedback;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    pub bitrateBps: u32,
    pub fps: u32,
}

pub(crate) type SharedTarget = Arc<Mutex<Target>>;

pub(crate) struct Quality {
    pub target: SharedTarget,
    max: Target,
    path: String,
    receiver: Option<VideoFeedback>,
    transport: Option<(f32, Option<u32>)>,
    lastRtt: Option<u32>,
    bad: u8,
    good: u8,
    pub reason: &'static str,
}

impl Quality {
    pub fn new(bitrateBps: u32, fps: u32) -> Self {
        let max = Target {
            bitrateBps: bitrateBps.clamp(200_000, 12_000_000),
            fps: fps.clamp(1, if cfg!(target_os = "linux") { 30 } else { 60 }),
        };
        Self {
            target: Arc::new(Mutex::new(max)),
            max,
            path: String::new(),
            receiver: None,
            transport: None,
            lastRtt: None,
            bad: 0,
            good: 0,
            reason: "normal",
        }
    }

    fn ceiling(&self) -> Target {
        if self.path == "officialRelay" {
            Target {
                bitrateBps: self.max.bitrateBps.min(2_500_000),
                fps: self.max.fps.min(30),
            }
        } else {
            self.max
        }
    }

    pub fn setPath(&mut self, path: &str) {
        if self.path == path {
            return;
        }
        self.path = path.to_owned();
        self.receiver = None;
        self.transport = None;
        self.bad = 0;
        self.good = 0;
        self.lastRtt = None;
        self.reason = if path == "officialRelay" {
            "relay"
        } else {
            "normal"
        };
        *self.target.lock().unwrap_or_else(|e| e.into_inner()) = self.ceiling();
    }

    pub fn receiver(&mut self, report: VideoFeedback) {
        if (1..=500_000).contains(&report.packets)
            && report.lost <= report.packets
            && report.decoded <= 1000
            && report.dropped <= 1000
            && report
                .decodeMs
                .is_none_or(|ms| ms.is_finite() && (0.0..=2000.0).contains(&ms))
        {
            self.receiver = Some(report);
        }
    }

    pub fn transport(&mut self, loss: f32, rttMs: Option<u32>) {
        if loss.is_finite() && (0.0..=1.0).contains(&loss) {
            self.transport = Some((loss, rttMs));
        }
    }

    pub fn tick(&mut self, sentFps: f64, encodeMs: f64) -> Target {
        let max = self.ceiling();
        let mut value = self.target.lock().unwrap_or_else(|e| e.into_inner());
        let report = self.receiver.take();
        let rtcp = self.transport.take();
        // 没有持续画面时，不能把低流量当作带宽下降，也不按旧反馈回升。
        if sentFps < 2.0 {
            self.good = 0;
            self.bad = 0;
            self.lastRtt = None;
            return *value;
        }
        let loss = report
            .as_ref()
            .filter(|r| r.packets >= 20)
            .map(|r| r.lost as f32 / r.packets as f32)
            .or_else(|| rtcp.map(|r| r.0));
        let rtt = rtcp
            .and_then(|r| r.1)
            .or_else(|| report.as_ref().and_then(|r| r.rttMs))
            .filter(|t| *t <= 10_000);
        let rising = rtt
            .zip(self.lastRtt)
            .is_some_and(|(now, last)| now > last + 60 && now > 120);
        self.lastRtt = rtt;
        let frameMs = 1000.0 / f64::from(value.fps);
        let decoder = report.is_some_and(|r| {
            let count = r.decoded + r.dropped;
            (count >= 5 && r.dropped * 10 >= count)
                || (r.decoded >= 3 && r.decodeMs.is_some_and(|ms| ms > frameMs * 1.1))
        });
        let encoder = encodeMs > frameMs * 1.15;
        let severe = loss.is_some_and(|p| p >= 0.08);
        let network = rising || loss.is_some_and(|p| p >= 0.025);
        if network || encoder || decoder {
            self.good = 0;
            self.bad += 1;
            if severe || self.bad >= 2 {
                self.bad = 0;
                let floor = 400_000.min(max.bitrateBps);
                if network {
                    value.bitrateBps =
                        (value.bitrateBps * if severe { 60 } else { 80 } / 100).max(floor);
                    self.reason = "network";
                } else {
                    self.reason = if decoder { "decoder" } else { "encoder" };
                }
                if !network || severe || value.bitrateBps < 3_000_000 {
                    value.fps = match value.fps {
                        46.. => 45,
                        31.. => 30,
                        21.. => 20,
                        16.. => 15,
                        11.. => 10,
                        _ => 8,
                    }
                    .min(value.fps);
                }
            }
        } else {
            self.bad = 0;
            if loss.is_none_or(|p| p >= 0.01) {
                self.good = 0;
                return *value;
            }
            self.good += 1;
            if self.good >= 4 {
                self.good = 0;
                value.bitrateBps =
                    (value.bitrateBps + (value.bitrateBps / 5).max(150_000)).min(max.bitrateBps);
                if value.bitrateBps >= 2_000_000.min(max.bitrateBps) {
                    value.fps = (value.fps + 5).min(max.fps);
                }
                self.reason = if *value != max {
                    "recovering"
                } else if self.path == "officialRelay" {
                    "relay"
                } else {
                    "normal"
                };
            }
        }
        *value
    }
}
