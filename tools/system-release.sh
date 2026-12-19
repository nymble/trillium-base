#!/usr/bin/env bash
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#
# Describe and sign a system release for A/B updates (docs/system-updates.md).
#
#   tools/system-release.sh --key SECRET.key --image trillium-base-V.img.xz [--channel C]
#                           [--notes TEXT] [--out DIR]
#
# Writes system-manifest.json and system-manifest.json.minisig next to a copy of the image in
# OUT (default: the image's folder). The image is the SD card image from image/build.sh; its
# version comes from its file name. The signature is checked against keys/update-signing.pub
# before the script ends. Publishes nothing; copy OUT to a unit and run
# `sudo tbase-privd system-update-stage OUT` there, or attach it to a release (owner's approval).
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
KEY=${TBASE_SIGNING_KEY:-}
IMAGE=""
CHANNEL=""
NOTES=""
OUT=""
die() { echo "system-release.sh: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
    case "$1" in
        --key) KEY=$2; shift 2 ;;
        --image) IMAGE=$2; shift 2 ;;
        --channel) CHANNEL=$2; shift 2 ;;
        --notes) NOTES=$2; shift 2 ;;
        --out) OUT=$2; shift 2 ;;
        *) die "unknown option $1" ;;
    esac
done
[ -n "$KEY" ] && [ -f "$KEY" ] || die "--key SECRET.key is required"
[ -f "$IMAGE" ] || die "--image FILE.img.xz is required"
command -v minisign >/dev/null || die "minisign is not installed"
NAME=$(basename "$IMAGE")
case "$NAME" in trillium-base-*.img.xz) ;; *) die "image name must be trillium-base-VERSION.img.xz" ;; esac
VERSION=${NAME#trillium-base-}; VERSION=${VERSION%.img.xz}
[ -n "$CHANNEL" ] || { case "$VERSION" in *-*) CHANNEL=beta ;; *) CHANNEL=stable ;; esac; }
OUT=${OUT:-$(dirname "$IMAGE")}
mkdir -p "$OUT"
[ "$(cd "$(dirname "$IMAGE")" && pwd)/$NAME" = "$(cd "$OUT" && pwd)/$NAME" ] || cp "$IMAGE" "$OUT/$NAME"
if command -v sha256sum >/dev/null; then SUM=$(sha256sum "$OUT/$NAME" | cut -d' ' -f1); else SUM=$(shasum -a 256 "$OUT/$NAME" | cut -d' ' -f1); fi
SIZE=$(wc -c < "$OUT/$NAME" | tr -d ' ')
COMMIT=$(git -C "$REPO" rev-parse --short=12 HEAD)
python3 - "$OUT/system-manifest.json" <<PY
import json, sys
json.dump({
    "schema": 1,
    "product": "trillium-base-system",
    "version": "$VERSION",
    "channel": "$CHANNEL",
    "commit": "$COMMIT",
    "released": __import__("datetime").datetime.now(__import__("datetime").timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "arch": "aarch64-linux",
    "notes": """$NOTES""",
    "image": {"name": "$NAME", "sha256": "$SUM", "size": $SIZE},
}, open(sys.argv[1], "w"), indent=2)
PY
minisign -S -s "$KEY" -m "$OUT/system-manifest.json" -t "trillium-base-system $VERSION $CHANNEL $COMMIT" >/dev/null
minisign -V -q -p "$REPO/keys/update-signing.pub" -m "$OUT/system-manifest.json" \
    || die "the signature does not verify with keys/update-signing.pub"
echo "== $OUT: system-manifest.json (+ .minisig), $NAME ($SUM)"
