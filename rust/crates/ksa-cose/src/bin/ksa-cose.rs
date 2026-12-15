// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! Batch front end for the interop harness.
//!
//! `ksa-cose export`  stdin: [{"id", "suite", "secret", "envelope", "profile"}] (hex)
//! `ksa-cose verify`  stdin: [{"id", "cose", "keys"?: [{"suite", "pub"}]}]
//! `ksa-cose inspect` stdin: one COSE_Sign1 as hex; prints the developer fields.
//! Output is JSON on stdout.

use std::io::Read;

use coset::iana::EnumI64;
use ksa_cose::{hex, unhex, AlgProfile, Secret, Suite};
use serde_json::{json, Value};

fn main() {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        eprintln!("cannot read stdin");
        std::process::exit(2);
    }
    let out = match cmd.as_str() {
        "export" => batch(&input, export_one),
        "verify" => batch(&input, verify_one),
        "inspect" => inspect(input.trim()),
        _ => {
            eprintln!("usage: ksa-cose export|verify|inspect < input");
            std::process::exit(2);
        }
    };
    println!("{out}");
}

fn batch(input: &str, f: fn(&Value) -> Value) -> Value {
    match serde_json::from_str::<Value>(input) {
        Ok(Value::Array(items)) => Value::Array(items.iter().map(f).collect()),
        _ => json!({"error": "expected a JSON array"}),
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn export_one(v: &Value) -> Value {
    let id = s(v, "id");
    let suite = v
        .get("suite")
        .and_then(Value::as_i64)
        .and_then(Suite::from_code);
    let secret = suite.and_then(|su| Secret::from_parts(su, &unhex(s(v, "secret"))?));
    let (Some(secret), Some(env)) = (secret, unhex(s(v, "envelope"))) else {
        return json!({"id": id, "ok": false, "step": "input", "reason": "bad suite, secret or envelope"});
    };
    let profile = if s(v, "profile") == "fully-specified" {
        AlgProfile::FullySpecified
    } else {
        AlgProfile::Interop
    };
    match ksa_cose::export(&env, &secret, profile) {
        Ok(x) => json!({"id": id, "ok": true, "cose": hex(&x), "pub": hex(&secret.public_key())}),
        Err(r) => {
            json!({"id": id, "ok": false, "step": r.step, "reason": r.reason, "detail": r.detail})
        }
    }
}

fn keys_of(v: &Value) -> Vec<(Suite, Vec<u8>)> {
    v.get("keys")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|k| {
                    let su = Suite::from_code(k.get("suite")?.as_i64()?)?;
                    Some((su, unhex(k.get("pub")?.as_str()?)?))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn verify_one(v: &Value) -> Value {
    let id = s(v, "id");
    let Some(x) = unhex(s(v, "cose")) else {
        return json!({"id": id, "ok": false, "step": "input", "reason": "bad hex"});
    };
    let keys = keys_of(v);
    let lookup = move |su: Suite, kid: &[u8; 32]| {
        keys.iter()
            .find(|(s2, p)| *s2 == su && ksa_cose::suite::kid(p) == *kid)
            .map(|(_, p)| p.clone())
    };
    match ksa_cose::verify(&x, &lookup) {
        Ok(r) => json!({"id": id, "ok": true, "alg": r.alg.to_i64(), "iss": r.iss, "sub": r.sub,
            "digest": hex(&r.native.digest), "kind": r.native.kind(), "receipts": r.receipts}),
        Err(r) => {
            json!({"id": id, "ok": false, "step": r.step, "reason": r.reason, "detail": r.detail})
        }
    }
}

fn inspect(h: &str) -> Value {
    let Some(x) = unhex(h) else {
        return json!({"error": "bad hex"});
    };
    let rows = ksa_cose::inspect(&x, &|_, _| None);
    Value::Array(
        rows.iter()
            .map(|r| json!({"label": r.label, "source": r.source, "value": r.value}))
            .collect(),
    )
}
