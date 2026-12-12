//! 同一份插件制品在安装、启停对账和管理页面共用内容摘要。
//! 旧版随包记录接受 Bun 的短哈希，当前版本始终写入完整 SHA-256。
use sha2::{Digest, Sha256};

pub(crate) fn sha256Hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn wyhashMum(a: u64, b: u64) -> u64 {
    let prod = u128::from(a).wrapping_mul(u128::from(b));
    (prod as u64) ^ ((prod >> 64) as u64)
}

/// 兼容旧 Bun 版 `Bun.hash(source).toString(16)`（wyhash final4，seed=0）。
fn wyhash64(data: &[u8]) -> u64 {
    const s0: u64 = 0xa076_1d64_78bd_642f;
    const s1: u64 = 0xe703_7ed1_a0b4_28db;
    const s2: u64 = 0x8ebc_6af0_9c88_c6e3;
    const s3: u64 = 0x5899_65cc_7537_4cc3;
    let r8 =
        |offset: usize| -> u64 { u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap()) };
    let r4 = |offset: usize| -> u64 {
        u64::from(u32::from_le_bytes(
            data[offset..offset + 4].try_into().unwrap(),
        ))
    };
    let mut seed = wyhashMum(s0, s1);
    let len = data.len();
    let (a, b) = if len <= 16 {
        if len >= 4 {
            let a = (r4(0) << 32) | r4((len >> 3) << 2);
            let b = (r4(len - 4) << 32) | r4(len - 4 - ((len >> 3) << 2));
            (a, b)
        } else if len > 0 {
            let a = (u64::from(data[0]) << 16)
                | (u64::from(data[len >> 1]) << 8)
                | u64::from(data[len - 1]);
            (a, 0)
        } else {
            (0, 0)
        }
    } else {
        let mut i = len;
        let mut p = 0usize;
        if i > 48 {
            let mut see1 = seed;
            let mut see2 = seed;
            while i > 48 {
                seed = wyhashMum(r8(p) ^ s1, r8(p + 8) ^ seed);
                see1 = wyhashMum(r8(p + 16) ^ s2, r8(p + 24) ^ see1);
                see2 = wyhashMum(r8(p + 32) ^ s3, r8(p + 40) ^ see2);
                p += 48;
                i -= 48;
            }
            seed ^= see1 ^ see2;
        }
        while i > 16 {
            seed = wyhashMum(r8(p) ^ s1, r8(p + 8) ^ seed);
            p += 16;
            i -= 16;
        }
        (r8(p + i - 16), r8(p + i - 8))
    };
    let prod = u128::from(a ^ s1).wrapping_mul(u128::from(b ^ seed));
    let lo = prod as u64;
    let hi = (prod >> 64) as u64;
    wyhashMum(lo ^ s0 ^ (len as u64), hi ^ s1)
}

pub(crate) fn matchesBundledHash(recorded: &str, bytes: &[u8], sha256: &str) -> bool {
    if recorded == sha256 {
        return true;
    }
    if (1..=16).contains(&recorded.len())
        && recorded.bytes().all(|b| b.is_ascii_hexdigit())
        && let Ok(expected) = u64::from_str_radix(recorded, 16)
    {
        return wyhash64(bytes) == expected;
    }
    false
}
