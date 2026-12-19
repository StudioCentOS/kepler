//! AES-256-GCM secret vault (R7a), byte-compatible with Node's
//! `sealSecret`/`unsealSecret` in `desktop/src/server/security.ts`.
//!
//! Sealed shape: `autcir-enc:v1:{iv base64url}:{tag base64url}:{ct base64url}`
//! with a 12-byte IV, a 16-byte tag and the AAD bound per record
//! (`mcp_server:{id}` / `plugin:{id}`), so a sealed value copied to another
//! record never opens.
//!
//! Key resolution, in order (resolved once per process):
//! 1. `KEPLER_ENCRYPTION_KEY`, else `AUTCIR_ENCRYPTION_KEY`: 64-hex decodes to
//!    bytes, a base64 value decoding to 32 bytes is used directly, anything
//!    else is SHA-256 hashed (Node parity).
//! 2. `KEPLER_VAULT_KEY_FILE`: load-or-create a 64-hex key file (parent dir
//!    `0700`, file `0600`). A file whose content starts with `sealed:` is
//!    invalid and never used as key material; resolution falls through.
//! 3. An ephemeral random key (with a warning): secrets sealed in this
//!    process do not survive a restart.

use std::path::Path;
use std::sync::OnceLock;

use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD},
    Engine as _,
};
use rand::RngCore;
use ring::aead::{Aad, LessSafeKey, UnboundKey, AES_256_GCM};
use sha2::{Digest, Sha256};

struct ResolvedKey {
    key: [u8; 32],
    ephemeral: bool,
}

fn resolved_key() -> &'static ResolvedKey {
    static KEY: OnceLock<ResolvedKey> = OnceLock::new();
    KEY.get_or_init(resolve_key)
}

fn resolve_key() -> ResolvedKey {
    if let Some(key) = key_from_env() {
        return ResolvedKey {
            key,
            ephemeral: false,
        };
    }
    if let Some(key) = key_from_vault_file_env() {
        return ResolvedKey {
            key,
            ephemeral: false,
        };
    }
    tracing::warn!(
        "no KEPLER_ENCRYPTION_KEY/AUTCIR_ENCRYPTION_KEY or KEPLER_VAULT_KEY_FILE configured; \
         IDE Store secrets will use an ephemeral key and will not survive a restart"
    );
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    ResolvedKey {
        key,
        ephemeral: true,
    }
}

fn env_key_raw() -> Option<String> {
    for name in ["KEPLER_ENCRYPTION_KEY", "AUTCIR_ENCRYPTION_KEY"] {
        if let Ok(value) = std::env::var(name) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Whether a vault key is configured, by environment or key file. A server that stores provider keys and
/// cloud credentials must not start without one: with the ephemeral key every sealed secret is lost at the
/// next restart.
pub fn key_is_configured() -> bool {
    configured_from(
        env_key_raw().is_some(),
        std::env::var("KEPLER_VAULT_KEY_FILE").ok().as_deref(),
    )
}

fn configured_from(env_key: bool, key_file: Option<&str>) -> bool {
    env_key || key_file.is_some_and(|path| !path.trim().is_empty())
}

fn key_from_env() -> Option<[u8; 32]> {
    env_key_raw().map(|raw| key_from_raw(&raw))
}

/// Node's key derivation from a raw configured string: 64-hex bytes, else a
/// base64 value that decodes to 32 bytes, else SHA-256 of the raw string.
fn key_from_raw(raw: &str) -> [u8; 32] {
    let trimmed = raw.trim();
    if trimmed.len() == 64 {
        if let Some(bytes) = decode_hex(trimmed) {
            return bytes;
        }
    }
    for engine in [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD] {
        if let Ok(decoded) = engine.decode(trimmed) {
            if decoded.len() == 32 {
                let mut key = [0u8; 32];
                key.copy_from_slice(&decoded);
                return key;
            }
        }
    }
    let digest = Sha256::digest(trimmed.as_bytes());
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

fn decode_hex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (index, pair) in text.as_bytes().chunks(2).enumerate() {
        let pair = std::str::from_utf8(pair).ok()?;
        out[index] = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(out)
}

fn key_from_vault_file_env() -> Option<[u8; 32]> {
    let raw = std::env::var("KEPLER_VAULT_KEY_FILE").ok()?;
    let path = raw.trim();
    if path.is_empty() {
        return None;
    }
    load_or_create_vault_key(Path::new(path))
}

/// Loads a 64-hex vault key file, or creates one with a fresh random key
/// (parent directory `0700`, file `0600`). A `sealed:`-prefixed file is
/// invalid key material and yields `None` without being overwritten.
fn load_or_create_vault_key(path: &Path) -> Option<[u8; 32]> {
    if path.exists() {
        let raw = std::fs::read_to_string(path).ok()?;
        let trimmed = raw.trim();
        if trimmed.starts_with("sealed:") {
            tracing::warn!(
                path = %path.display(),
                "vault key file holds a sealed value, not key material; ignoring it"
            );
            return None;
        }
        if let Some(key) = decode_hex(trimmed) {
            return Some(key);
        }
        // Any other unreadable content is replaced, matching Node's
        // load-or-create behaviour.
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let _ = std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(parent);
            }
            #[cfg(not(unix))]
            {
                let _ = std::fs::create_dir_all(parent);
            }
        }
    }
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).ok()?;
    use std::io::Write as _;
    file.write_all(format!("{hex}\n").as_bytes()).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Some(key)
}

/// True when the process key is the ephemeral fallback (no configured key).
pub fn is_using_ephemeral_encryption_key() -> bool {
    resolved_key().ephemeral
}

fn less_safe_key(key: &[u8; 32]) -> LessSafeKey {
    // UnboundKey::new only fails for a wrong-length key; ours is always 32.
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).expect("32-byte AES-256 key"))
}

fn seal_with_key(key: &[u8; 32], plaintext: &str, aad: &str) -> String {
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    seal_with_iv(key, &iv, plaintext, aad)
}

fn seal_with_iv(key: &[u8; 32], iv: &[u8; 12], plaintext: &str, aad: &str) -> String {
    let nonce = ring::aead::Nonce::assume_unique_for_key(*iv);
    let sealing_key = less_safe_key(key);
    let mut ciphertext = plaintext.as_bytes().to_vec();
    // ring appends the 16-byte tag to the ciphertext in place.
    sealing_key
        .seal_in_place_append_tag(nonce, Aad::from(aad.as_bytes()), &mut ciphertext)
        .expect("AES-256-GCM sealing cannot fail for a valid key");
    let (ct, tag) = ciphertext.split_at(ciphertext.len() - 16);
    format!(
        "autcir-enc:v1:{}:{}:{}",
        URL_SAFE_NO_PAD.encode(iv),
        URL_SAFE_NO_PAD.encode(tag),
        URL_SAFE_NO_PAD.encode(ct)
    )
}

fn decode_b64url(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(text)
        .or_else(|_| URL_SAFE.decode(text))
        .ok()
}

fn unseal_with_key(key: &[u8; 32], sealed: &str, aad: &str) -> Option<String> {
    let parts: Vec<&str> = sealed.split(':').collect();
    if parts.len() != 5 || parts[0] != "autcir-enc" || parts[1] != "v1" {
        return None;
    }
    let iv_bytes = decode_b64url(parts[2])?;
    let tag = decode_b64url(parts[3])?;
    let ciphertext = decode_b64url(parts[4])?;
    if iv_bytes.len() != 12 || tag.len() != 16 {
        return None;
    }
    let mut iv = [0u8; 12];
    iv.copy_from_slice(&iv_bytes);
    let nonce = ring::aead::Nonce::assume_unique_for_key(iv);
    let opening_key = less_safe_key(key);
    let mut combined = ciphertext;
    combined.extend_from_slice(&tag);
    let opened = opening_key
        .open_in_place(nonce, Aad::from(aad.as_bytes()), &mut combined)
        .ok()?;
    String::from_utf8(opened.to_vec()).ok()
}

/// Seals `plaintext` under `aad` with the process key (Node `sealSecret`).
pub fn seal_secret(plaintext: &str, aad: &str) -> String {
    seal_with_key(&resolved_key().key, plaintext, aad)
}

/// Opens a sealed value under `aad` with the process key (Node
/// `unsealSecret`); `None` for any malformed, tampered or wrong-AAD value.
pub fn unseal_secret(sealed: &str, aad: &str) -> Option<String> {
    unseal_with_key(&resolved_key().key, sealed, aad)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key() -> [u8; 32] {
        key_from_raw("interop-test-key")
    }

    #[test]
    fn seal_unseal_roundtrip_and_format() {
        let key = test_key();
        let sealed = seal_with_key(&key, "a-secret-token", "mcp_server:mcp-1");
        let parts: Vec<&str> = sealed.split(':').collect();
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[0], "autcir-enc");
        assert_eq!(parts[1], "v1");
        assert_eq!(decode_b64url(parts[2]).expect("iv").len(), 12);
        assert_eq!(decode_b64url(parts[3]).expect("tag").len(), 16);
        assert_eq!(
            unseal_with_key(&key, &sealed, "mcp_server:mcp-1").as_deref(),
            Some("a-secret-token")
        );
        // Two seals of the same plaintext differ (random IV).
        let again = seal_with_key(&key, "a-secret-token", "mcp_server:mcp-1");
        assert_ne!(sealed, again);
    }

    #[test]
    fn wrong_aad_and_tampering_fail() {
        let key = test_key();
        let sealed = seal_with_key(&key, "a-secret-token", "mcp_server:mcp-1");
        assert_eq!(
            unseal_with_key(&key, &sealed, "mcp_server:mcp-other"),
            None,
            "a sealed value copied to another record must not open"
        );
        assert_eq!(unseal_with_key(&key, &sealed, "plugin:mcp-1"), None);
        let mut parts: Vec<&str> = sealed.split(':').collect();
        let mut ct: Vec<u8> = parts[4].as_bytes().to_vec();
        ct[0] = if ct[0] == b'A' { b'B' } else { b'A' };
        parts[4] = Box::leak(String::from_utf8(ct).expect("ascii").into_boxed_str());
        let tampered = parts.join(":");
        assert_eq!(
            unseal_with_key(&key, &tampered, "mcp_server:mcp-1"),
            None,
            "a flipped ciphertext byte must fail authentication"
        );
        assert_eq!(
            unseal_with_key(&key, "not-sealed", "mcp_server:mcp-1"),
            None
        );
        assert_eq!(
            unseal_with_key(&key, "autcir-enc:v2:a:b:c", "mcp_server:mcp-1"),
            None
        );
    }

    #[test]
    fn node_generated_vector_opens() {
        // Generated with Node crypto: key = sha256("interop-test-key"),
        // iv = bytes 1..=12, aad = "mcp_server:mcp-test123",
        // plaintext = "interop-secret-token" (see security.ts sealSecret).
        let sealed =
            "autcir-enc:v1:AQIDBAUGBwgJCgsM:2vQJTgth-DLOZYL2LplJpQ:hRm8aO9un8DfZKkx0RXVn-oSfao";
        assert_eq!(
            unseal_with_key(&test_key(), sealed, "mcp_server:mcp-test123").as_deref(),
            Some("interop-secret-token")
        );
        // And sealing the same inputs reproduces a value Node can open:
        // verified by unsealing with a fixed IV through the same key.
        let iv: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let resealed = seal_with_iv(
            &test_key(),
            &iv,
            "interop-secret-token",
            "mcp_server:mcp-test123",
        );
        assert_eq!(resealed, sealed);
    }

    #[test]
    fn key_derivation_matches_node() {
        // 64-hex decodes directly.
        let hex = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let key = key_from_raw(hex);
        assert_eq!(key[0], 0);
        assert_eq!(key[31], 31);
        assert_eq!(key, key_from_raw(&hex.to_uppercase()));
        // Base64 of 32 bytes is used directly.
        let raw32: Vec<u8> = (0..32u8).collect();
        let b64 = STANDARD.encode(&raw32);
        let expected32: [u8; 32] = raw32.clone().try_into().expect("32 bytes");
        assert_eq!(key_from_raw(&b64), expected32);
        // Anything else is SHA-256.
        let mut expected = [0u8; 32];
        expected.copy_from_slice(&Sha256::digest(b"some passphrase"));
        assert_eq!(key_from_raw("some passphrase"), expected);
    }

    #[test]
    fn vault_key_file_loads_creates_and_rejects_sealed() {
        let dir = std::env::temp_dir().join(format!(
            "kepler-vault-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let nested = dir.join("inner");
        let path = nested.join("vault.key");
        let created = load_or_create_vault_key(&path).expect("created");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file_mode = std::fs::metadata(&path).expect("meta").permissions().mode();
            assert_eq!(file_mode & 0o777, 0o600, "key file must be 0600");
            let dir_mode = std::fs::metadata(&nested)
                .expect("dir meta")
                .permissions()
                .mode();
            assert_eq!(dir_mode & 0o777, 0o700, "key dir must be 0700");
        }
        // Loading returns the same key.
        assert_eq!(load_or_create_vault_key(&path), Some(created));
        // A sealed:-prefixed file is invalid key material.
        std::fs::write(&path, "sealed:whatever\n").expect("write sealed");
        assert_eq!(load_or_create_vault_key(&path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod configured_tests {
    use super::configured_from;

    #[test]
    fn a_key_in_the_environment_or_a_key_file_counts() {
        assert!(configured_from(true, None));
        assert!(configured_from(false, Some("/run/kepler/vault.key")));
    }

    #[test]
    fn nothing_or_a_blank_path_does_not() {
        assert!(!configured_from(false, None));
        assert!(!configured_from(false, Some("  ")));
    }
}
