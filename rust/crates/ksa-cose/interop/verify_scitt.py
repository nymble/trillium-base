# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""SCITT checks of ksa-cose exports, in an environment with capsule-anchor installed.

Usage: verify_scitt.py <inputs.json> <exports.json> <out.json> [<rust-bin>]

1. scitt-cose (PyPI): parse_signed_statement(msg, public_key_pem=...), the RFC 9943
   Signed Statement parser and verifier, on every export.
2. capsule-anchor, an RFC 9943 Transparency Service, run in process (FastAPI test
   client, in-memory log, ephemeral key; nothing leaves the box): register a sample
   of exports at POST /transparency/register-statement, then verify each COSE Receipt
   (RFC 9942, vds RFC9162_SHA256) with scitt_cose.verify_receipt against the service
   key from GET /anchor/authority-pubkey, and attach it to make a Transparent
   Statement, which the Rust verifier must still accept (unprotected label 394 only).
"""

import base64
import collections
import json
import os
import subprocess
import sys

os.environ.setdefault("CAPSULE_ANCHOR_INSECURE_EPHEMERAL_KEY", "1")
os.environ.setdefault("CAPSULE_ANCHOR_INSECURE_IN_MEMORY", "1")
os.environ.setdefault("CAPSULE_ANCHOR_PUBLIC_HOST", "ts.localhost.test")
os.environ.setdefault("CAPSULE_ANCHOR_STH_REFRESH_INTERVAL", "86400")
os.environ.pop("CAPSULE_ANCHOR_DATABASE_URL", None)

import scitt_cose  # noqa: E402
from cryptography.hazmat.primitives.asymmetric import ec, ed25519, mldsa  # noqa: E402
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

from capsule_anchor.app import create_app  # noqa: E402

inputs_path, exports_path, out_path = sys.argv[1:4]
rust_bin = sys.argv[4] if len(sys.argv) > 4 else None
inputs = {q["id"]: q for q in json.load(open(inputs_path))["requests"]}
exports = [e for e in json.load(open(exports_path)) if e["ok"]]


def pem(suite, pub):
    if suite == 1:
        k = ed25519.Ed25519PublicKey.from_public_bytes(pub)
    elif suite == 2:
        k = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), pub)
    else:
        k = mldsa.MLDSA65PublicKey.from_public_bytes(pub)
    return k.public_bytes(Encoding.PEM, PublicFormat.SubjectPublicKeyInfo)


rows = []
for e in exports:
    suite = inputs[e["id"]]["suite"]
    raw, pub = bytes.fromhex(e["cose"]), bytes.fromhex(e["pub"])
    p = scitt_cose.parse_signed_statement(raw, public_key_pem=pem(suite, pub))
    v = p.get("signature_verified")
    rows.append({"id": e["id"], "scitt_cose": "accept" if v is True else f"reject: {p.get('error') or p.get('reason') or v}",
                 "issuer": p.get("issuer"), "subject": p.get("subject")})

client = TestClient(create_app())
key = client.get("/anchor/authority-pubkey").json()
log_pem = ed25519.Ed25519PublicKey.from_public_bytes(bytes.fromhex(key["pubkey_hex"])).public_bytes(
    Encoding.PEM, PublicFormat.SubjectPublicKeyInfo)

sample = [e for e in exports if e["id"].split("/")[0] in {f"TV-{i}" for i in range(1, 11)}]
reg_rows, transparent = [], []
for e in sample:
    raw = bytes.fromhex(e["cose"])
    resp = client.post("/transparency/register-statement",
                       json={"signed_statement_b64": base64.b64encode(raw).decode()})
    row = {"id": e["id"], "http": resp.status_code}
    if resp.status_code == 200:
        reg = resp.json()
        receipt = base64.b64decode(reg["receipt_b64"])
        rr = scitt_cose.verify_receipt(receipt, leaf_entry_hex=reg["entry_hash"], log_public_key_pem=log_pem)
        row.update({"entry_hash_scheme": reg["entry_hash_scheme"], "leaf_index": reg["leaf_index"],
                    "service_subject": reg.get("subject"), "receipt_ok": bool(getattr(rr, "ok", False))})
        ts = scitt_cose.attach_receipts(raw, [receipt])
        transparent.append({"id": e["id"] + "+receipt", "cose": ts.hex()})
    else:
        row["error"] = resp.text[:200]
    reg_rows.append(row)

# scitt-cose on the COSE-level negatives written by verify_python.py, if present.
mut_rows = []
if os.path.exists("py-results.json"):
    for m in json.load(open("py-results.json"))["mutations"]:
        p = scitt_cose.parse_signed_statement(bytes.fromhex(m["cose"]),
                                              public_key_pem=pem(m["suite"], bytes.fromhex(m["pub"])))
        mut_rows.append({"id": m["id"], "scitt_cose": "accept" if p.get("signature_verified") is True else "reject"})
    json.dump(mut_rows, open("scitt-mutations.json", "w"))

rust_ts = None
if rust_bin:
    rust_ts = json.loads(subprocess.run([rust_bin, "verify"], input=json.dumps(transparent),
                                        capture_output=True, text=True).stdout)

json.dump({"scitt_cose": rows, "capsule_anchor": reg_rows, "transparent_rust": rust_ts,
           "service_key_id": key.get("key_id")}, open(out_path, "w"), indent=1)

c = collections.Counter((r["id"].split("/", 1)[1], r["scitt_cose"][:70]) for r in rows)
for k in sorted(c):
    print("scitt-cose", k, c[k])
c = collections.Counter((r["id"].split("/", 1)[1], r["http"], r.get("receipt_ok"), r.get("entry_hash_scheme"),
                         (r.get("service_subject") or "")[:8]) for r in reg_rows)
for k in sorted(c):
    print("capsule-anchor", k, c[k])
if rust_ts:
    print("rust on transparent statements:", collections.Counter((r["ok"], r.get("receipts")) for r in rust_ts))
