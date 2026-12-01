//! 配对密码学原语：随机令牌/配对码、常量时间比较、RFC 7914 scrypt + HMAC-SHA256 手工配对验证。
//! 参数与推导完全对照 `apps/desktop/server/src/utils/mobileLink/directTls.ts` 与 `index.ts`。
#![allow(non_snake_case, non_upper_case_globals)]

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    digest::{SHA256, digest},
    hmac, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{net::IpAddr, num::NonZeroU32};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

const scryptN: usize = 65_536;
const scryptR: usize = 8;
const scryptDkLen: usize = 64;

pub(crate) fn sha256Hex(value: &str) -> String {
    let d = digest(&SHA256, value.as_bytes());
    let mut out = String::with_capacity(64);
    for b in d.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub(crate) fn constantTimeEq(a: &[u8], b: &[u8]) -> bool {
    bool::from(a.ct_eq(b))
}

pub(crate) fn matchesTokenHash(rawToken: &str, expectedHex: &str) -> bool {
    let Some(expected) = decodeHex32(expectedHex) else {
        return false;
    };
    let actual = digest(&SHA256, rawToken.as_bytes());
    constantTimeEq(actual.as_ref(), &expected)
}

fn decodeHex32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for i in 0..32 {
        let hi = (bytes[i * 2] as char).to_digit(16)?;
        let lo = (bytes[i * 2 + 1] as char).to_digit(16)?;
        out[i] = ((hi << 4) | lo) as u8;
    }
    Some(out)
}

pub(crate) fn randomBase64Url32() -> Result<Zeroizing<String>, ()> {
    let rng = SystemRandom::new();
    let mut bytes = Zeroizing::new([0u8; 32]);
    rng.fill(&mut *bytes).map_err(|_| ())?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice())))
}

pub(crate) fn randomBase64Url24() -> Result<Zeroizing<String>, ()> {
    let rng = SystemRandom::new();
    let mut bytes = Zeroizing::new([0u8; 24]);
    rng.fill(&mut *bytes).map_err(|_| ())?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice())))
}

/// 生成密码学无偏随机 12 位十进制数字配对码（000000000000..=999999999999）。
pub(crate) fn randomManualCode12() -> Result<Zeroizing<String>, ()> {
    const limit: u64 = 1_000_000_000_000;
    const rejectThreshold: u64 = u64::MAX - (u64::MAX % limit);
    let rng = SystemRandom::new();
    let mut buf = [0u8; 8];
    loop {
        rng.fill(&mut buf).map_err(|_| ())?;
        let val = u64::from_le_bytes(buf);
        if val < rejectThreshold {
            let code = val % limit;
            return Ok(Zeroizing::new(format!("{code:012}")));
        }
    }
}

pub(crate) fn isValidAppVersion(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

pub(crate) fn isValidClientNonce(raw: &str) -> bool {
    (16..=128).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn isValidClientProof(raw: &str) -> bool {
    (32..=128).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(crate) fn isTwelveDigits(raw: &str) -> bool {
    raw.len() == 12 && raw.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn normalizeFingerprintHex(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(trimmed.to_ascii_lowercase());
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() == 32
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Some(parts.concat().to_ascii_lowercase());
    }
    None
}

pub(crate) fn isPublicHttpsHostname(hostname: &str) -> bool {
    let lower = hostname.trim().to_ascii_lowercase();
    if lower.is_empty()
        || lower.parse::<IpAddr>().is_ok()
        || lower.starts_with('[')
        || lower == "localhost"
        || lower.ends_with(".local")
        || lower.ends_with(".lan")
    {
        return false;
    }
    lower.contains('.')
}

pub(crate) fn certificatePairingBinding(rawFingerprint: &str) -> Option<String> {
    normalizeFingerprintHex(rawFingerprint).map(|fp| format!("fp:{fp}"))
}

pub(crate) fn hostnamePairingBinding(hostname: &str) -> Option<String> {
    let lower = hostname.trim().to_ascii_lowercase();
    isPublicHttpsHostname(&lower).then(|| format!("host:{lower}"))
}

fn isValidPairingBinding(binding: &str) -> bool {
    if let Some(fp) = binding.strip_prefix("fp:") {
        fp.len() == 64 && fp.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    } else if let Some(host) = binding.strip_prefix("host:") {
        (3..=253).contains(&host.len())
            && host
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-'))
    } else {
        false
    }
}

pub(crate) struct ManualPairingProofs {
    pub clientProof: String,
    pub serverProof: String,
}

/// 对应 `directTls.ts` 的 `deriveManualPairingProofs`：
/// scrypt(N=65536, r=8, p=1, dkLen=64) + HMAC-SHA256 推导 clientProof / serverProof。
pub(crate) fn deriveManualPairingProofs(
    manualCode: &str,
    channelBinding: &str,
    clientNonce: &str,
) -> Result<ManualPairingProofs, &'static str> {
    let binding = channelBinding.trim();
    if !isTwelveDigits(manualCode)
        || !isValidPairingBinding(binding)
        || !isValidClientNonce(clientNonce)
    {
        return Err("配对通道绑定参数无效");
    }
    let salt = format!("coda-mobile-link-v2:{binding}:{clientNonce}");
    let mut derived = Zeroizing::new([0u8; scryptDkLen]);
    scryptP1(manualCode.as_bytes(), salt.as_bytes(), &mut *derived);

    let clientKey = hmac::Key::new(hmac::HMAC_SHA256, &derived[0..32]);
    let clientTag = hmac::sign(&clientKey, format!("client:{binding}:{clientNonce}").as_bytes());
    let clientProof = URL_SAFE_NO_PAD.encode(clientTag.as_ref());

    let serverKey = hmac::Key::new(hmac::HMAC_SHA256, &derived[32..64]);
    let serverTag = hmac::sign(&serverKey, format!("server:{binding}:{clientNonce}").as_bytes());
    let serverProof = URL_SAFE_NO_PAD.encode(serverTag.as_ref());

    Ok(ManualPairingProofs {
        clientProof,
        serverProof,
    })
}

/// 纯 Rust RFC 7914 scrypt（固定 N=65536, r=8, p=1），复用 `ring::pbkdf2`，零新依赖。
fn scryptP1(password: &[u8], salt: &[u8], out: &mut [u8]) {
    const blockBytes: usize = 128 * scryptR; // 1024 bytes
    const blockWords: usize = blockBytes / 4; // 256 u32 words
    let one = NonZeroU32::new(1).unwrap();

    let mut b = vec![0u8; blockBytes];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, one, salt, password, &mut b);

    let mut x = [0u32; blockWords];
    for (i, &chunk) in b.as_chunks::<4>().0.iter().enumerate() {
        x[i] = u32::from_le_bytes(chunk);
    }

    let mut v = vec![0u32; scryptN * blockWords];
    let mut y = [0u32; blockWords];

    for i in 0..scryptN {
        v[i * blockWords..(i + 1) * blockWords].copy_from_slice(&x);
        scryptBlockMix(&x, &mut y);
        x.copy_from_slice(&y);
    }

    for _ in 0..scryptN {
        // RFC 7914 Section 5: Integerify(X) = X[2r-1] mod N (little-endian first 64-bit word of last 64-byte chunk).
        let j = (x[(2 * scryptR - 1) * 16] as usize) & (scryptN - 1);
        let vj = &v[j * blockWords..(j + 1) * blockWords];
        for (dst, &src) in x.iter_mut().zip(vj.iter()) {
            *dst ^= src;
        }
        scryptBlockMix(&x, &mut y);
        x.copy_from_slice(&y);
    }

    for (i, &word) in x.iter().enumerate() {
        b[i * 4..(i + 1) * 4].copy_from_slice(&word.to_le_bytes());
    }

    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, one, &b, password, out);

    b.zeroize();
    x.zeroize();
    y.zeroize();
    v.zeroize();
}

#[inline]
fn scryptBlockMix(b: &[u32; 256], y: &mut [u32; 256]) {
    let mut x = [0u32; 16];
    x.copy_from_slice(&b[(2 * scryptR - 1) * 16..2 * scryptR * 16]);

    for i in 0..(2 * scryptR) {
        let block = &b[i * 16..(i + 1) * 16];
        for k in 0..16 {
            x[k] ^= block[k];
        }
        salsa20_8(&mut x);
        let dstIndex = if i & 1 == 0 {
            (i / 2) * 16
        } else {
            (scryptR + i / 2) * 16
        };
        y[dstIndex..dstIndex + 16].copy_from_slice(&x);
    }
}

#[inline]
fn salsa20_8(b: &mut [u32; 16]) {
    let mut x = *b;
    for _ in 0..4 {
        x[4] ^= x[0].wrapping_add(x[12]).rotate_left(7);
        x[8] ^= x[4].wrapping_add(x[0]).rotate_left(9);
        x[12] ^= x[8].wrapping_add(x[4]).rotate_left(13);
        x[0] ^= x[12].wrapping_add(x[8]).rotate_left(18);

        x[9] ^= x[5].wrapping_add(x[1]).rotate_left(7);
        x[13] ^= x[9].wrapping_add(x[5]).rotate_left(9);
        x[1] ^= x[13].wrapping_add(x[9]).rotate_left(13);
        x[5] ^= x[1].wrapping_add(x[13]).rotate_left(18);

        x[14] ^= x[10].wrapping_add(x[6]).rotate_left(7);
        x[2] ^= x[14].wrapping_add(x[10]).rotate_left(9);
        x[6] ^= x[2].wrapping_add(x[14]).rotate_left(13);
        x[10] ^= x[6].wrapping_add(x[2]).rotate_left(18);

        x[3] ^= x[15].wrapping_add(x[11]).rotate_left(7);
        x[7] ^= x[3].wrapping_add(x[15]).rotate_left(9);
        x[11] ^= x[7].wrapping_add(x[3]).rotate_left(13);
        x[15] ^= x[11].wrapping_add(x[7]).rotate_left(18);

        x[1] ^= x[0].wrapping_add(x[3]).rotate_left(7);
        x[2] ^= x[1].wrapping_add(x[0]).rotate_left(9);
        x[3] ^= x[2].wrapping_add(x[1]).rotate_left(13);
        x[0] ^= x[3].wrapping_add(x[2]).rotate_left(18);

        x[6] ^= x[5].wrapping_add(x[4]).rotate_left(7);
        x[7] ^= x[6].wrapping_add(x[5]).rotate_left(9);
        x[4] ^= x[7].wrapping_add(x[6]).rotate_left(13);
        x[5] ^= x[4].wrapping_add(x[7]).rotate_left(18);

        x[11] ^= x[10].wrapping_add(x[9]).rotate_left(7);
        x[8] ^= x[11].wrapping_add(x[10]).rotate_left(9);
        x[9] ^= x[8].wrapping_add(x[11]).rotate_left(13);
        x[10] ^= x[9].wrapping_add(x[8]).rotate_left(18);

        x[12] ^= x[15].wrapping_add(x[14]).rotate_left(7);
        x[13] ^= x[12].wrapping_add(x[15]).rotate_left(9);
        x[14] ^= x[13].wrapping_add(x[12]).rotate_left(13);
        x[15] ^= x[14].wrapping_add(x[13]).rotate_left(18);
    }
    for i in 0..16 {
        b[i] = b[i].wrapping_add(x[i]);
    }
}
