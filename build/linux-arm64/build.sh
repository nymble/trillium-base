#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#
# Run cargo inside the pinned linux/arm64 image (Docker on the Mac, Colima or similar).
# Never build on the unit's SD card: this is the only supported build path.
#   build.sh test      cargo test --release (tbase-spoken, tbased; ARGS overrides)
#   build.sh release   cargo build --release -p tbased, stripped binaries in rust/dist-arm64/
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
img=${TBASE_BUILD_IMAGE:-tbase-build:arm64}
docker image inspect "$img" >/dev/null 2>&1 || docker build --platform linux/arm64 -t "$img" "$here"
run() {
  docker run --rm --platform linux/arm64 \
    -v "$repo:/src" \
    -v tbase-cargo-registry:/usr/local/cargo/registry \
    -v tbase-cargo-git:/usr/local/cargo/git \
    -v "${TBASE_TARGET_VOLUME:-tbase-target}:/target" \
    "$img" sh -c "$1"
}
case "${1:-}" in
  test) run "RUSTFLAGS='-D warnings' cargo test --release ${ARGS:--p tbase-spoken -p tbased}" ;;
  release)
    run "RUSTFLAGS='-D warnings' cargo build --release -p tbased && mkdir -p /src/rust/dist-arm64 && for b in tbased tbasectl; do strip -o /src/rust/dist-arm64/\$b /target/release/\$b; done && file /src/rust/dist-arm64/* && ldd /src/rust/dist-arm64/tbased"
    ;;
  *) echo "usage: build.sh test|release" >&2; exit 2 ;;
esac
