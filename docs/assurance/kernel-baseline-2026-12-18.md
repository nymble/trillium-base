<!--
Copyright (C) 2026 Paul Lambert
SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
-->
# Kernel and security baseline, 2026-12-18

Read-only capture of the lab unit on 2026-12-18, the proposed hardening and its effect on
real-time audio, and the package trust tiers and pod boundaries. Nothing on the unit was
changed for this capture. Related: [os-hardening.md](os-hardening.md),
[performance-realtime.md](performance-realtime.md),
[first-product-security-process.md](first-product-security-process.md),
[../../kernel/trillium-rt.fragment](../../kernel/trillium-rt.fragment).

## 1. Live baseline (lab unit, 2026-12-18)

| Item | Observed |
| --- | --- |
| Kernel | `6.18.60-trillium-rt+` (PREEMPT_RT), custom build of the stock 6.18.60 RT config plus `kernel/trillium-rt.fragment` |
| OS | Debian 13.7 (trixie), root on SD card |
| Bootloader | 2025-08-28; 2026-10-30 available |
| Command line | `isolcpus=managed_irq,domain,3 irqaffinity=0-2 nohz_full=3 rcu_nocbs=3 panic=10` |
| Real-time audio | tbased audio thread FIFO 83 on CPU 3; PipeWire data loop FIFO 88; `@audio` rtprio 95; 48 kHz, quantum 64 |
| CPU governor | `performance` on all four cores, 2.4 GHz |
| CPU mitigations | Spectre v1 (pointer sanitization), Spectre v2 (CSV2, BHB), SSB (prctl); others "Not affected" |
| Active LSMs | `capability` only; AppArmor is built but not enabled |
| Boot time | 22.5 s (NetworkManager-wait-online 8.4 s, fstrim 3.3 s) |

### Kernel configuration

| Already on | Off |
| --- | --- |
| STACKPROTECTOR_STRONG, INIT_STACK_ALL_ZERO, RANDOMIZE_BASE, RANDOMIZE_KSTACK_OFFSET, STRICT_KERNEL_RWX, STRICT_MODULE_RWX, UNMAP_KERNEL_AT_EL0, ARM64_PTR_AUTH, ARM64_BTI, SECCOMP_FILTER, MODULE_SIG (SHA-512, not forced), BPF_UNPRIV_DEFAULT_OFF; USERFAULTFD and PROC_KCORE off | FORTIFY_SOURCE, HARDENED_USERCOPY, INIT_ON_ALLOC/FREE_DEFAULT_ON, SLAB_FREELIST_RANDOM, SLAB_FREELIST_HARDENED, SHUFFLE_PAGE_ALLOCATOR, LIST_HARDENED, BUG_ON_DATA_CORRUPTION, SHADOW_CALL_STACK, CFI_CLANG, SECURITY_LANDLOCK, SECURITY_YAMA, SECURITY_LOCKDOWN_LSM, MODULE_SIG_FORCE, STRICT_DEVMEM |

Still on and worth reducing later: IO_URING, COMPAT (32-bit), DEVMEM, DEBUG_FS, FTRACE, KPROBES.

### Runtime settings

| Setting | Observed | Baseline |
| --- | --- | --- |
| `kernel.kptr_restrict` | 0 | 2 |
| `kernel.dmesg_restrict` | 0 | 1 |
| `kernel.yama.ptrace_scope` | not available (Yama off) | 1 |
| `kernel.unprivileged_bpf_disabled` | 2 | 2 |
| `kernel.io_uring_disabled` | 0 | 2 |
| `kernel.sysrq` | 438 | lab decision |
| `net.ipv4.conf.all.rp_filter` | 0 | 1 |
| ICMP redirects accepted/sent | 1 | 0 |
| `fs.suid_dumpable`, `fs.protected_*`, ASLR | already safe | unchanged |

Loaded modules: 96. Bluetooth (bluetooth, hci_uart, btbcm, bnep, rfcomm) is loaded and
Bluetooth `AutoEnable` is left at the default. brcmfmac, cifs (read-only NAS music share),
nf_tables and algif_hash/algif_skcipher are loaded. The only modprobe blacklist is 8192cu.

systemd exposure (`systemd-analyze security`): `tbased.service` 2.1 (OK),
`tbase-privd.service` 5.4 (MEDIUM, privileged helper by design),
`trillium-cpu-isolation.service` 9.6 (UNSAFE).

### Packages and updates

- 1,866 packages installed, from the Debian trixie, trixie-updates and trixie-security archives and the Raspberry Pi archive.
- 164 updates pending, 53 of them security updates (dbus, krb5, webkit2gtk, imagemagick, libheif, samba libraries, unbound, ruby, zstd, passwd and others).
- No automatic updates installed (unattended-upgrades, needrestart absent). Decision: pending security updates are shown read-only for manual approval; nothing installs automatically.
- The Raspberry Pi kernel packages have moved to 6.18.65. The custom kernel is not updated by apt and must be rebuilt.
- Extras beyond a music appliance: cups and cups-browsed, ModemManager, labwc and wayvnc, bluez, imagemagick, ruby.

## 2. Hardening and real-time performance matrix

| Change | Where | Cost for audio | Plan |
| --- | --- | --- | --- |
| FORTIFY_SOURCE, HARDENED_USERCOPY | kernel fragment | compile-time or small bounds checks | add now, verify with the RT gate |
| SLAB_FREELIST_RANDOM/HARDENED, SHUFFLE_PAGE_ALLOCATOR, LIST_HARDENED, BUG_ON_DATA_CORRUPTION | kernel fragment | negligible | add now, verify with the RT gate |
| STRICT_DEVMEM | kernel fragment | none | add now |
| Landlock, Yama, AppArmor enabled (`lsm=landlock,yama,apparmor,capability`) | kernel fragment + command line | none on the audio path | add now, verify with the RT gate |
| COMPAT=n | kernel fragment | none | add now |
| kptr/dmesg restrict, ptrace scope, io_uring off, rp_filter, redirects off | sysctl baseline rendered by `tbase_core::hardening` | none | report drift now; apply later as a confirmed step |
| Bluetooth blacklist unless BLE MIDI is enabled; unused protocol and filesystem modules | modprobe baseline rendered by `tbase_core::hardening` | none | report drift now |
| INIT_ON_ALLOC/FREE_DEFAULT_ON | kernel | zeroes every allocation and free; can add jitter | benchmark first |
| SHADOW_CALL_STACK | kernel | small | benchmark first |
| CFI_CLANG | kernel | needs a Clang kernel build | later |
| Lockdown, forced module signing | kernel | none, but needs signing keys and release pipeline | later |

Kept on purpose: PREEMPT_RT, NO_HZ_FULL, RCU_NOCB, IP_MULTICAST (mDNS, AirPlay, AES67/SAP),
USB audio, vfat and exfat (boot partition and drives), cifs (NAS music share).

Real-time acceptance gate for any kernel candidate, on the same unit and quantum (64):
cyclictest max on CPU 3, xruns, DAC ring fill, MIDI-to-synth latency and AES67 round trip
stay within [performance-realtime.md](performance-realtime.md). The stock RT kernel stays as
rollback (`kernel=kernel8_rt.img`). Installing or booting a new kernel, and the bootloader
update, need owner approval.

Speed-up candidates: rebuild the custom kernel on 6.18.65; take NetworkManager-wait-online
out of the boot path of the console and audio units; move fstrim to its timer; NVMe boot on
the second build.

## 3. Tooling in this change (read-only)

- `trillium-base security status [--json] [--ble-midi on|off]`: kernel, LSM list, sysctl and module drift, managed files, pending updates with security updates marked.
- `trillium-base security dry-run`: the baseline files that would be written; writes nothing.
- `trillium-base security render`: prints the baseline sysctl and modprobe files.
- `trillium-base security updates`: pending updates from the cached package lists; never refreshes or installs.
- `trillium-base security stage-apply DIR` / `stage-revert DIR`: write or remove the baseline files under a staging directory; refuses `/`.
- `GET /api/v1/security/status`: the same status as JSON, behind the console's normal authentication.
- `trillium-base security gate`: validates the CVE gate policy, the VEX file and cargo-deny review dates.

Applying the baseline to a live unit is a later step through the privileged helper, with
confirmation. Nothing applies automatically.

## 4. Package trust tiers and pod boundaries

| Tier | What | Patching | Where it runs |
| --- | --- | --- | --- |
| T0 | Our own Rust code | us, through CI and the CVE gate | base platform or pod |
| T1 | Packages maintained by Debian or Raspberry Pi security, from signed archives | distributor security updates, approved manually | base platform |
| T2 | Reviewed upstream source builds, pinned and checksum or signature verified (for example shairport-sync, nqptp, Cabbage) | us, by rebuilding | base platform or pod |
| T3 | Unreviewed or binary-only third-party code | upstream only | pod sandbox only, flagged in the console |

- **Base platform:** the minimal set needed to boot, network, play audio (PipeWire/ALSA), manage storage, run the console and privileged helper, and apply signed updates. It is covered by the image SBOM and the CVE gate.
- **Pods:** optional or heavy capabilities (synths and instruments, spoken-word tooling, SDR and packet radio, local AI, library tooling) ship as signed pods or app bundles, installed only when needed. Each pod carries its own SBOM, signature, declared permissions (network, devices, real-time CPU) and sandbox profile, runs as its own user and unit with no network unless declared, and removes its packages and CVE exposure when uninstalled. The app manifest in [../app-manager.md](../app-manager.md) is the starting point.
- **Updates change posture:** installing, removing or updating a pod changes the installed set, so the exposure is recomputed from the SBOMs. Platform updates bring a new base SBOM and VEX file. The console shows pending security updates for manual approval.
