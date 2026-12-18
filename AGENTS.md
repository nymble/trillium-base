<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Instructions for coding agents

Trillium Base is a real-time, security-hardened Raspberry Pi 5 distribution: the Rust console
`tbased`, its CLI `tbasectl` (`trillium-base`), the privileged helper `tbase-privd`, and an
rpi-image-gen image recipe. The document index is [docs/README.md](docs/README.md).

**This repository is public.** Do not commit secrets, LAN addresses, MAC addresses, device serials or
personal names (write "the owner"). Keep local knowledge out too: paths on someone's computer, their machines and
host names, the parts they own. It belongs in each person's own agent settings, such as `~/.claude/CLAUDE.md`.

## Needs the owner's approval, each one separately

An approval covers one action. It does not carry over to the next step or the next release.

| Action | Notes |
| --- | --- |
| Build an SD image | `image/build.sh`; `image/VERSION` changes on `main` only with this approval |
| Push a tag | |
| Publish a GitHub release | `tools/release.sh --publish ...`; `--local` publishes nothing |
| Deploy the product website | The site lives in another repository |
| Flash a card, provision or wipe a drive, change the bootloader (EEPROM) | [docs/install-and-first-boot.md](docs/install-and-first-boot.md) |
| Merge to `main` | Work on a branch and open a pull request |

## Where to build

| What | Where |
| --- | --- |
| Tests and app binaries | `build/linux-arm64/build.sh test` or `release`: a pinned arm64 container, run with Docker on an arm64 computer. Do not compile on a unit's SD card |
| App release | `tools/release.sh`. Its `--build-host` option compiles on an arm64 Linux host over SSH |
| Kernel `.deb` | `kernel/build-deb.sh WORKDIR` on Linux ([kernel/README.md](kernel/README.md)) |
| SD image | `image/build.sh` on native arm64 Debian 13 with `CAP_SYS_ADMIN`: a VM, a container or a spare Pi 5 ([docs/image.md](docs/image.md)) |

Before a pull request, in `rust/`: `cargo fmt --all --check`,
`cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked`.
CI also runs an aarch64 build and `cargo deny`.

## Working on a running unit

- Read-only checks are fine. Ask before a reboot, a deploy, a kernel or `/boot/firmware` change, or anything
  that stops playback or changes a volume.
- The console runs as the unprivileged account `tbase` (home `/var/lib/tbase`), not as `lab`
  ([privilege separation](docs/assurance/privilege-separation.md)).
- Deploy procedure and lock: [docs/assurance/robustness-and-ops.md](docs/assurance/robustness-and-ops.md).

## Conventions

- Sign off every commit (`git commit -s`, see [CONTRIBUTING.md](CONTRIBUTING.md)).
- New files carry the copyright and SPDX header used by their neighbours.
- Code moves between machines by git only, never by copying a working tree.
- A hardening fix is a repeatable routine in the code with a check that fails when it is removed, not
  a command run once on a unit ([requirements](docs/assurance/requirements.md)).
- Docs say what was tested, on what hardware and when. Mark anything else "not tested".
