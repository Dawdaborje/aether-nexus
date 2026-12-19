use super::*;
use nexus_platform::{PlatformError, SecretStore};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Memory(Mutex<HashMap<String, Vec<u8>>>);

impl SecretStore for Memory {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn set(&self, key: &str, value: &[u8]) -> Result<(), PlatformError> {
        self.0.lock().unwrap().insert(key.to_string(), value.to_vec());
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<(), PlatformError> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

#[test]
fn the_challenge_is_s256_of_the_verifier() {
    // RFC 7636 appendix B.
    assert_eq!(challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    let (a, b) = (Pkce::new(), Pkce::new());
    assert_eq!(a.verifier.len(), 43, "256 bits");
    assert_eq!(a.challenge, challenge_of(&a.verifier));
    assert_ne!((a.verifier, a.state), (b.verifier, b.state), "fresh every time");
}

#[test]
fn the_refresh_proof_matches_the_shared_golden_vector() {
    let path = format!("{}/../../fixtures/protocol/refresh_proof.json", env!("CARGO_MANIFEST_DIR"));
    let golden: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let seed: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&golden["seed_hex"].as_str().unwrap()[i * 2..i * 2 + 2], 16).unwrap()).collect();
    let key = DeviceKey::from_bytes(&seed.try_into().unwrap());
    assert_eq!(key.public_key_b64(), golden["public_key_b64"]);
    assert_eq!(key.sign_refresh(golden["refresh_token"].as_str().unwrap(), golden["timestamp"].as_u64().unwrap()), golden["signature_b64"]);
    assert_ne!(key.sign_refresh("another token", 1_700_000_000), golden["signature_b64"], "a proof fits one token");
    assert_ne!(key.sign_refresh(golden["refresh_token"].as_str().unwrap(), 1_700_000_001), golden["signature_b64"], "and one moment");
}

#[test]
fn only_our_own_callback_gives_a_code() {
    let redirect = "http://127.0.0.1:47123/cb";
    let ok = |url: &str| code_from_callback(url, redirect, "st4te");
    assert_eq!(ok("http://127.0.0.1:47123/cb?code=abc&state=st4te"), Ok("abc".into()));
    assert_eq!(ok("http://127.0.0.1:47123/cb?state=st4te&code=abc&extra=1"), Ok("abc".into()));
    assert_eq!(ok("http://127.0.0.1:47123/cb?code=abc&state=other"), Err(AuthError::StateMismatch));
    assert_eq!(ok("http://127.0.0.1:47123/cb?code=abc"), Err(AuthError::StateMismatch), "no state is no state");
    assert_eq!(ok("http://127.0.0.1:47124/cb?code=abc&state=st4te"), Err(AuthError::BadCallback), "another port");
    assert_eq!(ok("http://127.0.0.1:47123/other?code=abc&state=st4te"), Err(AuthError::BadCallback), "another path");
    assert_eq!(ok("http://evil.example:47123/cb?code=abc&state=st4te"), Err(AuthError::BadCallback), "another host");
    assert_eq!(ok("https://127.0.0.1:47123/cb?code=abc&state=st4te"), Err(AuthError::BadCallback), "another scheme");
    assert_eq!(ok("http://127.0.0.1:47123/cb?error=access_denied&state=st4te"), Err(AuthError::Denied));
    assert_eq!(ok("http://127.0.0.1:47123/cb?error=access_denied&state=bad"), Err(AuthError::StateMismatch), "an error from a page we did not start");
    assert_eq!(ok("http://127.0.0.1:47123/cb?code=&state=st4te"), Err(AuthError::BadCallback));
    assert_eq!(ok("not a url"), Err(AuthError::BadCallback));
    assert_eq!(code_from_callback("myaether://callback?code=c&state=s", "myaether://callback", "s"), Ok("c".into()), "the app's own scheme");
}

#[test]
fn a_server_with_another_id_is_not_the_server() {
    assert_eq!(check_server("srv_1", "srv_1"), Ok(()));
    assert_eq!(check_server("srv_1", "srv_2"), Err(AuthError::ServerChanged { expected: "srv_1".into(), got: "srv_2".into() }));
}

#[test]
fn the_vault_keeps_one_servers_credentials_apart_and_clears_them_all() {
    let store = Arc::new(Memory::default());
    let (a, b) = (Vault::new(store.clone(), "srv_a", "p1").unwrap(), Vault::new(store.clone(), "srv_b", "p1").unwrap());
    let key = DeviceKey::generate();
    a.save_device_key(&key).unwrap();
    a.save_device_id("dev1").unwrap();
    a.save_refresh_token("aer_x").unwrap();
    assert_eq!(a.device_key().unwrap().unwrap().public_key_b64(), key.public_key_b64());
    assert_eq!((a.device_id().unwrap().as_deref(), a.refresh_token().unwrap().as_deref()), (Some("dev1"), Some("aer_x")));
    assert!(b.device_key().unwrap().is_none() && b.refresh_token().unwrap().is_none(), "another server finds nothing (NXS-SEC-02)");
    a.forget_refresh_token().unwrap();
    assert!(a.refresh_token().unwrap().is_none() && a.device_key().unwrap().is_some(), "a dead refresh token goes, the key stays");
    a.clear().unwrap();
    assert!(a.device_key().unwrap().is_none() && a.device_id().unwrap().is_none());
    for bad in ["", "a/b", "../x", "a b", &"x".repeat(129)] {
        assert!(Vault::new(store.clone(), bad, "p1").is_err(), "{bad:?}");
        assert!(Vault::new(store.clone(), "srv_a", bad).is_err(), "{bad:?}");
    }
    assert!(Vault::new(store, "srv_a", &new_profile_id()).is_ok());
}

#[test]
fn two_accounts_on_one_server_are_apart() {
    let store = Arc::new(Memory::default());
    let (a, b) = (Vault::new(store.clone(), "srv", "p1").unwrap(), Vault::new(store, "srv", "p2").unwrap());
    a.save_refresh_token("one").unwrap();
    b.save_refresh_token("two").unwrap();
    assert_eq!((a.refresh_token().unwrap().unwrap(), b.refresh_token().unwrap().unwrap()), ("one".into(), "two".into()));
    a.clear().unwrap();
    assert!(a.refresh_token().unwrap().is_none());
    assert_eq!(b.refresh_token().unwrap().as_deref(), Some("two"), "signing out of one leaves the other");
}

#[test]
fn a_sign_in_from_before_profiles_moves_once_and_never_replaces_a_newer_one() {
    let store = Arc::new(Memory::default());
    let seed = |token: &str| {
        for (name, value) in [("device_key", &[7u8; 32][..]), ("device_id", b"dev1"), ("refresh", token.as_bytes())] {
            store.set(&format!("nexus/srv/{name}"), value).unwrap();
        }
    };
    let vault = Vault::new(store.clone(), "srv", "p1").unwrap();
    seed("old");
    vault.adopt_unprofiled("srv").unwrap();
    assert_eq!(vault.refresh_token().unwrap().as_deref(), Some("old"));
    assert!(vault.device_key().unwrap().is_some() && vault.device_id().unwrap().is_some());
    assert!(store.get("nexus/srv/refresh").unwrap().is_none() && store.get("nexus/srv/device_key").unwrap().is_none());
    // Interrupted before the old copy was deleted, and the profile's token has rotated since.
    seed("old");
    vault.save_refresh_token("rotated").unwrap();
    vault.adopt_unprofiled("srv").unwrap();
    assert_eq!(vault.refresh_token().unwrap().as_deref(), Some("rotated"));
    assert!(store.get("nexus/srv/refresh").unwrap().is_none());
}
