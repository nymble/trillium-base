#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# One-time move of an existing install from the old "pilab" names to Trillium Base names.
# Run by scripts/install-console.sh on the Pi, as user lab; safe to run again (it does
# nothing once everything has moved). Nothing is deleted: old directories stay as symlinks
# to the new ones, old binaries and units stay reachable under their old names, and the
# library database and edited config files are copied to *.pre-rename first.
#   sh scripts/migrate-legacy-names.sh cache     before the build (reuses the build cache)
#   sh scripts/migrate-legacy-names.sh data      with tbased and tbase-mpd stopped
#   sh scripts/migrate-legacy-names.sh system    root-owned paths (sudo): /etc, /usr/local, /var/lib
set -eu
HOME_=${HOME:?}
CFG=${XDG_CONFIG_HOME:-$HOME_/.config}
DATA=${XDG_DATA_HOME:-$HOME_/.local/share}
STATE=${XDG_STATE_HOME:-$HOME_/.local/state}
CACHE=${XDG_CACHE_HOME:-$HOME_/.cache}
OLD=pilab
NEW=trillium-base

# move_dir BASE: BASE/pilab -> BASE/trillium-base, symlink left under the old name.
# If both already exist as real directories, merge old into new without overwriting, keep the
# old one as BASE/pilab.migrated and link the old name to the new.
move_dir() {
  b=$1
  [ -d "$b/$OLD" ] && [ ! -L "$b/$OLD" ] || return 0
  if [ ! -e "$b/$NEW" ]; then
    mv "$b/$OLD" "$b/$NEW"
  else
    cp -an "$b/$OLD/." "$b/$NEW/"
    mv "$b/$OLD" "$b/$OLD.migrated"
  fi
  ln -s "$NEW" "$b/$OLD"
  echo "moved $b/$OLD -> $b/$NEW"
}

case "${1:-}" in
cache)
  move_dir "$CACHE"
  ;;
data)
  for b in "$CFG" "$DATA" "$STATE" "$CACHE"; do move_dir "$b"; done
  # ~/.local/lib/pilab-pw-modules (AirPlay build) -> tbase-pw-modules
  L=$HOME_/.local/lib
  if [ -d "$L/pilab-pw-modules" ] && [ ! -L "$L/pilab-pw-modules" ] && [ ! -e "$L/tbase-pw-modules" ]; then
    mv "$L/pilab-pw-modules" "$L/tbase-pw-modules"; ln -s tbase-pw-modules "$L/pilab-pw-modules"
    echo "moved $L/pilab-pw-modules"
  fi
  # Config files that hold paths: point them at the new directories (original kept once).
  python3 - "$CFG/$NEW" "$STATE/$NEW/music/library.sqlite" <<'PY'
import os, re, shutil, sqlite3, sys
cfg, db = sys.argv[1:3]
SUBS = [(".config/pilab/", ".config/trillium-base/"), (".local/share/pilab/", ".local/share/trillium-base/"),
        (".local/state/pilab/", ".local/state/trillium-base/"), (".cache/pilab/", ".cache/trillium-base/"),
        (".config/pilab\"", ".config/trillium-base\""), (".local/share/pilab\"", ".local/share/trillium-base\""),
        ("/etc/pilab/", "/etc/trillium-base/")]
def fix(s):
    for a, b in SUBS:
        s = s.replace(a, b)
    return s
def once_backup(p):
    if not os.path.exists(p + ".pre-rename"):
        shutil.copy2(p, p + ".pre-rename")
for name in ["settings.toml", "state.toml", "midi-router.json", "zynaddsubfx.env", "music/sources.toml", "music/outputs.json", "music/streams.m3u"]:
    p = os.path.join(cfg, name)
    if not os.path.isfile(p):
        continue
    s = open(p).read()
    t = fix(s)
    if name == "midi-router.json":
        t = t.replace('"pilab-midi-router"', '"tbase-midi-router"')
    if t != s:
        once_backup(p)
        open(p, "w").write(t)
        print("rewrote", p)
# Library index: directory prefixes only. Take ids (pilab-rec-...) are names of existing
# folders and stay as they are.
if os.path.isfile(db):
    once_backup(db)
    c = sqlite3.connect(db)
    n = 0
    for (tbl,) in c.execute("select name from sqlite_master where type='table' and sql not like 'CREATE VIRTUAL%' and name not like 'fts%' and name not like 'sqlite_%'").fetchall():
        cols = [r[1] for r in c.execute(f'pragma table_info("{tbl}")') if "TEXT" in (r[2] or "").upper()]
        for col in cols:
            for a, b in SUBS:
                cur = c.execute(f'update "{tbl}" set "{col}" = replace("{col}", ?, ?) where instr("{col}", ?) > 0', (a, b, a))
                n += max(cur.rowcount, 0)
    c.commit()
    c.close()
    print("library index: %d value(s) pointed at the new directories" % n)
PY
  ;;
system)
  # Root-owned paths. Each: move, leave a symlink under the old name.
  sudo_move() {
    o=$1; n=$2
    if [ -d "$o" ] && [ ! -L "$o" ] && [ ! -e "$n" ]; then
      sudo mv "$o" "$n" && sudo ln -s "$(basename "$n")" "$o" && echo "moved $o -> $n"
    fi
  }
  sudo_move /etc/pilab /etc/trillium-base
  sudo_move /var/lib/pilab /var/lib/trillium-base
  sudo_move /usr/local/share/pilab /usr/local/share/trillium-base
  sudo_move /usr/share/pilab /usr/share/trillium-base
  ;;
*)
  echo "usage: migrate-legacy-names.sh cache|data|system" >&2; exit 2;;
esac
