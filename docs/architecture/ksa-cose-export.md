<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# KSA → COSE_Sign1 export profile (spike)

> **Later decision (2026-12-14, after D2).** KSA v1 is COSE_Sign1-only, so there is no
> native envelope plus a separate export any more. KSA (Attestations) supports P-256,
> Ed25519 and P-384, starting with P-256. Under this decision, the export path in this
> document becomes the native format, and the suite 8 (ML-DSA-65) context issue in §5
> goes away, because ML-DSA is not in KSA v1. This spike's code and results are kept as
> they are and describe the D2 design. The code has not been rewritten for the new
> decision, and P-384 is not implemented or tested here.

Status: **spike, 2026-12-14.** Not normative and not used by any Trillium Base binary.
Decision D2 (owner, 2026-12-14): KSA's native envelope stays the source of truth, and a
COSE export profile sits beside it. This document records the profile as built in
`rust/crates/ksa-cose`, the evidence that independent verifiers and a SCITT
Transparency Service accept it, and what is still open.

Inputs: mofn `main` at 2756ca8 (SPEC-0002, `spec/vectors/ksa-core/vectors.json`, the
reference wallet in `prototype/wallet`). The one-on-one decisions D1 to D7 and the
Provenance and Weft validations of them. RFC 9052, 9053, 9596, 9597, 9864, 9942, 9943, 9964.

## 1. Result in brief

- 345 exports were produced, in five variants of 69. Only 138 of them come from real
  mofn vectors: the 69 positive vectors, all suite 1 (Ed25519), exported once with
  alg -8 and once with alg -19. The other 207 (suite 2 P-256 with alg -7 and -9, and
  suite 8 ML-DSA-65 with alg -49) are re-keyed synthetic copies of those vectors,
  because mofn publishes no suite-2 or suite-8 vectors. The crate verified all 345.
- Independent verifiers, by algorithm (tables in §8):
  - pycose 1.1.0 and go-cose 1.3.0 verified only EdDSA -8 and ES256 -7.
  - scitt-cose 0.6.0 accepted -8, -19, -7 and -49, and rejected every ESP256 -9 export.
  - cryptography 51.0.1 (OpenSSL 4.1.1) verified ML-DSA-65 -49 over a Sig_structure
    built with cbor2.
  - So -8, -7 and -49 each have at least two independent verifiers, Ed25519 -19 has one
    (scitt-cose), and ESP256 -9 has none.
- capsule-anchor, an RFC 9943 Transparency Service, registered 50 sampled exports across
  all five variants and issued COSE Receipts. scitt-cose's `verify_receipt` verified
  every receipt, and the crate accepts the resulting Transparent Statements.
  capsule-anchor does not check issuer signatures, and **no SCITT service that checks
  issuer signatures has accepted a KSA key yet** (§8.6).
- All 16 negative vectors are refused by the exporter at the same verification step the
  vector names. 68 COSE-level tamperings are rejected by the KSA-aware verifier at the
  expected step.
- **Suite 8 conflict confirmed with a failing vector.** A COSE signature made with
  KSA's ML-DSA context `"KSA-STMT-SIG-v1"` fails in every RFC 9964 verifier tested. The
  export therefore re-signs with an empty context (§5).
- **Signature option chosen: re-sign the COSE Sig_structure with the same key, and carry
  the native signature unchanged in the protected header** (§4).

## 2. Object layout

```
COSE_Sign1_Tagged = #6.18([
  protected:   bstr .cbor {            ; signed
      1: alg, 3: cty, 4: kid,
      15: { 1: iss, 2: sub },          ; CWT Claims (RFC 9597)
      16: typ,
      -65537: ksa-suite, -65538: ksa-sig, -65539: ksa-pub
  },
  unprotected: {},                     ; empty; only 394 (receipts) on a Transparent Statement
  payload:     bstr,                   ; the KSA TBS, byte for byte
  signature:   bstr                    ; over Sig_structure ["Signature1", protected, h'', payload]
])
```

The protected header is written in deterministic order (1, 3, 4, 15, 16, -65537,
-65538, -65539), and the verifier rejects a header whose bytes differ from that
encoding. Example for TV-4 (suite 1, alg -8):

```
1: -8
3: "application/ksa-cbor"
4: h'21fe31dfa154a261…' (32)
15: {1: "ksa:kid:21fe31df…f9721b9", 2: "ni:///sha-256;SN_DlYawxPnpBbO2D1mjC3wMdAjkT3y03yoJ-_Pme6c"}
16: "application/ksa-statement+cose"
-65537: 1
-65538: h'8f30ee4ef039d818…' (64)
-65539: h'd75a980182b10ab7…' (32)
```

Size: an export is 297 to 342 octets larger than the native envelope for suites 1
and 2 (536 to 786 octets in total across the vectors). For suite 8 it is 3544 to 5509
octets larger, because it carries a second 3309-octet signature and, in most cases, the
1952-octet public key (8950 to 10901 octets in total).

## 3. Header map and field mapping

### 3.1 Header map

| Label | Name | Bucket | Value | Required | Why |
|---|---|---|---|---|---|
| 1 | alg | protected | per suite, §3.3 | yes | RFC 9052; checked against `ksa-suite` (E4) |
| 3 | cty | protected | `"application/ksa-cbor"` | yes | payload media type (unregistered, see §11) |
| 4 | kid | protected | the 32-octet KSA kid, SHA-256 of the public-key encoding | yes | RFC 9943 §6 requires it in the protected header when x5t/x5chain are absent |
| 15 | CWT Claims | protected | `{1: iss, 2: sub}` | yes | RFC 9943 §6 and RFC 9597: `iss` and `sub` always present |
| 16 | typ | protected | `"application/ksa-statement+cose"` | yes | RFC 9596; the domain separator of the export (§5) |
| -65537 | ksa-suite | protected | KSA suite code (1, 2, 8) | yes | the native suite, so the native envelope can be rebuilt |
| -65538 | ksa-sig | protected | the native signature, unchanged | yes | §4 |
| -65539 | ksa-pub | protected | the speaker's public-key encoding | yes in this spike | lets any verifier check `kid = SHA-256(ksa-pub)` without a key store |
| 394 | receipts | unprotected | array of COSE Receipts | only on a Transparent Statement | RFC 9942/9943; outside the signature by design |

Nothing else may appear in either header (E2, E3). The private labels are in the
private-use range (below -65536) and are **not** listed in `crit`, so generic COSE and
SCITT software ignores them safely. They are protected, so they cannot be swapped.

### 3.2 Native to COSE, field by field

| Native (SPEC-0002 §5, §7) | COSE export | Notes |
|---|---|---|
| `envelope[0]` suite | protected -65537, and implied by `alg` | verifier checks both agree (E4) and match TBS key 2 (E8) |
| `envelope[1]` says | protected 4 `kid`, and `iss = "ksa:kid:" + hex(kid)` | equal to TBS key 3 (E8, E9) |
| `envelope[2]` tbs | payload, byte for byte | statement digest = SHA-256(payload), unchanged |
| `envelope[3]` sig | protected -65538, byte for byte | still verifies natively (E7) |
| `envelope[4]` pub (optional) | protected -65539 (always, in this spike) | |
| TBS 4 `this` | CWT `sub` (§3.4) | |
| TBS 5 `valid` | not mapped to CWT `nbf`/`exp`/`iat` | open question, §11 |
| — | COSE signature over Sig_structure | new; §4 |

### 3.3 Algorithms

| KSA suite | Interop profile (default) | Fully specified profile | Signature encoding |
|---|---|---|---|
| 1 `ksa-ed25519-sha256` | EdDSA (-8) | Ed25519 (-19) | 64-octet R ‖ S; strict key and S < L rules |
| 2 `ksa-p256-sha256` (as D3 proposes) | ES256 (-7) | ESP256 (-9) | 64-octet raw r ‖ s, **low S required**; key is the 33-octet SEC1 compressed point |
| 8 `ksa-mldsa65-sha256` | ML-DSA-65 (-49) | ML-DSA-65 (-49) | 3309 octets; **empty context** (RFC 9964 §5) |

RFC 9864 deprecates the polymorphic EdDSA (-8) and recommends ESP256 (-9) and
Ed25519 (-19). Today only some verifiers know those values (pycose 1.1.0 and go-cose
1.3.0 know neither; scitt-cose 0.6.0 knows -19 but not -9). So the default profile writes
-8 and -7, and the fully specified profile is ready for when verifiers catch up. Either
way, the verifier accepts both values for a suite.

### 3.4 `iss` and `sub`

`iss` is `ksa:kid:<64 hex>`. `sub` comes from the statement's target:

| Target (`this`) | `sub` |
|---|---|
| 1 key `[1, kid]` | `ksa:key:<hex kid>` |
| 2 digest `[2, alg, bytes]` | `ni:///sha-256;<base64url>` (RFC 6920; sha-384, sha-512 likewise) |
| 3 statement | `ksa:stmt:<hex digest>` |
| 4 definition | `ksa:def:<hex DefinitionId>` |
| 6 description | `ksa:desc:<hex SHA-256 of the KSA-CBOR target>` |
| 7 name `[7, kid, labels]` | `ksa:name:<hex kid>/<label>/<label>…` |
| absent (threshold `trust`) | `ksa:stmt:<hex own digest>` |

**`sub` is not a supersession key.** In SCITT a relying party may treat a later
statement with the same `iss` and `sub` as replacing an earlier one. KSA allows many
independent statements by one key about one target, and only a `revoke` withdraws one.
A KSA consumer of a SCITT log must not apply "latest per (iss, sub)" (Provenance §3.2).

## 4. Signature option

The native signature covers `DS ‖ TBS` (suites 1, 2) or the TBS with an ML-DSA context
(suite 8). A COSE verifier checks only the RFC 9052 Sig_structure. These are different
byte strings, so **the native signature can never be a valid COSE signature.**

| Option | Standard libraries verify it? | Native signature kept? | Cost |
|---|---|---|---|
| A. Carry the native signature as the COSE signature | **no**: the Sig_structure differs | yes | — |
| B. Detached native signature, no new signature | **no**: nothing for a COSE verifier to check | yes | — |
| C. COSE countersignature (RFC 9338) | no: a countersignature also signs a COSE structure, and libraries rarely support it | no | — |
| **D. Re-sign the Sig_structure with the same key; carry the native signature in the protected header** | **yes** | yes, unchanged and bound by the COSE signature | a second signature per export, and one key used in two signing formats |
| E. Re-sign with a separate export key, linked by a KSA `speaks` statement | yes | yes | `kid` and `iss` become the export key, so SCITT no longer sees the speaker; key management doubles |

**Chosen: D.** It is the only option that standard COSE and SCITT software verifies
while keeping the KSA principal (`kid`) as the SCITT issuer. A KSA-aware verifier rebuilds
the native envelope from the payload and protected header and checks the native
signature too (E7), so nothing native is lost.

The cost is cross-protocol use of one key, which SPEC-0002 §13.2 says SHOULD be avoided
"even so". It is safe here because the two signed inputs cannot collide: native inputs
start with `"KSA-STMT-SIG-v1\0"` (0x4b…) or use a non-empty ML-DSA context, while a COSE
Sig_structure starts with the CBOR array head and `"Signature1"` (0x84 0x6a…) and, for ML-DSA,
an empty context. The protected `typ` adds a KSA-specific label inside the signed bytes.
An ADR should accept this explicitly (§11). Option E stays available if a deployment
forbids key reuse.

## 5. Suite 8: the context conflict

SPEC-0002 §6.5 signs suite 8 with ML-DSA-65 and `ctx = "KSA-STMT-SIG-v1"` (15
octets). RFC 9964 §5: "The ctx parameter MUST be the empty string for ML-DSA-44,
ML-DSA-65, and ML-DSA-87." Under COSE alg -49 a verifier always uses an empty context.

Evidence from this spike:

1. The native suite-8 signature verifies with the KSA context and **fails** with the
   empty context over the same TBS (unit test `suite8_context_conflict`; also checked
   with the Python cryptography package and OpenSSL 4.1.1).
2. Mutation `mldsa-ksa-ctx`: a COSE signature over the correct Sig_structure, made with
   the KSA context, is **rejected** by cryptography (OpenSSL), scitt-cose 0.6.0, and the
   crate (fips204 0.5.1). Mutation `mldsa-native-as-cose` (the native signature placed as
   the COSE signature) is rejected by the same three.
3. The export, re-signed with the empty context, is accepted by all three, for all 69
   re-keyed vectors.

So with option D the conflict does not block the export. It would block any design that
reuses the native suite-8 signature as a COSE signature, including a COSE-native envelope
(the "native now" variant of D2).

**Proposal (for an ADR, not applied):** take domain separation out of the ML-DSA context.

- In the COSE export: the empty context, as built here. Domain separation comes from the
  protected `typ` (`application/ksa-statement+cose`) and the Sig_structure's
  `"Signature1"`, both inside the signed bytes.
- In the native suite 8: sign `DS ‖ TBS` with an empty context, the same rule as suites 1
  and 2. That gives one signing rule for every suite, works with ML-DSA APIs that do not
  expose a context, and stays distinct from every COSE input. Suite 8 has no published
  vectors yet, so the change is cheap now.

## 6. Producing an export

The library API takes byte slices and returns results, so the signing key can live
anywhere (§10):

1. `prepare(envelope, public_key, profile)` checks the native envelope through V1 to V8
   (fail closed; refuses anything the native verifier refuses), derives `iss` and
   `sub`, and builds the protected header.
2. The caller signs `Prepared::to_be_signed()` (the Sig_structure bytes) with the
   speaker's key: Ed25519 over the bytes; ECDSA P-256 with SHA-256, raw `r ‖ s`; ML-DSA-65
   pure with an empty context.
3. `assemble(prepared, signature)` normalises an ECDSA signature to low S, encodes
   COSE_Sign1_Tagged, and verifies the result (E1 to E10) before returning it.

`export(envelope, secret, profile)` does all three with an in-process key (tests and the
harness). `native_signing_input(suite, tbs)` returns the bytes a native signature
covers, for hosts that make native statements themselves.

## 7. Verification

### 7.1 A generic COSE or SCITT verifier

Decode COSE_Sign1, find the key for `kid` (or use `ksa-pub` and check
`SHA-256(ksa-pub) = kid`), and verify the Sig_structure under `alg`. That proves the
speaker signed this TBS. It does **not** check the native signature, the KSA structure,
`sub`, low S, or whether the speaker is entitled to say it (§8.5 shows what generic
verifiers miss).

### 7.2 KSA-aware verification (`ksa_cose::verify`)

| Step | Check | Reason code |
|---|---|---|
| E1 | COSE_Sign1 with tag 18 | `cose` |
| E2 | unprotected header empty, or only 394 receipts | `unprotected` |
| E3 | protected header has exactly the profile's labels, in deterministic encoding; `kid` 32 octets; CWT `iss` and `sub` present | `protected` |
| E4 | `alg` is allowed for `ksa-suite` | `suite`, `alg` |
| E5 | key from the key store by (suite, kid), else `ksa-pub` with `SHA-256(ksa-pub) = kid`; strict key rules | `unknown-key`, `key` |
| E6 | COSE signature over Sig_structure; low S for P-256; empty context for ML-DSA | `cose-signature` |
| E7 | the native envelope `[suite, kid, payload, ksa-sig, ksa-pub]` passes native V1 to V8 | native reason |
| E8 | payload suite and `says` equal the header's | `mismatch` |
| E9 | `iss` and `sub` equal the values derived from the statement | `issuer`, `subject` |
| E10 | `typ` and `cty` are the profile's | `type` |

Native V7 and V8 are ported from the reference wallet for single-statement checks
(closed maps, target shapes, the kind's allowed targets, threshold rules). Attribute
values are not checked against definitions, and trust evaluation (SPEC-0004) is out of
scope, including revocation (D5).

## 8. Interop results

Produced by `rust/crates/ksa-cose/interop/run_all.sh <mofn> <workdir>`, everything
local. Suite 2 and suite 8 have no published vectors, so the harness re-keys each
positive vector: every vector kid is replaced by the kid of a deterministic test key, the
suite code and any published key are replaced, and the TBS is re-signed natively in
Python. The reference schema (V7) accepts every re-keyed statement. Statement-digest
targets still name the suite-1 statements, which does not matter for single-statement
checks. The mofn vectors are not copied into this repository (D7 is open). The crate's
own unit tests use only RFC 8032 test key 1 and locally derived test keys.

### 8.0 Implementations and versions

| Implementation | Version | Role |
|---|---|---|
| ksa-cose (this crate), on coset | coset 0.4.2, ed25519-dalek 2.2.0, curve25519-dalek 4.1.3, p256 0.13.2, fips204 0.5.1 | exporter; KSA-aware verifier |
| pycose | 1.1.0 (with cbor2 5.9.0; pycose 1.1.0 cannot decode cbor2 6 arrays) | independent COSE verifier |
| veraison/go-cose | v1.3.0 (fxamacker/cbor v2.5.0), Go 1.27.3 | independent COSE verifier |
| cryptography (OpenSSL) | 51.0.1, OpenSSL 4.1.1 | ML-DSA-65 over a Sig_structure built with cbor2; native suite 2 and 8 checks |
| scitt-cose | 0.6.0 (PyPI) | RFC 9943 Signed Statement parser and verifier; RFC 9942 receipt verifier |
| capsule-anchor | 0.1.8, commit 1aed757 (2026-12-13), run in process with an in-memory log and an ephemeral key | RFC 9943 Transparency Service |
| mofn reference wallet | mofn 2756ca8 | native reference verifier (suite 1), schema check |

### 8.1 Exports from the 69 positive vectors (suite 1 real; suites 2 and 8 re-keyed synthetic copies)

| Variant | Exported | ksa-cose (Rust, coset) | pycose 1.1.0 | go-cose 1.3.0 | cryptography ML-DSA | scitt-cose 0.6.0 | RFC 9943 structure | Native rebuilt |
|---|---|---|---|---|---|---|---|---|
| Suite 1 Ed25519, alg -8 (EdDSA) | 69/69 | accept 69 | accept 69 | accept 69 | - 69 | accept 69 | accept 69 | accept 69 |
| Suite 1 Ed25519, alg -19 (Ed25519) | 69/69 | accept 69 | unsupported 69 | unsupported 69 | - 69 | accept 69 | accept 69 | accept 69 |
| Suite 2 P-256, alg -7 (ES256) | 69/69 | accept 69 | accept 69 | accept 69 | - 69 | accept 69 | accept 69 | accept 69 |
| Suite 2 P-256, alg -9 (ESP256) | 69/69 | accept 69 | unsupported 69 | unsupported 69 | - 69 | reject 69 | accept 69 | accept 69 |
| Suite 8 ML-DSA-65, alg -49 | 69/69 | accept 69 | unsupported 69 | unsupported 69 | accept 69 | accept 69 | accept 69 | accept 69 |

### 8.2 Negative vectors (exporter must refuse)

| Vector | Vector says | Reference wallet | ksa-cose exporter |
|---|---|---|---|
| N-1 | V5 canonical decode | reject V5 | refused at V5: map keys not in sorted order |
| N-2 | V4 signature | reject V4 | refused at V4: the native signature does not verify |
| N-3 | V6 outer/inner agreement | reject V6 | refused at V6: the envelope's suite or says differs from the statement's |
| N-4 | V3 strict key check | reject V3 | refused at V3: the public key fails the strict key rules |
| N-5 | V4 strict signature | reject V4 | refused at V4: the native signature does not verify |
| N-6 | V5 canonical decode | reject V5 | refused at V5: floating-point and extended simple values are not allowed |
| N-7 | V8 threshold form | reject V8 | refused at V8: threshold must be between 1 and the number of keys |
| N-8 | V8 threshold form | reject V8 | refused at V8: threshold must be between 1 and the number of keys |
| N-9 | V7 closed map | reject V7 | refused at V7: community is not a byte string of the right length |
| N-10 | V5 canonical decode | reject V5 | refused at V5: map keys not in sorted order |
| N-11 | V7 structure | reject V7 | refused at V7: target type 5 is reserved, never assigned |
| N-12 | V7 structure | reject V7 | refused at V7: name labels is not a list of at least 1 |
| N-13 | V7 structure | reject V7 | refused at V7: a name label is outside [a-z][a-z0-9-]{0,62} |
| N-14 | V8 threshold form | reject V8 | refused at V8: trusts must not list a kid twice |
| N-15 | V8 threshold form | reject V8 | refused at V8: a trust carries trusts or community, not both |
| N-16 | V8 threshold form | reject V8 | refused at V8: the threshold form needs trusts or community, and threshold |

### 8.3 COSE-level negatives (mutations of TV-1 and TV-9 exports)

| Mutation | Generic COSE expected | ksa-cose (Rust) | pycose | go-cose | cryptography ML-DSA | scitt-cose | RFC 9943 structure |
|---|---|---|---|---|---|---|---|
| payload-flip: payload altered after signing | reject | reject E6 10 | - 2, reject 4, unsupported 4 | reject 4, unsupported 6 | - 8, reject 2 | reject 10 | accept 10 |
| kid-unprotected: kid moved to the unprotected header (re-signed) | accept | reject E2 10 | - 2, accept 4, unsupported 4 | accept 4, unsupported 6 | - 8, accept 2 | accept 8, reject 2 | reject 10 |
| no-cwt: CWT claims removed (re-signed) | accept | reject E3 10 | - 2, accept 4, unsupported 4 | accept 4, unsupported 6 | - 8, accept 2 | accept 8, reject 2 | reject 10 |
| native-sig-broken: native signature corrupted, COSE signature valid | accept | reject E7 10 | - 2, accept 4, unsupported 4 | accept 4, unsupported 6 | - 8, accept 2 | accept 8, reject 2 | accept 10 |
| sub-mismatch: sub not derived from the target (re-signed) | accept | reject E9 10 | - 2, accept 4, unsupported 4 | accept 4, unsupported 6 | - 8, accept 2 | accept 8, reject 2 | accept 10 |
| typ-wrong: typ is not the profile's (re-signed) | accept | reject E10 10 | - 2, accept 4, unsupported 4 | accept 4, unsupported 6 | - 8, accept 2 | accept 8, reject 2 | accept 10 |
| alg-mismatch: alg ES256 on a suite-1 key (re-signed) | reject | reject E4 2 | reject 2 | unsupported 2 | - 2 | reject 2 | accept 2 |
| high-s: COSE signature with high S (valid ECDSA, not valid KSA) | accept | reject E6 2 | accept 2 | accept 2 | - 2 | accept 2 | accept 2 |
| mldsa-ksa-ctx: COSE signature made with ctx KSA-STMT-SIG-v1 (suite 8 as specified) | reject | reject E6 2 | - 2 | unsupported 2 | reject 2 | reject 2 | accept 2 |
| mldsa-native-as-cose: the native suite-8 signature placed as the COSE signature | reject | reject E6 2 | - 2 | unsupported 2 | reject 2 | reject 2 | accept 2 |

### 8.4 SCITT registration (capsule-anchor, in process)

| Variant | Registered (HTTP 200) | Receipt verified (scitt-cose verify_receipt) | Entry hash scheme | Rust accepts the Transparent Statement |
|---|---|---|---|---|
| Suite 1 Ed25519, alg -8 (EdDSA) | 10/10 | 10/10 | sig_structure 10 | 10/10 |
| Suite 1 Ed25519, alg -19 (Ed25519) | 10/10 | 10/10 | sig_structure 10 | 10/10 |
| Suite 2 P-256, alg -7 (ES256) | 10/10 | 10/10 | sig_structure 10 | 10/10 |
| Suite 2 P-256, alg -9 (ESP256) | 10/10 | 10/10 | sig_structure 10 | 10/10 |
| Suite 8 ML-DSA-65, alg -49 | 10/10 | 10/10 | sig_structure 10 | 10/10 |

### 8.5 Reading the tables

- **Which exports are real vectors.** Suite 1 with alg -8 and with alg -19 (138 exports)
  are exports of the 69 mofn positive vectors. Suite 2 with alg -7 and -9, and suite 8
  (207 exports), are re-keyed synthetic copies. The same holds for the registration
  sample in §8.4: 20 of the 50 are real suite-1 vectors, and 30 are synthetic.
- **Independent verifiers per algorithm.** pycose and go-cose verified only EdDSA -8
  and ES256 -7; for -19, -9 and -49 they report "unsupported". scitt-cose accepted
  ES256 -7 but rejected ESP256 -9. Ed25519 -19 was accepted by one independent
  verifier, scitt-cose. ESP256 -9 was accepted by no independent verifier.

- **Generic verifiers accept KSA-semantic errors made by the key holder.** pycose,
  go-cose and scitt-cose accept an export whose native signature is corrupt, whose
  `sub` is wrong, whose `kid` sits in the unprotected header or whose CWT claims are
  missing, as long as the COSE signature is good. scitt-cose's statement parser checks
  only the signature. Only the KSA-aware verifier, and for header placement the RFC 9943
  structure check, catch these. A KSA relying party must use E1 to E10, not a generic
  verify.
- **High S:** every generic ECDSA verifier accepts it. KSA (D3) rejects it, and
  `assemble` normalises it.
- "unsupported" means the library has no implementation of that `alg` value: pycose and
  go-cose for -19, -9 and -49; scitt-cose for -9.

### 8.6 What the Transparency Service checked

capsule-anchor accepted every export and returned a receipt over the Sig_structure
digest (its `sig_structure` entry scheme). It read the CWT `sub` and indexed the
statement under it (`ksa:key:…`, `ni:///sha-256;…` and so on). It **does not verify
the issuer's signature** on open registration (its source says the subject is "never authenticated: the witness
stores what was claimed, it never verifies who signed it"). RFC 9943 leaves key discovery and registration policy to
each service. No locally runnable open-source service found during this spike verifies
an issuer that has only a bare `kid`:

- scitt-api-emulator: archived in 2024, pre-RFC headers (CWT label 14). Not used.
- tradeverifyd transparency-service (Go): skips signature verification at registration.
  Not used.
- scittles: no signature verification. Not used.
- Microsoft scitt-ccf-ledger verifies issuers through `did:x509` and an x5chain. It
  needs CCF in Docker, and the box has no Docker. **Not run.** A KSA key has no
  certificate, so that service would need either a registration-policy extension or an
  X.509 binding (§11).

So what is shown today is narrower than "a real SCITT verifier accepts it":
scitt-cose's RFC 9943 statement parser and verifier, given the key, accepts the
export, and a running Transparency Service that does not check issuer signatures
registers it and issues receipts that verify. **No SCITT service that checks issuer
signatures has accepted a KSA key yet.**

## 9. Developer field display

Users see one quiet state: verified, not verified, or not checked. Developers in early
deployments get an inspector that shows every protocol field. `ksa_cose::inspect`
returns these rows in this order. The verdict row always comes first, so a failure is
never below the fold.

| Label | Source | Render |
|---|---|---|
| Verdict | E1 to E10 | badge: verified, or "rejected at E<n> (<reason>): <detail>" |
| Key source | E5 | "key store", or "protected ksa-pub, kid checked" |
| Envelope | CBOR tag | "COSE_Sign1, tag 18, <n> octets" |
| Protected header size | COSE_Sign1[0] | octets |
| Algorithm | protected 1 | name and number, e.g. "EdDSA (-8)"; flag deprecated -8 in a tooltip |
| Key ID | protected 4 | hex shortened as 8…8 with the octet count; full value on expand, with copy |
| Payload type | protected 3 | text |
| Object type | protected 16 | text |
| Issuer | protected 15 → 1 | text; tick when equal to "ksa:kid:" + kid |
| Subject | protected 15 → 2 | text; for `ni:` show the algorithm and digest; for `ksa:key:` link to that key |
| KSA suite | protected -65537 | code and name, e.g. "1 ksa-ed25519-sha256" |
| Native signature | protected -65538 | shortened hex and length; native check result (E7) |
| Public key | protected -65539 | shortened hex and length; "SHA-256 matches kid" or a red mismatch |
| Unprotected header | COSE_Sign1[1] | "empty", "<n> receipt(s), not checked here", or "NOT EMPTY (rejected)" |
| COSE signature | COSE_Sign1[3] | shortened hex and length |
| Statement digest | SHA-256(payload) | full hex: the statement's identity, the same as the native digest |
| Kind | payload 1 | number and name, e.g. "4 attestation" |
| Speaker (says) | payload 3 | shortened hex; must equal Key ID |
| Target (this) | payload 4 | the `sub` form of §3.4 |
| Not before, Not on or after, Issued | payload 5 | KSA time as `YYYY-MM-DDTHH:MM:SSZ` (UTC); the console may add local time beside it |
| Body fields | payload 6 | the field numbers present |

Planned rows that `inspect` does not produce yet: each receipt's service issuer, log
id, tree size, leaf index and verification result; the E1 to E10 checklist as one row per
step; and CBOR diagnostic notation of the protected header and payload behind a toggle.

## 10. Reuse from Swift

The crate is kept reusable outside Trillium Base, for the Weft Apple app among others:

- **No coupling.** It depends on no other trillium-base crate, no async runtime and no I/O.
  The library builds with `--no-default-features` (the `cli` feature only adds the
  harness front end and serde_json).
- **iOS.** `cargo check -p ksa-cose --no-default-features --lib --target aarch64-apple-ios`
  and `--target aarch64-apple-ios-sim` pass on the box. The dependency graph needs no C
  toolchain (no cc or bindgen); its build scripts are pure Rust. Linking needs Xcode on a Mac and has not been done.
- **Licence.** `Apache-2.0 OR MIT` in the crate's manifest and file headers, with a
  TODO: pending the owner's D7 decision.

**Route.** Wrap the four calls (`prepare`, `Prepared::to_be_signed`, `assemble`,
`verify`/`inspect`) in a thin UniFFI crate. Bytes become `Data`, `Reject` becomes a
Swift error, and inspector rows become a struct array. Build static libraries for
`aarch64-apple-ios`, `aarch64-apple-ios-sim` and `aarch64-apple-darwin`, package them
with `xcodebuild -create-xcframework`, and ship the XCFramework with the generated Swift
file as a Swift package. The UniFFI wrapper belongs to the consuming app's repository or
a shared one, not to this crate, so the core API stays plain Rust.

**What stays in Swift:**

- **Keys and signing.** A Secure Enclave key signs `to_be_signed()` with
  `SecureEnclave.P256.Signing.PrivateKey.signature(for:)` (SHA-256 inside), and the app
  passes `rawRepresentation` (r ‖ s) to `assemble`, which normalises S. The native
  signature is made the same way over `native_signing_input(2, tbs)`. The Secure Enclave
  supports only P-256, so suite 2 is the Apple path, which is why D3 matters. Ed25519 and
  ML-DSA keys are not in the Secure Enclave.
- **Public key encoding.** CryptoKit's `compressedRepresentation` gives the 33-octet
  SEC1 form that the kid derivation needs.
- Key storage, user presence (Face ID) policy, networking to a Transparency Service, and
  all UI. The inspector rows are data, and the app draws them.

## 11. Open questions

1. **ADR for cross-protocol key use** (option D, §4) versus a separate export key
   (option E). SPEC-0002 §13.2 currently says SHOULD NOT.
2. **Suite 8**: accept the context change of §5 (empty context, `DS ‖ TBS`) before
   publishing suite-8 vectors.
3. **Default `alg` values**: switch to -19 and -9 once the verifiers that matter support
   them. The profile already accepts both.
4. **`iss` form**: `ksa:kid:<hex>` is an unregistered URI scheme. Alternatives are a
   `did:` method for KSA keys (`did:key` hashes differently from the KSA kid) or an
   issuer URL per deployment. This needs a decision before any public service use.
5. **Media types** `application/ksa-statement+cose` and `application/ksa-cbor` are
   unregistered.
6. **Validity**: whether to mirror `valid` as CWT `nbf`, `exp` and `iat` (Unix seconds,
   converted from the 2026 epoch). It is redundant with the payload but useful to a
   Transparency Service. Not done, to keep D6 separate.
7. **Carrying `ksa-pub` always** costs 1952 octets for suite 8. It could be optional when
   the relying party has a key store, but a Transparency Service then cannot check
   `kid`.
8. **Transparency Service issuer verification for bare-key issuers**: no tested service
   does it. Options are a registration-policy plug-in that checks `SHA-256(ksa-pub) = kid`
   and the COSE signature, or an X.509 or `did:x509` binding for KSA keys (R-I-05).
9. **C2PA** is not served by this export: a C2PA claim signature needs a detached claim
   and an x5chain certificate (Provenance §3.3). A C2PA path would be a separate,
   certificate-backed signature with a KSA link carried as an assertion.
10. **MSRV and advisories**: two RustSec advisories (RUSTSEC-2026-0387, crypto-bigint
    0.5 timing; RUSTSEC-2026-0620, curve25519-dalek 4.1 AVX-512 on nightly) are
    ignored in `rust/deny.toml` with reasons, because the fixes need Rust 1.85 to 1.87
    and the workspace MSRV is 1.82. Raising the MSRV to 1.87 would remove both ignores.
    A third advisory (RUSTSEC-2026-0682, fips204 before 0.5.1, a possible 32-bit overflow in
    ML-DSA verification) is fixed by upgrading to fips204 0.5.1, which needs Rust 1.85. The
    ksa-cose crate therefore declares rust-version 1.85 itself; no binary links it, and
    the workspace MSRV stays 1.82.
11. **Licence** (D7): the crate is marked `Apache-2.0 OR MIT` pending the owner's decision.

## 12. Reproduce

```
cd rust && cargo test -p ksa-cose
cargo check -p ksa-cose --no-default-features --lib --target aarch64-apple-ios
crates/ksa-cose/interop/run_all.sh /path/to/mofn /tmp/ksa-cose-run   # writes results.md
```

`run_all.sh` needs Python 3, Go and network access the first time it runs, to install
pycose, cryptography, PyYAML and capsule-anchor into two virtual environments in the work
directory. It sends nothing anywhere.
