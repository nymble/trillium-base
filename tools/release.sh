#!/usr/bin/env bash
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#
# Build, describe and sign a Trillium Base application release (docs/updates.md).
#
#   tools/release.sh --key SECRET.key [--version V] [--channel stable|beta]
#                    [--artifacts DIR | --build-host USER@HOST] [--out DIR]
#                    [--local | --publish draft|prerelease|release] [--notes FILE]
#
#   --artifacts DIR    use prebuilt aarch64 tbased, tbasectl, tbase-fw from DIR
#   --build-host H     build on an aarch64 Linux host over ssh (CPUs 0-2, nice), copy back
#                      (default when not on aarch64 Linux and no --artifacts)
#   --version V        default: the workspace version in rust/Cargo.toml; the binaries are
#                      built with TBASE_VERSION=V so they report the manifest's version
#   --channel C        default: beta for a pre-release version (has a "-"), else stable
#   --key FILE         minisign secret key (or TBASE_SIGNING_KEY). Never commit it.
#   --local            only write OUT (manifest.json, manifest.json.minisig, files) for
#                      testing with `trillium-base update apply --source URL --allow-http`
#   --notes FILE       user-facing release notes (Markdown) for the GitHub release; the
#                      first paragraph also goes into the manifest's "notes"
#   --publish MODE     create a GitHub release with gh: draft, prerelease or release.
#                      Needs a clean tree at a pushed commit and the owner's approval.
#
# The signature is checked against keys/update-signing.pub (the key the units trust)
# before anything is written to OUT, so a release signed with the wrong key never leaves
# this machine.
set -euo pipefail

REPO=$(cd "$(dirname "$0")/.." && pwd)
VERSION="" CHANNEL="" ARTIFACTS="" BUILD_HOST="" OUT="" PUBLISH="" LOCAL=0 NOTES=""
KEY=${TBASE_SIGNING_KEY:-}
die() { echo "release: $*" >&2; exit 1; }
while [ $# -gt 0 ]; do
  case "$1" in
    --version) VERSION=$2; shift 2 ;;
    --channel) CHANNEL=$2; shift 2 ;;
    --artifacts) ARTIFACTS=$2; shift 2 ;;
    --build-host) BUILD_HOST=$2; shift 2 ;;
    --out) OUT=$2; shift 2 ;;
    --key) KEY=$2; shift 2 ;;
    --local) LOCAL=1; shift ;;
    --publish) PUBLISH=$2; shift 2 ;;
    --notes) NOTES=$2; shift 2 ;;
    *) sed -n '5,26p' "$0" >&2; exit 2 ;;
  esac
done
command -v minisign >/dev/null || die "minisign is not installed"
[ -n "$KEY" ] && [ -f "$KEY" ] || die "no signing key (--key or TBASE_SIGNING_KEY)"
[ "$LOCAL" = 1 ] || [ -n "$PUBLISH" ] || die "choose --local or --publish draft|prerelease|release"
[ "$LOCAL" = 0 ] || [ -z "$PUBLISH" ] || die "--local and --publish are exclusive"
[ -z "$NOTES" ] || [ -f "$NOTES" ] || die "notes file not found: $NOTES"
case "$PUBLISH" in ""|draft|prerelease|release) ;; *) die "--publish draft|prerelease|release" ;; esac

[ -n "$VERSION" ] || VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$REPO/rust/Cargo.toml" | head -1)
case "$VERSION" in *-*) def=beta ;; *) def=stable ;; esac
CHANNEL=${CHANNEL:-$def}
case "$CHANNEL" in stable|beta) ;; *) die "--channel stable|beta" ;; esac
COMMIT=$(git -C "$REPO" rev-parse --short HEAD)
DIRTY=$(git -C "$REPO" diff --quiet HEAD -- 2>/dev/null || echo "-dirty")
MIN_IMAGE=$(cat "$REPO/image/VERSION")
OUT=${OUT:-$REPO/rust/target/release-out/$VERSION}
mkdir -p "$OUT"
STAGE=$(mktemp -d); trap 'rm -rf "$STAGE"' EXIT
FILES="tbased tbasectl tbase-fw"
echo "== Trillium Base $VERSION ($CHANNEL) at $COMMIT$DIRTY"

# 1. artifacts
build_cmd="cd rust && PATH=\$HOME/.cargo/bin:\$PATH TBASE_VERSION='$VERSION' TBASE_COMMIT='$COMMIT$DIRTY' CARGO_TARGET_DIR=\$HOME/.cache/trillium-base/target taskset -c 0-2 nice cargo build --release --locked -p tbased -p tbase-firmware"
if [ -n "$ARTIFACTS" ]; then
  for f in $FILES; do cp "$ARTIFACTS/$f" "$STAGE/$f"; done
elif [ -z "$BUILD_HOST" ] && [ "$(uname -s)-$(uname -m)" = "Linux-aarch64" ]; then
  (cd "$REPO" && eval "$build_cmd")
  for f in $FILES; do cp "$HOME/.cache/trillium-base/target/release/$f" "$STAGE/$f"; done
else
  [ -n "$BUILD_HOST" ] || die "not on aarch64 Linux: give --build-host USER@HOST or --artifacts DIR"
  SRC=src/trillium-base-release
  echo "-- building on $BUILD_HOST:~/$SRC"
  (cd "$REPO" && git ls-files -z --cached --others --exclude-standard) \
    | rsync -a --delete --from0 --files-from=- "$REPO/" "$BUILD_HOST:$SRC/"
  ssh "$BUILD_HOST" "cd $SRC && $build_cmd"
  for f in $FILES; do scp -q "$BUILD_HOST:.cache/trillium-base/target/release/$f" "$STAGE/$f"; done
fi
for f in $FILES; do
  file "$STAGE/$f" | grep -q 'ARM aarch64' || die "$f is not an aarch64 binary"
done

# 2. manifest
python3 - "$STAGE" "$VERSION" "$CHANNEL" "$COMMIT$DIRTY" "$MIN_IMAGE" "$NOTES" $FILES <<'PY'
import hashlib, json, os, sys, datetime
stage, version, channel, commit, min_image, notes_file, *files = sys.argv[1:]
summary = f"Trillium Base {version}"
if notes_file:
    paras = [p.strip() for p in open(notes_file).read().split("\n\n")]
    paras = [p for p in paras if p and not p.startswith("#")]
    if paras:
        summary = " ".join(paras[0].split())[:400]
entries = []
for f in files:
    b = open(os.path.join(stage, f), "rb").read()
    entries.append({"name": f, "install": f, "sha256": hashlib.sha256(b).hexdigest(), "size": len(b)})
m = {
    "schema": 1, "product": "trillium-base", "version": version, "channel": channel,
    "commit": commit,
    "released": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "min_image": min_image, "arch": "aarch64-linux",
    "notes": summary,
    "files": entries,
}
open(os.path.join(stage, "manifest.json"), "w").write(json.dumps(m, indent=2) + "\n")
PY

# 3. sign, then verify with the key the units trust
minisign -S -s "$KEY" -m "$STAGE/manifest.json" -t "trillium-base $VERSION $CHANNEL $COMMIT$DIRTY" >/dev/null
minisign -V -q -p "$REPO/keys/update-signing.pub" -m "$STAGE/manifest.json" \
  || die "signature does not verify with keys/update-signing.pub (wrong key?)"
cp "$STAGE"/manifest.json "$STAGE"/manifest.json.minisig "$OUT/"
for f in $FILES; do cp "$STAGE/$f" "$OUT/$f"; done
echo "-- wrote $OUT"
ls -l "$OUT"

[ "$LOCAL" = 1 ] && { echo "local release only (nothing published)"; exit 0; }

# 4. publish (owner approval required; never run by automation)
[ -z "$DIRTY" ] || die "tree is dirty; commit first"
git -C "$REPO" fetch -q origin
git -C "$REPO" merge-base --is-ancestor HEAD origin/main || die "HEAD is not on origin/main; push first"
TAG=v$VERSION
args=(release create "$TAG" --repo nymble/trillium-base --target "$(git -C "$REPO" rev-parse HEAD)" --title "Trillium Base $VERSION" --notes "Trillium Base $VERSION ($CHANNEL). Signed manifest; see docs/updates.md.")
[ -z "$NOTES" ] || args=("${args[@]:0:${#args[@]}-2}" --notes-file "$NOTES")
case "$PUBLISH" in draft) args+=(--draft) ;; prerelease) args+=(--prerelease) ;; esac
[ "$CHANNEL" = beta ] && [ "$PUBLISH" = draft ] && args+=(--prerelease)
[ "$CHANNEL" = beta ] && [ "$PUBLISH" = release ] && die "a beta release must be --publish prerelease (or draft)"
gh "${args[@]}" "$OUT/manifest.json" "$OUT/manifest.json.minisig" $(for f in $FILES; do echo "$OUT/$f"; done)
