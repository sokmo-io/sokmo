//! Two-factor sign-in with TOTP (RFC 6238): 6 digits, 30-second steps, SHA-1, one step of clock
//! drift either way, as every authenticator app expects. The `totp-rs` crate does the maths; this
//! module adds the one-use rule for codes, recovery codes and the QR code.

use qrcodegen::{QrCode, QrCodeEcc};
use sha2::{Digest, Sha256};
use totp_rs::{Builder, Secret, Totp};

const ISSUER: &str = "Sokmo";
const RECOVERY_CODES: usize = 8;

/// A new random secret, base32 encoded (160 bits, as RFC 4226 recommends).
pub fn new_secret() -> String {
    Secret::generate().to_base32()
}

fn totp(secret: &str, account: &str) -> laravel::Result<Totp> {
    let secret = Secret::try_from_base32(secret).map_err(|error| laravel::Error::msg(error.to_string()))?;

    Builder::new()
        .with_secret(secret)
        .with_issuer(Some(ISSUER))
        .with_account_name(account.replace(':', ""))
        .build()
        .map_err(|error| laravel::Error::msg(error.to_string()))
}

/// The `otpauth://totp/...` link an authenticator app reads from the QR code.
pub fn otpauth_url(secret: &str, account: &str) -> laravel::Result<String> {
    totp(secret, account)?
        .to_url()
        .map_err(|error| laravel::Error::msg(error.to_string()))
}

/// The time step `code` belongs to, if it is valid now and newer than `last_step`. Each code is
/// accepted once: a step at or before the last accepted one is refused.
pub fn verify(secret: &str, code: &str, last_step: Option<i64>, now: u64) -> Option<i64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let totp = totp(secret, "").ok()?;
    let counter = totp.check(&code, now)?;
    let step = i64::try_from(counter).ok()?;

    match last_step {
        Some(last) if step <= last => None,
        _ => Some(step),
    }
}

/// The QR code of `text` as an SVG document, black on white with a quiet zone.
pub fn qr_svg(text: &str) -> laravel::Result<String> {
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium).map_err(|error| laravel::Error::msg(error.to_string()))?;
    let border = 4;
    let size = qr.size() + border * 2;
    let mut path = String::new();
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if qr.get_module(x, y) {
                path.push_str(&format!("M{},{}h1v1h-1z", x + border, y + border));
            }
        }
    }

    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" shape-rendering=\"crispEdges\">\
         <rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/><path d=\"{path}\" fill=\"#000000\"/></svg>"
    ))
}

/// New recovery codes, such as `k3v9q-2mx7d`, and their hashes for storing.
pub fn recovery_codes() -> (Vec<String>, Vec<String>) {
    let codes: Vec<String> = (0..RECOVERY_CODES)
        .map(|_| {
            let raw = laravel::str::random(10).to_lowercase();
            format!("{}-{}", &raw[..5], &raw[5..])
        })
        .collect();
    let hashes = codes.iter().map(|code| hash_code(code)).collect();

    (codes, hashes)
}

pub fn hash_code(code: &str) -> String {
    hex::encode(Sha256::digest(code.trim().to_lowercase().as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 Appendix B's SHA-1 key, "12345678901234567890", in base32.
    const RFC_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

    #[test]
    fn accepts_the_rfc_6238_test_vectors() {
        // Appendix B lists 8-digit codes; a 6-digit code is their last 6 digits.
        for (time, code) in [
            (59, "94287082"),
            (1_111_111_109, "07081804"),
            (1_111_111_111, "14050471"),
            (1_234_567_890, "89005924"),
            (2_000_000_000, "69279037"),
        ] {
            assert!(verify(RFC_SECRET, &code[2..], None, time).is_some(), "{time}");
        }
        assert!(verify(RFC_SECRET, "000000", None, 59).is_none());
    }

    #[test]
    fn a_code_works_once_and_allows_one_step_of_drift() {
        let step = verify(RFC_SECRET, "287082", None, 59).unwrap();
        assert_eq!(step, 1);
        assert!(verify(RFC_SECRET, "287082", Some(step), 59).is_none());
        // 30 seconds later the previous code is still accepted once.
        assert!(verify(RFC_SECRET, "287082", None, 89).is_some());
        assert!(verify(RFC_SECRET, "287 082", None, 59).is_some());
        assert!(verify(RFC_SECRET, "287082", None, 119).is_none());
    }

    #[test]
    fn builds_the_otpauth_link_and_qr_code() {
        let url = otpauth_url(RFC_SECRET, "owner@example.com").unwrap();
        assert!(
            url.starts_with("otpauth://totp/Sokmo:owner%40example.com?secret=GEZDGNBVGY3TQOJQ"),
            "{url}"
        );
        assert!(url.contains("issuer=Sokmo"));
        assert!(qr_svg(&url).unwrap().starts_with("<svg"));
        assert_eq!(new_secret().len(), 32);

        let (codes, hashes) = recovery_codes();
        assert_eq!(codes.len(), 8);
        assert_eq!(hash_code(&codes[0].to_uppercase()), hashes[0]);
    }
}
