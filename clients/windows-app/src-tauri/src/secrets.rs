//! API keys: kept in Windows Credential Manager only, one generic credential
//! per key ("Winfall/<ENV NAME>"), and handed only to the environment of the
//! brain the app starts. Never in settings, logs, arguments, the UI after
//! saving, or error text (`redact`).

use std::collections::HashMap;
use std::sync::Mutex;

/// Where keys live. The app uses Credential Manager; tests use memory.
pub trait KeyStore: Send + Sync {
    fn get(&self, env: &str) -> Result<Option<String>, String>;
    fn set(&self, env: &str, value: &str) -> Result<(), String>;
    fn delete(&self, env: &str) -> Result<(), String>;
    fn has(&self, env: &str) -> bool {
        matches!(self.get(env), Ok(Some(_)))
    }
}

/// Only the key names the app offers may be stored or read.
pub fn check_name(env: &str) -> Result<(), String> {
    if crate::providers::all_key_envs().contains(&env) {
        Ok(())
    } else {
        Err("unknown key".into())
    }
}

/// A pasted key, trimmed. Refused (with a message that never repeats it)
/// when it cannot be a key: empty, too short or long, spaces or symbols a
/// key never has.
pub fn clean_key(raw: &str) -> Result<String, String> {
    let k = raw.trim();
    if k.is_empty() {
        return Err("Paste a key first.".into());
    }
    if k.len() < 8 || k.len() > 512 {
        return Err("That does not look like a whole key. Copy it again and paste it.".into());
    }
    if !k.chars().all(|c| c.is_ascii_graphic()) {
        return Err("That key has spaces or characters keys never have. Copy it again and paste it.".into());
    }
    Ok(k.to_string())
}

#[derive(Default)]
pub struct MemStore(Mutex<HashMap<String, String>>);

impl KeyStore for MemStore {
    fn get(&self, env: &str) -> Result<Option<String>, String> {
        check_name(env)?;
        Ok(self.0.lock().map_err(|_| "poisoned")?.get(env).cloned())
    }
    fn set(&self, env: &str, value: &str) -> Result<(), String> {
        check_name(env)?;
        self.0
            .lock()
            .map_err(|_| "poisoned")?
            .insert(env.into(), clean_key(value)?);
        Ok(())
    }
    fn delete(&self, env: &str) -> Result<(), String> {
        check_name(env)?;
        self.0.lock().map_err(|_| "poisoned")?.remove(env);
        Ok(())
    }
}

/// The uninstaller's "delete app data" choice: remove every key Winfall
/// saved. Returns how many could not be removed.
pub const FORGET_KEYS_ARG: &str = "--forget-keys";
pub fn forget_all(store: &dyn KeyStore) -> usize {
    crate::providers::all_key_envs()
        .into_iter()
        .filter(|env| store.delete(env).is_err())
        .count()
}

/// Text that may hold a key (brain output, an error) made safe to show or
/// export: every saved key value and common token shapes are replaced.
pub fn redact(text: &str, secrets: &[String]) -> String {
    let mut t = text.to_string();
    for s in secrets.iter().filter(|s| s.len() >= 8) {
        t = t.replace(s.as_str(), "[redacted]");
    }
    let mut out = String::with_capacity(t.len());
    let mut after_scheme = false;
    for piece in split_keep(&t) {
        if piece.chars().all(|c| !is_token_char(c)) {
            out.push_str(piece);
            continue;
        }
        let redacted = if after_scheme {
            after_scheme = false;
            piece.len() >= 6
        } else {
            looks_like_key(piece)
        };
        if matches!(piece, "Bearer" | "Basic" | "bearer" | "basic") {
            after_scheme = true;
        }
        if redacted {
            out.push_str("[redacted]");
        } else if let Some(cut) = query_secret(piece) {
            out.push_str(&piece[..cut]);
            out.push_str("[redacted]");
        } else {
            out.push_str(piece);
        }
    }
    out
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_.~+/=&?:%".contains(c)
}

/// Split into runs of token characters and runs of everything else.
fn split_keep(t: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut kind: Option<bool> = None;
    for (i, c) in t.char_indices() {
        let k = is_token_char(c);
        if kind.is_some_and(|prev| prev != k) {
            parts.push(&t[start..i]);
            start = i;
        }
        kind = Some(k);
    }
    if start < t.len() {
        parts.push(&t[start..]);
    }
    parts
}

fn looks_like_key(tok: &str) -> bool {
    let core = tok.trim_matches(|c: char| ".,:;".contains(c));
    if (core.starts_with("sk-") && core.len() >= 11) || (core.starts_with("AIza") && core.len() >= 34) {
        return true;
    }
    // Long runs of key characters with letters and digits mixed: API keys,
    // bearer tokens. Paths and words rarely look like this.
    core.len() >= 32
        && core.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
        && core.chars().any(|c| c.is_ascii_digit())
        && core.chars().any(|c| c.is_ascii_alphabetic())
}

/// `...?key=SECRET` / `&token=SECRET`: where the secret starts.
fn query_secret(tok: &str) -> Option<usize> {
    let lower = tok.to_ascii_lowercase();
    for name in ["key=", "api_key=", "api-key=", "apikey=", "token=", "access_token="] {
        if let Some(i) = lower.find(name) {
            let before = lower[..i].chars().last();
            if before.is_none_or(|c| c == '?' || c == '&') {
                return Some(i + name.len());
            }
        }
    }
    None
}

#[cfg(windows)]
pub use win::CredentialManager;

#[cfg(windows)]
mod win {
    use super::{KeyStore, check_name, clean_key};
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows::Win32::Security::Credentials::{
        CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
        CredWriteW,
    };
    use windows::core::{HSTRING, PWSTR};

    /// Windows Credential Manager (Control Panel > Credential Manager >
    /// Windows Credentials, "Winfall/..."). Per user, encrypted by Windows.
    pub struct CredentialManager;

    fn target(env: &str) -> HSTRING {
        HSTRING::from(format!("Winfall/{env}"))
    }

    impl KeyStore for CredentialManager {
        fn get(&self, env: &str) -> Result<Option<String>, String> {
            check_name(env)?;
            let mut out: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: out receives a buffer CredFree releases below.
            let read = unsafe { CredReadW(&target(env), CRED_TYPE_GENERIC, None, &mut out) };
            if read.is_err() {
                // SAFETY: plain thread-local error read.
                if unsafe { GetLastError() } == ERROR_NOT_FOUND {
                    return Ok(None);
                }
                return Err("Windows Credential Manager could not be read.".into());
            }
            // SAFETY: CredReadW succeeded, so out points to a credential
            // whose blob holds CredentialBlobSize bytes.
            let value = unsafe {
                let c = &*out;
                let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
                let v = String::from_utf8(bytes.to_vec()).ok();
                CredFree(out as *const _);
                v
            };
            Ok(value)
        }

        fn set(&self, env: &str, value: &str) -> Result<(), String> {
            check_name(env)?;
            let key = clean_key(value)?;
            let mut blob = key.into_bytes();
            let mut name: Vec<u16> = format!("Winfall/{env}").encode_utf16().chain([0]).collect();
            let mut user: Vec<u16> = "Winfall".encode_utf16().chain([0]).collect();
            let cred = CREDENTIALW {
                Flags: CRED_FLAGS(0),
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(name.as_mut_ptr()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                UserName: PWSTR(user.as_mut_ptr()),
                ..Default::default()
            };
            // SAFETY: every pointer in cred outlives the call.
            let r = unsafe { CredWriteW(&cred, 0) };
            blob.iter_mut().for_each(|b| *b = 0);
            r.map_err(|_| "Windows Credential Manager could not save the key.".into())
        }

        fn delete(&self, env: &str) -> Result<(), String> {
            check_name(env)?;
            // SAFETY: plain call with an owned string.
            match unsafe { CredDeleteW(&target(env), CRED_TYPE_GENERIC, None) } {
                Ok(()) => Ok(()),
                Err(_) if unsafe { GetLastError() } == ERROR_NOT_FOUND => Ok(()),
                Err(_) => Err("Windows Credential Manager could not remove the key.".into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forgetting_removes_every_saved_key() {
        let m = MemStore::default();
        m.set("OPENAI_API_KEY", "sk-proj-0123456789abcdef").unwrap();
        m.set("ANTHROPIC_API_KEY", "sk-ant-0123456789abcdef").unwrap();
        assert_eq!(forget_all(&m), 0);
        for env in crate::providers::all_key_envs() {
            assert!(!m.has(env), "{env}");
        }
    }

    #[test]
    fn only_offered_key_names_and_real_looking_keys_are_kept() {
        let s = MemStore::default();
        assert!(s.set("PATH", "abcdefghijk").is_err());
        assert!(s.get("HOME").is_err());
        assert!(s.set("OPENAI_API_KEY", "  ").is_err());
        assert!(s.set("OPENAI_API_KEY", "short").is_err());
        assert!(s.set("OPENAI_API_KEY", "sk-abc def ghi").is_err());
        let err = s.set("OPENAI_API_KEY", "sk-has a space-in-it-0123456789").unwrap_err();
        assert!(!err.contains("sk-"), "errors never repeat the key: {err}");
        s.set("OPENAI_API_KEY", " sk-test-0123456789abcdef \n").unwrap();
        assert_eq!(
            s.get("OPENAI_API_KEY").unwrap().as_deref(),
            Some("sk-test-0123456789abcdef")
        );
        assert!(s.has("OPENAI_API_KEY") && !s.has("ANTHROPIC_API_KEY"));
        s.delete("OPENAI_API_KEY").unwrap();
        assert!(!s.has("OPENAI_API_KEY"));
    }

    #[test]
    fn redact_removes_saved_keys_and_token_shapes() {
        let saved = vec!["my-very-own-secret-key".to_string()];
        let t = redact(
            "error: 401 for my-very-own-secret-key; Authorization: Bearer abc123def456 and sk-proj-AAAA1111BBBB \
             and AIzaSyA1234567890abcdefghijklmnopqrstu at https://x.test/v1?key=SECRET123&x=1 \
             token f3a9c0e1b2d3a4b5c6d7e8f9a0b1c2d3e4f5",
            &saved,
        );
        for leaked in [
            "my-very-own-secret-key",
            "abc123def456",
            "sk-proj",
            "AIzaSy",
            "SECRET123",
            "f3a9c0e1b2d3",
        ] {
            assert!(!t.contains(leaked), "{leaked} in {t}");
        }
        assert!(t.contains("error: 401 for [redacted]"), "{t}");
        assert!(t.contains("?key=[redacted]"), "{t}");
        // Ordinary text stays readable.
        let plain = "The brain stopped: No module named freefall (C:\\Program Files\\Winfall\\brain)";
        assert_eq!(redact(plain, &[]), plain);
    }
}
