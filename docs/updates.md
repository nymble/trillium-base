<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
# Application updates

Trillium Base units fetch new versions of the console and its tools on their own, check
that they were signed by the Trillium Base release key, install them with the previous
build kept, and undo the install automatically if the console does not come back. The
aim is easy updates for many beta installations; licensing and payment have a hook in the
format but are not built.

What updates cover today: `tbased` (the service, with the web console built in),
`tbasectl` (the `trillium-base` command) and `tbase-fw`. The OS, system packages and the
root-owned helpers in `/usr/local/bin` come from the SD image (and later an apt
repository); media and other content come from the phylos content catalog later. See
[architecture/README.md](architecture/README.md#8-distribution-and-updates).

## How a release looks

A release is a GitHub Release on `nymble/trillium-base` (pre-release = beta channel) with
these assets:

| Asset | What |
| --- | --- |
| `manifest.json` | What the release is and which files it has (below) |
| `manifest.json.minisig` | minisign (Ed25519) signature of `manifest.json` |
| `tbased`, `tbasectl`, `tbase-fw` | aarch64 Linux binaries |

```json
{
  "schema": 1,
  "product": "trillium-base",
  "version": "0.4.0-beta.4",
  "channel": "beta",
  "commit": "abc1234",
  "released": "2026-12-05T12:00:00Z",
  "min_image": "0.3.0-beta.1",
  "arch": "aarch64-linux",
  "notes": "Trillium Base 0.4.0-beta.4",
  "entitlement": { "product": "trillium-base", "tier": "beta", "required": false },
  "files": [
    { "name": "tbased", "install": "tbased", "sha256": "…", "size": 22556304 }
  ]
}
```

- `version` is semver; a unit only moves forward unless you roll back.
- `min_image` is compared with `VERSION_ID` in `/etc/trillium-release` (units built from
  the image). Units without that file (the lab unit) skip the check.
- `install` must be one of `tbased`, `tbasectl`, `tbase-fw`; file names cannot contain
  `/`. Anything else makes the whole manifest invalid.
- `entitlement` is the **licensing hook**: optional, parsed, logged, not enforced. Later a
  unit will hold a signed entitlement token from a licence service, and the updater will
  check `product`/`tier` against it before downloading. Old units that do not know a
  field inside `entitlement` ignore it.

## What a unit does

`trillium-base update apply` (or the console's Install button, or the timer in automatic
mode):

1. Finds the manifest. Source `github:nymble/trillium-base`: stable uses
   `releases/latest/download/manifest.json` (never a pre-release); beta reads the release
   list and takes the newest release with a manifest. A source can also be a direct
   `https://…/manifest.json`. Downloads use curl with HTTPS only (TLS 1.2+, no redirect
   to plain HTTP).
2. Verifies `manifest.json.minisig` with the public key compiled into the build
   (`keys/update-signing.pub`). Nothing in the manifest is used before this passes.
3. Refuses: another product or architecture, an unknown schema, a beta release on a
   stable unit, an image older than `min_image`, and any **downgrade** (older version
   than installed). The same version is "up to date".
4. Calls the entitlement hook (no-op).
5. Downloads each file to `~/.local/share/trillium-base/updates/staged/<version>/` and
   checks size and sha256. One mismatch stops the update with nothing installed.
6. For each file (tbased last): copies the current `~/.local/bin/<name>` to
   `<name>.prev`, then copies the new file next to it and renames it into place. Each
   swap is one atomic rename, so a running binary is never written to.
7. Restarts **only** the `tbased` user service and waits up to 10 s for
   `http://127.0.0.1:8410/` to answer 200.
8. If it does not, puts every `.prev` back, restarts again, and reports the failure.

`trillium-base update rollback` puts the `.prev` builds back the same way (on a unit
updated by hand, it uses whatever `.prev` files exist). Files that did not exist before
the update (an image unit's first update) are removed, so the image's own copy in
`/usr/local/bin` runs again; the image's `tbased.service` prefers `~/.local/bin/tbased`
when it exists.

Only one updater runs at a time (a lock in the state directory). Everything is logged to
`~/.local/share/trillium-base/updates/update.log`, and the last check, the available
version and the last result are in `state.json` next to it.

## Settings

`settings.toml`:

```toml
[updates]
channel = "beta"         # stable | beta (beta also takes pre-releases)
mode = "off"             # off | notify | automatic
window = "03:00-05:00"   # local time for timed checks and installs; "" = any time
source = "github:nymble/trillium-base"   # or an https:// manifest URL
```

- **off**: nothing runs on a timer (the default; a new unit stays off until its owner answers the first-start question).
- **notify**: the timer checks inside the window; Settings shows what is available.
- **automatic**: the timer installs inside the window (health check, automatic rollback).

The console's **Settings → Updates** card shows installed and available versions, the
last check and result, the timer state and the log, with Check now, Install and Roll back.
Install and Roll back run in their own transient user unit (`systemd-run --user`), so the
console restarting does not stop them.

`tbase-update.timer` (hourly, randomised by up to 20 minutes so many units do not arrive
at once) runs `trillium-base update auto`. The console enables it when the mode is not
off and disables it when off. Installed by `scripts/install-console.sh` and the image,
not enabled.

**First start.** On a new unit the console asks "Check for Trillium Base software and firmware
updates?" (see [first-run.md](first-run.md)). Allow sets the mode to `notify` and turns the
firmware release check on; Not now keeps both off. Until answered, `update check` and the timer
refuse with "Not set up yet". A unit that was already set up when it upgraded is never asked and keeps
its mode. After the question is answered, Check now keeps working whatever the mode (it is the
owner's own request); only the timer follows the mode.

API: `GET /api/v1/updates`, `POST /api/v1/updates/check`, `POST /api/v1/updates/apply`,
`POST /api/v1/updates/rollback`. Settings go through `PUT /api/v1/settings` (`updates`).

## Command line

```text
trillium-base update [status]        installed, available, settings, last result
trillium-base update check           fetch and verify the manifest; install nothing
trillium-base update apply           install the newer release (health check, rollback)
trillium-base update rollback        back to the previous build
trillium-base update auto            what the timer runs (obeys mode and window)
  --source URL [--allow-http]        another manifest (local test releases only)
  --json                             status as JSON
```

## Making a release

```sh
tools/release.sh --key SECRET.key --build-host lab@tbase.local --local --out /tmp/rel
tools/release.sh --key SECRET.key --build-host lab@tbase.local --publish prerelease
```

The script builds `tbased`, `tbasectl` and `tbase-fw` on an aarch64 host (CPUs 0–2,
nice) with `TBASE_VERSION` set to the release version, writes `manifest.json`, signs it
with minisign, verifies the signature against `keys/update-signing.pub`, and either
stops (`--local`) or creates the GitHub release (`--publish draft|prerelease|release`;
beta versions must be pre-releases). Publishing needs a clean tree at a commit on
`origin/main` and the owner's approval. The current release is `v0.4.0-beta.4` (a pre-release). The releases for `v0.4.0-beta.2` and `v0.4.0-beta.3` were deleted on 8 December 2026 and their tags kept, so only the latest release is listed.

Testing a release on a unit without publishing it: copy the `--local` directory to the
unit, serve it on loopback (`python3 -m http.server -b 127.0.0.1 8765`), and run
`trillium-base update apply --source http://127.0.0.1:8765/manifest.json --allow-http`.
`--allow-http` is accepted only together with `--source`; the signature and hashes are
still checked.

## Signing keys

- The units trust the key in `keys/update-signing.pub` (compiled in; the image also
  installs it at `/usr/share/trillium-base/update-signing.pub`).
- The key committed today is a **development key**. Its secret half is on the release
  machine only, unencrypted, mode 600, outside the repository.
- **Decision (owner, 8 December 2026):** early signing keys have low security value, so the
  development key may be used in any manner for now (any build, any machine, any pre-release).
  Treat everything signed with it as a test build.
- **Pre-launch item (scheduled):** before the first public release, generate a strong
  production key with a passphrase, keep its secret half offline (for example an encrypted USB
  key in a safe, plus a sealed paper backup of the passphrase), sign releases on a machine that
  has the key only for the signing step, and **rotate the root**: replace
  `keys/update-signing.pub` using the rotation below, so no unit in the field trusts the
  development key. Units that only ever ran test builds need no migration.
- Rotation: ship a release, signed with the old key, whose build trusts both keys
  (`BUILTIN_KEYS` in `tbase-core/src/update.rs`); later releases are signed with the new
  key only.
- A lost or leaked key: units that trust only that key need a manual update (or a new
  image). This is why the production key stays offline.

## Not done yet

- Updating the OS, system packages and root-owned helpers (image + apt repository).
- Licensing and payment (the `entitlement` hook only).
- Delta downloads (each release downloads the full binaries, about 25 MB).
- A staged rollout (a percentage of units first). Channels are the only control today.
