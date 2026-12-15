// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: Apache-2.0 OR MIT
//! KSA-CBOR (KSA SPEC-0002 §4): a validating decoder that rejects anything that is
//! not exactly the deterministic encoding of a value in the KSA data model, and the
//! matching encoder. Single forward pass; no repair.

use std::cmp::Ordering;

/// Largest integer magnitude allowed by the KSA data model (§4.1).
pub const MAX_INT: i64 = (1 << 53) - 1;
/// Nesting limit, a resource bound (§13.6).
const MAX_DEPTH: usize = 32;

/// A value in the KSA data model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    Bytes(Vec<u8>),
    Text(String),
    Bool(bool),
    Array(Vec<Value>),
    Map(Vec<(Value, Value)>),
}

impl Value {
    /// The entry of a map with an unsigned integer key.
    pub fn get(&self, key: i64) -> Option<&Value> {
        match self {
            Value::Map(m) => m
                .iter()
                .find(|(k, _)| *k == Value::Int(key))
                .map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }
}

/// Decode exactly one KSA-CBOR item that fills `input`.
pub fn decode(input: &[u8]) -> Result<Value, String> {
    let mut d = Decoder { b: input, i: 0 };
    let v = d.item(0)?;
    if d.i != input.len() {
        return Err("bytes remain after the top-level item".into());
    }
    Ok(v)
}

struct Decoder<'a> {
    b: &'a [u8],
    i: usize,
}

impl Decoder<'_> {
    fn take(&mut self, n: u64) -> Result<&[u8], String> {
        let n = usize::try_from(n).map_err(|_| "length too large".to_string())?;
        let end = self.i.checked_add(n).ok_or("length overflow")?;
        if end > self.b.len() {
            return Err("truncated item".into());
        }
        let s = &self.b[self.i..end];
        self.i = end;
        Ok(s)
    }

    fn head(&mut self) -> Result<(u8, u64), String> {
        let ib = self.take(1)?[0];
        let (mt, ai) = (ib >> 5, ib & 0x1f);
        if mt == 7 && ai >= 24 {
            return Err("floating-point and extended simple values are not allowed".into());
        }
        let v = match ai {
            0..=23 => u64::from(ai),
            24 => {
                let x = u64::from(self.take(1)?[0]);
                if x < 24 {
                    return Err("non-shortest head".into());
                }
                x
            }
            25 => {
                let s = self.take(2)?;
                let x = u64::from(u16::from_be_bytes([s[0], s[1]]));
                if x <= 0xff {
                    return Err("non-shortest head".into());
                }
                x
            }
            26 => {
                let s = self.take(4)?;
                let x = u64::from(u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
                if x <= 0xffff {
                    return Err("non-shortest head".into());
                }
                x
            }
            27 => {
                let s = self.take(8)?;
                let mut a = [0u8; 8];
                a.copy_from_slice(s);
                let x = u64::from_be_bytes(a);
                if x <= 0xffff_ffff {
                    return Err("non-shortest head".into());
                }
                x
            }
            31 => return Err("indefinite-length item".into()),
            _ => return Err("reserved additional information".into()),
        };
        Ok((mt, v))
    }

    fn item(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err("nesting too deep".into());
        }
        let (mt, v) = self.head()?;
        let remaining = (self.b.len() - self.i) as u64;
        match mt {
            0 => {
                if v > MAX_INT as u64 {
                    return Err("integer outside the KSA range".into());
                }
                Ok(Value::Int(v as i64))
            }
            1 => {
                if v > (MAX_INT - 1) as u64 {
                    return Err("integer outside the KSA range".into());
                }
                Ok(Value::Int(-1 - v as i64))
            }
            2 => Ok(Value::Bytes(self.take(v)?.to_vec())),
            3 => {
                let s = self.take(v)?.to_vec();
                String::from_utf8(s)
                    .map(Value::Text)
                    .map_err(|_| "text string is not valid UTF-8".into())
            }
            4 => {
                if v > remaining {
                    return Err("array count exceeds the input".into());
                }
                let mut a = Vec::with_capacity(v as usize);
                for _ in 0..v {
                    a.push(self.item(depth + 1)?);
                }
                Ok(Value::Array(a))
            }
            5 => {
                if v.saturating_mul(2) > remaining {
                    return Err("map count exceeds the input".into());
                }
                let mut m = Vec::with_capacity(v as usize);
                let mut prev: Option<(usize, usize)> = None;
                for _ in 0..v {
                    let start = self.i;
                    let k = self.item(depth + 1)?;
                    let end = self.i;
                    if let Some((ps, pe)) = prev {
                        match self.b[ps..pe].cmp(&self.b[start..end]) {
                            Ordering::Less => {}
                            Ordering::Equal => return Err("duplicate map key".into()),
                            Ordering::Greater => return Err("map keys not in sorted order".into()),
                        }
                    }
                    prev = Some((start, end));
                    let val = self.item(depth + 1)?;
                    m.push((k, val));
                }
                Ok(Value::Map(m))
            }
            6 => Err("tags are not allowed".into()),
            _ => match v {
                20 => Ok(Value::Bool(false)),
                21 => Ok(Value::Bool(true)),
                _ => Err("simple value other than true or false".into()),
            },
        }
    }
}

fn head(out: &mut Vec<u8>, mt: u8, n: u64) {
    let m = mt << 5;
    if n < 24 {
        out.push(m | n as u8);
    } else if n <= 0xff {
        out.extend_from_slice(&[m | 24, n as u8]);
    } else if n <= 0xffff {
        out.push(m | 25);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n <= 0xffff_ffff {
        out.push(m | 26);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

/// Encode a value as KSA-CBOR. Map entries are written in deterministic key order.
pub fn encode(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    encode_into(&mut out, v);
    out
}

fn encode_into(out: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Int(i) if *i >= 0 => head(out, 0, *i as u64),
        Value::Int(i) => head(out, 1, (-1 - *i) as u64),
        Value::Bytes(b) => {
            head(out, 2, b.len() as u64);
            out.extend_from_slice(b);
        }
        Value::Text(t) => {
            head(out, 3, t.len() as u64);
            out.extend_from_slice(t.as_bytes());
        }
        Value::Bool(b) => out.push(if *b { 0xf5 } else { 0xf4 }),
        Value::Array(a) => {
            head(out, 4, a.len() as u64);
            for x in a {
                encode_into(out, x);
            }
        }
        Value::Map(m) => {
            let mut entries: Vec<(Vec<u8>, Vec<u8>)> =
                m.iter().map(|(k, v)| (encode(k), encode(v))).collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            head(out, 5, entries.len() as u64);
            for (k, v) in entries {
                out.extend_from_slice(&k);
                out.extend_from_slice(&v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_canonical_forms() {
        assert!(decode(&[0x18, 0x17]).is_err(), "long head for 23");
        assert!(decode(&[0x9f, 0xff]).is_err(), "indefinite array");
        assert!(
            decode(&[0xa2, 0x02, 0x00, 0x01, 0x00]).is_err(),
            "unsorted keys"
        );
        assert!(
            decode(&[0xa2, 0x01, 0x00, 0x01, 0x00]).is_err(),
            "duplicate key"
        );
        assert!(decode(&[0xc1, 0x00]).is_err(), "tag");
        assert!(decode(&[0xf9, 0x3c, 0x00]).is_err(), "float16");
        assert!(decode(&[0xf6]).is_err(), "null");
        assert!(decode(&[0x00, 0x00]).is_err(), "trailing bytes");
        assert!(decode(&[0x62, 0xc3, 0x28]).is_err(), "bad UTF-8");
        assert!(
            decode(&[0x1b, 0, 0x20, 0, 0, 0, 0, 0, 0]).is_err(),
            "2^53 out of range"
        );
    }

    #[test]
    fn round_trips() {
        let v = Value::Map(vec![
            (Value::Int(1), Value::Int(-500)),
            (
                Value::Int(2),
                Value::Array(vec![Value::Bool(true), Value::Text("a".into())]),
            ),
            (Value::Int(3), Value::Bytes(vec![0; 40])),
        ]);
        let e = encode(&v);
        assert_eq!(decode(&e).unwrap(), v);
    }
}
