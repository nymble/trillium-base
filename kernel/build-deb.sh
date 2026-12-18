#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Reproducible build recipe for the Trillium Base RT kernel as Debian packages.
# Status: this pinned version has not been run yet. Runs on any Linux build machine (cross-compile for
# arm64) or natively on a Pi 5 with ~10 GB free. It never installs or flashes anything.
#   sh kernel/build-deb.sh /path/to/workdir
# Output: linux-image-*-trillium-rt_*.deb and linux-headers-*.deb in the workdir.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${1:-$PWD/kbuild}
# Source: the Raspberry Pi kernel tree, pinned to the commit that Debian package
# linux 1:6.18.60-1+rpt1 was made from (debian/changelog: "Linux commit: 0b41724521c9...").
# KERNEL_REF overrides it with another full commit id, tag or branch.
REPO=${KERNEL_REPO:-https://github.com/raspberrypi/linux}
REF=${KERNEL_REF:-0b41724521c9adf5399409d02aece6c1df0a4432}
BASE="$HERE/configs/6.18.60+rpt-rpi-v8-rt.config"
FRAG="$HERE/trillium-rt.fragment"

mkdir -p "$WORK"; cd "$WORK"
# git clone --branch cannot take a commit id, so fetch exactly that one.
[ -d linux/.git ] || git init -q linux
cd linux
git fetch -q --depth 1 "$REPO" "$REF"
git checkout -q --detach FETCH_HEAD
HEAD=$(git rev-parse HEAD)
# A full commit id must be what we got (a reused workdir or another repo must not slip through).
case "$REF" in *[!0-9a-f]*) ;; *) [ "${#REF}" -ne 40 ] || [ "$HEAD" = "$REF" ] || { echo "wrong source: $HEAD" >&2; exit 1; } ;; esac
echo "kernel source commit: $HEAD"
ARCH=arm64; export ARCH
case "$(uname -m)" in aarch64) ;; *) CROSS_COMPILE=${CROSS_COMPILE:-aarch64-linux-gnu-}; export CROSS_COMPILE ;; esac
# Reproducibility: fixed timestamps and build identity.
KBUILD_BUILD_TIMESTAMP=${KBUILD_BUILD_TIMESTAMP:-$(git log -1 --format=%cd)}
KBUILD_BUILD_USER=trillium KBUILD_BUILD_HOST=build
export KBUILD_BUILD_TIMESTAMP KBUILD_BUILD_USER KBUILD_BUILD_HOST

cp "$BASE" .config
./scripts/kconfig/merge_config.sh -m .config "$FRAG"
make olddefconfig
# Fail if a requested option did not survive olddefconfig.
grep -v '^#' "$FRAG" | grep '=' | while read -r l; do grep -qx "$l" .config || { echo "missing after merge: $l"; exit 1; }; done
make -j"$(nproc)" bindeb-pkg
( cd .. && sha256sum ./*.deb | tee SHA256SUMS )
