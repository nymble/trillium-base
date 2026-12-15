// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! The KSA cipher suites this spike covers, their native signing rule (SPEC-0002 §6)
//! and their COSE signing rule (RFC 9052 §4.4, RFC 9053, RFC 9864, RFC 9964).

use coset::iana;
use sha2::{Digest, Sha256};

/// Domain-separation label prepended to the TBS by suites 1 and 2 (SPEC-0002 §6.4).
pub const DS: &[u8] = b"KSA-STMT-SIG-v1\0";
/// The ML-DSA context string suite 8 uses natively today (SPEC-0002 §6.5).
/// RFC 9964 §5 requires an empty context under COSE, so this value cannot be used there.
pub const MLDSA_KSA_CTX: &[u8] = b"KSA-STMT-SIG-v1";

/// Which COSE algorithm identifiers the export writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlgProfile {
    /// EdDSA (-8) and ES256 (-7): the values every COSE library tested here accepts.
    Interop,
    /// Ed25519 (-19) and ESP256 (-9): the fully specified values of RFC 9864.
    FullySpecified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suite {
    /// Suite 1, `ksa-ed25519-sha256`.
    Ed25519,
    /// Suite 2, `ksa-p256-sha256` (reserved in SPEC-0002; profiled here as decision D3 proposes).
    P256,
    /// Suite 8, `ksa-mldsa65-sha256` (provisional).
    MlDsa65,
}

impl Suite {
    pub fn from_code(code: i64) -> Option<Suite> {
        match code {
            1 => Some(Suite::Ed25519),
            2 => Some(Suite::P256),
            8 => Some(Suite::MlDsa65),
            _ => None,
        }
    }

    pub fn code(self) -> i64 {
        match self {
            Suite::Ed25519 => 1,
            Suite::P256 => 2,
            Suite::MlDsa65 => 8,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Suite::Ed25519 => "ksa-ed25519-sha256",
            Suite::P256 => "ksa-p256-sha256",
            Suite::MlDsa65 => "ksa-mldsa65-sha256",
        }
    }

    /// `public-key.alg` (SPEC-0002 §12.4).
    pub fn key_alg(self) -> i64 {
        self.code()
    }

    pub fn pub_len(self) -> usize {
        match self {
            Suite::Ed25519 => 32,
            Suite::P256 => 33,
            Suite::MlDsa65 => fips204::ml_dsa_65::PK_LEN,
        }
    }

    pub fn sig_len(self) -> usize {
        match self {
            Suite::Ed25519 | Suite::P256 => 64,
            Suite::MlDsa65 => fips204::ml_dsa_65::SIG_LEN,
        }
    }

    /// The COSE `alg` the export writes for this suite.
    pub fn cose_alg(self, profile: AlgProfile) -> iana::Algorithm {
        match (self, profile) {
            (Suite::Ed25519, AlgProfile::Interop) => iana::Algorithm::EdDSA,
            (Suite::Ed25519, AlgProfile::FullySpecified) => iana::Algorithm::Ed25519,
            (Suite::P256, AlgProfile::Interop) => iana::Algorithm::ES256,
            (Suite::P256, AlgProfile::FullySpecified) => iana::Algorithm::ESP256,
            (Suite::MlDsa65, _) => iana::Algorithm::ML_DSA_65,
        }
    }

    /// Whether a COSE `alg` value is acceptable for this suite (the export's V6 analogue).
    pub fn accepts_cose_alg(self, alg: iana::Algorithm) -> bool {
        matches!(
            (self, alg),
            (Suite::Ed25519, iana::Algorithm::EdDSA)
                | (Suite::Ed25519, iana::Algorithm::Ed25519)
                | (Suite::P256, iana::Algorithm::ES256)
                | (Suite::P256, iana::Algorithm::ESP256)
                | (Suite::MlDsa65, iana::Algorithm::ML_DSA_65)
        )
    }
}

/// `kid = SHA-256(public-key encoding)` under every suite (SPEC-0002 §4.5).
pub fn kid(public_key: &[u8]) -> [u8; 32] {
    Sha256::digest(public_key).into()
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// The strict key rules: suite 1 per SPEC-0002 §6.3; suite 2 a SEC1 compressed point
/// on P-256 (D3); suite 8 a well-formed FIPS 204 public key.
pub fn key_ok(suite: Suite, public_key: &[u8]) -> bool {
    if public_key.len() != suite.pub_len() {
        return false;
    }
    match suite {
        Suite::Ed25519 => {
            let mut a = [0u8; 32];
            a.copy_from_slice(public_key);
            match curve25519_dalek::edwards::CompressedEdwardsY(a).decompress() {
                Some(p) => {
                    p.compress().to_bytes() == a && !p.is_small_order() && p.is_torsion_free()
                }
                None => false,
            }
        }
        Suite::P256 => {
            matches!(public_key[0], 0x02 | 0x03)
                && p256::ecdsa::VerifyingKey::from_sec1_bytes(public_key).is_ok()
        }
        Suite::MlDsa65 => mldsa_pub(public_key).is_some(),
    }
}

fn mldsa_pub(public_key: &[u8]) -> Option<fips204::ml_dsa_65::PublicKey> {
    use fips204::traits::SerDes;
    let a: [u8; fips204::ml_dsa_65::PK_LEN] = public_key.try_into().ok()?;
    fips204::ml_dsa_65::PublicKey::try_from_bytes(a).ok()
}

/// Verify `sig` over `msg` with the suite's base algorithm and KSA strictness.
/// `ctx` is used by ML-DSA only.
pub fn verify_raw(suite: Suite, public_key: &[u8], msg: &[u8], sig: &[u8], ctx: &[u8]) -> bool {
    if !key_ok(suite, public_key) || sig.len() != suite.sig_len() {
        return false;
    }
    match suite {
        Suite::Ed25519 => {
            let mut pk = [0u8; 32];
            pk.copy_from_slice(public_key);
            let mut sb = [0u8; 64];
            sb.copy_from_slice(sig);
            let mut s = [0u8; 32];
            s.copy_from_slice(&sb[32..]);
            // S < L, checked explicitly (SPEC-0002 §6.3 strict signature rules).
            if !bool::from(curve25519_dalek::scalar::Scalar::from_canonical_bytes(s).is_some()) {
                return false;
            }
            let Ok(vk) = ed25519_dalek::VerifyingKey::from_bytes(&pk) else {
                return false;
            };
            vk.verify_strict(msg, &ed25519_dalek::Signature::from_bytes(&sb))
                .is_ok()
        }
        Suite::P256 => {
            use p256::ecdsa::signature::Verifier;
            let Ok(vk) = p256::ecdsa::VerifyingKey::from_sec1_bytes(public_key) else {
                return false;
            };
            let Ok(s) = p256::ecdsa::Signature::from_slice(sig) else {
                return false;
            };
            // Low-S is required (D3): a high-S signature is valid ECDSA but not valid KSA.
            if s.normalize_s().is_some() {
                return false;
            }
            vk.verify(msg, &s).is_ok()
        }
        Suite::MlDsa65 => {
            use fips204::traits::Verifier;
            let Some(pk) = mldsa_pub(public_key) else {
                return false;
            };
            let Ok(s) = <[u8; fips204::ml_dsa_65::SIG_LEN]>::try_from(sig) else {
                return false;
            };
            pk.verify(msg, &s, ctx)
        }
    }
}

/// The native KSA signature check: `DS ‖ TBS` for suites 1 and 2; the TBS with
/// `ctx = "KSA-STMT-SIG-v1"` for suite 8 (SPEC-0002 §6.5 as written).
pub fn native_verify(suite: Suite, public_key: &[u8], tbs: &[u8], sig: &[u8]) -> bool {
    match suite {
        Suite::Ed25519 | Suite::P256 => {
            verify_raw(suite, public_key, &[DS, tbs].concat(), sig, b"")
        }
        Suite::MlDsa65 => verify_raw(suite, public_key, tbs, sig, MLDSA_KSA_CTX),
    }
}

/// The COSE signature check over the RFC 9052 Sig_structure bytes. ML-DSA uses the
/// empty context, as RFC 9964 §5 requires.
pub fn cose_verify(suite: Suite, public_key: &[u8], sig_structure: &[u8], sig: &[u8]) -> bool {
    verify_raw(suite, public_key, sig_structure, sig, b"")
}

/// A signing key, for producing exports (and test statements).
#[derive(Clone)]
pub enum Secret {
    /// RFC 8032 32-octet seed.
    Ed25519([u8; 32]),
    /// P-256 private scalar, big-endian.
    P256([u8; 32]),
    /// FIPS 204 key-generation seed (xi).
    MlDsa65([u8; 32]),
}

impl Secret {
    pub fn from_parts(suite: Suite, bytes: &[u8]) -> Option<Secret> {
        let a: [u8; 32] = bytes.try_into().ok()?;
        Some(match suite {
            Suite::Ed25519 => Secret::Ed25519(a),
            Suite::P256 => Secret::P256(a),
            Suite::MlDsa65 => Secret::MlDsa65(a),
        })
    }

    pub fn suite(&self) -> Suite {
        match self {
            Secret::Ed25519(_) => Suite::Ed25519,
            Secret::P256(_) => Suite::P256,
            Secret::MlDsa65(_) => Suite::MlDsa65,
        }
    }

    pub fn public_key(&self) -> Vec<u8> {
        match self {
            Secret::Ed25519(s) => ed25519_dalek::SigningKey::from_bytes(s)
                .verifying_key()
                .to_bytes()
                .to_vec(),
            Secret::P256(s) => match p256::ecdsa::SigningKey::from_slice(s) {
                Ok(k) => k.verifying_key().to_encoded_point(true).as_bytes().to_vec(),
                Err(_) => Vec::new(),
            },
            Secret::MlDsa65(s) => {
                use fips204::traits::{KeyGen, SerDes};
                let (pk, _) = fips204::ml_dsa_65::KG::keygen_from_seed(s);
                pk.into_bytes().to_vec()
            }
        }
    }

    /// Sign `msg` with the base algorithm. ECDSA is RFC 6979 deterministic and
    /// normalised to low-S; ML-DSA uses the deterministic variant (rnd = 0).
    pub fn sign_raw(&self, msg: &[u8], ctx: &[u8]) -> Vec<u8> {
        match self {
            Secret::Ed25519(s) => {
                use ed25519_dalek::Signer;
                ed25519_dalek::SigningKey::from_bytes(s)
                    .sign(msg)
                    .to_bytes()
                    .to_vec()
            }
            Secret::P256(s) => {
                use p256::ecdsa::signature::Signer;
                let Ok(k) = p256::ecdsa::SigningKey::from_slice(s) else {
                    return Vec::new();
                };
                let sig: p256::ecdsa::Signature = k.sign(msg);
                sig.normalize_s().unwrap_or(sig).to_bytes().to_vec()
            }
            Secret::MlDsa65(s) => {
                use fips204::traits::{KeyGen, Signer};
                let (_, sk) = fips204::ml_dsa_65::KG::keygen_from_seed(s);
                sk.try_sign_with_seed(&[0u8; 32], msg, ctx)
                    .map(|x| x.to_vec())
                    .unwrap_or_default()
            }
        }
    }

    /// The native KSA signature over a TBS.
    pub fn sign_native(&self, tbs: &[u8]) -> Vec<u8> {
        match self.suite() {
            Suite::Ed25519 | Suite::P256 => self.sign_raw(&[DS, tbs].concat(), b""),
            Suite::MlDsa65 => self.sign_raw(tbs, MLDSA_KSA_CTX),
        }
    }

    /// The COSE signature over Sig_structure bytes (empty ML-DSA context).
    pub fn sign_cose(&self, sig_structure: &[u8]) -> Vec<u8> {
        self.sign_raw(sig_structure, b"")
    }
}
