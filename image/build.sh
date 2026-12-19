#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
#
# Build the Trillium Base SD card image (Raspberry Pi 5, Debian 13 trixie arm64).
#
#   ZPOD_SRC=/path/to/zpod-checkout-or-bundle TBASE_KERNEL_DEB=/path/to/linux-image-*.deb \
#       sh image/build.sh [outdir]
#
# Kernel: the image ships the Trillium RT kernel (6.18.60-trillium-rt+) as the default, beside
# the stock RT kernel (kernel8_rt.img stays installed as the rollback). TBASE_KERNEL_DEB is
# the linux-image .deb made by kernel/build-deb.sh. TBASE_KERNEL=stock builds the stock RT
# kernel variant instead (no .deb; config.txt and the command line are rewritten to match).
#
# Runs on a native arm64 Debian 13 host (a Pi 5, or an arm64 Linux VM/container with
# CAP_SYS_ADMIN) as a normal user. Prerequisites, once:
#   - rpi-image-gen's dependencies:  sudo ./install_deps.sh   (in an rpi-image-gen checkout)
#   - Rust build deps: build-essential pkg-config libjack-jackd2-dev git curl, and cargo
#     (rustup stable) on PATH
# Steps: build tbased/tbasectl for aarch64 at this commit, fetch the AKWF wavetables (CC0),
# assemble the root filesystem overlay in image/stage/, run rpi-image-gen with
# image/config/trillium-base.yaml, then write <outdir>/trillium-base-<version>.img.xz and
# its .sha256. Nothing is flashed or published. Building, tagging, flashing or releasing
# an image still needs a separate owner approval.
set -eu
IMAGE_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$IMAGE_DIR/.." && pwd)
VERSION=$(cat "$IMAGE_DIR/VERSION")
OUT=${1:-$IMAGE_DIR/out}
STAGE=$IMAGE_DIR/stage
CACHE=${TBASE_CACHE:-$HOME/.cache/trillium-image}
# rpi-image-gen, pinned (override with RPI_IMAGE_GEN=/path/to/checkout)
RIG_URL=https://github.com/raspberrypi/rpi-image-gen.git
RIG_REV=${RIG_REV:-56ce7c6180fc2e6ac143f6b43ae978949fe22fe7}
RIG=${RPI_IMAGE_GEN:-$CACHE/rpi-image-gen}
ZPOD_SRC=${ZPOD_SRC:?set ZPOD_SRC to a zpod checkout or a git bundle holding the pinned commit}
COMMIT=$(git -C "$REPO" rev-parse HEAD)
SHORT=$(git -C "$REPO" rev-parse --short=7 HEAD)
DIRTY=$(git -C "$REPO" status --porcelain --untracked-files=no | grep -q . && echo "-dirty" || true)
NAME=trillium-base-$VERSION
KERNEL=${TBASE_KERNEL:-trillium}
case "$KERNEL" in
    trillium)
        KDEB=${TBASE_KERNEL_DEB:?set TBASE_KERNEL_DEB to the trillium linux-image .deb (kernel/build-deb.sh), or TBASE_KERNEL=stock}
        [ -f "$KDEB" ] || { echo "build.sh: no such file: $KDEB" >&2; exit 1; }
        # Only the kernel package pinned in kernel/kernel-deb.sha256 goes into an image.
        KSUM=$(sha256sum "$KDEB" | cut -d' ' -f1)
        grep -q "^$KSUM  " "$REPO/kernel/kernel-deb.sha256" || { echo "build.sh: $KDEB is not the pinned kernel ($KSUM); see kernel/README.md" >&2; exit 1; } ;;
    stock) ;;
    *) echo "build.sh: TBASE_KERNEL must be trillium or stock" >&2; exit 1 ;;
esac

[ "$(uname -m)" = aarch64 ] || { echo "build.sh: needs a native arm64 host" >&2; exit 1; }
mkdir -p "$CACHE" "$OUT"

echo "== Trillium Base $VERSION ($SHORT$DIRTY)"

# 1. tbased + tbasectl
MIRROR=$CACHE/zpod.git
if [ -d "$MIRROR" ]; then git -C "$MIRROR" fetch -q "$ZPOD_SRC" '+refs/heads/*:refs/heads/*'
else git clone -q --mirror "$ZPOD_SRC" "$MIRROR"; fi
export CARGO_TARGET_DIR=$CACHE/target
( cd "$REPO/rust" &&
  CARGO_NET_GIT_FETCH_WITH_CLI=true GIT_CONFIG_COUNT=1 \
  GIT_CONFIG_KEY_0="url.file://$MIRROR.insteadOf" GIT_CONFIG_VALUE_0=https://github.com/nymble/zpod \
  TBASE_COMMIT="$SHORT$DIRTY" cargo build --release --locked -p tbased -p tbase-priv )
BIN=$CARGO_TARGET_DIR/release
ls -l "$BIN/tbased" "$BIN/tbasectl"

# 2. AKWF single-cycle wavetables (CC0), into the base library tier
AKWF=$CACHE/akwf
[ -d "$AKWF/AKWF_0001" ] || TBASE_AKWF_DIR=$AKWF XDG_CACHE_HOME=$CACHE sh "$REPO/scripts/fetch-akwf.sh"

# 3. Root filesystem overlay
rm -rf "$STAGE"
R=$STAGE/rootfs
mkdir -p "$R"
cp -a "$IMAGE_DIR/rootfs/." "$R/"
install -D -m 755 "$BIN/tbased" "$R/usr/local/bin/tbased"
# Privileged helper and the privilege-separation routine (run once by tbase-privsep.service).
install -D -m 755 "$BIN/tbase-privd" "$R/usr/local/libexec/trillium-base/tbase-privd"
install -D -m 755 "$BIN/tbasectl" "$R/usr/local/bin/tbasectl"
ln -sf tbasectl "$R/usr/local/bin/trillium-base"
ln -sf tbased "$R/usr/local/bin/pilabd"
ln -sf tbasectl "$R/usr/local/bin/pilabctl"
install -D -m 755 "$REPO/bin/tbase-bench" "$R/usr/local/bin/tbase-bench"
install -D -m 755 "$REPO/bin/tbase-nvme" "$R/usr/local/bin/tbase-nvme"
install -D -m 755 "$REPO/kernel/irq-affinity.sh" "$R/usr/local/sbin/trillium-irq-affinity"
install -D -m 644 "$REPO/etc/systemd/system/irq-affinity.service" "$R/etc/systemd/system/irq-affinity.service"
install -D -m 755 "$REPO/tools/tbase-hostname.sh" "$R/usr/local/sbin/tbase-hostname"
install -D -m 755 "$REPO/kernel/cpu-isolation.sh" "$R/usr/local/sbin/trillium-cpu-isolation"
install -D -m 755 "$REPO/tools/ble-midi-advertise.py" "$R/usr/local/sbin/trillium-ble-midi"
install -D -m 644 "$REPO/etc/systemd/system/tbase-hostname.service" "$R/etc/systemd/system/tbase-hostname.service"
install -D -m 644 "$REPO/etc/systemd/system/cpu-performance.service" "$R/etc/systemd/system/cpu-performance.service"
install -D -m 644 "$REPO/etc/systemd/system.conf.d/10-cpu-affinity.conf" "$R/etc/systemd/system.conf.d/10-cpu-affinity.conf"
install -D -m 644 "$REPO/etc/security/limits.d/95-audio.conf" "$R/etc/security/limits.d/95-audio.conf"
install -D -m 644 "$REPO/etc/pipewire/pipewire.conf.d/10-lowlatency.conf" "$R/etc/pipewire/pipewire.conf.d/10-lowlatency.conf"
# Same unit as kernel/cpu-isolation.sh installs with `apply` (the command line part is set
# at build time by the layer's cmdline.d fragment).
cat > "$R/etc/systemd/system/trillium-cpu-isolation.service" <<UNIT
# Installed by the Trillium Base image (same unit as kernel/cpu-isolation.sh apply)
[Unit]
Description=Trillium Base: keep IRQs and kernel work off the audio core (CPU 3)
After=systemd-modules-load.service systemd-udev-trigger.service

[Service]
Type=oneshot
Environment=AUDIO_CPU=3 HOUSEKEEPING=0-2
ExecStart=/usr/local/sbin/trillium-cpu-isolation runtime
RemainAfterExit=yes

[Install]
WantedBy=multi-user.target
UNIT
# tbased as a user service of lab, binaries in /usr/local/bin. A signed app update
# (docs/updates.md) installs into ~/.local/bin, so the unit prefers that copy when present;
# rolling back past the image's build removes it and /usr/local/bin runs again.
# ($$ is a literal $ for systemd.)
mkdir -p "$R/etc/systemd/user"
sed -e 's|^ExecStart=/usr/bin/pw-jack %h/.local/bin/tbased serve|ExecStart=/bin/sh -c '"'"'exec /usr/bin/pw-jack "$$(test -x %h/.local/bin/tbased \&\& echo %h/.local/bin/tbased \|\| echo /usr/local/bin/tbased)" serve'"'"'|' \
    -e 's|^# Installed by scripts/install-console.sh.*|# Installed by the Trillium Base image; enabled for lab (linger on).|' \
    "$REPO/home/.config/systemd/user/tbased.service" > "$R/etc/systemd/user/tbased.service"
grep -q '/usr/local/bin/tbased)" serve' "$R/etc/systemd/user/tbased.service"
# Update check timer and its service: installed, not enabled (Settings > Updates turns it on).
install -m 644 "$REPO/home/.config/systemd/user/tbase-update.service" "$REPO/home/.config/systemd/user/tbase-update.timer" "$R/etc/systemd/user/"
# The update signing public key (also compiled into tbasectl/tbased), for inspection.
install -D -m 644 "$REPO/keys/update-signing.pub" "$R/usr/share/trillium-base/update-signing.pub"
# Console helpers (library mounts, drive manager); sudoers rules are added by the layer.
install -D -m 755 "$REPO/scripts/tbase-library-helper" "$R/usr/local/sbin/tbase-library-helper"
install -D -m 755 "$REPO/scripts/tbase-storage-helper" "$R/usr/local/sbin/tbase-storage-helper"
mkdir -p "$R/usr/share/trillium-base/library"
cp -a "$AKWF" "$R/usr/share/trillium-base/library/akwf"
rm -rf "$R/usr/share/trillium-base/library/akwf/.git"
D=$R/usr/share/doc/trillium-base
install -D -m 644 "$REPO/LICENSE" "$D/LICENSE"
install -m 644 "$REPO/LICENSE-COMMERCIAL.md" "$REPO/README.md" "$REPO/docs/image.md" "$REPO/docs/bluetooth-midi.md" "$D/"
cat > "$R/etc/trillium-release" <<REL
NAME="Trillium Base"
VERSION="$VERSION"
VERSION_ID=$VERSION
BUILD_COMMIT=$COMMIT$DIRTY
BUILD_DATE=$(date -u +%Y-%m-%dT%H:%M:%SZ)
BASE="Debian GNU/Linux 13 (trixie), Raspberry Pi archive"
HOME_URL=https://github.com/nymble/trillium-base
REL
# Kernel .deb for the layer (it installs it as kernel8_trillium.img + initramfs8_trillium).
mkdir -p "$STAGE/kernel"
if [ "$KERNEL" = trillium ]; then
    cp "$KDEB" "$STAGE/kernel/"
    printf 'KERNEL="Trillium RT (%s)"\nKERNEL_DEB_SHA256=%s\n' "$(basename "$KDEB")" "$(sha256sum "$KDEB" | cut -d' ' -f1)" >> "$R/etc/trillium-release"
else
    printf 'KERNEL="Raspberry Pi RT (stock)"\n' >> "$R/etc/trillium-release"
fi

# 4. rpi-image-gen
# The stock-kernel variant builds from a copy of the recipe with the Trillium kernel lines
# removed from config.txt and the command line (the committed recipe is the Trillium default).
SRC=$IMAGE_DIR
if [ "$KERNEL" = stock ]; then
    SRC=$CACHE/image-stock
    rm -rf "$SRC"; mkdir -p "$SRC"
    ( cd "$IMAGE_DIR" && tar --exclude=./out -cf - . ) | tar -C "$SRC" -xf -
    L=$SRC/layer/trillium-base.d/for
    sed -i -e 's|^kernel=kernel8_trillium.img|kernel=kernel8_rt.img|' -e '/^initramfs initramfs8_trillium/d' "$L/rpi-boot-firmware/config.txt.d/90-trillium-base"
    sed -i -e 's| nohz_full=3 rcu_nocbs=3||' "$L/linux-base/cmdline.d/90-trillium-cpu-isolation"
    grep -q 'kernel=kernel8_rt.img' "$L/rpi-boot-firmware/config.txt.d/90-trillium-base"
fi
if [ ! -d "$RIG/.git" ]; then git clone -q "$RIG_URL" "$RIG"; fi
git -C "$RIG" fetch -q origin 2>/dev/null || true
git -C "$RIG" checkout -q "$RIG_REV"
WORK=$CACHE/work
mkdir -p "$WORK"
( cd "$RIG" && ./rpi-image-gen build -S "$SRC" -c trillium-base.yaml -B "$WORK" )
IMG=$(ls "$WORK"/image-*/trillium-base.img)

# 5. Compress and checksum
xz -T0 -9 -c "$IMG" > "$OUT/$NAME.img.xz"
( cd "$OUT" && sha256sum "$NAME.img.xz" > "$NAME.img.xz.sha256" )
echo "== $OUT/$NAME.img.xz"
ls -l "$IMG" "$OUT/$NAME.img.xz"
cat "$OUT/$NAME.img.xz.sha256"
