# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: Apache-2.0 OR MIT
"""Summarise the interop result files in a work directory as Markdown tables."""

import collections
import json
import sys

w = sys.argv[1]
J = lambda n: json.load(open(f"{w}/{n}"))  # noqa: E731
inputs = {q["id"]: q for q in J("inputs.json")["requests"]}
exports = J("exports.json")
py = J("py-results.json")
rust = J("rust-results.json")
go = {r["id"]: r["result"] for r in J("go-results.json")}
ts = J("scitt-results.json")
sc = {r["id"]: r["scitt_cose"] for r in ts["scitt_cose"]}

LAB = {"s1": "Suite 1 Ed25519, alg -8 (EdDSA)", "s1/fs": "Suite 1 Ed25519, alg -19 (Ed25519)",
       "s2": "Suite 2 P-256, alg -7 (ES256)", "s2/fs": "Suite 2 P-256, alg -9 (ESP256)",
       "s8": "Suite 8 ML-DSA-65, alg -49"}


def word(s):
    s = s or "-"
    return "accept" if s.startswith("accept") else ("unsupported" if s.startswith("unsupported") else ("reject" if s != "-" else "-"))


def tally(vals):
    c = collections.Counter(vals)
    return ", ".join(f"{k} {v}" for k, v in sorted(c.items()))


print("### Exports from the 69 positive vectors\n")
print("| Variant | Exported | ksa-cose (Rust, coset) | pycose 1.1.0 | go-cose 1.3.0 | cryptography ML-DSA | scitt-cose 0.6.0 | RFC 9943 structure | Native rebuilt |")
print("|---|---|---|---|---|---|---|---|---|")
rr = {r["id"]: r for r in rust["exports"]}
pyx = {r["id"]: r for r in py["exports"]}
for var in LAB:
    ids = [i for i in inputs if inputs[i]["expect"] == "accept" and i.split("/", 1)[1] == var]
    ok = [e for e in exports if e["id"] in ids and e["ok"]]
    print(f"| {LAB[var]} | {len(ok)}/{len(ids)} | "
          f"{tally('accept' if rr[i]['ok'] else 'reject' for i in ids)} | "
          f"{tally(word(pyx[i]['pycose']) for i in ids)} | "
          f"{tally(word(go[i]) for i in ids)} | "
          f"{tally(word(pyx[i].get('mldsa')) for i in ids)} | "
          f"{tally(word(sc[i]) for i in ids)} | "
          f"{tally(word(pyx[i]['rfc9943']) for i in ids)} | "
          f"{tally(word(pyx[i]['native']) for i in ids)} |")

print("\n### Negative vectors (exporter must refuse)\n")
print("| Vector | Vector says | Reference wallet | ksa-cose exporter |")
print("|---|---|---|---|")
for e in exports:
    q = inputs[e["id"]]
    if q["expect"] == "reject":
        got = "exported (WRONG)" if e["ok"] else f"refused at {e['step']}: {e['detail']}"
        print(f"| {e['id']} | {q['step']} | {q['reference']} | {got} |")

print("\n### COSE-level negatives (mutations of TV-1 and TV-9 exports)\n")
print("| Mutation | Generic COSE expected | ksa-cose (Rust) | pycose | go-cose | cryptography ML-DSA | scitt-cose | RFC 9943 structure |")
print("|---|---|---|---|---|---|---|---|")
scm = {}
try:
    scm = {r["id"]: r["scitt_cose"] for r in J("scitt-mutations.json")}
except FileNotFoundError:
    pass
rm = {r["id"]: r for r in rust["mutations"]}
pm = {r["id"]: r for r in py["mutation_results"]}
groups = collections.defaultdict(list)
for m in py["mutations"]:
    groups[m["id"].split("~")[1]].append(m)
for name, ms in groups.items():
    ids = [m["id"] for m in ms]
    print(f"| {name}: {ms[0]['why']} | {ms[0]['generic_cose_expected']} | "
          f"{tally(('accept' if rm[i]['ok'] else 'reject ' + rm[i]['step']) for i in ids)} | "
          f"{tally(word(pm[i].get('pycose')) for i in ids)} | {tally(word(go.get(i)) for i in ids)} | "
          f"{tally(word(pm[i].get('mldsa')) for i in ids)} | {tally(word(scm.get(i)) for i in ids)} | "
          f"{tally(word(pm[i]['rfc9943']) for i in ids)} |")

print("\n### SCITT registration (capsule-anchor, in process)\n")
print("| Variant | Registered (HTTP 200) | Receipt verified (scitt-cose verify_receipt) | Entry hash scheme | Rust accepts the Transparent Statement |")
print("|---|---|---|---|---|")
tr = {r["id"].replace("+receipt", ""): r for r in (ts.get("transparent_rust") or [])}
for var in LAB:
    rows = [r for r in ts["capsule_anchor"] if r["id"].split("/", 1)[1] == var]
    print(f"| {LAB[var]} | {sum(r['http'] == 200 for r in rows)}/{len(rows)} | "
          f"{sum(bool(r.get('receipt_ok')) for r in rows)}/{len(rows)} | "
          f"{tally(r.get('entry_hash_scheme') for r in rows)} | "
          f"{sum(tr.get(r['id'], {}).get('ok', False) for r in rows)}/{len(rows)} |")
