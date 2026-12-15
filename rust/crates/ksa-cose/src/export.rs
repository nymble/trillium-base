// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! The KSA → COSE_Sign1 export profile: build, verify and inspect.

use coset::cbor::value::Value as CV;
use coset::iana::EnumI64;
use coset::{
    iana, CborSerializable, ContentType, CoseSign1, CoseSign1Builder, HeaderBuilder, Label,
    RegisteredLabelWithPrivate, TaggedCborSerializable,
};

use crate::cbor::{self, Value};
use crate::native::{self, KeyLookup, Native};
use crate::suite::{self, AlgProfile, Secret, Suite};
use crate::{b64url, hex, Reject};

/// `typ` (label 16): the media type of the whole COSE object (RFC 9596).
pub const TYP: &str = "application/ksa-statement+cose";
/// `cty` (label 3): the media type of the payload, a KSA-CBOR TBS.
pub const CTY: &str = "application/ksa-cbor";
/// COSE header label of CWT Claims (RFC 9597).
pub const LABEL_CWT_CLAIMS: i64 = 15;
/// COSE header label of `typ` (RFC 9596).
pub const LABEL_TYP: i64 = 16;
/// Unprotected header label of COSE Receipts (RFC 9942), allowed on a Transparent Statement.
pub const LABEL_RECEIPTS: i64 = 394;
/// Private-use label: the KSA suite code (SPEC-0002 §6.2).
pub const LABEL_KSA_SUITE: i64 = -65537;
/// Private-use label: the native KSA signature over the TBS, unchanged.
pub const LABEL_KSA_SIG: i64 = -65538;
/// Private-use label: the speaker's public-key encoding (kid = SHA-256 of it).
pub const LABEL_KSA_PUB: i64 = -65539;
/// CWT claim keys (RFC 8392).
pub const CWT_ISS: i64 = 1;
pub const CWT_SUB: i64 = 2;

/// The CWT `iss` for a KSA speaker.
pub fn issuer(kid: &[u8; 32]) -> String {
    format!("ksa:kid:{}", hex(kid))
}

/// The CWT `sub` for a statement: derived from its target (`this`, SPEC-0002 §7.2),
/// or from its own digest when it has no target (the threshold form of `trust`).
/// `sub` is not a supersession key: KSA statements about one target do not replace
/// each other; only a `revoke` withdraws one.
pub fn subject(statement: &Value, digest: &[u8; 32]) -> Result<String, Reject> {
    let bad = |d: &str| Reject::new("E9", "subject", d.to_string());
    let Some(this) = statement.get(4) else {
        return Ok(format!("ksa:stmt:{}", hex(digest)));
    };
    let t = this.as_array().ok_or_else(|| bad("this is not an array"))?;
    let ty = t
        .first()
        .and_then(Value::as_int)
        .ok_or_else(|| bad("no target type"))?;
    let b = |i: usize| t.get(i).and_then(Value::as_bytes);
    Ok(match ty {
        1 => format!("ksa:key:{}", hex(b(1).ok_or_else(|| bad("key target"))?)),
        2 => {
            let alg = match t.get(1).and_then(Value::as_int) {
                Some(1) => "sha-256",
                Some(2) => "sha-384",
                Some(3) => "sha-512",
                _ => return Err(bad("unknown digest algorithm")),
            };
            format!(
                "ni:///{alg};{}",
                b64url(b(2).ok_or_else(|| bad("digest target"))?)
            )
        }
        3 => format!(
            "ksa:stmt:{}",
            hex(b(1).ok_or_else(|| bad("statement target"))?)
        ),
        4 => format!(
            "ksa:def:{}",
            hex(b(1).ok_or_else(|| bad("definition target"))?)
        ),
        6 => format!("ksa:desc:{}", hex(&suite::sha256(&cbor::encode(this)))),
        7 => {
            let k = b(1).ok_or_else(|| bad("name target"))?;
            let labels = t
                .get(2)
                .and_then(Value::as_array)
                .ok_or_else(|| bad("name labels"))?
                .iter()
                .map(|l| l.as_text().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| bad("name label is not text"))?;
            format!("ksa:name:{}/{}", hex(k), labels.join("/"))
        }
        _ => return Err(bad("unknown target type")),
    })
}

/// An export waiting for its COSE signature: the output of [`prepare`].
///
/// The caller signs [`Prepared::to_be_signed`] with the speaker's key, by any means (a
/// Secure Enclave key in Swift, an HSM, or [`Secret::sign_cose`]), and passes the raw
/// signature to [`assemble`]. Ed25519: the 64-octet signature over the bytes. ECDSA
/// P-256: SHA-256 over the bytes, raw `r ‖ s` (64 octets; high S is normalised). ML-DSA-65:
/// pure ML-DSA over the bytes with an empty context.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub suite: Suite,
    pub public_key: Vec<u8>,
    sign1: CoseSign1,
}

impl Prepared {
    /// The RFC 9052 §4.4 Sig_structure bytes the COSE signature covers.
    pub fn to_be_signed(&self) -> Vec<u8> {
        self.sign1.tbs_data(&[])
    }
}

/// The bytes a native KSA signature covers (SPEC-0002 §6): `DS ‖ TBS` for suites 1
/// and 2; the TBS itself for suite 8, which signs with `ctx = "KSA-STMT-SIG-v1"`.
pub fn native_signing_input(suite: Suite, tbs: &[u8]) -> Vec<u8> {
    match suite {
        Suite::Ed25519 | Suite::P256 => [suite::DS, tbs].concat(),
        Suite::MlDsa65 => tbs.to_vec(),
    }
}

/// Step 1 of an export: check the native envelope (V1 to V8, fail closed) under the
/// speaker's public key and build the protected header. No private key is needed.
pub fn prepare(
    envelope: &[u8],
    public_key: &[u8],
    profile: AlgProfile,
) -> Result<Prepared, Reject> {
    let own_kid = suite::kid(public_key);
    let pk = public_key.to_vec();
    let lookup = move |_: Suite, k: &[u8; 32]| (*k == own_kid).then(|| pk.clone());
    let n = native::verify(envelope, &lookup)?;
    if n.says != own_kid {
        return Err(Reject::new(
            "X1",
            "signer",
            "the public key is not the statement's speaker",
        ));
    }
    let suite = n.suite;
    let sub = subject(&n.statement, &n.digest)?;
    let protected = HeaderBuilder::new()
        .algorithm(suite.cose_alg(profile))
        .content_type(CTY.to_string())
        .key_id(n.says.to_vec())
        .value(
            LABEL_CWT_CLAIMS,
            CV::Map(vec![
                (CV::from(CWT_ISS), CV::Text(issuer(&n.says))),
                (CV::from(CWT_SUB), CV::Text(sub)),
            ]),
        )
        .value(LABEL_TYP, CV::Text(TYP.to_string()))
        .value(LABEL_KSA_SUITE, CV::from(suite.code()))
        .value(LABEL_KSA_SIG, CV::Bytes(n.sig.clone()))
        .value(LABEL_KSA_PUB, CV::Bytes(n.public_key.clone()))
        .build();
    let sign1 = CoseSign1Builder::new()
        .protected(protected)
        .payload(n.tbs.clone())
        .build();
    // Round-trip so the protected header bytes are fixed before anyone signs them.
    let bytes = sign1
        .to_tagged_vec()
        .map_err(|e| Reject::new("X2", "encode", e.to_string()))?;
    let sign1 = CoseSign1::from_tagged_slice(&bytes)
        .map_err(|e| Reject::new("X2", "encode", e.to_string()))?;
    Ok(Prepared {
        suite,
        public_key: n.public_key,
        sign1,
    })
}

/// Step 2 of an export: attach a caller-made COSE signature, encode, and verify the
/// result under the KSA profile (E1 to E10) before returning it.
pub fn assemble(prepared: &Prepared, signature: &[u8]) -> Result<Vec<u8>, Reject> {
    let mut sig = signature.to_vec();
    if prepared.suite == Suite::P256 {
        if let Ok(s) = p256::ecdsa::Signature::from_slice(&sig) {
            if let Some(low) = s.normalize_s() {
                sig = low.to_bytes().to_vec();
            }
        }
    }
    let mut sign1 = prepared.sign1.clone();
    sign1.signature = sig;
    let out = sign1
        .to_tagged_vec()
        .map_err(|e| Reject::new("X2", "encode", e.to_string()))?;
    let pk = prepared.public_key.clone();
    let suite = prepared.suite;
    verify(&out, &move |s, _| (s == suite).then(|| pk.clone()))?;
    Ok(out)
}

/// Export with a key held in this process: [`prepare`], sign, [`assemble`].
pub fn export(envelope: &[u8], secret: &Secret, profile: AlgProfile) -> Result<Vec<u8>, Reject> {
    let p = prepare(envelope, &secret.public_key(), profile)?;
    if p.suite != secret.suite() {
        return Err(Reject::new(
            "X1",
            "signer",
            "the secret's suite is not the statement's",
        ));
    }
    assemble(&p, &secret.sign_cose(&p.to_be_signed()))
}

/// Where the verifying key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    /// The caller's key store, by (suite, kid).
    Store,
    /// The protected `ksa-pub` header, checked against `kid`.
    ProtectedHeader,
}

/// A verified export.
#[derive(Debug, Clone)]
pub struct Verified {
    pub alg: iana::Algorithm,
    pub kid: [u8; 32],
    pub iss: String,
    pub sub: String,
    pub key_source: KeySource,
    pub native: Native,
    pub receipts: usize,
    pub protected_len: usize,
    pub total_len: usize,
    pub cose_sig: Vec<u8>,
}

fn rest_get(h: &coset::Header, label: i64) -> Option<&CV> {
    h.rest
        .iter()
        .find(|(l, _)| *l == Label::Int(label))
        .map(|(_, v)| v)
}

fn cv_int(v: &CV) -> Option<i64> {
    match v {
        CV::Integer(i) => i64::try_from(*i).ok(),
        _ => None,
    }
}

/// Verify an export under the KSA profile, steps E1 to E10 (see the architecture doc).
pub fn verify(bytes: &[u8], keys: KeyLookup<'_>) -> Result<Verified, Reject> {
    // E1: a tagged COSE_Sign1 (tag 18).
    let s = CoseSign1::from_tagged_slice(bytes)
        .map_err(|e| Reject::new("E1", "cose", e.to_string()))?;
    // E2: the unprotected header is empty, or holds only receipts (a Transparent Statement).
    let u = &s.unprotected;
    let only_receipts = u.alg.is_none()
        && u.crit.is_empty()
        && u.content_type.is_none()
        && u.key_id.is_empty()
        && u.iv.is_empty()
        && u.partial_iv.is_empty()
        && u.counter_signatures.is_empty()
        && u.rest.iter().all(|(l, _)| *l == Label::Int(LABEL_RECEIPTS));
    if !only_receipts {
        return Err(Reject::new(
            "E2",
            "unprotected",
            "the unprotected header must be empty",
        ));
    }
    let receipts = match rest_get(u, LABEL_RECEIPTS) {
        Some(CV::Array(a)) => a.len(),
        Some(_) => {
            return Err(Reject::new(
                "E2",
                "unprotected",
                "receipts must be an array",
            ))
        }
        None => 0,
    };
    // E3: the protected header has exactly the profile's labels, deterministically encoded.
    let ph = &s.protected;
    let h = &ph.header;
    let original = ph.original_data.clone().unwrap_or_default();
    let reencoded = h
        .clone()
        .to_vec()
        .map_err(|e| Reject::new("E3", "protected", e.to_string()))?;
    if original != reencoded {
        return Err(Reject::new(
            "E3",
            "protected",
            "protected header is not in deterministic order",
        ));
    }
    if !h.crit.is_empty()
        || !h.iv.is_empty()
        || !h.partial_iv.is_empty()
        || !h.counter_signatures.is_empty()
    {
        return Err(Reject::new(
            "E3",
            "protected",
            "unexpected protected header parameter",
        ));
    }
    let allowed = [
        LABEL_CWT_CLAIMS,
        LABEL_TYP,
        LABEL_KSA_SUITE,
        LABEL_KSA_SIG,
        LABEL_KSA_PUB,
    ];
    if h.rest
        .iter()
        .any(|(l, _)| !matches!(l, Label::Int(i) if allowed.contains(i)))
    {
        return Err(Reject::new(
            "E3",
            "protected",
            "unknown protected header label",
        ));
    }
    let alg = match &h.alg {
        Some(RegisteredLabelWithPrivate::Assigned(a)) => *a,
        _ => {
            return Err(Reject::new(
                "E3",
                "protected",
                "alg is missing or not registered",
            ))
        }
    };
    let kid: [u8; 32] = h
        .key_id
        .as_slice()
        .try_into()
        .map_err(|_| Reject::new("E3", "protected", "kid must be the 32-octet KSA kid"))?;
    let code = rest_get(h, LABEL_KSA_SUITE)
        .and_then(cv_int)
        .ok_or_else(|| Reject::new("E3", "protected", "ksa-suite is missing"))?;
    let native_sig = match rest_get(h, LABEL_KSA_SIG) {
        Some(CV::Bytes(b)) => b.clone(),
        _ => return Err(Reject::new("E3", "protected", "ksa-sig is missing")),
    };
    let header_pub = match rest_get(h, LABEL_KSA_PUB) {
        Some(CV::Bytes(b)) => Some(b.clone()),
        None => None,
        _ => {
            return Err(Reject::new(
                "E3",
                "protected",
                "ksa-pub must be a byte string",
            ))
        }
    };
    let (iss, sub) = match rest_get(h, LABEL_CWT_CLAIMS) {
        Some(CV::Map(m)) => {
            let get = |k: i64| {
                m.iter()
                    .find(|(kk, _)| cv_int(kk) == Some(k))
                    .and_then(|(_, v)| v.as_text().map(str::to_string))
            };
            match (get(CWT_ISS), get(CWT_SUB)) {
                (Some(i), Some(s)) => (i, s),
                _ => {
                    return Err(Reject::new(
                        "E3",
                        "protected",
                        "CWT claims need iss and sub",
                    ))
                }
            }
        }
        _ => return Err(Reject::new("E3", "protected", "CWT claims are missing")),
    };
    // E4: alg agrees with the suite.
    let suite = Suite::from_code(code)
        .ok_or_else(|| Reject::new("E4", "suite", format!("suite {code} is not supported")))?;
    if !suite.accepts_cose_alg(alg) {
        return Err(Reject::new("E4", "alg", "alg does not match the KSA suite"));
    }
    // E5: the key.
    let (public_key, key_source) = match keys(suite, &kid) {
        Some(k) => (k, KeySource::Store),
        None => {
            let p = header_pub
                .clone()
                .ok_or_else(|| Reject::new("E5", "unknown-key", "no key for kid"))?;
            if suite::kid(&p) != kid {
                return Err(Reject::new("E5", "key", "kid(ksa-pub) does not equal kid"));
            }
            (p, KeySource::ProtectedHeader)
        }
    };
    if !suite::key_ok(suite, &public_key) {
        return Err(Reject::new(
            "E5",
            "key",
            "the public key fails the strict key rules",
        ));
    }
    // E6: the COSE signature over Sig_structure.
    s.verify_signature(&[], |sig, data| {
        if suite::cose_verify(suite, &public_key, data, sig) {
            Ok(())
        } else {
            Err(Reject::new(
                "E6",
                "cose-signature",
                "the COSE signature does not verify",
            ))
        }
    })?;
    // E7: the native envelope, rebuilt from the payload and the protected header, passes V1 to V8.
    let tbs = s.payload.clone().ok_or_else(|| {
        Reject::new(
            "E7",
            "payload",
            "detached payloads are not used by this profile",
        )
    })?;
    let env = native::envelope(suite, &kid, &tbs, &native_sig, header_pub.as_deref());
    let pk = public_key.clone();
    let lookup = move |su: Suite, k: &[u8; 32]| (su == suite && *k == kid).then(|| pk.clone());
    let n = native::verify(&env, &lookup)
        .map_err(|r| Reject::new("E7", r.reason, format!("native {}: {}", r.step, r.detail)))?;
    // E8: the payload's suite and says are the header's (native V6 checks the same against the rebuilt envelope).
    if n.suite != suite || n.says != kid {
        return Err(Reject::new(
            "E8",
            "mismatch",
            "payload suite or says differs from the header",
        ));
    }
    // E9: iss and sub are the ones derived from the statement.
    if iss != issuer(&kid) {
        return Err(Reject::new("E9", "issuer", "iss is not derived from kid"));
    }
    if sub != subject(&n.statement, &n.digest)? {
        return Err(Reject::new(
            "E9",
            "subject",
            "sub is not derived from the statement's target",
        ));
    }
    // E10: typ and cty.
    let typ_ok = rest_get(h, LABEL_TYP).and_then(CV::as_text) == Some(TYP);
    let cty_ok = matches!(&h.content_type, Some(ContentType::Text(t)) if t == CTY);
    if !typ_ok || !cty_ok {
        return Err(Reject::new(
            "E10",
            "type",
            "typ or cty is not the KSA profile's",
        ));
    }
    Ok(Verified {
        alg,
        kid,
        iss,
        sub,
        key_source,
        native: n,
        receipts,
        protected_len: original.len(),
        total_len: bytes.len(),
        cose_sig: s.signature.clone(),
    })
}

/// One row of the developer inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub label: &'static str,
    pub source: &'static str,
    pub value: String,
}

fn kind_name(k: i64) -> &'static str {
    match k {
        1 => "key-publish",
        2 => "self",
        3 => "speaks",
        4 => "attestation",
        5 => "trust",
        6 => "revoke",
        7 => "rotate",
        8 => "define",
        9 => "review",
        10 => "approve",
        11 => "aggregate",
        _ => "(kind not in this inspector)",
    }
}

/// KSA time (SPEC-0002 §4.4) as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn ksa_time(t: i64) -> String {
    let s = if t.rem_euclid(2) == 1 {
        ((t - 1) / 2) * 86400
    } else {
        t / 2
    };
    // 2026-01-01 is day 20454 after 1970-01-01.
    let unix = s + 20454 * 86400;
    let (days, secs) = (unix.div_euclid(86400), unix.rem_euclid(86400));
    // Civil-from-days (proleptic Gregorian).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

fn short(b: &[u8]) -> String {
    let h = hex(b);
    if h.len() > 16 {
        format!("{}…{} ({} octets)", &h[..8], &h[h.len() - 8..], b.len())
    } else {
        h
    }
}

/// The developer inspector: every protocol field, in display order, plus the verdict.
/// The verdict row is always first so a failure is never hidden below the fold.
pub fn inspect(bytes: &[u8], keys: KeyLookup<'_>) -> Vec<Field> {
    let f = |label, source, value: String| Field {
        label,
        source,
        value,
    };
    let mut out = Vec::new();
    match verify(bytes, keys) {
        Ok(v) => {
            out.push(f("Verdict", "E1–E10", "verified (COSE and native)".into()));
            out.push(f(
                "Key source",
                "E5",
                match v.key_source {
                    KeySource::Store => "key store".into(),
                    KeySource::ProtectedHeader => "protected ksa-pub, kid checked".into(),
                },
            ));
        }
        Err(r) => out.push(f(
            "Verdict",
            "E1–E10",
            format!("rejected at {} ({}): {}", r.step, r.reason, r.detail),
        )),
    }
    let Ok(s) = CoseSign1::from_tagged_slice(bytes) else {
        return out;
    };
    let h = &s.protected.header;
    out.push(f(
        "Envelope",
        "CBOR tag",
        format!("COSE_Sign1, tag 18, {} octets", bytes.len()),
    ));
    out.push(f(
        "Protected header size",
        "COSE_Sign1[0]",
        format!(
            "{} octets",
            s.protected.original_data.as_ref().map_or(0, Vec::len)
        ),
    ));
    if let Some(RegisteredLabelWithPrivate::Assigned(a)) = &h.alg {
        out.push(f(
            "Algorithm",
            "protected 1 (alg)",
            format!("{a:?} ({})", a.to_i64()),
        ));
    }
    out.push(f("Key ID", "protected 4 (kid)", short(&h.key_id)));
    if let Some(ContentType::Text(t)) = &h.content_type {
        out.push(f("Payload type", "protected 3 (cty)", t.clone()));
    }
    if let Some(CV::Text(t)) = rest_get(h, LABEL_TYP) {
        out.push(f("Object type", "protected 16 (typ)", t.clone()));
    }
    if let Some(CV::Map(m)) = rest_get(h, LABEL_CWT_CLAIMS) {
        for (k, v) in m {
            let label = match cv_int(k) {
                Some(CWT_ISS) => "Issuer",
                Some(CWT_SUB) => "Subject",
                _ => "Other CWT claim",
            };
            let src = if label == "Issuer" {
                "protected 15 → 1 (iss)"
            } else if label == "Subject" {
                "protected 15 → 2 (sub)"
            } else {
                "protected 15"
            };
            out.push(f(
                label,
                src,
                v.as_text().unwrap_or("(not text)").to_string(),
            ));
        }
    }
    if let Some(code) = rest_get(h, LABEL_KSA_SUITE).and_then(cv_int) {
        let name = Suite::from_code(code).map_or("unsupported", Suite::name);
        out.push(f("KSA suite", "protected -65537", format!("{code} {name}")));
    }
    if let Some(CV::Bytes(b)) = rest_get(h, LABEL_KSA_SIG) {
        out.push(f("Native signature", "protected -65538", short(b)));
    }
    if let Some(CV::Bytes(b)) = rest_get(h, LABEL_KSA_PUB) {
        let m = if suite::kid(b).as_slice() == h.key_id.as_slice() {
            "matches kid"
        } else {
            "DOES NOT match kid"
        };
        out.push(f(
            "Public key",
            "protected -65539",
            format!("{}; SHA-256 {m}", short(b)),
        ));
    }
    let receipts = match rest_get(&s.unprotected, LABEL_RECEIPTS) {
        Some(CV::Array(a)) => format!("{} receipt(s), not checked here", a.len()),
        _ if s.unprotected.is_empty() => "empty".into(),
        _ => "NOT EMPTY (rejected)".into(),
    };
    out.push(f("Unprotected header", "COSE_Sign1[1]", receipts));
    out.push(f("COSE signature", "COSE_Sign1[3]", short(&s.signature)));
    if let Some(p) = &s.payload {
        out.push(f(
            "Statement digest",
            "SHA-256(payload)",
            hex(&suite::sha256(p)),
        ));
        if let Ok(st) = cbor::decode(p) {
            if let Some(k) = st.get(1).and_then(Value::as_int) {
                out.push(f("Kind", "payload 1", format!("{k} {}", kind_name(k))));
            }
            if let Some(b) = st.get(3).and_then(Value::as_bytes) {
                out.push(f("Speaker (says)", "payload 3", short(b)));
            }
            out.push(f(
                "Target (this)",
                "payload 4",
                subject(&st, &suite::sha256(p)).unwrap_or_else(|r| r.detail),
            ));
            if let Some(valid) = st.get(5) {
                for (key, label) in [(1, "Not before"), (2, "Not on or after"), (3, "Issued")] {
                    if let Some(t) = valid.get(key).and_then(Value::as_int) {
                        out.push(f(label, "payload 5", ksa_time(t)));
                    }
                }
            }
            if let Some(Value::Map(b)) = st.get(6) {
                let keys: Vec<String> = b
                    .iter()
                    .map(|(k, _)| match k {
                        Value::Int(i) => i.to_string(),
                        _ => "?".into(),
                    })
                    .collect();
                out.push(f("Body fields", "payload 6", keys.join(", ")));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cbor::Value as V;

    const RFC8032_SEED: [u8; 32] = [
        0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec, 0x2c,
        0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03, 0x1c, 0xae,
        0x7f, 0x60,
    ];

    fn secrets() -> Vec<Secret> {
        vec![
            Secret::Ed25519(RFC8032_SEED),
            Secret::P256(suite::sha256(b"ksa-cose test p256")),
            Secret::MlDsa65(suite::sha256(b"ksa-cose test mldsa65")),
        ]
    }

    /// An attestation about an artifact digest, signed natively.
    fn statement(secret: &Secret) -> (Vec<u8>, Vec<u8>) {
        let kid = suite::kid(&secret.public_key());
        let st = V::Map(vec![
            (V::Int(1), V::Int(4)),
            (V::Int(2), V::Int(secret.suite().code())),
            (V::Int(3), V::Bytes(kid.to_vec())),
            (
                V::Int(4),
                V::Array(vec![V::Int(2), V::Int(1), V::Bytes(vec![0xab; 32])]),
            ),
            (
                V::Int(5),
                V::Map(vec![(V::Int(3), V::Int(2 * 86400 * 300 + 2))]),
            ),
            (
                V::Int(6),
                V::Map(vec![(V::Int(1), V::Text("value".into()))]),
            ),
        ]);
        let tbs = cbor::encode(&st);
        let sig = secret.sign_native(&tbs);
        (
            native::envelope(secret.suite(), &kid, &tbs, &sig, None),
            tbs,
        )
    }

    fn none(_: Suite, _: &[u8; 32]) -> Option<Vec<u8>> {
        None
    }

    #[test]
    fn export_verifies_for_every_suite_and_profile() {
        for s in secrets() {
            for p in [AlgProfile::Interop, AlgProfile::FullySpecified] {
                let (env, tbs) = statement(&s);
                let x = export(&env, &s, p).expect("export");
                let v = verify(&x, &none).expect("verify");
                assert_eq!(v.native.tbs, tbs, "payload is the TBS unchanged");
                assert_eq!(v.native.digest, suite::sha256(&tbs));
                assert!(v.sub.starts_with("ni:///sha-256;"));
                assert!(
                    native::verify(&env, &none).is_err(),
                    "the original envelope has no pub, so it needs a key store"
                );
            }
        }
    }

    /// The two-step API with a signature made outside the crate (high S on purpose).
    #[test]
    fn prepare_then_assemble_with_external_signature() {
        let s = Secret::P256(suite::sha256(b"ksa-cose test p256"));
        let (env, _) = statement(&s);
        let p = prepare(&env, &s.public_key(), AlgProfile::Interop).unwrap();
        let low = p256::ecdsa::Signature::from_slice(&s.sign_cose(&p.to_be_signed())).unwrap();
        let (r, sv) = low.split_scalars();
        let high = p256::ecdsa::Signature::from_scalars(r, -*sv).unwrap();
        let x = assemble(&p, &high.to_bytes()).unwrap();
        assert!(verify(&x, &none).is_ok());
        assert_eq!(assemble(&p, &[0u8; 64]).unwrap_err().step, "E6");
        let other = Secret::P256([9; 32]);
        assert_eq!(
            prepare(&env, &other.public_key(), AlgProfile::Interop)
                .unwrap_err()
                .step,
            "V3"
        );
        assert_eq!(
            native_signing_input(Suite::P256, b"x"),
            [suite::DS, b"x"].concat()
        );
    }

    #[test]
    fn native_signature_is_carried_unchanged() {
        for s in secrets() {
            let (env, _) = statement(&s);
            let original = cbor::decode(&env).unwrap();
            let sig = original.as_array().unwrap()[3].as_bytes().unwrap().to_vec();
            let x = export(&env, &s, AlgProfile::Interop).unwrap();
            let v = verify(&x, &none).unwrap();
            assert_eq!(v.native.sig, sig);
        }
    }

    #[test]
    fn rejects_tampering() {
        let s = Secret::P256(suite::sha256(b"ksa-cose test p256"));
        let (env, _) = statement(&s);
        let x = export(&env, &s, AlgProfile::Interop).unwrap();
        let good = CoseSign1::from_tagged_slice(&x).unwrap();

        // Payload changed: E6.
        let mut m = good.clone();
        m.payload.as_mut().unwrap()[10] ^= 1;
        assert_eq!(
            verify(&m.to_tagged_vec().unwrap(), &none).unwrap_err().step,
            "E6"
        );

        // kid moved to the unprotected header: E2.
        let mut m = good.clone();
        m.unprotected.key_id = m.protected.header.key_id.clone();
        assert_eq!(
            verify(&m.to_tagged_vec().unwrap(), &none).unwrap_err().step,
            "E2"
        );

        // High-S COSE signature (valid ECDSA, not valid KSA): E6.
        let mut m = good.clone();
        let sig = p256::ecdsa::Signature::from_slice(&m.signature).unwrap();
        let (r, sv) = sig.split_scalars();
        let high = p256::ecdsa::Signature::from_scalars(r, -*sv).unwrap();
        m.signature = high.to_bytes().to_vec();
        assert_eq!(
            verify(&m.to_tagged_vec().unwrap(), &none).unwrap_err().step,
            "E6"
        );

        // Untagged: E1.
        assert_eq!(
            verify(&good.clone().to_vec().unwrap(), &none)
                .unwrap_err()
                .step,
            "E1"
        );
    }

    #[test]
    fn export_refuses_bad_native_statements() {
        let s = Secret::Ed25519(RFC8032_SEED);
        let (env, tbs) = statement(&s);
        // Native signature broken.
        let mut a = cbor::decode(&env).unwrap();
        if let V::Array(ref mut v) = a {
            v[3] = V::Bytes(vec![0; 64]);
        }
        assert_eq!(
            export(&cbor::encode(&a), &s, AlgProfile::Interop)
                .unwrap_err()
                .step,
            "V4"
        );
        // A different signer.
        let other = Secret::Ed25519([7; 32]);
        assert_eq!(
            export(&env, &other, AlgProfile::Interop).unwrap_err().step,
            "V3"
        );
        // Non-canonical TBS, correctly signed.
        let mut bad = tbs.clone();
        bad[0] = 0xb8; // map head with a one-octet count
        bad.insert(1, 6);
        let sig = s.sign_native(&bad);
        let kid = suite::kid(&s.public_key());
        let e = native::envelope(Suite::Ed25519, &kid, &bad, &sig, None);
        assert_eq!(export(&e, &s, AlgProfile::Interop).unwrap_err().step, "V5");
    }

    /// Suite 8: the native ctx and RFC 9964's empty ctx are incompatible.
    #[test]
    fn suite8_context_conflict() {
        let s = Secret::MlDsa65(suite::sha256(b"ksa-cose test mldsa65"));
        let pk = s.public_key();
        let (env, tbs) = statement(&s);
        let native_sig = cbor::decode(&env).unwrap().as_array().unwrap()[3]
            .as_bytes()
            .unwrap()
            .to_vec();
        // The native signature verifies with ctx "KSA-STMT-SIG-v1" …
        assert!(suite::verify_raw(
            Suite::MlDsa65,
            &pk,
            &tbs,
            &native_sig,
            suite::MLDSA_KSA_CTX
        ));
        // … and not with the empty ctx a COSE alg -49 verifier uses, over the same bytes.
        assert!(!suite::verify_raw(
            Suite::MlDsa65,
            &pk,
            &tbs,
            &native_sig,
            b""
        ));
        // A COSE signature made with the KSA ctx fails an RFC 9964 verifier.
        let x = export(&env, &s, AlgProfile::Interop).unwrap();
        let mut m = CoseSign1::from_tagged_slice(&x).unwrap();
        let data = m.tbs_data(&[]);
        m.signature = s.sign_raw(&data, suite::MLDSA_KSA_CTX);
        assert_eq!(
            verify(&m.to_tagged_vec().unwrap(), &none).unwrap_err().step,
            "E6"
        );
    }

    #[test]
    fn inspector_lists_fields() {
        let s = Secret::Ed25519(RFC8032_SEED);
        let (env, _) = statement(&s);
        let x = export(&env, &s, AlgProfile::Interop).unwrap();
        let rows = inspect(&x, &none);
        assert!(rows[0].value.starts_with("verified"));
        for l in [
            "Algorithm",
            "Key ID",
            "Issuer",
            "Subject",
            "KSA suite",
            "Native signature",
            "Public key",
            "Unprotected header",
            "Statement digest",
            "Kind",
            "Issued",
        ] {
            assert!(rows.iter().any(|r| r.label == l), "missing {l}");
        }
        assert_eq!(ksa_time(1), "2026-01-01T00:00:00Z");
        assert_eq!(ksa_time(2 * 3600), "2026-01-01T01:00:00Z");
        assert_eq!(ksa_time(2 * 59 + 1), "2026-03-01T00:00:00Z");
    }
}
