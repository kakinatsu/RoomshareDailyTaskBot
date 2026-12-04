use crate::configuration::var;
use ed25519_dalek::{Signature, VerifyingKey};
use worker::{Env, Request, Result};

pub(super) async fn verified_body(
    request: &mut Request,
    env: &Env,
    started: u64,
) -> Result<Option<Vec<u8>>> {
    let stamp = request
        .headers()
        .get("X-Signature-Timestamp")?
        .unwrap_or_default();
    let signature = request
        .headers()
        .get("X-Signature-Ed25519")?
        .unwrap_or_default();
    let body = request.bytes().await?;
    let key = hex::decode(var(env, "DISCORD_PUBLIC_KEY"))
        .ok()
        .and_then(|v| <[u8; 32]>::try_from(v).ok())
        .and_then(|v| VerifyingKey::from_bytes(&v).ok());
    let sig = hex::decode(signature)
        .ok()
        .and_then(|v| Signature::from_slice(&v).ok());
    let mut signed = stamp.as_bytes().to_vec();
    signed.extend(&body);
    let valid = stamp
        .parse::<u64>()
        .is_ok_and(|s| s.abs_diff(started / 1000) <= 300)
        && stamp.bytes().all(|b| b.is_ascii_digit())
        && key
            .zip(sig)
            .is_some_and(|(k, s)| k.verify_strict(&signed, &s).is_ok());
    Ok(valid.then_some(body))
}
