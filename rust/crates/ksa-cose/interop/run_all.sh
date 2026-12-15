#!/usr/bin/env bash
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
# Reproduce the ksa-cose interop results. Everything runs locally; nothing is sent.
#
#   run_all.sh <mofn checkout> <work dir>
#
# Needs: python3, go, and cargo. Creates two virtual environments in <work dir>:
#   venv-cose  pycose 1.1.0, cbor2 < 6 (pycose 1.1.0 cannot decode cbor2 6 arrays),
#              cryptography, PyYAML (for the mofn reference wallet)
#   venv-ts    capsule-anchor (cloned into <work dir>), which brings scitt-cose
set -euo pipefail
MOFN=$(cd "$1" && pwd)
WORK=$(mkdir -p "$2" && cd "$2" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
RUST=$(cd "$HERE/../../.." && pwd)

cargo build --release -p ksa-cose --manifest-path "$RUST/Cargo.toml"
BIN="$RUST/target/release/ksa-cose"

if [ ! -d "$WORK/venv-cose" ]; then
  python3 -m venv "$WORK/venv-cose"
  "$WORK/venv-cose/bin/pip" install -q pycose==1.1.0 "cbor2<6" cryptography pyyaml pynacl
  "$WORK/venv-cose/bin/pip" install -q -r "$MOFN/prototype/wallet/requirements.txt"
fi
if [ ! -d "$WORK/venv-ts" ]; then
  [ -d "$WORK/capsule-anchor" ] || git clone -q https://github.com/action-state-group/capsule-anchor.git "$WORK/capsule-anchor"
  python3 -m venv "$WORK/venv-ts"
  "$WORK/venv-ts/bin/pip" install -q -e "$WORK/capsule-anchor"
fi
(cd "$HERE/go-verify" && go build -o "$WORK/goverify" .)

cd "$WORK"
"$WORK/venv-cose/bin/python" "$HERE/gen_inputs.py" "$MOFN" inputs.json
"$WORK/venv-cose/bin/python" - "$BIN" <<'PY'
import json, subprocess, sys
d = json.load(open("inputs.json"))
out = subprocess.run([sys.argv[1], "export"], input=json.dumps(d["requests"]), capture_output=True, text=True, check=True).stdout
open("exports.json", "w").write(out)
PY
"$WORK/venv-cose/bin/python" "$HERE/verify_python.py" "$MOFN" inputs.json exports.json py-results.json > /dev/null
"$WORK/venv-cose/bin/python" - "$BIN" <<'PY'
import json, subprocess, sys
bin_ = sys.argv[1]
inp = {q["id"]: q for q in json.load(open("inputs.json"))["requests"]}
ex = [e for e in json.load(open("exports.json")) if e["ok"]]
muts = json.load(open("py-results.json"))["mutations"]
run = lambda cmd, items: json.loads(subprocess.run(cmd, input=json.dumps(items), capture_output=True, text=True, check=True).stdout)
rust = {"exports": run([bin_, "verify"], [{"id": e["id"], "cose": e["cose"]} for e in ex]),
        "mutations": run([bin_, "verify"], [{"id": m["id"], "cose": m["cose"]} for m in muts])}
json.dump(rust, open("rust-results.json", "w"))
items = [{"id": e["id"], "cose": e["cose"], "pub": e["pub"], "suite": inp[e["id"]]["suite"]} for e in ex]
items += [{"id": m["id"], "cose": m["cose"], "pub": m["pub"], "suite": m["suite"]} for m in muts]
json.dump(run(["./goverify"], items), open("go-results.json", "w"))
PY
"$WORK/venv-ts/bin/python" "$HERE/verify_scitt.py" inputs.json exports.json scitt-results.json "$BIN" > /dev/null 2>&1
"$WORK/venv-cose/bin/python" "$HERE/summarize.py" . > results.md
cat results.md
