//! 媒体工作进程内置的轻量 RFC 5389 STUN Binding 客户端。
//!
//! - 在工作进程同一媒体 UDP 套接字上探测公网反射地址（`srflx`），
//!   供局域网直连失败后的跨网打洞与查看端自建 TURN 许可绑定；
//! - 仅按本进程生成的 12 字节 Transaction ID 识别并消费自己的 STUN 响应包，
//!   绝不拦截 `str0m` 自身的 ICE STUN 连通性检查与 DTLS / SRTP 数据。
#![allow(non_snake_case, non_upper_case_globals)]

use sha2::{Digest, Sha256};
use std::hash::{BuildHasher, RandomState};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const stunHeaderBytes: usize = 20;
const stunBindingRequest: u16 = 0x0001;
const stunBindingResponse: u16 = 0x0101;
const stunMagicCookieBytes: [u8; 4] = [0x21, 0x12, 0xA4, 0x42];
const stunMagicCookieU32: u32 = 0x2112_A442;
const stunMagicCookieHiU16: u16 = 0x2112;
const attrMappedAddress: u16 = 0x0001;
const attrXorMappedAddress: u16 = 0x0020;
const retryInterval: Duration = Duration::from_millis(250);
const maxAttemptsPerTarget: u8 = 2;

/// 入站数据包经 STUN 探测器匹配后的处置结果。
pub enum StunPacketOutcome {
    /// 非本探测器发出的 Pending Transaction ID，交由 `str0m` 继续处理。
    NotOurs,
    /// 是本探测器的挂起响应但无新增候选（如错误响应或重复映射地址），已消费。
    Ignored,
    /// 新发现一个尚未上报过的公网反射候选地址。
    Discovered(SocketAddr),
}

struct PendingTarget {
    addr: SocketAddr,
    txId: [u8; 12],
    attempts: u8,
    nextSendAt: Instant,
    done: bool,
}

/// 运行于媒体工作进程主循环内的非阻塞 STUN 反射地址探测器。
pub struct StunGatherer {
    localPort: u16,
    nextSeq: u64,
    resolverRx: Option<Receiver<Vec<SocketAddr>>>,
    targets: Vec<PendingTarget>,
    reportedAddrs: Vec<SocketAddr>,
}

impl StunGatherer {
    pub fn new(servers: Vec<String>, localPort: u16) -> Self {
        let resolverRx = if servers.is_empty() {
            None
        } else {
            Some(spawnEndpointResolver(servers))
        };
        Self {
            localPort,
            nextSeq: 1,
            resolverRx,
            targets: Vec::new(),
            reportedAddrs: Vec::new(),
        }
    }

    /// Reoffer 时若尚无公网反射候选，则轮换 Transaction ID 并重置发送计数重新探测一次。
    pub fn restartIfNeeded(&mut self, now: Instant) {
        if !self.reportedAddrs.is_empty() {
            return;
        }
        for i in 0..self.targets.len() {
            let addr = self.targets[i].addr;
            let nextId = self.nextTxId(addr);
            self.targets[i].txId = nextId;
            self.targets[i].attempts = 0;
            self.targets[i].done = false;
            self.targets[i].nextSendAt = now;
        }
    }

    pub fn poll(&mut self, socket: &UdpSocket, now: Instant) {
        if let Some(rx) = &self.resolverRx {
            match rx.try_recv() {
                Ok(addrs) => {
                    self.resolverRx = None;
                    for addr in addrs {
                        if !self.targets.iter().any(|t| t.addr == addr) {
                            let txId = self.nextTxId(addr);
                            self.targets.push(PendingTarget {
                                addr,
                                txId,
                                attempts: 0,
                                nextSendAt: now,
                                done: false,
                            });
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.resolverRx = None;
                }
            }
        }

        for target in &mut self.targets {
            if target.done || target.attempts >= maxAttemptsPerTarget || now < target.nextSendAt {
                continue;
            }
            let packet = buildBindingRequest(&target.txId);
            let _ = socket.send_to(&packet, target.addr);
            target.attempts += 1;
            target.nextSendAt = now + retryInterval;
        }
    }

    /// 尝试消费一个入站 STUN 响应包；必须匹配目标源地址与 Pending Transaction ID。
    pub fn tryHandlePacket(&mut self, source: SocketAddr, data: &[u8]) -> StunPacketOutcome {
        if data.len() < stunHeaderBytes || data[4..8] != stunMagicCookieBytes {
            return StunPacketOutcome::NotOurs;
        }
        let msgType = u16::from_be_bytes([data[0], data[1]]);
        let Ok(txId): Result<[u8; 12], _> = data[8..20].try_into() else {
            return StunPacketOutcome::NotOurs;
        };

        let Some(targetIdx) = self
            .targets
            .iter()
            .position(|t| t.addr == source && !t.done && t.txId == txId)
        else {
            return StunPacketOutcome::NotOurs;
        };

        if msgType != stunBindingResponse {
            return StunPacketOutcome::Ignored;
        }
        let Some(mapped) = parseBindingResponseAddr(data, &txId) else {
            return StunPacketOutcome::Ignored;
        };
        if !mapped.is_ipv4() || mapped.port() == 0 || isInvalidMappedIp(mapped.ip()) {
            return StunPacketOutcome::Ignored;
        }
        self.targets[targetIdx].done = true;
        if self.reportedAddrs.contains(&mapped) {
            return StunPacketOutcome::Ignored;
        }
        self.reportedAddrs.push(mapped);
        StunPacketOutcome::Discovered(mapped)
    }

    pub fn nextTimeout(&self) -> Option<Instant> {
        self.targets
            .iter()
            .filter(|t| !t.done && t.attempts < maxAttemptsPerTarget)
            .map(|t| t.nextSendAt)
            .min()
    }

    pub fn reportedAddrs(&self) -> &[SocketAddr] {
        &self.reportedAddrs
    }

    fn nextTxId(&mut self, addr: SocketAddr) -> [u8; 12] {
        let seq = self.nextSeq;
        self.nextSeq = self.nextSeq.wrapping_add(1);
        let nowNs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut hasher = Sha256::new();
        hasher.update(b"coda-stun-tx-v2");
        hasher.update(RandomState::new().hash_one(seq).to_le_bytes());
        hasher.update(RandomState::new().hash_one(nowNs).to_le_bytes());
        hasher.update(seq.to_le_bytes());
        hasher.update(self.localPort.to_le_bytes());
        hasher.update(nowNs.to_le_bytes());
        hasher.update(addr.to_string().as_bytes());
        let digest = hasher.finalize();
        let mut txId = [0u8; 12];
        txId.copy_from_slice(&digest[..12]);
        txId
    }
}

fn spawnEndpointResolver(servers: Vec<String>) -> Receiver<Vec<SocketAddr>> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("coda-rd-stun-dns".to_owned())
        .spawn(move || {
            let mut out = Vec::new();
            for entry in servers {
                let clean = entry.trim();
                let clean = clean.strip_prefix("stun:").unwrap_or(clean);
                if clean.is_empty() {
                    continue;
                }
                if let Ok(iter) = clean.to_socket_addrs() {
                    for addr in iter {
                        // 当前媒体 socket 仅绑定 IPv4 (`0.0.0.0`)，过滤掉无法由此发出的 IPv6 目标。
                        if addr.is_ipv4() && !out.contains(&addr) {
                            out.push(addr);
                            break;
                        }
                    }
                }
            }
            let _ = tx.send(out);
        });
    rx
}

fn buildBindingRequest(txId: &[u8; 12]) -> [u8; stunHeaderBytes] {
    let mut buf = [0u8; stunHeaderBytes];
    buf[0..2].copy_from_slice(&stunBindingRequest.to_be_bytes());
    buf[2..4].copy_from_slice(&0u16.to_be_bytes());
    buf[4..8].copy_from_slice(&stunMagicCookieBytes);
    buf[8..20].copy_from_slice(txId);
    buf
}

fn parseBindingResponseAddr(data: &[u8], txId: &[u8; 12]) -> Option<SocketAddr> {
    let declaredLen = u16::from_be_bytes([data[2], data[3]]) as usize;
    if !declaredLen.is_multiple_of(4) {
        return None;
    }
    let bodyEnd = stunHeaderBytes.checked_add(declaredLen)?;
    if bodyEnd > data.len() {
        return None;
    }
    let mut offset = stunHeaderBytes;
    let mut fallbackMapped: Option<SocketAddr> = None;

    while offset + 4 <= bodyEnd {
        let attrType = u16::from_be_bytes([data[offset], data[offset + 1]]);
        let attrLen = u16::from_be_bytes([data[offset + 2], data[offset + 3]]) as usize;
        let valStart = offset + 4;
        let Some(valEnd) = valStart.checked_add(attrLen) else {
            break;
        };
        if valEnd > bodyEnd {
            break;
        }
        let val = &data[valStart..valEnd];
        if attrType == attrXorMappedAddress {
            if let Some(addr) = decodeMappedValue(val, true, txId) {
                return Some(addr);
            }
        } else if attrType == attrMappedAddress && fallbackMapped.is_none() {
            fallbackMapped = decodeMappedValue(val, false, txId);
        }
        let paddedLen = (attrLen.saturating_add(3)) & !3;
        let Some(nextOffset) = valStart.checked_add(paddedLen) else {
            break;
        };
        offset = nextOffset;
    }
    fallbackMapped
}

fn decodeMappedValue(val: &[u8], xored: bool, txId: &[u8; 12]) -> Option<SocketAddr> {
    if val.len() < 8 {
        return None;
    }
    let family = val[1];
    let rawPort = u16::from_be_bytes([val[2], val[3]]);
    let port = if xored {
        rawPort ^ stunMagicCookieHiU16
    } else {
        rawPort
    };
    match family {
        0x01 if val.len() >= 8 => {
            let rawIp = u32::from_be_bytes([val[4], val[5], val[6], val[7]]);
            let ipVal = if xored {
                rawIp ^ stunMagicCookieU32
            } else {
                rawIp
            };
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(ipVal)), port))
        }
        0x02 if val.len() >= 20 => {
            let mut bytes = [0u8; 16];
            bytes.copy_from_slice(&val[4..20]);
            if xored {
                for i in 0..4 {
                    bytes[i] ^= stunMagicCookieBytes[i];
                }
                for i in 0..12 {
                    bytes[4 + i] ^= txId[i];
                }
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(bytes)), port))
        }
        _ => None,
    }
}

fn isInvalidMappedIp(ip: IpAddr) -> bool {
    ip.is_unspecified() || ip.is_loopback() || ip.is_multicast()
}
