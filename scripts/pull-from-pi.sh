#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Re-sync live files from the Pi into this repo. Read-only on the Pi.
# Usage (from anywhere):
#   scripts/pull-from-pi.sh
# Override the SSH target with TBASE_HOST (default: lab@tbase.local).
set -eu

ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
HOST="${TBASE_HOST:-lab@tbase.local}"
export LC_ALL=C

ssh -o BatchMode=yes -o ConnectTimeout=8 "$HOST" 'true' >/dev/null

copy() {
    src=$1
    dest=$2
    mkdir -p "$(dirname "$dest")"
    scp -o BatchMode=yes -q "$HOST:$src" "$dest"
}

copy /boot/firmware/config.txt            "$ROOT/boot/config.txt"
copy /boot/firmware/user-data             "$ROOT/boot/user-data"
copy /boot/firmware/issue.txt             "$ROOT/boot/issue.txt" || true

copy /etc/security/limits.d/95-audio.conf                 "$ROOT/etc/security/limits.d/95-audio.conf"
copy /etc/systemd/system/cpu-performance.service          "$ROOT/etc/systemd/system/cpu-performance.service"
copy /etc/systemd/system.conf.d/10-cpu-affinity.conf      "$ROOT/etc/systemd/system.conf.d/10-cpu-affinity.conf"
copy /etc/pipewire/pipewire.conf.d/10-lowlatency.conf     "$ROOT/etc/pipewire/pipewire.conf.d/10-lowlatency.conf"
copy /etc/wayvnc/config                                   "$ROOT/etc/wayvnc/config"
copy /etc/shairport-sync.conf                             "$ROOT/etc/shairport-sync.conf" || true
copy /usr/lib/systemd/system/nqptp.service                "$ROOT/etc/systemd/system/nqptp.service.installed" || true
copy /etc/systemd/system/getty@tty1.service.d/autologin.conf \
    "$ROOT/etc/systemd/system/getty@tty1.service.d/autologin.conf" || true

copy /home/lab/.config/wayvnc/config                      "$ROOT/home/.config/wayvnc/config"
copy /home/lab/.config/systemd/user/wayvnc-lab.service    "$ROOT/home/.config/systemd/user/wayvnc-lab.service"
copy /home/lab/.config/systemd/user/shairport-sync.service       "$ROOT/home/.config/systemd/user/shairport-sync.service" || true
copy /home/lab/.config/systemd/user/tbase-airplay-sender.service "$ROOT/home/.config/systemd/user/tbase-airplay-sender.service" || true
copy /home/lab/.config/pipewire/tbase-airplay-sender.conf        "$ROOT/home/.config/pipewire/tbase-airplay-sender.conf" || true

mkdir -p "$ROOT/home/patches"
scp -o BatchMode=yes -q "$HOST:/home/lab/patches/*.scd" "$ROOT/home/patches/" || true

copy /usr/local/bin/sc-play        "$ROOT/bin/sc-play"
copy /usr/local/bin/tbase-bench    "$ROOT/bin/tbase-bench"
copy /usr/local/bin/faust-play     "$ROOT/bin/faust-play"
copy /usr/local/bin/faust-gui      "$ROOT/bin/faust-gui"
copy /usr/local/bin/tbase-airplay  "$ROOT/bin/tbase-airplay"
chmod 755 "$ROOT/bin/sc-play" "$ROOT/bin/tbase-bench" "$ROOT/bin/faust-play" "$ROOT/bin/faust-gui" "$ROOT/bin/tbase-airplay"

mkdir -p "$ROOT/home/faust"
scp -o BatchMode=yes -q "$HOST:/home/lab/faust/*.dsp" "$ROOT/home/faust/" || true

if [ -f "$HOME/bin/tbase-desktop.command" ]; then
    mkdir -p "$ROOT/mac"
    cp "$HOME/bin/tbase-desktop.command" "$ROOT/mac/tbase-desktop.command"
    chmod 755 "$ROOT/mac/tbase-desktop.command"
fi

# Never copy wayvnc TLS keys or anything under ~/.ssh
mkdir -p "$ROOT/packages"
ssh -o BatchMode=yes "$HOST" 'uname -a' > "$ROOT/packages/uname.txt"
ssh -o BatchMode=yes "$HOST" 'apt-mark showmanual' > "$ROOT/packages/apt-mark-showmanual.txt"
ssh -o BatchMode=yes "$HOST" "dpkg-query -W -f='\${Package}\t\${Version}\n' linux-image-rpi-v8-rt linux-headers-rpi-v8-rt pipewire pipewire-bin pipewire-jack pipewire-pulse wireplumber rtkit alsa-utils supercollider supercollider-server supercollider-language sc3-plugins puredata csound faust rpd-wayland-core rpd-preferences wayvnc labwc jackd2 avahi-daemon avahi-utils libpipewire-0.3-modules 2>/dev/null" \
    > "$ROOT/packages/key-packages.txt" || true

mkdir -p "$ROOT/bench"
# Drop previous copies so removed bench files do not linger, then refresh.
find "$ROOT/bench" -type f -name '*.txt' -delete
scp -o BatchMode=yes -q "$HOST:/var/lib/trillium-base/bench/*" "$ROOT/bench/" 2>/dev/null || true

# Replace any SSH public keys in cloud-init user-data with a placeholder.
python3 "$ROOT/scripts/scrub-user-data.py" "$ROOT/boot/user-data"

echo "Updated $ROOT from $HOST"

# Source builds that dpkg does not know about
{
    printf 'shairport-sync\t%s\n' "$(ssh -o BatchMode=yes "$HOST" '/usr/local/bin/shairport-sync -V 2>/dev/null' || echo absent)"
    printf 'nqptp\t%s\n' "$(ssh -o BatchMode=yes "$HOST" '/usr/local/bin/nqptp -V 2>/dev/null' || echo absent)"
    printf 'cabbage\t%s\n' "$(ssh -o BatchMode=yes "$HOST" 'test -x /opt/cabbage/bin/Cabbage && echo 2.10.7 v2-master-final fe44ff9' || echo absent)"
} > "$ROOT/packages/source-builds.txt"
