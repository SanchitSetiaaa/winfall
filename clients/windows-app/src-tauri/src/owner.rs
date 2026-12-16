//! The owner token of the brain the app starts (src/freefall/server, public
//! #958): a fresh random token per brain, in its environment only; each
//! session proves it with a fresh nonce and HMAC-SHA256, and the brain proves
//! it back. The token never crosses the socket, an argument, a file or a log.

use freefall_client_core::session::OwnerProof;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

pub const APP_ROLE: &str = "freefall owner app\n";
pub const BRAIN_ROLE: &str = "freefall owner brain\n";

/// 32 random bytes from the OS, as 64 hex characters.
pub fn random_hex() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the OS random source");
    hex(&bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// hex HMAC-SHA256(token, role + nonce), as the brain computes it.
pub fn proof(token: &str, role: &str, nonce: &str) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(token.as_bytes()).expect("HMAC takes any key length");
    mac.update(role.as_bytes());
    mac.update(nonce.as_bytes());
    hex(&mac.finalize().into_bytes())
}

/// Both halves for one new session.
pub fn session_proof(token: &str) -> OwnerProof {
    let nonce = random_hex();
    OwnerProof {
        app: proof(token, APP_ROLE, &nonce),
        brain: proof(token, BRAIN_ROLE, &nonce),
        nonce,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proofs_match_the_brains_own_hmac() {
        // From src/freefall/server/__init__.py owner_proof with the same inputs.
        let token = "0123456789abcdef".repeat(4);
        let nonce = "a1".repeat(16);
        assert_eq!(
            proof(&token, APP_ROLE, &nonce),
            "f84e7e9628e815ab9f0d5e1e1c12785c429a375204249f1dd5b0d510ddc099a0"
        );
        assert_eq!(
            proof(&token, BRAIN_ROLE, &nonce),
            "f89a3b89c49eec30d5b4d07bab8995a24da645dfd8879335e0f2c460570166e4"
        );
    }

    #[test]
    fn every_session_gets_a_fresh_nonce_and_the_token_is_never_in_it() {
        let token = random_hex();
        assert_eq!(token.len(), 64);
        let (a, b) = (session_proof(&token), session_proof(&token));
        assert_ne!(a.nonce, b.nonce);
        assert_ne!(a.app, b.app);
        assert!(a.nonce.chars().all(|c| c.is_ascii_alphanumeric()) && a.nonce.len() == 64);
        for part in [&a.nonce, &a.app, &a.brain] {
            assert!(!part.contains(&token));
        }
        assert!(a.accepts(Some(&a.brain)) && !a.accepts(Some(&a.app)));
    }
}
