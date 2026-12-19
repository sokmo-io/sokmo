//! App JWT claims and key handling.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{SystemTime, UNIX_EPOCH};

use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use sokmo_github::{AppAuth, AppClaims, Error, Secret};

const PRIVATE_KEY: &str = include_str!("fixtures/test-app-key.pem");
const PUBLIC_KEY: &[u8] = include_bytes!("fixtures/test-app-key.pub.pem");

fn decode(token: &Secret, validate_exp: bool) -> jsonwebtoken::TokenData<AppClaims> {
    let mut validation = Validation::new(Algorithm::RS256);
    validation.validate_exp = validate_exp;
    validation.set_issuer(&["Iv23liExampleClientId"]);
    validation.set_required_spec_claims(&["exp", "iat", "iss"]);

    jsonwebtoken::decode(
        token.expose(),
        &DecodingKey::from_rsa_pem(PUBLIC_KEY).unwrap(),
        &validation,
    )
    .unwrap()
}

#[test]
fn claims_are_backdated_and_expire_within_ten_minutes() {
    let auth = AppAuth::from_pem("Iv23liExampleClientId", &Secret::new(PRIVATE_KEY)).unwrap();
    let now = 1_800_000_000;

    let data = decode(&auth.jwt_at(now).unwrap(), false);

    assert_eq!(data.header.alg, Algorithm::RS256);
    assert_eq!(data.claims.iss, "Iv23liExampleClientId");
    assert_eq!(data.claims.iat, now - 60);
    assert!(data.claims.exp > now);
    assert!(data.claims.exp <= now + 600);
}

#[test]
fn a_fresh_jwt_verifies_now() {
    let auth = AppAuth::from_pem("Iv23liExampleClientId", &Secret::new(PRIVATE_KEY)).unwrap();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();

    let data = decode(&auth.jwt().unwrap(), true);

    assert!(data.claims.iat <= now - 60);
    assert!(data.claims.exp <= now + 600);
}

#[test]
fn a_bad_key_is_rejected_and_debug_hides_the_key() {
    assert!(matches!(
        AppAuth::from_pem("1", &Secret::new("not a key")),
        Err(Error::InvalidKey(_))
    ));

    let auth = AppAuth::from_pem("1", &Secret::new(PRIVATE_KEY)).unwrap();
    let debug = format!("{auth:?} {:?}", auth.jwt_at(1_800_000_000).unwrap());
    assert!(!debug.contains("MII"));
    assert!(!debug.contains("eyJ"));
    assert!(debug.contains("[redacted]"));
}
