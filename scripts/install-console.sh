#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Build and install the Trillium Base service (tbased + tbasectl, plus the `trillium-base`
# alias for tbasectl) on the Pi, as user lab.
#   sh scripts/install-console.sh [path/to/zpod-pin.bundle]
# Run from the repo root on the Pi (scripts/deploy-console.sh does this from the Mac).
# - installs a minimal Rust toolchain in ~/.rustup and ~/.cargo if cargo is missing
# - resolves the private ZPOD crates from a git bundle (no GitHub credentials on the Pi)
# - installs binaries to ~/.local/bin, the user unit, the app manifests and the avahi service file (sudo)
# - keeps the previous binaries as tbased.prev / tbasectl.prev (scripts/rollback-console.sh)
# - fetches the AKWF library if it is not there yet
# - on a unit installed before the rename from "pilab": moves its directories, units and binary
#   names across (scripts/migrate-legacy-names.sh); the old names stay as aliases for one release
# Does not print the pairing token. Get it with:  tbasectl pair
set -eu
REPO=$(cd "$(dirname "$0")/.." && pwd)
BUNDLE=${1:-$HOME/src/zpod-pin.bundle}
MIRROR=$HOME/.cache/trillium-base/zpod.git
BIN=$HOME/.local/bin

# Pre-rename install: bring the build cache across first so the build below stays incremental.
sh "$REPO/scripts/migrate-legacy-names.sh" cache

need_pkgs=""
for p in pkg-config libjack-jackd2-dev; do dpkg -s "$p" >/dev/null 2>&1 || need_pkgs="$need_pkgs $p"; done
[ -z "$need_pkgs" ] || sudo apt-get -o DPkg::Lock::Timeout=600 install -y -q --no-install-recommends $need_pkgs

if ! command -v cargo >/dev/null 2>&1 && [ ! -x "$HOME/.cargo/bin/cargo" ]; then
  echo "installing Rust (rustup, minimal profile)"
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain stable --no-modify-path
fi
PATH=$HOME/.cargo/bin:$PATH

if [ -f "$BUNDLE" ]; then
  if [ -d "$MIRROR" ]; then git -C "$MIRROR" fetch -q "$BUNDLE" '+refs/heads/*:refs/heads/*'
  else mkdir -p "$(dirname "$MIRROR")"; git clone -q --mirror "$BUNDLE" "$MIRROR"; fi
fi
[ -d "$MIRROR" ] || { echo "no ZPOD mirror: pass the zpod bundle path" >&2; exit 1; }

cd "$REPO/rust"
export CARGO_TARGET_DIR=$HOME/.cache/trillium-base/target
CARGO_NET_GIT_FETCH_WITH_CLI=true GIT_CONFIG_COUNT=1 \
GIT_CONFIG_KEY_0="url.file://$MIRROR.insteadOf" GIT_CONFIG_VALUE_0=https://github.com/nymble/zpod \
  TBASE_COMMIT=$(cat "$REPO/COMMIT" 2>/dev/null || echo unknown) cargo build --release --locked -p tbased -p tbase-firmware -p tbase-priv

# Swap point. The old service names (pilabd, pilab-mpd) and the new ones are the same units
# once migrated, so stop whichever answers, then move the data while nothing has it open.
for u in tbased.service pilabd.service tbase-mpd.service pilab-mpd.service; do
  systemctl --user stop "$u" >/dev/null 2>&1 || true
done
sh "$REPO/scripts/migrate-legacy-names.sh" data
sh "$REPO/scripts/migrate-legacy-names.sh" system
UNITS=$HOME/.config/systemd/user
for u in pilabd pilab-mpd pilab-airplay-sender pilab-fluidsynth pilab-zynaddsubfx; do
  # An old unit file (not an alias link made by a newer install): disable and remove it.
  if [ -f "$UNITS/$u.service" ] && [ ! -L "$UNITS/$u.service" ]; then
    systemctl --user disable "$u.service" >/dev/null 2>&1 || true
    rm -f "$UNITS/$u.service"
  fi
done
mkdir -p "$BIN" "$HOME/.config/systemd/user"
# Old binaries: keep them as the previous build, then leave the old names as links.
for pair in pilabd:tbased pilabctl:tbasectl; do
  o=${pair%%:*}; n=${pair##*:}
  if [ -f "$BIN/$o" ] && [ ! -L "$BIN/$o" ]; then
    [ -e "$BIN/$n.prev" ] || cp -p "$BIN/$o" "$BIN/$n.prev"
    rm -f "$BIN/$o"
  fi
done
# keep the binaries being replaced so scripts/rollback-console.sh can put them back
for b in tbased tbasectl; do [ -x "$BIN/$b" ] && cp -p "$BIN/$b" "$BIN/$b.prev"; done
install -m 755 "$CARGO_TARGET_DIR/release/tbased" "$CARGO_TARGET_DIR/release/tbasectl" "$BIN"/
ln -sf tbasectl "$BIN/trillium-base"
# Stand-alone firmware tool (same crate as the console's Firmware page) and the Trillium
# repository's UF2 checker, used as a second check before every firmware write.
install -m 755 "$CARGO_TARGET_DIR/release/tbase-fw" "$BIN"/
mkdir -p "$HOME/.local/share/trillium-base/firmware"
install -m 755 "$REPO/tools/xiao_uf2.py" "$HOME/.local/share/trillium-base/firmware/xiao_uf2.py"
ln -sf tbased "$BIN/pilabd"        # old names, kept for one release
ln -sf tbasectl "$BIN/pilabctl"
install -m 644 "$REPO/home/.config/systemd/user/tbased.service" "$HOME/.config/systemd/user/tbased.service"
# Engines tbased starts on demand (FluidSynth, ZynAddSubFX); not enabled at boot.
for u in "$REPO"/home/.config/systemd/user/tbase-*.service; do
  [ -f "$u" ] && install -m 644 "$u" "$HOME/.config/systemd/user/$(basename "$u")"
done
# Update check timer: installed, not enabled. The console enables it when Settings >
# Updates mode is not "off" (docs/updates.md).
install -m 644 "$REPO/home/.config/systemd/user/tbase-update.timer" "$HOME/.config/systemd/user/tbase-update.timer"
systemctl --user daemon-reload

# AirPlay sender: its PipeWire config (the unit starts pipewire with it) and the command-line tools.
mkdir -p "$HOME/.config/pipewire"
install -m 644 "$REPO/home/.config/pipewire/tbase-airplay-sender.conf" "$HOME/.config/pipewire/tbase-airplay-sender.conf"
rm -f "$HOME/.config/pipewire/pilab-airplay-sender.conf"
sudo install -m 755 "$REPO/bin/tbase-airplay" "$REPO/bin/tbase-airplay-lladdr" "$REPO/bin/tbase-bench" /usr/local/bin/
sudo ln -sf tbase-airplay /usr/local/bin/pilab-airplay   # old names, kept for one release
sudo ln -sf tbase-bench /usr/local/bin/pilab-bench

# Network audio (docs/network-audio.md). tbased writes the client config and starts
# tbase-aes67 (user unit, installed above) only while a stream is on. linuxptp serves the
# multi-device mode; its units are installed but never enabled, and tbased starts ptp4l only in that mode (not phc2sys).
[ -x /usr/sbin/ptp4l ] || sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends linuxptp
sudo install -D -m 644 "$REPO/etc/linuxptp/tbase-ptp4l.conf" /etc/linuxptp/tbase-ptp4l.conf
sudo install -m 644 "$REPO/etc/systemd/system/tbase-ptp4l@.service" "$REPO/etc/systemd/system/tbase-phc2sys.service" /etc/systemd/system/
sudo systemctl daemon-reload

# Trillium Zero serial ports: no ModemManager probing, raw/no-echo, stable names.
UDEV_RULE="$REPO/etc/udev/rules.d/70-trillium-zero.rules"
if [ -f "$UDEV_RULE" ] && ! cmp -s "$UDEV_RULE" /etc/udev/rules.d/70-trillium-zero.rules 2>/dev/null; then
  sudo install -m 644 "$UDEV_RULE" /etc/udev/rules.d/70-trillium-zero.rules
  sudo udevadm control --reload-rules
  sudo udevadm trigger --subsystem-match=tty --attr-match=idVendor=1209 || true
fi

# App manifests for `trillium-base apps` (docs/app-manager.md).
if [ -d "$REPO/etc/trillium/apps.d" ]; then
  sudo install -d -m 755 /etc/trillium/apps.d
  sudo install -m 644 "$REPO"/etc/trillium/apps.d/*.toml /etc/trillium/apps.d/
fi

# The avahi file used to be called pilab-console.service; two files would advertise twice.
sudo rm -f /etc/avahi/services/pilab-console.service
TMP=$(mktemp)
"$BIN/tbased" mdns-service > "$TMP"
if ! cmp -s "$TMP" /etc/avahi/services/tbase-console.service 2>/dev/null; then
  sudo install -m 644 "$TMP" /etc/avahi/services/tbase-console.service
fi
rm -f "$TMP"

# SMB credentials live here as <source-id>-ro (mode 0600, root only). The
# privileged helper writes them when a library is added in the console; this
# install does not write any secrets.
sudo install -d -m 750 /etc/trillium-base /etc/trillium-base/credentials
sudo chmod 750 /etc/trillium-base /etc/trillium-base/credentials
sudo install -d -m 0755 /mnt/net
sudo install -D -m 0755 "$REPO/scripts/tbase-library-helper" /usr/local/sbin/tbase-library-helper
if ! dpkg -s cifs-utils >/dev/null 2>&1; then
  sudo apt-get -o DPkg::Lock::Timeout=600 install -y -q --no-install-recommends cifs-utils
fi
sudo tee /etc/sudoers.d/tbase-library-helper >/dev/null <<'EOF'
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Narrow rule for the library helper. Passwords travel on the helper's stdin only.
lab ALL=(root) NOPASSWD: /usr/local/sbin/tbase-library-helper
EOF
sudo chmod 0440 /etc/sudoers.d/tbase-library-helper
sudo visudo -cf /etc/sudoers.d/tbase-library-helper
# Drive manager (docs/storage.md): filesystem checks, mounts at /media/tbase/<name> or
# /data/tbase, safe eject. Same narrow pattern as the library helper.
sudo env DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=600 install -y -q --no-install-recommends exfatprogs dosfstools e2fsprogs smartmontools psmisc udisks2
sudo install -D -m 0755 "$REPO/scripts/tbase-storage-helper" /usr/local/sbin/tbase-storage-helper
sudo install -d -m 0755 /media/tbase
sudo tee /etc/sudoers.d/tbase-storage-helper >/dev/null <<EOF2
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Narrow rule for the drive manager's helper (validated arguments, managed mount points only).
$(id -un) ALL=(root) NOPASSWD: /usr/local/sbin/tbase-storage-helper
EOF2
sudo chmod 0440 /etc/sudoers.d/tbase-storage-helper
sudo visudo -cf /etc/sudoers.d/tbase-storage-helper
# Proposal bundles for the Librarian. tbased falls back to ~/.local/share/trillium-base/outbox
# if this directory is not writable.
sudo install -d -m 775 /var/lib/trillium-base/outbox
if grp=$(id -gn 2>/dev/null); then
  sudo chgrp "$grp" /etc/trillium-base /etc/trillium-base/credentials /var/lib/trillium-base /var/lib/trillium-base/outbox 2>/dev/null || true
fi

[ -d "$HOME/.local/share/trillium-base/library/akwf" ] || sh "$REPO/scripts/fetch-akwf.sh"

# Music page: MPD as a separate player process, its config and the demo albums.
sh "$REPO/scripts/install-music.sh"
sh "$REPO/scripts/install-dac-pin.sh"

systemctl --user daemon-reload
if [ -f /etc/systemd/system/tbased.service ]; then
  # Privilege separation is on (docs/assurance/privilege-separation.md): the console runs as
  # the unprivileged account tbase. The routine installs the new binaries there and restarts it.
  sudo "$CARGO_TARGET_DIR/release/tbase-privd" provision --apply --from-user "$(id -un)" --bin-dir "$BIN"
  systemctl --no-pager --lines=0 status tbased.service | head -5
else
  systemctl --user enable tbased.service >/dev/null 2>&1   # also creates the pilabd.service alias
  systemctl --user enable tbase-mpd.service >/dev/null 2>&1
  systemctl --user restart tbased.service
  sleep 2
  systemctl --user --no-pager --lines=0 status tbased.service | head -5
  echo "To run the console unprivileged: sudo $CARGO_TARGET_DIR/release/tbase-privd provision --apply"
fi
echo "Trillium Console: http://$(hostname).local:8410/   pairing token: run 'trillium-base pair' on the Pi"
