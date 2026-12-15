// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Native KSA single-statement verification, steps V1 to V8 of SPEC-0002 §9.2.
//! V7 and V8 live in the schema module; checks that need definitions, other
//! statements or a time (V9 and trust evaluation) are out of scope.

use crate::cbor::{self, Value};
use crate::schema;
use crate::suite::{self, Suite};
use crate::Reject;

/// A native statement that passed V1 to V8.
#[derive(Debug, Clone)]
pub struct Native {
    pub suite: Suite,
    pub says: [u8; 32],
    pub tbs: Vec<u8>,
    pub sig: Vec<u8>,
    /// The public key the signature verified under.
    pub public_key: Vec<u8>,
    /// Whether the envelope carried `pub`.
    pub pub_in_envelope: bool,
    pub statement: Value,
    /// SHA-256(TBS): the statement digest.
    pub digest: [u8; 32],
}

impl Native {
    pub fn kind(&self) -> Option<i64> {
        self.statement.get(1).and_then(Value::as_int)
    }
}

/// Look up a public key by (suite, kid).
pub type KeyLookup<'a> = &'a dyn Fn(Suite, &[u8; 32]) -> Option<Vec<u8>>;

/// Build the native envelope `[suite, says, tbs, sig, ? pub]` (SPEC-0002 §5).
pub fn envelope(
    suite: Suite,
    says: &[u8; 32],
    tbs: &[u8],
    sig: &[u8],
    public_key: Option<&[u8]>,
) -> Vec<u8> {
    let mut a = vec![
        Value::Int(suite.code()),
        Value::Bytes(says.to_vec()),
        Value::Bytes(tbs.to_vec()),
        Value::Bytes(sig.to_vec()),
    ];
    if let Some(p) = public_key {
        a.push(Value::Bytes(p.to_vec()));
    }
    cbor::encode(&Value::Array(a))
}

/// Verify a native envelope through V1 to V8.
pub fn verify(envelope: &[u8], keys: KeyLookup<'_>) -> Result<Native, Reject> {
    // V1: the envelope is an array of (uint, 32-octet bytes, bytes, bytes, ? bytes).
    let v = cbor::decode(envelope).map_err(|e| Reject::new("V1", "envelope", e))?;
    let a = v
        .as_array()
        .filter(|a| a.len() == 4 || a.len() == 5)
        .ok_or_else(|| {
            Reject::new(
                "V1",
                "envelope",
                "an envelope is an array of 4 or 5 elements",
            )
        })?;
    let code = a[0]
        .as_int()
        .filter(|c| *c >= 0)
        .ok_or_else(|| Reject::new("V1", "envelope", "suite is not an unsigned integer"))?;
    let says: [u8; 32] = a[1]
        .as_bytes()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| Reject::new("V1", "envelope", "says is not a 32-octet byte string"))?;
    let (Some(tbs), Some(sig)) = (a[2].as_bytes(), a[3].as_bytes()) else {
        return Err(Reject::new(
            "V1",
            "envelope",
            "tbs and sig must be byte strings",
        ));
    };
    let env_pub = match a.get(4) {
        Some(p) => Some(
            p.as_bytes()
                .ok_or_else(|| Reject::new("V1", "envelope", "pub must be a byte string"))?,
        ),
        None => None,
    };

    // V2: a supported suite.
    let suite = Suite::from_code(code)
        .ok_or_else(|| Reject::new("V2", "suite", format!("suite {code} is not supported")))?;

    // V3: the key, from the key store or from `pub` checked against `says`.
    let public_key = match keys(suite, &says) {
        Some(k) => k,
        None => {
            let p = env_pub.ok_or_else(|| Reject::new("V3", "unknown-key", "no key for says"))?;
            if suite::kid(p) != says {
                return Err(Reject::new("V3", "key", "kid(pub) does not equal says"));
            }
            p.to_vec()
        }
    };
    if let Some(p) = env_pub {
        if p != public_key.as_slice() {
            return Err(Reject::new(
                "V3",
                "key",
                "pub differs from the key for says",
            ));
        }
    }
    if !suite::key_ok(suite, &public_key) {
        return Err(Reject::new(
            "V3",
            "key",
            "the public key fails the strict key rules",
        ));
    }

    // V4: the signature, over the TBS exactly as received, before decoding it.
    if !suite::native_verify(suite, &public_key, tbs, sig) {
        return Err(Reject::new(
            "V4",
            "signature",
            "the native signature does not verify",
        ));
    }

    // V5: canonical decode.
    let statement = cbor::decode(tbs).map_err(|e| Reject::new("V5", "encoding", e))?;

    // V6: outer suite and says agree with the statement's.
    if statement.get(2).and_then(Value::as_int) != Some(code)
        || statement.get(3).and_then(Value::as_bytes) != Some(says.as_slice())
    {
        return Err(Reject::new(
            "V6",
            "envelope-mismatch",
            "the envelope's suite or says differs from the statement's",
        ));
    }

    // V7 and V8.
    schema::structure(&statement)?;
    schema::kind_rules(&statement, suite, env_pub)?;

    Ok(Native {
        suite,
        says,
        tbs: tbs.to_vec(),
        sig: sig.to_vec(),
        public_key,
        pub_in_envelope: env_pub.is_some(),
        digest: suite::sha256(tbs),
        statement,
    })
}
