// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! V7 (structure) and V8 (kind rules) of KSA SPEC-0002 §9.2, ported from the
//! reference wallet (prototype/wallet/engine/schema.py and verifier.py) for the parts a
//! single statement needs: closed maps, field presence, target shapes, the kind's
//! allowed targets, and the kind-specific rules. Attribute values and definition
//! references are checked only for shape, not against definitions.

use crate::cbor::Value;
use crate::suite::{self, Suite};
use crate::Reject;

fn v7(d: impl Into<String>) -> Reject {
    Reject::new("V7", "structure", d)
}

fn v8(d: impl Into<String>) -> Reject {
    Reject::new("V8", "kind-rule", d)
}

/// A map whose keys are all unsigned integers drawn from `allowed`, with `required` present.
fn closed(v: &Value, allowed: &[i64], required: &[i64], what: &str) -> Result<(), Reject> {
    let Value::Map(m) = v else {
        return Err(v7(format!("{what} is not a map")));
    };
    for (k, _) in m {
        match k.as_int() {
            Some(i) if allowed.contains(&i) => {}
            _ => return Err(v7(format!("{what} has a field that does not exist"))),
        }
    }
    for r in required {
        if v.get(*r).is_none() {
            return Err(v7(format!("{what} is missing required field {r}")));
        }
    }
    Ok(())
}

fn bstr(v: Option<&Value>, len: Option<usize>, what: &str) -> Result<(), Reject> {
    match v.and_then(Value::as_bytes) {
        Some(b) if len.is_none_or(|l| b.len() == l) => Ok(()),
        _ => Err(v7(format!(
            "{what} is not a byte string of the right length"
        ))),
    }
}

fn uint(v: Option<&Value>, what: &str) -> Result<i64, Reject> {
    v.and_then(Value::as_int)
        .filter(|i| *i >= 0)
        .ok_or_else(|| v7(format!("{what} is not an unsigned integer")))
}

fn list<'a>(v: Option<&'a Value>, min: usize, what: &str) -> Result<&'a [Value], Reject> {
    v.and_then(Value::as_array)
        .filter(|a| a.len() >= min)
        .ok_or_else(|| v7(format!("{what} is not a list of at least {min}")))
}

fn type_ref(v: &Value) -> Result<(), Reject> {
    closed(v, &[1, 2], &[1, 2], "type-ref")?;
    bstr(v.get(1), Some(32), "type-ref.definition")?;
    v.get(2)
        .and_then(Value::as_text)
        .map(|_| ())
        .ok_or_else(|| v7("type-ref.label is not text"))
}

fn label_ok(l: &str) -> bool {
    let b = l.as_bytes();
    !b.is_empty()
        && b.len() <= 63
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// A target (`this`, SPEC-0002 §7.2). Returns its type.
fn target(v: &Value) -> Result<i64, Reject> {
    let a = v
        .as_array()
        .filter(|a| a.len() >= 2)
        .ok_or_else(|| v7("a target is an array"))?;
    let t = a[0]
        .as_int()
        .ok_or_else(|| v7("target type is not an integer"))?;
    match t {
        1 | 3 | 4 if a.len() == 2 => bstr(a.get(1), Some(32), "target")?,
        2 if a.len() == 3 => {
            let len = match a[1].as_int() {
                Some(1) => 32,
                Some(2) => 48,
                Some(3) => 64,
                _ => return Err(v7("unknown digest algorithm")),
            };
            bstr(a.get(2), Some(len), "digest")?;
        }
        6 if a.len() == 3 => type_ref(&a[1])?,
        7 if a.len() == 3 => {
            bstr(a.get(1), Some(32), "name issuer")?;
            let labels = list(a.get(2), 1, "name labels")?;
            if labels.len() > 16 {
                return Err(v7("a name has at most 16 labels"));
            }
            if !labels.iter().all(|l| l.as_text().is_some_and(label_ok)) {
                return Err(v7("a name label is outside [a-z][a-z0-9-]{0,62}"));
            }
        }
        5 => return Err(v7("target type 5 is reserved, never assigned")),
        1..=7 => return Err(v7("target has the wrong number of elements")),
        _ => return Err(v7("unregistered target type")),
    }
    Ok(t)
}

fn public_key(v: Option<&Value>) -> Result<(), Reject> {
    let v = v.ok_or_else(|| v7("key is missing"))?;
    closed(v, &[1, 2], &[1, 2], "public-key")?;
    match v.get(1).and_then(Value::as_int) {
        Some(1 | 2 | 8) => {}
        _ => return Err(v7("public-key.alg is not registered")),
    }
    bstr(v.get(2), None, "public-key.pub")
}

/// V7: the statement's structure.
pub fn structure(s: &Value) -> Result<(), Reject> {
    closed(s, &[1, 2, 3, 4, 5, 6], &[1, 2, 3, 6], "statement")?;
    let kind = uint(s.get(1), "kind")?;
    if !(1..=11).contains(&kind) {
        return Err(v7("kind is not registered"));
    }
    uint(s.get(2), "suite")?;
    bstr(s.get(3), Some(32), "says")?;
    if let Some(valid) = s.get(5) {
        closed(valid, &[1, 2, 3], &[], "valid")?;
        for k in [1, 2, 3] {
            if let Some(t) = valid.get(k) {
                let t = t.as_int().ok_or_else(|| v7("a time is not an integer"))?;
                if t % 2 == 0 && (t / 2) % 86400 == 0 {
                    return Err(v7("a time in the seconds form names a whole day"));
                }
            }
        }
    }
    let body = s.get(6).ok_or_else(|| v7("body is missing"))?;
    let (allowed, required): (&[i64], &[i64]) = match kind {
        1 => (&[1], &[1]),
        2 => (&[1, 2, 3, 4, 5], &[]),
        3 => (&[1], &[1]),
        4 => (&[1, 3], &[1]),
        5 => (&[1, 2, 3, 4, 5], &[1]),
        6 => (&[1], &[1]),
        7 => (&[1], &[]),
        8 => (&[1, 2, 3], &[1, 2]),
        9 => (&[1, 2, 3], &[1]),
        10 => (&[1, 2, 3], &[]),
        _ => (&[1, 2, 3], &[1, 2, 3]),
    };
    closed(body, allowed, required, "body")?;
    match kind {
        1 => public_key(body.get(1))?,
        2 if body.get(1).is_some() => public_key(body.get(1))?,
        3 => {
            for d in list(body.get(1), 0, "definitions")? {
                bstr(Some(d), Some(32), "definition id")?;
            }
        }
        5 => {
            if body.get(3).is_some() {
                for k in list(body.get(3), 2, "trusts")? {
                    bstr(Some(k), Some(32), "trusts member")?;
                }
            }
            if body.get(4).is_some() {
                uint(body.get(4), "threshold")?;
            }
            if body.get(5).is_some() {
                bstr(body.get(5), Some(32), "community")?;
            }
        }
        6 => bstr(body.get(1), Some(32), "revokes")?,
        _ => {}
    }
    let allowed_targets: &[i64] = match kind {
        1 | 2 | 3 | 6 | 7 => &[1],
        4 => &[1, 2, 3, 4, 6, 7],
        5 => &[1, 7],
        8 => &[4],
        9 | 10 => &[2, 3],
        _ => &[2, 3, 4, 6],
    };
    match s.get(4) {
        Some(this) => {
            let t = target(this)?;
            if !allowed_targets.contains(&t) {
                return Err(v7("this kind cannot be about that target type"));
            }
        }
        None if kind != 5 => return Err(v7("missing required field this")),
        None => {}
    }
    Ok(())
}

/// V8: the kind-specific rules that need only this statement.
pub fn kind_rules(s: &Value, suite: Suite, env_pub: Option<&[u8]>) -> Result<(), Reject> {
    let kind = s.get(1).and_then(Value::as_int).unwrap_or(0);
    let says = s.get(3).and_then(Value::as_bytes).unwrap_or_default();
    let own = Value::Array(vec![Value::Int(1), Value::Bytes(says.to_vec())]);
    let this = s.get(4);
    let empty = Value::Map(Vec::new());
    let body = s.get(6).unwrap_or(&empty);
    if matches!(kind, 1 | 2 | 3 | 6) && this != Some(&own) {
        return Err(v8("this kind must be about its own key"));
    }
    if kind == 1 || (kind == 2 && body.get(1).is_some()) {
        let key = body.get(1).unwrap_or(&empty);
        if key.get(1).and_then(Value::as_int) != Some(suite.key_alg()) {
            return Err(v8("the published key's algorithm does not match the suite"));
        }
        let kp = key.get(2).and_then(Value::as_bytes).unwrap_or_default();
        if suite::kid(kp).as_slice() != says {
            return Err(v8("kid(body.key) does not equal says"));
        }
        if env_pub != Some(kp) {
            return Err(v8("the envelope must carry pub, equal to body.key.pub"));
        }
    }
    if kind == 5 {
        let (t, k, c) = (body.get(3), body.get(4), body.get(5));
        if this.is_none() {
            if t.is_some() && c.is_some() {
                return Err(v8("a trust carries trusts or community, not both"));
            }
            if (t.is_none() && c.is_none()) || k.is_none() {
                return Err(v8(
                    "the threshold form needs trusts or community, and threshold",
                ));
            }
            let k = k.and_then(Value::as_int).unwrap_or(0);
            if let Some(members) = t.and_then(Value::as_array) {
                let mut seen: Vec<&Value> = Vec::new();
                for m in members {
                    if seen.contains(&m) {
                        return Err(v8("trusts must not list a kid twice"));
                    }
                    seen.push(m);
                }
                if k < 1 || k as usize > members.len() {
                    return Err(v8("threshold must be between 1 and the number of keys"));
                }
            } else if k < 1 {
                return Err(v8("threshold must be at least 1"));
            }
        } else if t.is_some() || k.is_some() || c.is_some() {
            return Err(v8(
                "trusts, community and threshold belong only to the threshold form",
            ));
        }
    }
    if matches!(kind, 6 | 7) && s.get(5).and_then(|v| v.get(3)).is_none() {
        return Err(v8("this kind must carry valid.issued"));
    }
    if kind == 7 && this == Some(&own) {
        return Err(v8("a rotate cannot name its own key as successor"));
    }
    Ok(())
}
