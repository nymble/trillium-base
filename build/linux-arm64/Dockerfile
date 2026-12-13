# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#
# Reproducible linux/arm64 build image for tbased and tbasectl.
# Matches the lab unit: Debian 13 (trixie), glibc 2.41, rustc 1.100.0.
# Build:  docker build --platform linux/arm64 -t tbase-build:arm64 build/linux-arm64
# Use:    build/linux-arm64/build.sh test | release
FROM rust:1.100.0-slim-trixie@sha256:24516ae4487ab804e3db145c93f7240e58e225587ab9b7c62ea31a218727bf67

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      pkg-config libjack-jackd2-dev libasound2-dev git ca-certificates binutils file \
 && rm -rf /var/lib/apt/lists/*

ENV CARGO_TARGET_DIR=/target \
    CARGO_TERM_COLOR=never \
    CARGO_NET_GIT_FETCH_WITH_CLI=true
WORKDIR /src/rust
