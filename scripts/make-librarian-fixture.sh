#!/bin/sh
# Copyright (C) 2026 Paul Lambert
# SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
# Build a small Librarian-layout tree on this unit for branch-library tests.
# Copies a few existing local albums (prefers short folders under ~/Music, including
# Eno if present) into ~/.local/share/trillium-base/fixtures/librarian-v1, and writes
# library.yaml / album.yaml / files.tsv. Does not touch a NAS or any network share.
# Outside the git repo. Run on the Pi: sh scripts/make-librarian-fixture.sh
set -eu
DEST=${DEST:-$HOME/.local/share/trillium-base/fixtures/librarian-v1}
SRC=${SRC:-$HOME/Music}
MAX_ALBUMS=${MAX_ALBUMS:-3}
MAX_BYTES=${MAX_BYTES:-40000000}

need() { command -v "$1" >/dev/null 2>&1 || { echo "need $1"; exit 1; }; }
need python3
need sha256sum

if [ ! -d "$SRC" ]; then
  echo "no music at $SRC"
  exit 1
fi

# Pick small album folders (contain at least one audio file), prefer names matching Eno.
python3 - "$SRC" "$DEST" "$MAX_ALBUMS" "$MAX_BYTES" <<'PY'
import os, re, shutil, sys, hashlib, datetime
from pathlib import Path

src, dest, max_albums, max_bytes = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
AUDIO = {".flac", ".mp3", ".m4a", ".ogg", ".opus", ".wav", ".aiff", ".aif"}

def album_dirs(root):
    found = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [d for d in dirnames if d not in {"_meta", "_inbox", "_tbase-fixture"} and not d.startswith(".")]
        files = [f for f in filenames if Path(f).suffix.lower() in AUDIO]
        if files:
            p = Path(dirpath)
            # skip if this looks like a parent of other album dirs (has only subdirs with audio)
            found.append(p)
    # Prefer deepest folders (actual albums).
    found.sort(key=lambda p: (-len(p.parts), p.as_posix()))
    # Unique: drop a folder if a deeper child is also listed.
    kept = []
    posix = [p.as_posix() for p in found]
    for p in found:
        if not any(other != p.as_posix() and other.startswith(p.as_posix() + "/") for other in posix):
            kept.append(p)
    def score(p):
        name = p.as_posix().lower()
        eno = 0 if "eno" in name else 1
        size = sum((p / f).stat().st_size for f in os.listdir(p) if (p / f).is_file() and (p / f).suffix.lower() in AUDIO)
        return (eno, size, p.as_posix())
    kept.sort(key=score)
    return kept

cands = album_dirs(src)
picked = []
for p in cands:
    size = sum((p / f).stat().st_size for f in os.listdir(p) if (p / f).is_file() and (p / f).suffix.lower() in AUDIO)
    if size == 0:
        continue
    if size > max_bytes and picked:
        continue
    picked.append(p)
    if len(picked) >= max_albums:
        break
if not picked:
    sys.exit("no small albums found under %s" % src)

if dest.exists():
    shutil.rmtree(dest)
dest.mkdir(parents=True)

def slug(s):
    s = re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")
    return s or "album"

def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

lib_id = "tbase-fixture"
(dest / "library.yaml").write_text(
    "schema: music-archive.library/v1\n"
    "id: %s\n"
    "title: Local fixture library (branch-library tests)\n"
    "role: staging\n"
    "location: file://tbase-fixture\n"
    "layout: \"{Artist}/{Album}/\"\n"
    "created: %s\n" % (lib_id, datetime.date.today().isoformat())
)
# skip dirs in the fixture so a scan can prove it
(dest / "_meta" / "docs").mkdir(parents=True)
(dest / "_meta" / "docs" / "README.txt").write_text("snapshot; skip when scanning\n")
(dest / "_inbox" / "work").mkdir(parents=True)

copied = []
for p in picked:
    artist = p.parent.name
    album = p.name
    target = dest / artist / album
    target.mkdir(parents=True)
    files = []
    for name in sorted(os.listdir(p)):
        srcf = p / name
        if not srcf.is_file():
            continue
        ext = srcf.suffix.lower()
        if ext in AUDIO or name.lower() in {"cover.jpg", "cover.png", "folder.jpg", "album.yaml", "files.tsv"}:
            if name.startswith("."):
                continue
            shutil.copy2(srcf, target / name)
            if ext in AUDIO:
                files.append(name)
    # Always write fresh sidecars from the copied files (don't reuse a foreign album.yaml).
    rows = []
    for name in files:
        fp = target / name
        digest = sha256(fp)
        mime = {".flac": "audio/flac", ".mp3": "audio/mpeg", ".m4a": "audio/mp4", ".ogg": "audio/ogg", ".opus": "audio/opus", ".wav": "audio/wav"}.get(fp.suffix.lower(), "application/octet-stream")
        rows.append("%s\t%d\t%s\t%s" % (name, fp.stat().st_size, digest, mime))
    (target / "files.tsv").write_text("\n".join(rows) + "\n")
    sl = slug(artist + "-" + album)
    # album_id is filled by tbased (UUID5 of library:slug) if we leave it blank; write a slug id.
    (target / "album.yaml").write_text(
        "schema: music-archive.album/v1\n"
        "id: %s\n"
        "title: %s\n"
        "root: %s\n"
        "path: %s/%s\n"
        "music:\n"
        "  album_artist: %s\n"
        "  tracks: []\n" % (sl, album, lib_id, artist, album, artist)
    )
    copied.append("%s/%s (%d files)" % (artist, album, len(files)))

print("fixture: %s" % dest)
print("library id: %s" % lib_id)
for line in copied:
    print("  ", line)
print("add with:  trillium-base music library add library %s" % dest)
print("then:      trillium-base music scan --wait")
PY
