//! 基于 `str0m 0.26.0` sans-IO 的宿主机 WebRTC 媒体与 `control` / `cursor` 数据通道封装。
//!
//! 核心安全与实时约束：
//! - 注入宿主机持久 DTLS 证书，私钥使用后立即释放/清零，绝不写入日志或错误信息；
//! - 对 Offer、Reoffer 与 DTLS 握手后的远端证书执行 `sha-256` 归一化与恒定时间指纹校验（`RD-D15`）；
//! - 远端指纹校验通过前绝不向上层暴露 `Connected` 事件、绝不发送任何视频帧；
//! - 按双方能力协商 H.264 / HEVC / AV1 与 `abs-capture-time` RTP 扩展头；
//! - 本地同时公布局域网 IPv4 与 `127.0.0.1` 回环候选，容忍浏览器 mDNS `.local` 远端候选。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::encode::{CodecLimit, EncodedFrame, VideoCodec};
use crate::protocol::{
    ControlInbound, ControlOutbound, CursorOutbound, IceCandidateWire, InputInbound,
    PointerInbound, RelaySource,
};
use crate::stun::{StunGatherer, StunPacketOutcome};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant, SystemTime};
use str0m::change::{SdpAnswer, SdpOffer};
use str0m::channel::ChannelId;
use str0m::config::DtlsCert;
use str0m::format::{Codec, FormatParams, PayloadParams};
use str0m::media::{Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{AbsCaptureTime, Extension};
use str0m::{
    Candidate, CandidateKind, Event, IceConnectionState, Input, Output, Rtc, RtcConfig, RtcError,
};
use zeroize::Zeroizing;

const absCaptureTimeExtId: u8 = 5;
const videoSendBufferPackets: usize = 2000;
const maxDrainSteps: usize = 64;
const maxUdpPacketsPerPoll: usize = 64;
const udpRecvBufferBytes: usize = 4096;
const pliThrottleInterval: Duration = Duration::from_millis(250);

const lanProbeTargets: &[&str] = &[
    "1.1.1.1:80",
    "192.168.1.1:80",
    "10.0.0.1:80",
    "172.16.0.1:80",
];

/// WebRTC 会话向工作进程主循环上报的领域事件。
#[derive(Debug)]
pub enum WebRtcEvent {
    LocalCandidate(IceCandidateWire),
    Connected {
        remoteFingerprint: String,
        mediaPath: String,
    },
    MediaPathChanged(String),
    VideoReport { loss: f32, rttMs: Option<u32> },
    FingerprintMismatch {
        received: String,
    },
    ControlOpen,
    ControlClosed,
    ControlMessage(ControlInbound),
    CursorOpen,
    CursorClosed,
    InputOpen,
    InputClosed,
    InputMessage(InputInbound),
    PointerOpen,
    PointerClosed,
    PointerMessage(PointerInbound),
    KeyframeRequested,
    IceStateChanged(IceConnectionState),
    Closed,
}

/// 单个远程桌面会话的 `str0m` sans-IO WebRTC 封装。
pub struct WebRtcSession {
    rtc: Rtc,
    socket: UdpSocket,
    localPort: u16,
    lanAddrs: Vec<SocketAddr>,
    loopbackAddr: SocketAddr,
    localCandidates: Vec<Candidate>,
    primarySdpMid: String,
    hostFingerprint: String,
    expectedViewerFingerprint: String,
    connected: bool,
    verifiedRemoteFingerprint: Option<String>,
    videoMid: Option<Mid>,
    videoPayloads: Vec<(CodecLimit, Pt)>,
    lastVideoPt: Option<Pt>,
    videoSending: bool,
    absCaptureTimeNegotiated: bool,
    controlChannelId: Option<ChannelId>,
    cursorChannelId: Option<ChannelId>,
    inputChannelId: Option<ChannelId>,
    pointerChannelId: Option<ChannelId>,
    selectedRemoteAddr: Option<SocketAddr>,
    lastTransmitAddr: Option<SocketAddr>,
    relaySource: Option<RelaySource>,
    remoteRelayAddrs: HashSet<SocketAddr>,
    stunGatherer: StunGatherer,
    lastReportedMediaPath: Option<&'static str>,
    lastPliAt: Option<Instant>,
    lastRtpTicks90k: Option<u64>,
    nextTimeout: Instant,
    recvBuf: Vec<u8>,
}

impl WebRtcSession {
    /// 以宿主机持久 DTLS 证书与期望的查看端指纹初始化 WebRTC 会话并收集本地候选。
    pub fn new(
        hostCertDer: Vec<u8>,
        hostKeyDer: Zeroizing<Vec<u8>>,
        expectedViewerFingerprint: &str,
        fixedUdpPort: Option<u16>,
        stunServers: Vec<String>,
        videoCodecs: &[String],
    ) -> Result<Self, String> {
        if hostCertDer.is_empty() || hostKeyDer.is_empty() {
            return Err("宿主机 DTLS 证书或私钥内容为空".to_owned());
        }

        let expectedViewerNorm = normalizeFingerprint(expectedViewerFingerprint)?;
        let expectedHostFp = sha256FingerprintOfBytes(&hostCertDer);

        let dtlsCert = DtlsCert {
            certificate: hostCertDer,
            private_key: hostKeyDer.to_vec(),
        };
        // 构造完 DTLS 证书材料后立即销毁并清零外部私钥缓冲。
        drop(hostKeyDer);

        let now = Instant::now();
        let mut config = RtcConfig::new()
            .set_dtls_cert(dtlsCert)
            .set_fingerprint_verification(true)
            .clear_codecs()
            .set_extension(absCaptureTimeExtId, Extension::AbsoluteCaptureTime)
            .set_rtp_mode(false)
            .enable_raw_packets(false)
            .set_send_buffer_video(videoSendBufferPackets)
            .set_stats_interval(Some(Duration::from_secs(1)));

        let codecs = config.codec_config();
        // Init 仅传入查看端明确启用且宿主机已探测的硬编；旧端缺省只使用 H.264。
        if videoCodecs.iter().any(|v| v == "av1") {
            // str0m 对 AV1 的 level-idx 做精确匹配。分别注册 Main 的常用级别，
            // 包括浏览器省略 fmtp 时的缺省值 5，最终 PT 仍由远端 Offer 决定。
            for (pt, level) in [
                (45u8, 5), (47, 8), (49, 9), (51, 12), (53, 13), (55, 14), (57, 16),
            ] {
                codecs.add_config(
                    pt.into(),
                    Some((pt + 1).into()),
                    Codec::Av1,
                    Frequency::NINETY_KHZ,
                    None,
                    FormatParams {
                        profile: Some(0),
                        level_idx: Some(level),
                        tier: Some(0),
                        ..Default::default()
                    },
                );
            }
        }
        if videoCodecs.iter().any(|v| v == "hevc") {
            codecs.enable_h265(true);
        }
        // H.264 包化器会使用 STAP-A / FU-A。只公布支持分片的 Baseline 系列，
        // RTX 与主 PT 成对交给 str0m 做远端 PT 重映射，不能协商 mode 0 后仍发分片。
        codecs.add_h264(108.into(), Some(109.into()), true, 0x42e01f);
        codecs.add_h264(127.into(), Some(121.into()), true, 0x42001f);

        let mut rtc = catch_unwind(AssertUnwindSafe(move || config.build(now)))
            .map_err(|_| "初始化宿主机 WebRTC DTLS 证书失败".to_owned())?;

        let actualLocalFpRaw = rtc.direct_api().local_dtls_fingerprint().to_string();
        let actualLocalFp = normalizeFingerprint(&actualLocalFpRaw)
            .map_err(|_| "宿主机 DTLS 本地证书指纹格式异常".to_owned())?;
        if !fingerprintsMatch(&actualLocalFp, &expectedHostFp) {
            return Err("宿主机 DTLS 证书指纹与注入证书不一致".to_owned());
        }

        let bindAddr = match fixedUdpPort {
            Some(port) => format!("0.0.0.0:{port}"),
            None => "0.0.0.0:0".to_owned(),
        };
        let socket = UdpSocket::bind(&bindAddr).map_err(|e| {
            if fixedUdpPort.is_some() {
                format!("绑定固定 UDP 端口（{bindAddr}）失败，请确认端口未被占用：{e}")
            } else {
                format!("绑定本地 UDP 套接字失败：{e}")
            }
        })?;
        socket
            .set_nonblocking(true)
            .map_err(|e| format!("设置 UDP 套接字非阻塞模式失败：{e}"))?;
        let localPort = socket
            .local_addr()
            .map_err(|e| format!("读取本地 UDP 端口失败：{e}"))?
            .port();

        let lanIps = discoverLanIpv4Addrs();
        let mut lanAddrs = Vec::with_capacity(lanIps.len());
        let mut localCandidates = Vec::with_capacity(lanIps.len() + 1);

        for ip in lanIps {
            let addr = SocketAddr::new(IpAddr::V4(ip), localPort);
            if let Ok(cand) = Candidate::host(addr, "udp")
                && let Some(added) = rtc.add_local_candidate(cand)
            {
                lanAddrs.push(addr);
                localCandidates.push(added.clone());
            }
        }

        let loopbackAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), localPort);
        if let Ok(cand) = Candidate::host(loopbackAddr, "udp")
            && let Some(added) = rtc.add_local_candidate(cand)
        {
            localCandidates.push(added.clone());
        }

        if localCandidates.is_empty() {
            return Err("未能收集到任何可用的本地 UDP 候选地址".to_owned());
        }

        // 先驱动一次 Timeout，激活 str0m 内部 ICE 与统计时钟；否则首包到达前 poll_timeout() 会返回未来百年导致不主动发起出站 STUN 连通性检查。
        let initNow = Instant::now();
        rtc.handle_input(Input::Timeout(initNow))
            .map_err(|e| format!("初始化 WebRTC 定时器状态失败：{e}"))?;
        let initialNextTimeout = loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(t)) => break t,
                Ok(Output::Transmit(transmit)) => {
                    let _ = socket.send_to(&transmit.contents, transmit.destination);
                }
                Ok(Output::Event(_)) => {}
                Err(e) => {
                    return Err(format!("排空 WebRTC 初始输出失败：{e}"));
                }
            }
        };

        let stunGatherer = StunGatherer::new(stunServers, localPort);

        Ok(Self {
            rtc,
            socket,
            localPort,
            lanAddrs,
            loopbackAddr,
            localCandidates,
            primarySdpMid: "0".to_owned(),
            hostFingerprint: actualLocalFp,
            expectedViewerFingerprint: expectedViewerNorm,
            connected: false,
            verifiedRemoteFingerprint: None,
            videoMid: None,
            videoPayloads: Vec::new(),
            lastVideoPt: None,
            videoSending: false,
            absCaptureTimeNegotiated: false,
            controlChannelId: None,
            cursorChannelId: None,
            inputChannelId: None,
            pointerChannelId: None,
            selectedRemoteAddr: None,
            lastTransmitAddr: None,
            relaySource: None,
            remoteRelayAddrs: HashSet::new(),
            stunGatherer,
            lastReportedMediaPath: None,
            lastPliAt: None,
            lastRtpTicks90k: None,
            nextTimeout: initialNextTimeout,
            recvBuf: vec![0u8; udpRecvBufferBytes],
        })
    }

    pub fn hostFingerprint(&self) -> &str {
        &self.hostFingerprint
    }

    pub fn isConnected(&self) -> bool {
        self.connected
    }

    pub fn isAlive(&self) -> bool {
        self.rtc.is_alive()
    }

    pub fn isControlOpen(&self) -> bool {
        self.controlChannelId.is_some()
    }

    pub fn isCursorOpen(&self) -> bool {
        self.cursorChannelId.is_some()
    }

    pub fn absCaptureTimeNegotiated(&self) -> bool {
        self.absCaptureTimeNegotiated
    }

    pub fn nextTimeout(&self) -> Instant {
        match self.stunGatherer.nextTimeout() {
            Some(stunTimeout) if stunTimeout < self.nextTimeout => stunTimeout,
            _ => self.nextTimeout,
        }
    }

    pub fn pollStun(&mut self, now: Instant) {
        self.stunGatherer.poll(&self.socket, now);
    }

    pub fn setRelaySource(&mut self, source: RelaySource) -> Vec<WebRtcEvent> {
        self.relaySource = Some(source);
        let mut events = Vec::new();
        if self.connected {
            let nextPath = self.mediaPath();
            if self.lastReportedMediaPath != Some(nextPath) {
                self.lastReportedMediaPath = Some(nextPath);
                events.push(WebRtcEvent::MediaPathChanged(nextPath.to_owned()));
            }
        }
        events
    }

    pub fn mediaPath(&self) -> &'static str {
        let remoteAddr = self.selectedRemoteAddr.or(self.lastTransmitAddr);
        if let Some(addr) = remoteAddr
            && self.remoteRelayAddrs.contains(&addr)
        {
            return match self.relaySource {
                Some(RelaySource::Official) => "officialRelay",
                _ => "selfHostedRelay",
            };
        }
        match remoteAddr.map(|a| a.ip()) {
            Some(ip) if isLanOrLoopbackIp(ip) => "lan",
            Some(_) => "direct",
            None => "lan",
        }
    }

    /// 接受查看端初始 SDP Offer，严格校验查看端指纹并返回 Answer、本地候选及初始事件。
    pub fn acceptOffer(
        &mut self,
        offerSdp: &str,
    ) -> Result<(String, Vec<IceCandidateWire>, Vec<WebRtcEvent>), String> {
        let offerFp = extractSdpFingerprint(offerSdp)?;
        if !fingerprintsMatch(&offerFp, &self.expectedViewerFingerprint) {
            return Err("Offer SDP 证书指纹与期望查看端指纹不一致".to_owned());
        }

        if let Some(mid) = extractFirstSdpMid(offerSdp) {
            self.primarySdpMid = mid;
        }
        self.recordRemoteRelayCandidatesFromSdp(offerSdp);

        let parsedOffer = SdpOffer::from_sdp_string(offerSdp)
            .map_err(|e| format!("解析查看端 SDP Offer 失败：{e}"))?;
        let offered = offeredPayloads(&parsedOffer);

        let answer = self
            .rtc
            .sdp_api()
            .accept_offer(parsedOffer)
            .map_err(|e| format!("WebRTC 协商 Offer 失败：{e}"))?;

        let answerSdp = answer.to_sdp_string();
        let answerFp = extractSdpFingerprint(&answerSdp)?;
        if !fingerprintsMatch(&answerFp, &self.hostFingerprint) {
            return Err("生成的 Answer SDP 证书指纹与宿主机持久证书不一致".to_owned());
        }
        self.acceptVideoPayloads(&offered, &answer, offerSdp)?;
        // str0m 在 DTLS+SRTP 就绪前不会发出 Event::MediaAdded，先以 Answer SDP 初始化扩展头协商状态，
        // 后续 MediaAdded 到达后再以 media.remote_extmap() 为准覆盖。
        self.absCaptureTimeNegotiated = answerHasAbsCaptureTime(&answerSdp);

        let mut events = Vec::new();
        self.drainOutputs(&mut events)?;
        self.stunGatherer.poll(&self.socket, Instant::now());

        let wires = self.buildLocalCandidateWires();
        Ok((answerSdp, wires, events))
    }

    /// 接受 ICE restart 的 Reoffer，强制要求查看端指纹与初始会话完全一致。
    pub fn acceptReoffer(
        &mut self,
        offerSdp: &str,
        expectedViewerFingerprint: &str,
    ) -> Result<(String, Vec<IceCandidateWire>, Vec<WebRtcEvent>), String> {
        if !fingerprintsMatch(expectedViewerFingerprint, &self.expectedViewerFingerprint) {
            self.rtc.disconnect();
            return Err("Reoffer 期望指纹与初始会话查看端指纹不一致".to_owned());
        }

        let offerFp = extractSdpFingerprint(offerSdp)?;
        if !fingerprintsMatch(&offerFp, &self.expectedViewerFingerprint) {
            self.rtc.disconnect();
            return Err("Reoffer SDP 证书指纹与初始会话查看端指纹不一致".to_owned());
        }

        self.recordRemoteRelayCandidatesFromSdp(offerSdp);

        let parsedOffer = SdpOffer::from_sdp_string(offerSdp)
            .map_err(|e| format!("解析 Reoffer SDP 失败：{e}"))?;
        let offered = offeredPayloads(&parsedOffer);

        let answer = self
            .rtc
            .sdp_api()
            .accept_offer(parsedOffer)
            .map_err(|e| format!("处理 ICE restart Reoffer 失败：{e}"))?;

        let answerSdp = answer.to_sdp_string();
        let answerFp = extractSdpFingerprint(&answerSdp)?;
        if !fingerprintsMatch(&answerFp, &self.hostFingerprint) {
            return Err("Reoffer Answer 证书指纹与宿主机持久证书不一致".to_owned());
        }
        self.acceptVideoPayloads(&offered, &answer, offerSdp)?;
        self.absCaptureTimeNegotiated = answerHasAbsCaptureTime(&answerSdp);

        let mut events = Vec::new();
        self.drainOutputs(&mut events)?;
        if self.videoSending {
            events.push(WebRtcEvent::KeyframeRequested);
        }
        let now = Instant::now();
        self.stunGatherer.restartIfNeeded(now);
        self.stunGatherer.poll(&self.socket, now);

        let wires = self.buildLocalCandidateWires();
        Ok((answerSdp, wires, events))
    }

    /// 添加远端 ICE 候选；对浏览器 mDNS `.local` 与无法解析的候选安静忽略。
    pub fn addRemoteCandidate(&mut self, wire: &IceCandidateWire) -> Result<Vec<WebRtcEvent>, String> {
        let trimmed = wire.candidate.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let cleaned = trimmed
            .strip_prefix("a=")
            .or_else(|| trimmed.strip_prefix("A="))
            .unwrap_or(trimmed)
            .trim();
        if cleaned.is_empty() || containsMdnsLocal(cleaned) {
            return Ok(Vec::new());
        }

        let Ok(candidate) = Candidate::from_sdp_string(cleaned) else {
            return Ok(Vec::new());
        };
        if candidate.kind() == CandidateKind::Relayed && self.remoteRelayAddrs.len() < 128 {
            self.remoteRelayAddrs.insert(candidate.addr());
        }
        if candidate.proto() != Protocol::Udp {
            return Ok(Vec::new());
        }

        self.rtc.add_remote_candidate(candidate);
        let mut events = Vec::new();
        self.drainOutputs(&mut events)?;
        Ok(events)
    }

    /// 从非阻塞 UDP 套接字读取待处理数据包并驱动 `str0m` 状态机。
    pub fn pollUdp(&mut self) -> Result<(usize, Vec<WebRtcEvent>), String> {
        let mut events = Vec::new();
        let mut packetsRead = 0usize;
        let mut resetErrors = 0usize;

        while packetsRead < maxUdpPacketsPerPoll
            && resetErrors < maxUdpPacketsPerPoll
            && self.rtc.is_alive()
        {
            let (len, source) = match self.socket.recv_from(&mut self.recvBuf) {
                Ok(pair) => pair,
                Err(err) if err.kind() == io::ErrorKind::ConnectionReset => {
                    // Windows 上向不可达候选发包触发 ICMP Port Unreachable 会返回 WSAECONNRESET，
                    // 仅忽略本次错误并继续读取同 tick 队列中后续有效 DTLS/SRTP 包。
                    resetErrors += 1;
                    continue;
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    break;
                }
                Err(err) => {
                    return Err(format!("读取 UDP 数据包失败：{err}"));
                }
            };

            packetsRead += 1;
            if len == 0 {
                continue;
            }

            match self.stunGatherer.tryHandlePacket(source, &self.recvBuf[..len]) {
                StunPacketOutcome::Discovered(mappedAddr) => {
                    let base = self.lanAddrs.first().copied().unwrap_or(self.loopbackAddr);
                    if let Ok(srflx) = Candidate::server_reflexive(mappedAddr, base, "udp")
                        && let Some(added) = self.rtc.add_local_candidate(srflx)
                    {
                        let addedCand = added.clone();
                        self.localCandidates.push(addedCand.clone());
                        let localUfrag = self.rtc.direct_api().local_ice_credentials().ufrag;
                        let wire = candidateToWire(&addedCand, &localUfrag, &self.primarySdpMid);
                        events.push(WebRtcEvent::LocalCandidate(wire));
                        self.drainOutputs(&mut events)?;
                    }
                    continue;
                }
                StunPacketOutcome::Ignored => continue,
                StunPacketOutcome::NotOurs => {}
            }

            let destination = self.selectLocalDestination(source);
            let recvTime = Instant::now();
            let Ok(receive) = Receive::new(Protocol::Udp, source, destination, &self.recvBuf[..len])
            else {
                continue;
            };

            let input = Input::Receive(recvTime, receive);
            if !self.rtc.accepts(&input) {
                continue;
            }

            if let Err(err) = self.rtc.handle_input(input) {
                self.handleRtcError(err, &mut events)?;
                break;
            }
            self.drainOutputs(&mut events)?;
        }

        Ok((packetsRead, events))
    }

    /// 推进 `str0m` 定时器。
    pub fn handleTimeout(&mut self, now: Instant) -> Result<Vec<WebRtcEvent>, String> {
        let mut events = Vec::new();
        if !self.rtc.is_alive() {
            return Ok(events);
        }
        if let Err(err) = self.rtc.handle_input(Input::Timeout(now)) {
            self.handleRtcError(err, &mut events)?;
            return Ok(events);
        }
        self.drainOutputs(&mut events)?;
        Ok(events)
    }

    /// 最近一次成功交给 WebRTC 的 90 kHz RTP 时间戳，与查看端视频帧回调一致。
    pub fn lastVideoTimestamp(&self) -> Option<u32> {
        self.lastRtpTicks90k.map(|ticks| ticks as u32)
    }

    pub fn videoCodecs(&mut self) -> Vec<VideoCodec> {
        if !self.videoSending {
            return Vec::new();
        }
        self.videoPayloads.iter().map(|&(limit, _)| limit.codec).collect()
    }

    pub fn videoLimits(&self) -> Vec<CodecLimit> {
        if !self.videoSending {
            return Vec::new();
        }
        self.videoPayloads.iter().map(|&(limit, _)| limit).collect()
    }

    /// 只按实际编码器的格式选择协商成功的 PT，切换格式必须从独立帧开始。
    pub fn sendVideoFrame(
        &mut self,
        frame: &EncodedFrame,
        capturedWallclock: Instant,
        capturedSystemTime: SystemTime,
        codec: VideoCodec,
    ) -> Result<(bool, Vec<WebRtcEvent>), String> {
        let mut events = Vec::new();
        if !self.connected
            || !self.videoSending
            || !self.rtc.is_alive()
            || frame.data.is_empty()
        {
            return Ok((false, events));
        }
        let Some(mid) = self.videoMid else {
            return Ok((false, events));
        };
        let Some(&(_, pt)) = self.videoPayloads.iter().find(|&&(limit, _)| limit.codec == codec) else {
            return Err("当前编码器未在视频轨道上协商成功".into());
        };
        if self.lastVideoPt != Some(pt) && !frame.isKeyframe {
            events.push(WebRtcEvent::KeyframeRequested);
            return Ok((false, events));
        }

        let mut rtpTicks90k =
            ((frame.timestampUs as u128).saturating_mul(90_000) / 1_000_000) as u64;
        if let Some(prev) = self.lastRtpTicks90k
            && rtpTicks90k <= prev
        {
            rtpTicks90k = prev.saturating_add(1);
        }

        let Some(mut writer) = self.rtc.writer(mid) else {
            return Ok((false, events));
        };

        if self.absCaptureTimeNegotiated {
            writer = writer.abs_capture_time(AbsCaptureTime {
                capture_time: capturedSystemTime,
                clock_offset: None,
            });
        }

        let mediaTime = MediaTime::from_90khz(rtpTicks90k);
        if let Err(err) = writer.write(pt, capturedWallclock, mediaTime, frame.data.as_slice()) {
            self.handleRtcError(err, &mut events)?;
            return Ok((false, events));
        }

        self.lastVideoPt = Some(pt);
        self.lastRtpTicks90k = Some(rtpTicks90k);
        self.drainOutputs(&mut events)?;
        Ok((true, events))
    }

    /// 经 `control` DataChannel 向查看端发送 UTF-8 JSON 文本消息。
    pub fn sendControl(&mut self, msg: &ControlOutbound) -> Result<(bool, Vec<WebRtcEvent>), String> {
        if !self.connected || !self.rtc.is_alive() {
            return Ok((false, Vec::new()));
        }
        let Some(cid) = self.controlChannelId else {
            return Ok((false, Vec::new()));
        };

        let payload = serde_json::to_vec(msg).map_err(|e| format!("序列化控制通道消息失败：{e}"))?;
        self.writeChannel(cid, &payload)
    }

    /// 经 `cursor` DataChannel 向查看端发送 UTF-8 JSON 文本消息。
    pub fn sendCursor(&mut self, msg: &CursorOutbound) -> Result<(bool, Vec<WebRtcEvent>), String> {
        if !self.connected || !self.rtc.is_alive() {
            return Ok((false, Vec::new()));
        }
        let Some(cid) = self.cursorChannelId else {
            return Ok((false, Vec::new()));
        };

        let payload = serde_json::to_vec(msg).map_err(|e| format!("序列化光标通道消息失败：{e}"))?;
        self.writeChannel(cid, &payload)
    }

    fn writeChannel(
        &mut self,
        cid: ChannelId,
        payload: &[u8],
    ) -> Result<(bool, Vec<WebRtcEvent>), String> {
        let mut events = Vec::new();
        let Some(mut channel) = self.rtc.channel(cid) else {
            return Ok((false, events));
        };

        let accepted = match channel.write(false, payload) {
            Ok(ok) => ok,
            Err(err) => {
                self.handleRtcError(err, &mut events)?;
                return Ok((false, events));
            }
        };

        self.drainOutputs(&mut events)?;
        Ok((accepted, events))
    }

    /// 发起优雅关闭并尽量冲刷挂起的 DTLS `close_notify` 与 RTCP BYE。
    pub fn closeAndFlush(&mut self) {
        if !self.rtc.is_alive() {
            return;
        }
        let _ = self.rtc.close();
        let mut ignoredEvents = Vec::new();
        let _ = self.drainOutputs(&mut ignoredEvents);
    }

    fn buildLocalCandidateWires(&mut self) -> Vec<IceCandidateWire> {
        let localUfrag = self.rtc.direct_api().local_ice_credentials().ufrag;
        self.localCandidates
            .iter()
            .map(|cand| candidateToWire(cand, &localUfrag, &self.primarySdpMid))
            .collect()
    }

    fn recordRemoteRelayCandidatesFromSdp(&mut self, sdp: &str) {
        for rawLine in sdp.split(['\r', '\n']) {
            let line = rawLine.trim();
            let normalized = stripAsciiPrefix(line, "a=").unwrap_or(line);
            if stripAsciiPrefix(normalized, "candidate:").is_none() || containsMdnsLocal(normalized) {
                continue;
            }
            if let Ok(cand) = Candidate::from_sdp_string(normalized)
                && cand.kind() == CandidateKind::Relayed
                && self.remoteRelayAddrs.len() < 128
            {
                self.remoteRelayAddrs.insert(cand.addr());
            }
        }
    }

    fn selectLocalDestination(&self, source: SocketAddr) -> SocketAddr {
        if source.ip().is_loopback() {
            return self.loopbackAddr;
        }
        if self.lanAddrs.is_empty() {
            return self.loopbackAddr;
        }
        if let IpAddr::V4(srcV4) = source.ip() {
            let srcOctets = srcV4.octets();
            // 优先按同 /24、/16、/8 网段匹配本地局域网候选地址，兼顾多网卡环境。
            for prefixLen in [3usize, 2, 1] {
                if let Some(matched) = self.lanAddrs.iter().find(|addr| match addr.ip() {
                    IpAddr::V4(localV4) => localV4.octets()[..prefixLen] == srcOctets[..prefixLen],
                    IpAddr::V6(_) => false,
                }) {
                    return *matched;
                }
            }
        }
        self.lanAddrs[0]
    }

    fn drainOutputs(&mut self, events: &mut Vec<WebRtcEvent>) -> Result<(), String> {
        for _ in 0..maxDrainSteps {
            if !self.rtc.is_alive() {
                return Ok(());
            }

            let nextTimeout = loop {
                match self.rtc.poll_output() {
                    Ok(Output::Timeout(t)) => break t,
                    Ok(Output::Transmit(transmit)) => {
                        self.lastTransmitAddr = Some(transmit.destination);
                        let _ = self.socket.send_to(&transmit.contents, transmit.destination);
                    }
                    Ok(Output::Event(ev)) => {
                        self.handleStr0mEvent(ev, events);
                        if !self.rtc.is_alive() {
                            return Ok(());
                        }
                    }
                    Err(err) => {
                        self.handleRtcError(err, events)?;
                        return Ok(());
                    }
                }
            };

            self.nextTimeout = nextTimeout;
            let now = Instant::now();
            if nextTimeout <= now && self.rtc.is_alive() {
                if let Err(err) = self.rtc.handle_input(Input::Timeout(now)) {
                    self.handleRtcError(err, events)?;
                    return Ok(());
                }
                continue;
            }
            break;
        }
        Ok(())
    }

    fn handleRtcError(&mut self, err: RtcError, events: &mut Vec<WebRtcEvent>) -> Result<(), String> {
        if let RtcError::RemoteSdp(ref msg) = err
            && msg.to_ascii_lowercase().contains("fingerprint")
        {
            let received = self
                .rtc
                .direct_api()
                .remote_dtls_fingerprint()
                .map(ToString::to_string)
                .unwrap_or_default();
            self.rtc.disconnect();
            events.push(WebRtcEvent::FingerprintMismatch { received });
            return Ok(());
        }
        Err(format!("WebRTC 协议栈错误：{err}"))
    }

    fn handleStr0mEvent(&mut self, event: Event, events: &mut Vec<WebRtcEvent>) {
        match event {
            Event::Connected => {
                // RD-D15 严格远端指纹核对门禁：握手完成后必须再次恒定时间校验远端证书指纹。
                let remoteFpRaw = self
                    .rtc
                    .direct_api()
                    .remote_dtls_fingerprint()
                    .map(ToString::to_string);
                let Some(raw) = remoteFpRaw else {
                    self.rtc.disconnect();
                    events.push(WebRtcEvent::FingerprintMismatch {
                        received: String::new(),
                    });
                    return;
                };
                let Ok(remoteNorm) = normalizeFingerprint(&raw) else {
                    self.rtc.disconnect();
                    events.push(WebRtcEvent::FingerprintMismatch { received: raw });
                    return;
                };
                if !fingerprintsMatch(&remoteNorm, &self.expectedViewerFingerprint) {
                    self.rtc.disconnect();
                    events.push(WebRtcEvent::FingerprintMismatch {
                        received: remoteNorm,
                    });
                    return;
                }
                self.connected = true;
                self.verifiedRemoteFingerprint = Some(remoteNorm.clone());
                let initialPath = self.mediaPath();
                self.lastReportedMediaPath = Some(initialPath);
                events.push(WebRtcEvent::Connected {
                    remoteFingerprint: remoteNorm,
                    mediaPath: initialPath.to_owned(),
                });
            }
            Event::MediaAdded(mediaAdded) => {
                if mediaAdded.kind == MediaKind::Video && self.videoMid == Some(mediaAdded.mid) {
                    self.videoSending = mediaAdded.direction.is_sending();
                    if let Some(media) = self.rtc.media(mediaAdded.mid) {
                        self.absCaptureTimeNegotiated = media
                            .remote_extmap()
                            .id_of(Extension::AbsoluteCaptureTime)
                            .is_some();
                    }
                    if self.videoSending {
                        events.push(WebRtcEvent::KeyframeRequested);
                    }
                }
            }
            Event::MediaChanged(mediaChanged) => {
                if self.videoMid == Some(mediaChanged.mid) {
                    self.videoSending = mediaChanged.direction.is_sending();
                    if self.videoSending {
                        events.push(WebRtcEvent::KeyframeRequested);
                    }
                }
            }
            Event::KeyframeRequest(req) => {
                if self.videoMid == Some(req.mid) {
                    let now = Instant::now();
                    let allowed = self
                        .lastPliAt
                        .is_none_or(|prev| now.saturating_duration_since(prev) >= pliThrottleInterval);
                    if allowed {
                        self.lastPliAt = Some(now);
                        events.push(WebRtcEvent::KeyframeRequested);
                    }
                }
            }
            Event::ChannelOpen(cid, label) => {
                if label == "control" && self.connected {
                    self.controlChannelId = Some(cid);
                    events.push(WebRtcEvent::ControlOpen);
                } else if label == "cursor" && self.connected {
                    self.cursorChannelId = Some(cid);
                    events.push(WebRtcEvent::CursorOpen);
                } else if label == "input" && self.connected {
                    self.inputChannelId = Some(cid);
                    events.push(WebRtcEvent::InputOpen);
                } else if label == "pointer" && self.connected {
                    self.pointerChannelId = Some(cid);
                    events.push(WebRtcEvent::PointerOpen);
                }
            }
            Event::ChannelClose(cid) => {
                if self.controlChannelId == Some(cid) {
                    self.controlChannelId = None;
                    events.push(WebRtcEvent::ControlClosed);
                } else if self.cursorChannelId == Some(cid) {
                    self.cursorChannelId = None;
                    events.push(WebRtcEvent::CursorClosed);
                } else if self.inputChannelId == Some(cid) {
                    self.inputChannelId = None;
                    events.push(WebRtcEvent::InputClosed);
                } else if self.pointerChannelId == Some(cid) {
                    self.pointerChannelId = None;
                    events.push(WebRtcEvent::PointerClosed);
                }
            }
            Event::ChannelData(data) => {
                if self.connected
                    && !data.binary
                    && let Ok(text) = std::str::from_utf8(&data.data)
                {
                    if self.controlChannelId == Some(data.id) {
                        if let Ok(msg) = serde_json::from_str::<ControlInbound>(text) {
                            events.push(WebRtcEvent::ControlMessage(msg));
                        }
                    } else if self.inputChannelId == Some(data.id) {
                        if let Ok(msg) = serde_json::from_str::<InputInbound>(text) {
                            events.push(WebRtcEvent::InputMessage(msg));
                        }
                    } else if self.pointerChannelId == Some(data.id)
                        && let Ok(msg) = serde_json::from_str::<PointerInbound>(text)
                    {
                        events.push(WebRtcEvent::PointerMessage(msg));
                    }
                }
            }
            Event::IceConnectionStateChange(state) => {
                events.push(WebRtcEvent::IceStateChanged(state));
            }
            Event::MediaEgressStats(report) => {
                // 只使用本窗口新收到的 RTCP RR，静止或缺失反馈时不沿用历史丢包率。
                if self.connected && self.videoMid == Some(report.mid)
                    && let Some(loss) = report.loss
                {
                    events.push(WebRtcEvent::VideoReport {
                        loss,
                        rttMs: report.rtt.and_then(|rtt| u32::try_from(rtt.as_millis()).ok()),
                    });
                }
            }
            Event::PeerStats(peerStats) => {
                if let Some(pair) = peerStats.selected_candidate_pair {
                    self.selectedRemoteAddr = Some(pair.remote.addr);
                    if self.connected {
                        let nextPath = self.mediaPath();
                        if self.lastReportedMediaPath != Some(nextPath) {
                            self.lastReportedMediaPath = Some(nextPath);
                            events.push(WebRtcEvent::MediaPathChanged(nextPath.to_owned()));
                        }
                    }
                }
            }
            Event::Closed => {
                events.push(WebRtcEvent::Closed);
            }
            _ => {}
        }
    }

    fn acceptVideoPayloads(
        &mut self,
        offered: &[Vec<PayloadParams>],
        answer: &SdpAnswer,
        offerSdp: &str,
    ) -> Result<(), String> {
        let (index, video) = answer
            .media_lines
            .iter()
            .enumerate()
            .find(|(_, line)| {
                !line.disabled
                    && line.direction().is_sending()
                    && self.rtc.media(line.mid()).is_some_and(|media| media.kind() == MediaKind::Video)
            })
            .ok_or("未协商到有效的视频发送轨道")?;
        let mid = video.mid();
        if self.videoMid.is_some_and(|previous| previous != mid) {
            return Err("ICE restart 不能更换视频轨道".into());
        }
        let remote = offered.get(index).ok_or("查看端视频轨道缺失")?;
        // str0m 0.26 的 remote_pts 在首次协商后保持不变。对照本轮 Offer 的 PT、
        // 编码与 fmtp，防止 ICE restart 后误用已被移除或重新分配的 PT。
        let mut payloads: Vec<(CodecLimit, Pt)> = Vec::new();
        let config = self.rtc.codec_config();
        for params in config.params() {
            let spec = params.spec();
            let codec = match spec.codec {
                Codec::H264 if spec.format.packetization_mode == Some(1) => VideoCodec::H264,
                Codec::H265 => VideoCodec::Hevc,
                Codec::Av1 => VideoCodec::Av1,
                _ => continue,
            };
            let pt = params.pt();
            if !video.pts.contains(&pt) {
                continue;
            }
            let Some(remotePt) = remote.iter().copied().find(|p| {
                p.pt() == pt && config.match_params(*p).is_some_and(|v| v.pt() == pt)
            }) else {
                return Err("查看端视频编码映射发生变化，请重新连接".into());
            };
            if !payloads.iter().any(|(limit, _)| limit.codec == codec) {
                let level = match codec {
                    VideoCodec::H264 => 0,
                    VideoCodec::Av1 => remotePt.spec().format.level_idx.unwrap_or(5),
                    VideoCodec::Hevc => {
                        // str0m 只在 profile-id、tier-flag、level-id 齐全时保留完整 PTL。
                        // 缺项时从同一 m= 行、同一 PT 读取，避免把低级别误作默认 3.1。
                        let remoteLevel = hevcLevel(offerSdp, index, pt)?;
                        let localLevel = spec.format.h265_profile_tier_level
                            .map_or(180, |ptl| ptl.level_id());
                        remoteLevel.min(localLevel)
                    }
                };
                payloads.push((CodecLimit { codec, level }, pt));
            }
        }
        if !payloads.iter().any(|(limit, _)| limit.codec == VideoCodec::H264) {
            return Err("查看端需要支持 H.264 Baseline（packetization-mode=1）".into());
        }
        if self.videoMid.is_some() && self.videoPayloads != payloads {
            return Err("ICE restart 不能改变视频编码映射或降低接收级别，请重新连接".into());
        }
        self.videoMid = Some(mid);
        self.videoPayloads = payloads;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn localPort(&self) -> u16 {
        self.localPort
    }

    #[allow(dead_code)]
    pub fn verifiedRemoteFingerprint(&self) -> Option<&str> {
        self.verifiedRemoteFingerprint.as_deref()
    }
}

// ============================================================================
// 指纹归一化、SDP 提取与恒定时间比对
// ============================================================================

/// 归一化指纹为 `"sha-256 AA:BB:..."`（32 字节大写十六进制）；非法格式返回 Err。
pub fn normalizeFingerprint(raw: &str) -> Result<String, String> {
    let bytes = parseFingerprintBytes(raw)?;
    Ok(formatFingerprint(&bytes))
}

/// 从 SDP 中提取 `a=fingerprint:sha-256 ...`。
///
/// 拒绝缺失指纹、非 `sha-256` 算法或存在多条不一致 `a=fingerprint` 行的 SDP。
pub fn extractSdpFingerprint(sdp: &str) -> Result<String, String> {
    if sdp.as_bytes().contains(&0) {
        return Err("SDP 内容无效".to_owned());
    }
    const prefix: &str = "a=fingerprint:";
    let mut found: Option<([u8; 32], String)> = None;

    for rawLine in sdp.split(['\r', '\n']) {
        let line = rawLine.trim();
        let Some(head) = line.get(..prefix.len()) else {
            continue;
        };
        if !head.eq_ignore_ascii_case(prefix) {
            continue;
        }
        let value = line[prefix.len()..].trim();
        let mut parts = value.split_whitespace();
        let algo = parts
            .next()
            .ok_or_else(|| "SDP 证书指纹行格式无效".to_owned())?;
        let hexPart = parts
            .next()
            .ok_or_else(|| "SDP 证书指纹缺少摘要值".to_owned())?;
        if parts.next().is_some() {
            return Err("SDP 证书指纹行包含多余内容".to_owned());
        }
        if !algo.eq_ignore_ascii_case("sha-256") {
            return Err("SDP 仅接受 sha-256 证书指纹".to_owned());
        }
        let bytes = parseHex32(hexPart)?;
        let normalized = formatFingerprint(&bytes);
        if let Some((prevBytes, _)) = &found {
            if !ctEq32(prevBytes, &bytes) {
                return Err("SDP 包含不一致的多条证书指纹".to_owned());
            }
        } else {
            found = Some((bytes, normalized));
        }
    }

    found
        .map(|(_, normalized)| normalized)
        .ok_or_else(|| "SDP 中缺少 sha-256 证书指纹".to_owned())
}

/// 归一化后恒定时间比对两个 SHA-256 证书指纹。
pub fn fingerprintsMatch(a: &str, b: &str) -> bool {
    let (Ok(bytesA), Ok(bytesB)) = (parseFingerprintBytes(a), parseFingerprintBytes(b)) else {
        return false;
    };
    ctEq32(&bytesA, &bytesB)
}

fn ctEq32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff: u8 = 0;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    std::hint::black_box(diff) == 0
}

fn sha256FingerprintOfBytes(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(&digest);
    formatFingerprint(&bytes)
}

fn formatFingerprint(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity("sha-256 ".len() + 32 * 3 - 1);
    out.push_str("sha-256 ");
    for (idx, byte) in bytes.iter().enumerate() {
        if idx > 0 {
            out.push(':');
        }
        let _ = write!(&mut out, "{byte:02X}");
    }
    out
}

fn parseFingerprintBytes(raw: &str) -> Result<[u8; 32], String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("证书指纹不能为空".to_owned());
    }
    let mut parts = trimmed.split_whitespace();
    let first = parts
        .next()
        .ok_or_else(|| "证书指纹不能为空".to_owned())?;
    if let Some(second) = parts.next() {
        if parts.next().is_some() {
            return Err("证书指纹格式无效（包含多余片段）".to_owned());
        }
        if !first.eq_ignore_ascii_case("sha-256") {
            return Err("仅支持 sha-256 证书指纹".to_owned());
        }
        return parseHex32(second);
    }
    parseHex32(first)
}

fn parseHex32(hexBody: &str) -> Result<[u8; 32], String> {
    let bytes = hexBody.as_bytes();
    let mut out = [0u8; 32];
    if bytes.len() == 95 {
        for (i, slot) in out.iter_mut().enumerate() {
            let offset = i * 3;
            let hi = decodeHexNibble(bytes[offset])
                .ok_or_else(|| "证书指纹包含非法十六进制字符".to_owned())?;
            let lo = decodeHexNibble(bytes[offset + 1])
                .ok_or_else(|| "证书指纹包含非法十六进制字符".to_owned())?;
            if i < 31 && bytes[offset + 2] != b':' {
                return Err("证书指纹分隔符格式无效".to_owned());
            }
            *slot = (hi << 4) | lo;
        }
        return Ok(out);
    }
    if bytes.len() == 64 {
        for (i, slot) in out.iter_mut().enumerate() {
            let offset = i * 2;
            let hi = decodeHexNibble(bytes[offset])
                .ok_or_else(|| "证书指纹包含非法十六进制字符".to_owned())?;
            let lo = decodeHexNibble(bytes[offset + 1])
                .ok_or_else(|| "证书指纹包含非法十六进制字符".to_owned())?;
            *slot = (hi << 4) | lo;
        }
        return Ok(out);
    }
    Err("证书指纹长度无效（须为 32 字节 SHA-256 指纹）".to_owned())
}

fn decodeHexNibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ============================================================================
// 本地局域网 IP 探测与 SDP 辅助解析
// ============================================================================

fn discoverLanIpv4Addrs() -> Vec<Ipv4Addr> {
    let mut addrs = Vec::new();
    for target in lanProbeTargets {
        let Ok(probeSock) = UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        if probeSock.connect(target).is_err() {
            continue;
        }
        if let Ok(SocketAddr::V4(localV4)) = probeSock.local_addr() {
            let ip = *localV4.ip();
            if isUsableLanIpv4(ip) && !addrs.contains(&ip) {
                addrs.push(ip);
            }
        }
    }
    addrs
}

fn isUsableLanIpv4(ip: Ipv4Addr) -> bool {
    !ip.is_loopback()
        && !ip.is_unspecified()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && !ip.is_broadcast()
}

fn isLanOrLoopbackIp(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (octets[0] == 100 && (octets[1] & 0xC0) == 64)
        }
        IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            v6.is_loopback() || (seg0 & 0xFE00) == 0xFC00 || (seg0 & 0xFFC0) == 0xFE80
        }
    }
}

fn containsMdnsLocal(candidateLine: &str) -> bool {
    candidateLine
        .split_whitespace()
        .any(|token| token.to_ascii_lowercase().ends_with(".local"))
}

fn stripAsciiPrefix<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    let head = line.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&line[prefix.len()..])
    } else {
        None
    }
}

fn hevcLevel(sdp: &str, index: usize, pt: Pt) -> Result<u8, String> {
    let mut section = 0;
    let mut level = None;
    for line in sdp.lines().map(str::trim) {
        if stripAsciiPrefix(line, "m=").is_some() {
            section += 1;
            continue;
        }
        if section != index + 1 {
            continue;
        }
        let Some((payload, fields)) = stripAsciiPrefix(line, "a=fmtp:")
            .and_then(|value| value.split_once(char::is_whitespace)) else { continue };
        if payload.parse::<u8>().ok() != Some(*pt) {
            continue;
        }
        for field in fields.split(';') {
            let Some((key, value)) = field.split_once('=') else { continue };
            if key.trim().eq_ignore_ascii_case("level-id") {
                let Some(id @ (30 | 60 | 63 | 90 | 93 | 120 | 123 | 150 | 153 | 156 | 180 | 183 | 186)) =
                    value.trim().parse::<u8>().ok() else {
                    return Err("无效的 HEVC 接收级别".into());
                };
                if level.replace(id).is_some() {
                    return Err("重复的 HEVC 接收级别".into());
                }
            }
        }
    }
    Ok(level.unwrap_or(93))
}

fn offeredPayloads(offer: &SdpOffer) -> Vec<Vec<PayloadParams>> {
    offer.media_lines.iter()
        .map(|line| {
            line.rtp_params().into_iter()
                .filter(|params| line.pts.contains(&params.pt()))
                .collect()
        })
        .collect()
}

fn answerHasAbsCaptureTime(sdp: &str) -> bool {
    let mut inSessionLevel = true;
    let mut inActiveVideo = false;
    for rawLine in sdp.split(['\r', '\n']) {
        let line = rawLine.trim();
        if let Some(rest) = stripAsciiPrefix(line, "m=") {
            inSessionLevel = false;
            inActiveVideo = false;
            let mut parts = rest.split_whitespace();
            let Some(mediaKind) = parts.next() else {
                continue;
            };
            let Some(portToken) = parts.next() else {
                continue;
            };
            let portValid = portToken
                .split('/')
                .next()
                .and_then(|p| p.parse::<u16>().ok())
                .is_some_and(|port| port != 0);
            if mediaKind.eq_ignore_ascii_case("video") && portValid {
                inActiveVideo = true;
            }
            continue;
        }
        if !(inSessionLevel || inActiveVideo) {
            continue;
        }
        if let Some(extmapVal) = stripAsciiPrefix(line, "a=extmap:") {
            let mut parts = extmapVal.split_whitespace();
            let Some(idPart) = parts.next() else {
                continue;
            };
            if idPart
                .split('/')
                .nth(1)
                .is_some_and(|dir| dir.eq_ignore_ascii_case("inactive"))
            {
                continue;
            }
            if let Some(uriPart) = parts.next()
                && uriPart.to_ascii_lowercase().contains("abs-capture-time")
            {
                return true;
            }
        }
    }
    false
}

fn candidateToWire(cand: &Candidate, localUfrag: &str, sdpMid: &str) -> IceCandidateWire {
    let mut cloned = cand.clone();
    if !localUfrag.is_empty() {
        cloned.set_ufrag(localUfrag);
    }
    IceCandidateWire {
        candidate: cloned.to_sdp_string(),
        sdpMid: Some(sdpMid.to_owned()),
        sdpMLineIndex: Some(0),
    }
}

fn extractFirstSdpMid(sdp: &str) -> Option<String> {
    for rawLine in sdp.split(['\r', '\n']) {
        let line = rawLine.trim();
        if let Some(rest) = stripAsciiPrefix(line, "a=mid:") {
            let mid = rest.trim();
            if !mid.is_empty() {
                return Some(mid.to_owned());
            }
        }
    }
    None
}
