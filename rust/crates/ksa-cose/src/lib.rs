// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! # ksa-cose (spike)
//!
//! Export a native KSA signed statement (KSA SPEC-0002 §5) as a COSE_Sign1 signed
//! statement (RFC 9052) that SCITT (RFC 9943) transparency services and standard
//! COSE libraries accept, and verify such an export.
//!
//! The native envelope stays the source of truth (decision D2, 2026-12-14). The export:
//!
//! - carries the TBS unchanged as the COSE payload, so SHA-256(payload) is the KSA
//!   statement digest;
//! - re-signs the RFC 9052 Sig_structure with the same key, so any COSE library can
//!   verify it;
//! - carries the native signature (and the speaker's public key) in the protected
//!   header, so a KSA-aware verifier can rebuild and check the native envelope too;
//! - puts `alg`, `kid`, `typ`, `cty` and CWT claims `iss` and `sub` in the protected
//!   header and leaves the unprotected header empty.
//!
//! The API is byte slices in, results out, so other hosts (a Swift app through UniFFI,
//! for example) can use it: [`prepare`] checks the native statement and returns the bytes
//! to sign; the caller signs them with any key store; [`assemble`] attaches the signature
//! and verifies the export; [`verify`] and [`inspect`] check and display one. No async
//! runtime, no I/O, no dependency on other trillium-base crates.
//!
//! See docs/architecture/ksa-cose-export.md in trillium-base.

pub mod cbor;
pub mod export;
pub mod native;
pub mod schema;
pub mod suite;

pub use export::{
    assemble, export, inspect, native_signing_input, prepare, verify, Field, Prepared, Verified,
};
pub use suite::{AlgProfile, Secret, Suite};

/// A rejection, with the step that failed and a reason code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reject {
    pub step: &'static str,
    pub reason: &'static str,
    pub detail: String,
}

impl Reject {
    pub fn new(step: &'static str, reason: &'static str, detail: impl Into<String>) -> Self {
        Reject {
            step,
            reason,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for Reject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.step, self.reason, self.detail)
    }
}

impl std::error::Error for Reject {}

/// Lower-case hex.
pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Parse lower- or upper-case hex.
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

/// base64url without padding (RFC 4648 §5), for `ni` URIs (RFC 6920).
pub fn b64url(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        let chars = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        for ch in chars.iter().take(c.len() + 1) {
            out.push(A[*ch as usize] as char);
        }
    }
    out
}
