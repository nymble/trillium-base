#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# On a machine with the GitHub CLI (signed in to an account that can read nymble/trillium):
# download the latest successful CI firmware build of main, check its SHA256SUMS, and copy
# it to a Trillium Base, where `trillium-base firmware fetch --file` checks and stores it.
# Nothing is flashed. Flashing is a separate, confirmed step on the Base (Firmware page, or
# `trillium-base firmware flash latest --yes`).
#   sh scripts/fetch-firmware.sh [lab@host.local]
set -eu
HOST=${1:-${TBASE_HOST:-lab@pilab.local}}
REPO=nymble/trillium
ARTIFACT=xiao-sense-fw-unvalidated-on-hardware
FILE=xiao-sense-fw.uf2
command -v gh >/dev/null || { echo "needs the GitHub CLI (gh)" >&2; exit 1; }
set -- $(gh run list -R "$REPO" --branch main --workflow CI --status success --limit 1 --json databaseId,headSha --jq '.[0] | "\(.databaseId) \(.headSha)"')
RUN=$1 SHA=$2
VER=$(gh api -H 'Accept: application/vnd.github.raw' "repos/$REPO/contents/Cargo.toml?ref=$SHA" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
[ -n "$VER" ] || { echo "no version in Cargo.toml at $SHA" >&2; exit 1; }
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
gh run download "$RUN" -R "$REPO" -n "$ARTIFACT" -D "$TMP"
(cd "$TMP" && grep " $FILE\$" SHA256SUMS | shasum -a 256 -c - 2>/dev/null || grep " $FILE\$" SHA256SUMS | sha256sum -c -)
REMOTE=/tmp/tbase-fw-import-$$.uf2
ssh "$HOST" "cat > $REMOTE" < "$TMP/$FILE"
ssh "$HOST" "~/.local/bin/tbasectl firmware fetch --file $REMOTE --version $VER --commit $SHA; rc=\$?; rm -f $REMOTE; exit \$rc"
echo "CI run $RUN, commit $(echo "$SHA" | cut -c1-7), version $VER copied to $HOST (not flashed)."
