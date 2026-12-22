//! A token the server hands to a CLI it starts, so the CLI can use Kepler's own tools for one turn.
//!
//! It is signed with a key that exists only in this process, so it dies with a restart and no
//! database row outlives it. It carries a user and an organization and an end time, and it acts
//! with at most the rights of a member: the CLI never manages people or billing.

use std::sync::OnceLock;

use uuid::Uuid;

use crate::auth::hmac_sha256;

const PREFIX: &str = "kcli";

fn key() -> &'static [u8; 32] {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut bytes = [0u8; 32];
        bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
        bytes
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sign(user: Uuid, organization: Uuid, expires: i64) -> String {
    let message = format!("{PREFIX}.{user}.{organization}.{expires}");
    hex(&hmac_sha256(key(), message.as_bytes()))
}

/// A token for `user` in `organization` that stops working `seconds` from `now`.
pub fn mint(user: Uuid, organization: Uuid, now: i64, seconds: i64) -> String {
    let expires = now + seconds;
    format!(
        "{PREFIX}.{user}.{organization}.{expires}.{}",
        sign(user, organization, expires)
    )
}

/// Whether this is a token of an agent, still good or not.
pub fn is_ours(token: &str) -> bool {
    token.split('.').next() == Some(PREFIX)
}

/// The user and organization a token stands for, when it is ours, signed and not over.
pub fn verify(token: &str, now: i64) -> Option<(Uuid, Uuid)> {
    let mut parts = token.split('.');
    if parts.next()? != PREFIX {
        return None;
    }
    let user = Uuid::parse_str(parts.next()?).ok()?;
    let organization = Uuid::parse_str(parts.next()?).ok()?;
    let expires: i64 = parts.next()?.parse().ok()?;
    let signature = parts.next()?;
    if parts.next().is_some() || expires <= now {
        return None;
    }
    let expected = sign(user, organization, expires);
    // Same length, compared without stopping at the first difference.
    let same = signature.len() == expected.len()
        && signature
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0;
    same.then_some((user, organization))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_ours_signed_and_short() {
        let (user, organization) = (Uuid::new_v4(), Uuid::new_v4());
        let token = mint(user, organization, 1_000, 600);
        assert_eq!(verify(&token, 1_100), Some((user, organization)));
        assert_eq!(verify(&token, 1_600), None, "over");
        let other = mint(Uuid::new_v4(), organization, 1_000, 600);
        let forged = token.replacen(&user.to_string(), other.split('.').nth(1).unwrap(), 1);
        assert_eq!(
            verify(&forged, 1_100),
            None,
            "another user with this signature"
        );
        assert_eq!(verify("a-normal-session-token", 1_100), None);
        assert_eq!(verify(&format!("{token}.x"), 1_100), None);
    }
}
