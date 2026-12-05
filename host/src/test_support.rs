//! Helpers shared by the Host's unit tests.
//!
//! Integration tests compile the crate without `cfg(test)`, so they keep their
//! own copy in `tests/common`; this module removes the copies between the
//! pairing and auth unit tests.

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// Lower-case hex `HMAC-SHA256(secret, nonce)` as the Client computes it.
pub(crate) fn hmac_hex(secret_hex: &str, nonce: &str) -> String {
    let secret = hex::decode(secret_hex).expect("hex secret");
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret).expect("HMAC key");
    mac.update(nonce.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}
