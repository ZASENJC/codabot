//! LAN TLS certificate parsing, verification, and self-signed EC P-256 generation.
//! Shared between `lanTls` and `desktopAccount::proxy` (client-side pinned LAN verification).
#![allow(non_snake_case, non_upper_case_globals)]

use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STD};
use ring::digest::{self, SHA256};
use rustls_pki_types::{CertificateDer, ServerName, UnixTime};
use webpki::EndEntityCert;

#[cfg(feature = "lanTls")]
use {
    rcgen::{
        CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
        KeyUsagePurpose, PKCS_ECDSA_P256_SHA256,
    },
    ring::{
        rand::SystemRandom, signature::ECDSA_P256_SHA256_ASN1_SIGNING, signature::EcdsaKeyPair,
    },
    rustls::{crypto::ring::sign::any_ecdsa_type, sign::CertifiedKey},
    rustls_pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer},
    std::{
        sync::Arc,
        time::{Duration, SystemTime, UNIX_EPOCH},
    },
    time::OffsetDateTime,
    zeroize::Zeroizing,
};

const certBeginMarker: &str = "-----BEGIN CERTIFICATE-----";
const certEndMarker: &str = "-----END CERTIFICATE-----";
#[cfg(feature = "lanTls")]
const pkcs8BeginMarker: &str = "-----BEGIN PRIVATE KEY-----";
#[cfg(feature = "lanTls")]
const pkcs8EndMarker: &str = "-----END PRIVATE KEY-----";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertError {
    InvalidDeviceId,
    InvalidPem,
    InvalidEncoding,
    InvalidFingerprint,
    FingerprintMismatch,
    InvalidServerName,
    ParseFailed,
    VerificationFailed,
    SubjectMismatch,
    #[cfg(feature = "lanTls")]
    InvalidPrivateKey,
    #[cfg(feature = "lanTls")]
    KeyMismatch,
    #[cfg(feature = "lanTls")]
    GenerationFailed,
}

impl CertError {
    pub fn message(self) -> &'static str {
        match self {
            Self::InvalidDeviceId => "局域网设备标识格式无效",
            Self::InvalidPem => "局域网设备 TLS 证书格式无效",
            Self::InvalidEncoding => "局域网设备 TLS 证书编码无效",
            Self::InvalidFingerprint => "局域网设备 TLS 证书指纹格式无效",
            Self::FingerprintMismatch => "局域网设备 TLS 证书绑定校验失败",
            Self::InvalidServerName => "局域网设备 TLS 主机身份无效",
            Self::ParseFailed => "局域网设备 TLS 证书解析失败",
            Self::VerificationFailed => "局域网设备 TLS 证书无效或已过期",
            Self::SubjectMismatch => "局域网设备 TLS 主机身份不匹配",
            #[cfg(feature = "lanTls")]
            Self::InvalidPrivateKey => "局域网设备 TLS 私钥无效（须为 EC P-256 PKCS#8）",
            #[cfg(feature = "lanTls")]
            Self::KeyMismatch => "局域网设备 TLS 私钥与证书公钥不匹配",
            #[cfg(feature = "lanTls")]
            Self::GenerationFailed => "局域网设备 TLS 证书生成失败",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedLanCert {
    pub der: Vec<u8>,
    pub sha256: [u8; 32],
    #[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
    pub fingerprint: String,
    #[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
    pub shortFingerprint: String,
    #[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
    pub serverName: String,
    #[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
    pub notBeforeMs: Option<u64>,
    #[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
    pub notAfterMs: Option<u64>,
}

#[cfg(feature = "lanTls")]
pub struct VerifiedCertPair {
    pub deviceId: String,
    pub parsed: ParsedLanCert,
    pub certifiedKey: Arc<CertifiedKey>,
}

#[cfg(feature = "lanTls")]
pub struct GeneratedLanCert {
    pub deviceId: String,
    pub certPem: String,
    pub keyPem: Zeroizing<String>,
    pub parsed: ParsedLanCert,
    pub certifiedKey: Arc<CertifiedKey>,
}

/// Validate a LAN device ID: `[A-Za-z0-9-]{1,63}`, must not start or end with `-`.
/// Returns the lowercased DNS-label form.
#[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
pub fn validateDeviceId(raw: &str) -> Result<String, CertError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 63
        || trimmed.starts_with('-')
        || trimmed.ends_with('-')
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(CertError::InvalidDeviceId);
    }
    Ok(trimmed.to_ascii_lowercase())
}

pub fn sha256Bytes(bytes: &[u8]) -> [u8; 32] {
    let actual = digest::digest(&SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(actual.as_ref());
    out
}

#[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
pub fn sha256Hex(bytes: &[u8]) -> String {
    let digestBytes = sha256Bytes(bytes);
    bytesToHex(&digestBytes)
}

fn bytesToHex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn formatShortFingerprint(hex64: &str) -> String {
    if hex64.len() < 16 {
        return String::new();
    }
    let upper = hex64[..16].to_ascii_uppercase();
    format!(
        "{}-{}-{}-{}",
        &upper[0..4],
        &upper[4..8],
        &upper[8..12],
        &upper[12..16]
    )
}

pub fn normalizeFingerprint256(raw: &str) -> Option<[u8; 32]> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| *c != ':' && !c.is_ascii_whitespace())
        .collect();
    if cleaned.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let (chunks, _) = cleaned.as_bytes().as_chunks::<2>();
    for (i, chunk) in chunks.iter().enumerate() {
        let hi = (chunk[0] as char).to_digit(16)?;
        let lo = (chunk[1] as char).to_digit(16)?;
        out[i] = ((hi << 4) | lo) as u8;
    }
    Some(out)
}

fn decodeSinglePem(
    rawPem: &str,
    beginMarker: &str,
    endMarker: &str,
    minLen: usize,
    maxLen: usize,
) -> Result<Vec<u8>, CertError> {
    if rawPem.len() < minLen || rawPem.len() > maxLen {
        return Err(CertError::InvalidPem);
    }
    let trimmed = rawPem.trim();
    if trimmed.matches(beginMarker).count() != 1
        || trimmed.matches(endMarker).count() != 1
        || !trimmed.starts_with(beginMarker)
        || !trimmed.ends_with(endMarker)
    {
        return Err(CertError::InvalidPem);
    }
    let inner = &trimmed[beginMarker.len()..trimmed.len() - endMarker.len()];
    let b64: String = inner.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if b64.is_empty() {
        return Err(CertError::InvalidEncoding);
    }
    BASE64_STD
        .decode(&b64)
        .map_err(|_| CertError::InvalidEncoding)
}

/// Format a DER-encoded X.509 certificate as canonical PEM (64-char lines).
#[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
pub fn encodeCertPem(der: &[u8]) -> String {
    let b64 = BASE64_STD.encode(der);
    let mut out = String::with_capacity(
        certBeginMarker.len() + certEndMarker.len() + b64.len() + b64.len() / 64 + 4,
    );
    out.push_str(certBeginMarker);
    out.push('\n');
    for chunk in b64.as_bytes().chunks(64) {
        if let Ok(line) = std::str::from_utf8(chunk) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str(certEndMarker);
    out
}

/// Parse and verify a DER-encoded self-signed Direct TLS certificate:
/// - EC P-256 public key, non-CA BasicConstraints
/// - SAN DNS entry matching `<uuid>.coda.local`
/// - Optional pinned SHA-256 fingerprint check (constant-time)
/// - `webpki::EndEntityCert` self-signed `server_auth` verification at current time
#[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
pub fn parseAndVerifyDirectCertDer(
    der: &[u8],
    expectedFingerprint: Option<&str>,
) -> Result<ParsedLanCert, CertError> {
    if der.len() < 128 || der.len() > 8192 {
        return Err(CertError::InvalidEncoding);
    }
    let meta = inspectDirectX509Meta(der).ok_or(CertError::ParseFailed)?;
    if meta.isCa || !meta.isEcP256 {
        return Err(CertError::VerificationFailed);
    }
    let serverName = meta.directServerName.ok_or(CertError::SubjectMismatch)?;
    verifyCertDerForServerName(der, &serverName, expectedFingerprint)
}

/// Parse and verify a PEM-encoded self-signed Direct TLS certificate.
#[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
pub fn parseAndVerifyDirectCertPem(
    rawPem: &str,
    expectedFingerprint: Option<&str>,
) -> Result<ParsedLanCert, CertError> {
    let der = decodeSinglePem(rawPem, certBeginMarker, certEndMarker, 128, 8192)?;
    parseAndVerifyDirectCertDer(&der, expectedFingerprint)
}

/// Parse and verify a single self-signed LAN certificate PEM (`128..=8192` bytes):
/// - SHA-256 fingerprint (64 lowercase hex) and `shortFingerprint` (`XXXX-XXXX-XXXX-XXXX`)
/// - Optional pinned fingerprint check
/// - `webpki::EndEntityCert` self-signed `server_auth` verification at current time
/// - Subject Alt Name match against `expectedServerName` (`<deviceId>.coda.local`)
pub fn parseAndVerifyLanCertPem(
    rawPem: &str,
    expectedServerName: &str,
    expectedFingerprint: Option<&str>,
) -> Result<ParsedLanCert, CertError> {
    let der = decodeSinglePem(rawPem, certBeginMarker, certEndMarker, 128, 8192)?;
    let meta = inspectDirectX509Meta(&der).ok_or(CertError::ParseFailed)?;
    if meta.isCa || !meta.isEcP256 {
        return Err(CertError::VerificationFailed);
    }
    verifyCertDerForServerName(&der, expectedServerName, expectedFingerprint)
}

fn verifyCertDerForServerName(
    der: &[u8],
    expectedServerName: &str,
    expectedFingerprint: Option<&str>,
) -> Result<ParsedLanCert, CertError> {
    let sha256 = sha256Bytes(der);
    let fingerprint = bytesToHex(&sha256);
    let shortFingerprint = formatShortFingerprint(&fingerprint);

    if let Some(expectedFp) = expectedFingerprint {
        let expectedBytes =
            normalizeFingerprint256(expectedFp).ok_or(CertError::InvalidFingerprint)?;
        let mut diff = 0u8;
        for (&a, &b) in sha256.iter().zip(expectedBytes.iter()) {
            diff |= a ^ b;
        }
        if std::hint::black_box(diff) != 0 {
            return Err(CertError::FingerprintMismatch);
        }
    }

    let certDer = CertificateDer::from(der);
    let serverName = ServerName::try_from(expectedServerName.to_owned())
        .map_err(|_| CertError::InvalidServerName)?;
    let parsed = EndEntityCert::try_from(&certDer).map_err(|_| CertError::ParseFailed)?;
    let anchor = webpki::anchor_from_trusted_cert(&certDer).map_err(|_| CertError::ParseFailed)?;
    let now = UnixTime::now();
    parsed
        .verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &[anchor],
            &[],
            now,
            webpki::KeyUsage::server_auth(),
            None,
            None,
        )
        .map_err(|_| CertError::VerificationFailed)?;
    parsed
        .verify_is_valid_for_subject_name(&serverName)
        .map_err(|_| CertError::SubjectMismatch)?;

    let (notBeforeMs, notAfterMs) = extractX509ValidityMs(der).unzip();

    Ok(ParsedLanCert {
        der: der.to_vec(),
        sha256,
        fingerprint,
        shortFingerprint,
        serverName: expectedServerName.to_owned(),
        notBeforeMs,
        notAfterMs,
    })
}

/// Check if a verified LAN certificate DER is expired or will expire within `rotateWindowSecs`.
#[cfg(feature = "lanTls")]
pub fn isCertExpiringSoon(der: &[u8], rotateWindowSecs: u64) -> bool {
    let certDer = CertificateDer::from(der);
    let Ok(parsed) = EndEntityCert::try_from(&certDer) else {
        return true;
    };
    let Ok(anchor) = webpki::anchor_from_trusted_cert(&certDer) else {
        return true;
    };
    let nowSecs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let checkTime = UnixTime::since_unix_epoch(Duration::from_secs(
        nowSecs.saturating_add(rotateWindowSecs),
    ));
    parsed
        .verify_for_usage(
            webpki::ALL_VERIFICATION_ALGS,
            &[anchor],
            &[],
            checkTime,
            webpki::KeyUsage::server_auth(),
            None,
            None,
        )
        .is_err()
}

/// Strictly verify a LAN certificate PEM and EC P-256 PKCS#8 private key PEM pair:
/// - Valid device ID and self-signed `server_auth` cert for `<deviceId>.coda.local` (unexpired)
/// - Strictly EC P-256 PKCS#8 private key
/// - `rustls::crypto::ring::sign::any_ecdsa_type` + `CertifiedKey::keys_match()` 100% key match
#[cfg(feature = "lanTls")]
pub fn verifyCertAndKeyPair(
    certPem: &str,
    keyPem: &str,
    deviceId: &str,
) -> Result<VerifiedCertPair, CertError> {
    let normalizedDeviceId = validateDeviceId(deviceId)?;
    let serverName = format!("{normalizedDeviceId}.coda.local");
    let parsed = parseAndVerifyLanCertPem(certPem, &serverName, None)?;

    let keyDer = Zeroizing::new(
        decodeSinglePem(keyPem, pkcs8BeginMarker, pkcs8EndMarker, 64, 4096)
            .map_err(|_| CertError::InvalidPrivateKey)?,
    );

    // Strictly enforce EC P-256 PKCS#8 (rejects P-384, RSA, Ed25519, SEC1, etc.).
    let rng = SystemRandom::new();
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &keyDer, &rng)
        .map_err(|_| CertError::InvalidPrivateKey)?;

    let privateKey = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(keyDer.to_vec()));
    let signingKey = any_ecdsa_type(&privateKey).map_err(|_| CertError::InvalidPrivateKey)?;
    let certifiedKey =
        CertifiedKey::new(vec![CertificateDer::from(parsed.der.clone())], signingKey);
    certifiedKey
        .keys_match()
        .map_err(|_| CertError::KeyMismatch)?;

    Ok(VerifiedCertPair {
        deviceId: normalizedDeviceId,
        parsed,
        certifiedKey: Arc::new(certifiedKey),
    })
}

/// Generate a self-signed EC P-256 LAN TLS certificate via `rcgen`:
/// - `CN=<deviceId>.coda.local`, `O=Coda Bot`, SAN `DNS:<deviceId>.coda.local`
/// - `ExplicitNoCa` (critical), `KeyUsage=[DigitalSignature, KeyAgreement]` (critical),
///   `ExtKeyUsage=[ServerAuth]`
/// - `notBefore = now - 5m`, `notAfter = now + validityDays`
/// - Private key returned in `Zeroizing<String>`
#[cfg(feature = "lanTls")]
pub fn generateLanCert(deviceId: &str, validityDays: i64) -> Result<GeneratedLanCert, CertError> {
    let normalizedDeviceId = validateDeviceId(deviceId)?;
    let serverName = format!("{normalizedDeviceId}.coda.local");

    let keyPair =
        KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|_| CertError::GenerationFailed)?;

    let mut params = CertificateParams::new(vec![serverName.clone()])
        .map_err(|_| CertError::GenerationFailed)?;
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, serverName);
    dn.push(DnType::OrganizationName, "Coda Bot");
    params.distinguished_name = dn;
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::KeyAgreement,
    ];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];

    let now = OffsetDateTime::now_utc();
    params.not_before = now - time::Duration::minutes(5);
    params.not_after = now + time::Duration::days(validityDays);

    let cert = params
        .self_signed(&keyPair)
        .map_err(|_| CertError::GenerationFailed)?;
    let certPem = cert.pem();
    let keyPem = Zeroizing::new(keyPair.serialize_pem());

    let verified = verifyCertAndKeyPair(&certPem, &keyPem, &normalizedDeviceId)?;

    Ok(GeneratedLanCert {
        deviceId: verified.deviceId,
        certPem,
        keyPem,
        parsed: verified.parsed,
        certifiedKey: verified.certifiedKey,
    })
}

// ============================================================================
// Minimal ASN.1 DER reader for X.509 TBSCertificate.validity (notBefore/notAfter)
// ============================================================================

fn readDerTlv(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let &tag = input.first()?;
    let &lenByte = input.get(1)?;
    let (len, headerLen) = if lenByte & 0x80 == 0 {
        (lenByte as usize, 2usize)
    } else {
        let numBytes = (lenByte & 0x7f) as usize;
        if numBytes == 0 || numBytes > 4 || input.len() < 2 + numBytes {
            return None;
        }
        let mut len = 0usize;
        for &b in &input[2..2 + numBytes] {
            len = (len << 8) | (b as usize);
        }
        (len, 2 + numBytes)
    };
    let end = headerLen.checked_add(len)?;
    if end > input.len() {
        return None;
    }
    Some((tag, &input[headerLen..end], &input[end..]))
}

fn extractX509ValidityMs(der: &[u8]) -> Option<(u64, u64)> {
    // Certificate ::= SEQUENCE { tbsCertificate SEQUENCE, ... }
    let (certTag, certBody, _) = readDerTlv(der)?;
    if certTag != 0x30 {
        return None;
    }
    let (tbsTag, mut tbs, _) = readDerTlv(certBody)?;
    if tbsTag != 0x30 {
        return None;
    }
    // Optional version [0] EXPLICIT (tag 0xA0)
    if tbs.first() == Some(&0xA0) {
        let (_, _, rest) = readDerTlv(tbs)?;
        tbs = rest;
    }
    // serialNumber INTEGER (0x02)
    let (tag, _, rest) = readDerTlv(tbs)?;
    if tag != 0x02 {
        return None;
    }
    // signature AlgorithmIdentifier SEQUENCE (0x30)
    let (tag, _, rest) = readDerTlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    // issuer Name SEQUENCE (0x30)
    let (tag, _, rest) = readDerTlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    // validity Validity SEQUENCE (0x30)
    let (tag, validity, _) = readDerTlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    let (nbTag, nbVal, rest) = readDerTlv(validity)?;
    let (naTag, naVal, _) = readDerTlv(rest)?;
    let notBefore = parseDerTimeMs(nbTag, nbVal)?;
    let notAfter = parseDerTimeMs(naTag, naVal)?;
    Some((notBefore, notAfter))
}

fn parseDerTimeMs(tag: u8, bytes: &[u8]) -> Option<u64> {
    let s = std::str::from_utf8(bytes).ok()?;
    let (year, rest) = match tag {
        // UTCTime: YYMMDDHHMMSSZ
        0x17 => {
            if s.len() != 13 || !s.ends_with('Z') {
                return None;
            }
            let yy: i64 = s[0..2].parse().ok()?;
            let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
            (year, &s[2..12])
        }
        // GeneralizedTime: YYYYMMDDHHMMSSZ
        0x18 => {
            if s.len() != 15 || !s.ends_with('Z') {
                return None;
            }
            let year: i64 = s[0..4].parse().ok()?;
            (year, &s[4..14])
        }
        _ => return None,
    };
    let month: u32 = rest[0..2].parse().ok()?;
    let day: u32 = rest[2..4].parse().ok()?;
    let hour: u32 = rest[4..6].parse().ok()?;
    let minute: u32 = rest[6..8].parse().ok()?;
    let second: u32 = rest[8..10].parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let secs = civilToUnixSecs(year, month, day, hour, minute, second)?;
    u64::try_from(secs).ok()?.checked_mul(1000)
}

fn civilToUnixSecs(year: i64, month: u32, day: u32, h: u32, m: u32, s: u32) -> Option<i64> {
    // Howard Hinnant's civil-from-days inverse algorithm (proleptic Gregorian calendar).
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mAdj = month as u64;
    let doy = (153 * (if mAdj > 2 { mAdj - 3 } else { mAdj + 9 }) + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468;
    days.checked_mul(86_400)?
        .checked_add((h as i64) * 3600 + (m as i64) * 60 + (s as i64))
}

struct DirectX509Meta {
    isCa: bool,
    isEcP256: bool,
    #[cfg_attr(not(feature = "lanTls"), allow(dead_code))]
    directServerName: Option<String>,
}

const oidEcPublicKey: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const oidPrime256v1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const oidSubjectAltName: &[u8] = &[0x55, 0x1d, 0x11];
const oidBasicConstraints: &[u8] = &[0x55, 0x1d, 0x13];

fn isDirectCodaLocalDns(raw: &str) -> bool {
    let Some(prefix) = raw.strip_suffix(".coda.local") else {
        return false;
    };
    let bytes = prefix.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        let isHyphen = matches!(i, 8 | 13 | 18 | 23);
        if isHyphen {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn inspectDirectX509Meta(der: &[u8]) -> Option<DirectX509Meta> {
    let (certTag, certBody, _) = readDerTlv(der)?;
    if certTag != 0x30 {
        return None;
    }
    let (tbsTag, mut tbs, _) = readDerTlv(certBody)?;
    if tbsTag != 0x30 {
        return None;
    }
    // Optional version [0] EXPLICIT
    if tbs.first() == Some(&0xA0) {
        let (_, _, rest) = readDerTlv(tbs)?;
        tbs = rest;
    }
    // serialNumber INTEGER (0x02)
    let (tag, _, rest) = readDerTlv(tbs)?;
    if tag != 0x02 {
        return None;
    }
    // signature AlgorithmIdentifier SEQUENCE (0x30)
    let (tag, _, rest) = readDerTlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    // issuer Name SEQUENCE (0x30)
    let (tag, _, rest) = readDerTlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    // validity Validity SEQUENCE (0x30)
    let (tag, _, rest) = readDerTlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    // subject Name SEQUENCE (0x30)
    let (tag, _, rest) = readDerTlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    // subjectPublicKeyInfo SEQUENCE (0x30)
    let (tag, spki, mut rest) = readDerTlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    let isEcP256 = (|| -> Option<bool> {
        let (algTag, algBody, _) = readDerTlv(spki)?;
        if algTag != 0x30 {
            return Some(false);
        }
        let (oidTag, oidVal, algRest) = readDerTlv(algBody)?;
        if oidTag != 0x06 || oidVal != oidEcPublicKey {
            return Some(false);
        }
        let (curveTag, curveVal, _) = readDerTlv(algRest)?;
        Some(curveTag == 0x06 && curveVal == oidPrime256v1)
    })()
    .unwrap_or(false);

    // Optional issuerUniqueID [1], subjectUniqueID [2], extensions [3]
    if rest.first() == Some(&0x81) {
        let (_, _, next) = readDerTlv(rest)?;
        rest = next;
    }
    if rest.first() == Some(&0x82) {
        let (_, _, next) = readDerTlv(rest)?;
        rest = next;
    }

    let mut isCa = false;
    let mut directServerName = None;
    if rest.first() == Some(&0xA3) {
        let (_, extWrapper, _) = readDerTlv(rest)?;
        let (seqTag, mut exts, _) = readDerTlv(extWrapper)?;
        if seqTag != 0x30 {
            return None;
        }
        while !exts.is_empty() {
            let (extTag, extBody, nextExts) = readDerTlv(exts)?;
            exts = nextExts;
            if extTag != 0x30 {
                continue;
            }
            let (oidTag, oidVal, extRest) = readDerTlv(extBody)?;
            if oidTag != 0x06 {
                continue;
            }
            let (nextTag, nextVal, afterNext) = readDerTlv(extRest)?;
            let extnValue = if nextTag == 0x01 {
                // Skip optional critical BOOLEAN
                let (octTag, octVal, _) = readDerTlv(afterNext)?;
                if octTag != 0x04 {
                    continue;
                }
                octVal
            } else if nextTag == 0x04 {
                nextVal
            } else {
                continue;
            };
            if oidVal == oidBasicConstraints {
                if let Some((bcTag, bcBody, _)) = readDerTlv(extnValue)
                    && bcTag == 0x30
                    && !bcBody.is_empty()
                    && let Some((boolTag, boolVal, _)) = readDerTlv(bcBody)
                    && boolTag == 0x01
                    && boolVal.iter().any(|&b| b != 0)
                {
                    isCa = true;
                }
            } else if oidVal == oidSubjectAltName
                && let Some((sanTag, mut sanBody, _)) = readDerTlv(extnValue)
                && sanTag == 0x30
            {
                while !sanBody.is_empty() {
                    let Some((gnTag, gnVal, nextSan)) = readDerTlv(sanBody) else {
                        break;
                    };
                    sanBody = nextSan;
                    if gnTag == 0x82
                        && let Ok(dns) = std::str::from_utf8(gnVal)
                    {
                        let lower = dns.trim().to_ascii_lowercase();
                        if isDirectCodaLocalDns(&lower) && directServerName.is_none() {
                            directServerName = Some(lower);
                        }
                    }
                }
            }
        }
    }

    Some(DirectX509Meta {
        isCa,
        isEcP256,
        directServerName,
    })
}
