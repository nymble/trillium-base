# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Independent checks of ksa-cose exports in Python.

Usage: verify_python.py <mofn checkout> <inputs.json> <exports.json> <out.json>

For every export:
  pycose     pycose's Sign1Message.verify_signature (EdDSA -8, ES256 -7; it has no
             -9, -19 or -49, which is recorded as "unsupported").
  mldsa      for alg -49: the RFC 9052 Sig_structure built here with cbor2 and checked
             with the cryptography package's ML-DSA-65 (OpenSSL), context empty (RFC 9964 §5).
  rfc9943    a structural check written from RFC 9943 §6 and RFC 9597: tag 18, alg,
             kid in the protected header, CWT claims with text iss and sub in the
             protected header, empty unprotected header, embedded payload.
  native     the native envelope rebuilt from the payload and protected header, checked
             by the mofn reference verifier (suite 1) or by cryptography (suites 2, 8).
It also writes mutations (COSE-level negatives) for the Rust and Go verifiers.
"""

import hashlib
import json
import sys

import cbor2
from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec, ed25519, mldsa
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature
from pycose.keys import EC2Key, OKPKey
from pycose.keys.curves import Ed25519, P256
from pycose.messages import Sign1Message

mofn, inputs_path, exports_path, out_path = sys.argv[1:5]
sys.path.insert(0, f"{mofn}/prototype/wallet")
from engine import verifier  # noqa: E402
from engine.encoding.ksa_cbor import encode  # noqa: E402

DS = b"KSA-STMT-SIG-v1\x00"
CTX = b"KSA-STMT-SIG-v1"
N = 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551
SUITE, SIG, PUB = -65537, -65538, -65539

inputs = {q["id"]: q for q in json.load(open(inputs_path))["requests"]}
exports = [e for e in json.load(open(exports_path)) if e["ok"]]


def parts(raw):
    t = cbor2.loads(raw)
    assert isinstance(t, cbor2.CBORTag) and t.tag == 18, "not tag 18"
    prot_b, unprot, payload, sig = t.value
    return prot_b, cbor2.loads(prot_b), unprot, payload, sig


def pycose_key(suite, pub):
    if suite == 1:
        return OKPKey(crv=Ed25519, x=pub)
    pk = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), pub)
    n = pk.public_numbers()
    return EC2Key(crv=P256, x=n.x.to_bytes(32, "big"), y=n.y.to_bytes(32, "big"))


def check_pycose(raw, suite, pub):
    try:
        m = Sign1Message.decode(raw)
    except Exception as e:  # noqa: BLE001
        return f"unsupported: {type(e).__name__}: {str(e)[:60]}"
    m.key = pycose_key(suite, pub)
    try:
        return "accept" if m.verify_signature() else "reject"
    except Exception as e:  # noqa: BLE001
        return f"reject: {type(e).__name__}: {str(e)[:60]}"


def check_mldsa(raw, pub):
    prot_b, prot, _, payload, sig = parts(raw)
    if prot.get(1) != -49:
        return "reject: alg"
    tbs = cbor2.dumps(["Signature1", prot_b, b"", payload])
    try:
        mldsa.MLDSA65PublicKey.from_public_bytes(pub).verify(sig, tbs)
        return "accept"
    except InvalidSignature:
        return "reject: signature"


def check_9943(raw):
    try:
        prot_b, prot, unprot, payload, _ = parts(raw)
    except Exception as e:  # noqa: BLE001
        return f"reject: {e}"
    probs = []
    if not isinstance(prot.get(1), int):
        probs.append("alg")
    if not isinstance(prot.get(4), bytes) and 33 not in prot and 34 not in prot:
        probs.append("kid/x5chain/x5t not protected")
    cwt = prot.get(15)
    if not isinstance(cwt, dict) or not isinstance(cwt.get(1), str) or not isinstance(cwt.get(2), str):
        probs.append("CWT iss/sub")
    if unprot != {}:
        probs.append("unprotected header not empty")
    if payload is None:
        probs.append("payload detached")
    return "accept" if not probs else "reject: " + ", ".join(probs)


def check_native(raw, suite):
    _, prot, _, payload, _ = parts(raw)
    sig, pub, kid = prot[SIG], prot[PUB], prot[4]
    if hashlib.sha256(pub).digest() != kid:
        return "reject: kid"
    if suite == 1:
        env = encode([1, kid, payload, sig, pub])
        try:
            verifier.verify(env, {})
            return "accept (reference wallet)"
        except Exception as e:  # noqa: BLE001
            # Statements that must not carry pub still verify with a key store.
            try:
                verifier.verify(encode([1, kid, payload, sig]), {(1, kid): pub})
                return "accept (reference wallet)"
            except Exception:  # noqa: BLE001
                return f"reject: {e}"
    try:
        if suite == 2:
            r, s = int.from_bytes(sig[:32], "big"), int.from_bytes(sig[32:], "big")
            if s > N // 2:
                return "reject: high-S"
            from cryptography.hazmat.primitives.asymmetric.utils import encode_dss_signature
            ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), pub).verify(
                encode_dss_signature(r, s), DS + payload, ec.ECDSA(hashes.SHA256()))
        else:
            mldsa.MLDSA65PublicKey.from_public_bytes(pub).verify(sig, payload, CTX)
        return "accept (cryptography)"
    except InvalidSignature:
        return "reject: native signature"


results = []
for e in exports:
    q = inputs[e["id"]]
    raw, pub, suite = bytes.fromhex(e["cose"]), bytes.fromhex(e["pub"]), q["suite"]
    row = {"id": e["id"], "suite": suite, "alg": parts(raw)[1][1], "size": len(raw),
           "rfc9943": check_9943(raw), "native": check_native(raw, suite)}
    row["pycose"] = check_pycose(raw, suite, pub) if suite in (1, 2) else "unsupported: no ML-DSA"
    if suite == 8:
        row["mldsa"] = check_mldsa(raw, pub)
    results.append(row)


# ---- Mutations: COSE-level negatives -------------------------------------------------

def signer(q):
    sec = bytes.fromhex(q["secret"])
    if q["suite"] == 1:
        k = ed25519.Ed25519PrivateKey.from_private_bytes(sec)
        return lambda m: k.sign(m)
    if q["suite"] == 2:
        k = ec.derive_private_key(int.from_bytes(sec, "big"), ec.SECP256R1())

        def s2(m):
            r, s = decode_dss_signature(k.sign(m, ec.ECDSA(hashes.SHA256())))
            s = min(s, N - s)
            return r.to_bytes(32, "big") + s.to_bytes(32, "big")
        return s2
    k = mldsa.MLDSA65PrivateKey.from_seed_bytes(sec)
    return lambda m, ctx=b"": k.sign(m, ctx) if ctx else k.sign(m)


def build(prot, unprot, payload, sign):
    pb = cbor2.dumps(prot, canonical=True)
    sig = sign(cbor2.dumps(["Signature1", pb, b"", payload]))
    return cbor2.dumps(cbor2.CBORTag(18, [pb, unprot, payload, sig]))


mutations = []
picked = {}
for e in exports:
    key = e["id"].split("/", 1)[1]
    if e["id"].startswith("TV-1/") or (key not in picked and e["id"].startswith("TV-9/")):
        picked.setdefault(key, e)
for e in [x for x in exports if x["id"].split("/")[0] in ("TV-1", "TV-9")]:
    q = inputs[e["id"]]
    raw = bytes.fromhex(e["cose"])
    prot_b, prot, unprot, payload, sig = parts(raw)
    sign = signer(q)
    pub = e["pub"]
    base = e["id"]

    def add(name, data, why, generic):
        mutations.append({"id": f"{base}~{name}", "cose": data.hex(), "pub": pub, "suite": q["suite"],
                          "why": why, "generic_cose_expected": generic})

    flipped = bytearray(payload)
    flipped[-1] ^= 1
    add("payload-flip", cbor2.dumps(cbor2.CBORTag(18, [prot_b, unprot, bytes(flipped), sig])),
        "payload altered after signing", "reject")
    p2 = dict(prot)
    kid = p2.pop(4)
    add("kid-unprotected", build(p2, {4: kid}, payload, sign),
        "kid moved to the unprotected header (re-signed)", "accept")
    p3 = dict(prot)
    p3.pop(15)
    add("no-cwt", build(p3, {}, payload, sign), "CWT claims removed (re-signed)", "accept")
    p4 = dict(prot)
    bad = bytearray(p4[SIG])
    bad[0] ^= 1
    p4[SIG] = bytes(bad)
    add("native-sig-broken", build(p4, {}, payload, sign),
        "native signature corrupted, COSE signature valid", "accept")
    p5 = dict(prot)
    p5[15] = {1: p5[15][1], 2: "ksa:key:" + "00" * 32}
    add("sub-mismatch", build(p5, {}, payload, sign), "sub not derived from the target (re-signed)", "accept")
    p6 = dict(prot)
    p6[16] = "application/cose"
    add("typ-wrong", build(p6, {}, payload, sign), "typ is not the profile's (re-signed)", "accept")
    if q["suite"] == 2 and prot[1] == -7:
        r, s = sig[:32], int.from_bytes(sig[32:], "big")
        add("high-s", cbor2.dumps(cbor2.CBORTag(18, [prot_b, unprot, payload, r + (N - s).to_bytes(32, "big")])),
            "COSE signature with high S (valid ECDSA, not valid KSA)", "accept")
    if q["suite"] == 1 and prot[1] == -8:
        p7 = dict(prot)
        p7[1] = -7
        add("alg-mismatch", build(p7, {}, payload, sign), "alg ES256 on a suite-1 key (re-signed)", "reject")
    if q["suite"] == 8:
        pb = prot_b
        tbs = cbor2.dumps(["Signature1", pb, b"", payload])
        k = mldsa.MLDSA65PrivateKey.from_seed_bytes(bytes.fromhex(q["secret"]))
        add("mldsa-ksa-ctx", cbor2.dumps(cbor2.CBORTag(18, [pb, unprot, payload, k.sign(tbs, CTX)])),
            "COSE signature made with ctx KSA-STMT-SIG-v1 (suite 8 as specified)", "reject")
        add("mldsa-native-as-cose", cbor2.dumps(cbor2.CBORTag(18, [pb, unprot, payload, prot[SIG]])),
            "the native suite-8 signature placed as the COSE signature", "reject")

mut_results = []
for m in mutations:
    raw, pub = bytes.fromhex(m["cose"]), bytes.fromhex(m["pub"])
    row = {"id": m["id"], "why": m["why"], "generic_cose_expected": m["generic_cose_expected"],
           "rfc9943": check_9943(raw)}
    if m["suite"] in (1, 2):
        row["pycose"] = check_pycose(raw, m["suite"], pub)
    else:
        row["mldsa"] = check_mldsa(raw, pub)
    mut_results.append(row)

json.dump({"exports": results, "mutations": mutations, "mutation_results": mut_results},
          open(out_path, "w"), indent=1)

import collections  # noqa: E402
c = collections.Counter()
for r in results:
    sub = r["id"].split("/", 1)[1]
    for k in ("pycose", "mldsa", "rfc9943", "native"):
        if k in r:
            c[(sub, k, r[k].split(":")[0].split(" (")[0])] += 1
for k in sorted(c):
    print(k, c[k])
for r in mut_results:
    print(r["id"], "| expected generic:", r["generic_cose_expected"], "|", {k: v[:50] for k, v in r.items() if k in ("pycose", "mldsa", "rfc9943")})
