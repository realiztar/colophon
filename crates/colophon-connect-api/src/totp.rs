//! The authenticator's codes: TOTP (RFC 6238) as authenticator apps make
//! them by default, six digits every 30 seconds from HMAC-SHA1 of a
//! shared secret. The server checks them; tests and the app can make them.

use sha1::{Digest, Sha1};

/// Seconds each code lasts.
pub const STEP: i64 = 30;
/// Digits in a code.
pub const DIGITS: usize = 6;
/// Bytes of a secret: 160 bits, as RFC 4226 recommends.
pub const SECRET_LEN: usize = 20;

/// The time step `unix` falls in.
pub fn step_of(unix: i64) -> i64 {
    unix.div_euclid(STEP)
}

/// The code for `step` from `secret`.
pub fn code_at(secret: &[u8], step: i64) -> String {
    let mac = hmac_sha1(secret, &step.to_be_bytes());
    let offset = usize::from(mac[19] & 0x0f);
    let n = u32::from_be_bytes([mac[offset] & 0x7f, mac[offset + 1], mac[offset + 2], mac[offset + 3]]);
    format!("{:06}", n % 1_000_000)
}

/// The code for the moment `unix`, from a secret written in base32.
pub fn code(secret_base32: &str, unix: i64) -> Option<String> {
    Some(code_at(&from_base32(secret_base32)?, step_of(unix)))
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..20].copy_from_slice(&Sha1::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha1::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha1::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Base32 (RFC 4648) without padding, as authenticators take secrets.
pub fn to_base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Base32 back to bytes; spaces, dashes and padding are skipped, and
/// letters may be either case.
pub fn from_base32(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !matches!(c, b' ' | b'-' | b'=')) {
        let value = ALPHABET.iter().position(|&a| a == c.to_ascii_uppercase())? as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

/// The link authenticator apps open or read from a QR code.
pub fn uri(username: &str, secret_base32: &str) -> String {
    format!(
        "otpauth://totp/Colophon:{username}?secret={secret_base32}&issuer=Colophon&digits={DIGITS}&period={STEP}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6238, appendix B, with SHA-1 and its 20-byte secret, to 6 digits.
    #[test]
    fn the_rfc_codes() {
        let secret = b"12345678901234567890";
        for (time, want) in
            [(59, "287082"), (1_111_111_109, "081804"), (1_234_567_890, "005924"), (2_000_000_000, "279037")]
        {
            assert_eq!(code_at(secret, step_of(time)), want);
        }
    }

    #[test]
    fn base32_goes_and_comes_back() {
        assert_eq!(to_base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(from_base32("mzxw 6ytb-oi").unwrap(), b"foobar");
        assert_eq!(from_base32("MZXW6YTBOI======").unwrap(), b"foobar");
        assert!(from_base32("not base32!").is_none());
        let secret: Vec<u8> = (0..20).collect();
        assert_eq!(from_base32(&to_base32(&secret)).unwrap(), secret);
    }
}
