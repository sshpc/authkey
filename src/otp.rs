//! otpauth:// 解析 + TOTP/HOTP 计算（RFC 6238 / RFC 4226）
//! 算法全部手写，避免依赖 totp-rs 未稳定的 API。

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use subtle::ConstantTimeEq;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Algorithm {
    #[default]
    Sha1,
    Sha256,
    Sha512,
}

impl Algorithm {
    fn parse(s: &str) -> Self {
        match s.to_ascii_uppercase().as_str() {
            "SHA256" => Self::Sha256,
            "SHA512" => Self::Sha512,
            _ => Self::Sha1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OtpKind {
    #[default]
    Totp,
    Hotp,
}

/// 一条 2FA 记录；secret 为解码后的原始字节。
#[derive(Debug, Clone)]
pub struct OtpEntry {
    pub issuer: String,
    pub account: String,
    pub secret: Vec<u8>,
    pub digits: u32,
    pub period: u64,
    pub algorithm: Algorithm,
    pub kind: OtpKind,
    pub counter: u64,
    pub raw_url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    NotOtpAuth,
    MissingSecret,
    BadSecret,
    BadParams,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Self::NotOtpAuth => "不是 otpauth:// 链接",
            Self::MissingSecret => "缺少 secret 参数",
            Self::BadSecret => "secret 不是合法的 Base32",
            Self::BadParams => "参数格式错误",
        };
        f.write_str(s)
    }
}

/// 规范化 Base32：大写、去空格与连字符、补 padding（RFC4648）。
fn normalize_base32(s: &str) -> String {
    let mut out: String = s
        .bytes()
        .map(|b| b.to_ascii_uppercase() as char)
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '=')
        .collect();
    let payload = out.trim_end_matches('=').len();
    let pad = match payload % 8 {
        2 => 6,
        4 => 4,
        5 => 3,
        7 => 1,
        _ => 0,
    };
    out.truncate(payload);
    for _ in 0..pad {
        out.push('=');
    }
    out
}

fn decode_secret(s: &str) -> Result<Vec<u8>, ParseError> {
    let norm = normalize_base32(s);
    base32::decode(base32::Alphabet::Rfc4648 { padding: true }, &norm)
        .filter(|v| !v.is_empty())
        .ok_or(ParseError::BadSecret)
}

impl OtpEntry {
    /// 从 otpauth:// 链接解析。支持 totp 与 hotp，可选 algorithm/digits/period/counter/issuer。
    pub fn from_url(raw: &str) -> Result<Self, ParseError> {
        let raw = raw.trim();
        let url = Url::parse(raw).map_err(|_| ParseError::NotOtpAuth)?;
        if !url.scheme().eq_ignore_ascii_case("otpauth") {
            return Err(ParseError::NotOtpAuth);
        }
        let kind = match url.host_str().unwrap_or("").to_ascii_lowercase().as_str() {
            "hotp" => OtpKind::Hotp,
            "totp" => OtpKind::Totp,
            _ => return Err(ParseError::NotOtpAuth),
        };

        let mut secret = None;
        let mut issuer = String::new();
        let mut algorithm = Algorithm::Sha1;
        let mut digits = 6u32;
        let mut period = 30u64;
        let mut counter = 0u64;

        for (k, v) in url.query_pairs() {
            match k.to_ascii_lowercase().as_str() {
                "secret" => secret = Some(decode_secret(&v)?),
                "issuer" => issuer = v.into_owned(),
                "algorithm" => algorithm = Algorithm::parse(&v),
                "digits" => {
                    digits = v.parse().map_err(|_| ParseError::BadParams)?;
                    if !(6..=10).contains(&digits) {
                        return Err(ParseError::BadParams);
                    }
                }
                "period" => {
                    period = v.parse().map_err(|_| ParseError::BadParams)?;
                    if period == 0 {
                        return Err(ParseError::BadParams);
                    }
                }
                "counter" => counter = v.parse().map_err(|_| ParseError::BadParams)?,
                _ => {}
            }
        }

        // label: issuer:account（issuer 优先取 query，其次 label）
        let label = percent_decode_str(url.path().trim_start_matches('/'));
        let (label_issuer, mut account) = match label.split_once(':') {
            Some((i, a)) => (i.trim().to_string(), a.trim().to_string()),
            None => (String::new(), label.trim().to_string()),
        };
        if issuer.is_empty() {
            issuer = label_issuer;
        }
        if account.is_empty() {
            account = "未命名账号".to_string();
        }

        Ok(Self {
            issuer,
            account,
            secret: secret.ok_or(ParseError::MissingSecret)?,
            digits,
            period,
            algorithm,
            kind,
            counter,
            raw_url: raw.to_string(),
        })
    }

    /// 生成当前验证码。
    pub fn code(&self) -> String {
        match self.kind {
            OtpKind::Totp => {
                let now = chrono::Utc::now().timestamp() as u64;
                self.code_at_counter(now / self.period)
            }
            OtpKind::Hotp => self.code_at_counter(self.counter),
        }
    }

    fn code_at_counter(&self, counter: u64) -> String {
        let msg = counter.to_be_bytes();
        let hash = match self.algorithm {
            Algorithm::Sha1 => {
                let mut mac = Hmac::<Sha1>::new_from_slice(&self.secret).expect("HMAC any key size");
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
            Algorithm::Sha256 => {
                let mut mac =
                    Hmac::<Sha256>::new_from_slice(&self.secret).expect("HMAC any key size");
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
            Algorithm::Sha512 => {
                let mut mac =
                    Hmac::<Sha512>::new_from_slice(&self.secret).expect("HMAC any key size");
                mac.update(&msg);
                mac.finalize().into_bytes().to_vec()
            }
        };
        let offset = (hash[hash.len() - 1] & 0x0f) as usize;
        let bin = ((hash[offset] & 0x7f) as u32) << 24
            | (hash[offset + 1] as u32) << 16
            | (hash[offset + 2] as u32) << 8
            | hash[offset + 3] as u32;
        let code = bin % 10u32.pow(self.digits);
        format!("{:0width$}", code, width = self.digits as usize)
    }

    /// 距下个周期剩余秒数；HOTP 返回 0。
    pub fn remaining(&self) -> u64 {
        match self.kind {
            OtpKind::Totp => {
                let now = chrono::Utc::now().timestamp() as u64;
                self.period - (now % self.period)
            }
            OtpKind::Hotp => 0,
        }
    }

    /// 当前周期进度 0.0..=1.0，用于进度条。
    pub fn elapsed_fraction(&self) -> f32 {
        match self.kind {
            OtpKind::Totp => {
                let now = chrono::Utc::now().timestamp() as u64;
                (now % self.period) as f32 / self.period as f32
            }
            OtpKind::Hotp => 0.0,
        }
    }

    /// 恒定时间比较用户输入与当前验证码。
    #[allow(dead_code)]
    pub fn verify(&self, input: &str) -> bool {
        let code = self.code();
        bool::from(code.as_bytes().ct_eq(input.trim().as_bytes()))
    }
}

fn percent_decode_str(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_sha1_vector() {
        // RFC 6238 Appendix B: secret "12345678901234567890", T=59 -> 94287082 (8 digits)
        let secret = b"12345678901234567890".to_vec();
        let entry = OtpEntry {
            issuer: String::new(),
            account: String::new(),
            secret,
            digits: 8,
            period: 30,
            algorithm: Algorithm::Sha1,
            kind: OtpKind::Totp,
            counter: 0,
            raw_url: String::new(),
        };
        assert_eq!(entry.code_at_counter(1), "94287082");
        // RFC 6238: T=1111111109 -> counter=37037036 -> 07081804
        assert_eq!(entry.code_at_counter(3_703_703_6), "07081804");
        // RFC 6238: T=1111111111 -> counter=37037037 -> 14050471
        assert_eq!(entry.code_at_counter(3_703_703_7), "14050471");
    }

    #[test]
    fn parse_standard_otpauth() {
        let url = "otpauth://totp/GitHub:test@example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub&algorithm=SHA1&digits=6&period=30";
        let e = OtpEntry::from_url(url).unwrap();
        assert_eq!(e.issuer, "GitHub");
        assert_eq!(e.account, "test@example.com");
        assert_eq!(e.digits, 6);
        assert_eq!(e.secret.len(), 10);
    }
}
