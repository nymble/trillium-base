# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Build export requests from the mofn KSA vectors.

Usage: gen_inputs.py <mofn checkout> <out.json>

- Suite 1: every positive vector (TV-*) as published, checked first with the
  reference verifier (prototype/wallet/engine/verifier.py, V1 to V9).
- Suite 2 and suite 8: no published vectors exist, so each positive vector is
  re-keyed: every Ed25519 kid is replaced by the kid of a deterministic P-256 or
  ML-DSA-65 test key, the suite code is changed, a published key is replaced, and
  the TBS is signed natively here with the Python cryptography package (an
  implementation independent of the Rust exporter). The re-keyed statement is
  checked against the reference schema (V7). Statement-digest targets still
  name the suite-1 statements; that is irrelevant to single-statement checks.
- Negative vectors (N-*): passed to the exporter as they are; it must refuse them.
"""

import hashlib
import json
import sys

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec, mldsa
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

mofn, out_path = sys.argv[1], sys.argv[2]
sys.path.insert(0, f"{mofn}/prototype/wallet")
from engine import schema, verifier  # noqa: E402
from engine.encoding.ksa_cbor import decode, encode  # noqa: E402
from engine.errors import Invalid, Unverifiable  # noqa: E402

DS = b"KSA-STMT-SIG-v1\x00"
CTX = b"KSA-STMT-SIG-v1"
N = 0xFFFFFFFF00000000FFFFFFFFFFFFFFFFBCE6FAADA7179E84F3B9CAC2FC632551

V = json.load(open(f"{mofn}/spec/vectors/ksa-core/vectors.json"))
keys = V["keys"]
ed_by_kid = {bytes.fromhex(k["kid"]): name for name, k in keys.items()}
keystore = {(1, bytes.fromhex(k["kid"])): bytes.fromhex(k["pub"]) for k in keys.values()}


def p256_secret(name):
    return hashlib.sha256(b"ksa-cose spike p256/" + name.encode()).digest()


def mldsa_seed(name):
    return hashlib.sha256(b"ksa-cose spike mldsa65/" + name.encode()).digest()


def p256_pub(secret):
    k = ec.derive_private_key(int.from_bytes(secret, "big"), ec.SECP256R1())
    return k, k.public_key().public_bytes(Encoding.X962, PublicFormat.CompressedPoint)


def p256_sign(k, msg):
    r, s = decode_dss_signature(k.sign(msg, ec.ECDSA(hashes.SHA256())))
    if s > N // 2:
        s = N - s  # low-S (D3)
    return r.to_bytes(32, "big") + s.to_bytes(32, "big")


new_keys = {2: {}, 8: {}}
for name in keys:
    k, pub = p256_pub(p256_secret(name))
    new_keys[2][name] = (p256_secret(name), pub, k)
    mk = mldsa.MLDSA65PrivateKey.from_seed_bytes(mldsa_seed(name))
    new_keys[8][name] = (mldsa_seed(name), mk.public_key().public_bytes_raw(), mk)


def rekey(value, suite):
    kid_map = {old: hashlib.sha256(new_keys[suite][n][1]).digest() for old, n in ed_by_kid.items()}

    def walk(v):
        if isinstance(v, bytes):
            return kid_map.get(v, v)
        if isinstance(v, list):
            return [walk(x) for x in v]
        if isinstance(v, dict):
            return {k: walk(x) for k, x in v.items()}
        return v

    s = walk(value)
    s[2] = suite
    return s


requests, notes = [], {"suite1_reference_accept": 0, "rekeyed_schema_ok": 0}
for vid, tv in V["positive"].items():
    env = bytes.fromhex(tv["envelope"])
    verifier.verify(env, keystore)  # raises if the reference verifier disagrees
    notes["suite1_reference_accept"] += 1
    signer = tv["signer"]
    requests.append({"id": f"{vid}/s1", "suite": 1, "secret": keys[signer]["seed"],
                     "envelope": tv["envelope"], "profile": "interop", "expect": "accept"})
    requests.append({"id": f"{vid}/s1/fs", "suite": 1, "secret": keys[signer]["seed"],
                     "envelope": tv["envelope"], "profile": "fully-specified", "expect": "accept"})
    st = decode(bytes.fromhex(tv["tbs"]))
    for suite in (2, 8):
        secret, pub, k = new_keys[suite][signer]
        s = rekey(st, suite)
        body = s.get(6, {})
        carries_key = s[1] == 1 or (s[1] == 2 and 1 in body)
        if carries_key:
            body[1] = {1: suite, 2: pub}
        schema.STATEMENT.check(s)  # V7 on the re-keyed statement
        notes["rekeyed_schema_ok"] += 1
        tbs = encode(s)
        sig = p256_sign(k, DS + tbs) if suite == 2 else k.sign(tbs, CTX)
        kid = hashlib.sha256(pub).digest()
        arr = [suite, kid, tbs, sig] + ([pub] if carries_key else [])
        requests.append({"id": f"{vid}/s{suite}", "suite": suite, "secret": secret.hex(),
                         "envelope": encode(arr).hex(), "profile": "interop", "expect": "accept"})
        if suite == 2:
            requests.append({"id": f"{vid}/s2/fs", "suite": 2, "secret": secret.hex(),
                             "envelope": encode(arr).hex(), "profile": "fully-specified",
                             "expect": "accept"})

for nid, nv in V["negative"].items():
    env = bytes.fromhex(nv["envelope"])
    try:
        verifier.verify(env, keystore)
        ref = "accept"
    except (Invalid, Unverifiable) as e:
        ref = f"reject {getattr(e, 'step', '')}"
    # The speaker's seed, or Alice's when the speaker is not a vector key (N-4).
    says = decode(env)[1]
    name = ed_by_kid.get(says, "alice")
    requests.append({"id": nid, "suite": 1, "secret": keys[name]["seed"], "envelope": nv["envelope"],
                     "profile": "interop", "expect": "reject", "reference": ref,
                     "step": nv["step"], "why": nv["why"]})

json.dump({"requests": requests, "notes": notes,
           "keys": {str(su): {n: v[1].hex() for n, v in d.items()} for su, d in new_keys.items()}},
          open(out_path, "w"), indent=1)
print(json.dumps(notes), len(requests), "requests")
