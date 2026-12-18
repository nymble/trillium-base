# Trillium Base kernel

What the lab unit runs today, captured read-only, plus the recipe and proposed deltas for
a reproducible Trillium Base kernel. The custom kernel `6.18.60-trillium-rt+` was built
and installed as the default on the lab unit on 2026-12-08, with `nohz_full=3 rcu_nocbs=3`
(see "Installing the Trillium kernel" below and `docs/latency.md` for the numbers).

| File | What |
| --- | --- |
| `configs/6.18.60+rpt-rpi-v8-rt.config` | Full config of the running kernel (`/boot/config-6.18.60+rpt-rpi-v8-rt`), unmodified |
| `snapshots/2026-11-20-lab-unit.txt` | Boot and RT tuning snapshot (`scripts/capture-tuning.sh`, MAC scrubbed) |
| `trillium-rt.fragment` | Proposed config deltas, each with its reason |
| `cmdline-proposed.txt` | Kernel command-line additions for CPU 3 isolation (reference) |
| `irq-affinity.sh` | Steers USB, network, NVMe and PCIe interrupts to CPUs 0-2 at boot (`irq-affinity.service`); never CPU 3 |
| `cpu-isolation.sh` | Applies/reverts CPU 3 isolation: `cmdline.txt` (with backups) + boot service for IRQs, workqueues, kthreads |
| `kernel-deb.sha256` | Checksum of the kernel package that goes into the image |
| `build-deb.sh` | Build recipe: stock config + fragment → `.deb` packages (built 2026-12-08) |

## Running before 2026-12-08 (captured 2026-11-20; stock kernel)

The Pi now boots `6.18.60-trillium-rt+` with `nohz_full=3 rcu_nocbs=3`; the notes below describe the stock kernel it replaced.

- Raspberry Pi 5 Model B Rev 1.1, bootloader 2025-08-28, 32 GB SD card (no NVMe), Debian 13 trixie.
- Kernel `6.18.60+rpt-rpi-v8-rt`, Debian package `linux-image-rpi-v8-rt 1:6.18.60-1+rpt1`:
  the stock Raspberry Pi PREEMPT_RT build, selected with `kernel=kernel8_rt.img` under
  `[pi5]` in `config.txt`. 4K pages (the `v8` flavour; the non-RT `2712` flavour uses 16K),
  `HZ=250`, `NO_HZ_IDLE`, no `NO_HZ_FULL`, modules unsigned, default governor ondemand.
- CPU tuning is userspace only:
  - systemd `CPUAffinity=0-2` (`etc/systemd/system.conf.d/10-cpu-affinity.conf`) keeps
    services off CPU 3; tbased's audio thread is placed on CPU 3.
  - `cpu-performance.service` sets all four cores to `performance` (2.4 GHz).
  - **Kernel isolation** (since 2026-11-20, `cpu-isolation.sh`): `isolcpus=managed_irq,domain,3
    irqaffinity=0-2`; `trillium-cpu-isolation.service` moves movable IRQs, unbound
    workqueues and unbound kthreads to CPUs 0-2 at boot. Only the per-core PMU IRQ remains
    on CPU 3 (1 of 53); timer ticks and IPIs remain until a `NO_HZ_FULL` kernel.
- Limits: `@audio` and `@pipewire` rtprio 95, memlock unlimited / 4 GiB, nice −19.
- PipeWire 1.4.2: 48 kHz, quantum 64 (1.33 ms), min 32, max 1024
  (`etc/pipewire/pipewire.conf.d`). The DAC is an Allo Katana HAT (`allo-katana-dac-audio`),
  onboard audio off.
- No A/B boot: no `autoboot.txt`; one boot partition. One-time trials use `tryboot.txt` (see above).
- Latency (`bench/20261120-*-isolation.txt`, cyclictest on all 4 cores, P95): isolated
  CPU 3 max 9 µs idle / 38 µs under load (before isolation 10 / 58 µs); all cores
  22 / 77 µs (before 20 / 96 µs). Well inside the 1.33 ms period.

## CPU isolation (`cpu-isolation.sh`)

```
sudo sh kernel/cpu-isolation.sh status            # what is applied and booted
sudo sh kernel/cpu-isolation.sh apply --dry-run   # show the new cmdline.txt
sudo sh kernel/cpu-isolation.sh apply             # write it (backup first), install service
sudo reboot
sudo sh kernel/cpu-isolation.sh revert && sudo reboot   # undo
```

- Idempotent: running `apply` again changes nothing.
- Backups: every write keeps `/var/lib/trillium/cmdline-backups/cmdline.txt.<time>`; the first
  original also stays on the boot partition as `cmdline.txt.pre-isolation`, so a card can be
  restored from any computer by copying that file over `cmdline.txt` (no flashing).
- Only adds parameters the running kernel supports (`nohz_full`, `rcu_nocbs` need
  `CONFIG_NO_HZ_FULL` / `CONFIG_RCU_NOCB_CPU`).
- `AUDIO_CPU` and `HOUSEKEEPING` override the defaults (3 and 0-2).
- tbased pins its audio thread to CPU 3 explicitly, which `isolcpus` allows.

## Reproducing the running kernel

The running kernel is a Debian package, so "reproduce" today means: pin
`linux-image-rpi-v8-rt=1:6.18.60-1+rpt1` and keep `configs/` as the record. Building it
from source means fetching the matching `raspberrypi/linux` commit, which the package source
names in `debian/changelog`:

    0b41724521c9adf5399409d02aece6c1df0a4432   (6.18.60, 2026-11-02)

`build-deb.sh` fetches exactly that commit. The kernel on the reference unit was built from the same one:
its package version is `6.18.60-g0b41724521c9-1`. Two builds of it do not give identical files, because the
kernel build makes a new module signing key each time. The image therefore pins the package itself:
`kernel-deb.sha256` holds the checksum of the `.deb` built on 2026-12-08, the one the reference unit runs, and
`image/build.sh` refuses any other. After a rebuild, test the new package and update that file.

## Installing the Trillium kernel

What worked on 2026-12-08, in three tryboot stages and one commit:

1. Install the deb (`dpkg -i linux-image-6.18.60-trillium-rt+_*.deb`). It creates the
   initramfs in `/boot`, but the raspi-firmware hooks skip an unknown flavour, so copy by
   hand to `/boot/firmware`: `kernel8_trillium.img` (the `vmlinuz`) and
   `initramfs8_trillium`. Leave the stock `kernel8_rt.img` and `initramfs8_rt` untouched.
2. Back up first: the boot partition files and `/proc/cmdline` to `backup-<date>/`, and keep
   `config.txt.pre-trillium-<date>` and `cmdline.txt.pre-trillium-<date>` next to the live ones.
3. **Tryboot reads `tryboot.txt` instead of `config.txt`.** With the flag set
   (`sudo reboot '0 tryboot'`) the bootloader loads `/boot/firmware/tryboot.txt` as the whole
   configuration, unless `tryboot_a_b=1`. A `[tryboot]` section inside `config.txt` is never
   read. A first trial that used such a section booted with no kernel line and hung. So
   `tryboot.txt` must be a complete copy of `config.txt` with the changes for that stage.
   The flag is one-shot; a power cycle returns to `config.txt`. In a tryboot boot,
   `/proc/device-tree/chosen/bootloader/tryboot` reads 1.
4. Stage 0: `tryboot.txt` = `config.txt` booting the stock kernel, plus a marker on the
   cmdline (set in a separate cmdline file with `cmdline=`). Reboot with the tryboot flag and
   confirm the marker in `/proc/cmdline`. This proves the mechanism with no risk.
5. Stage 1: the new kernel (`kernel=kernel8_trillium.img`, `initramfs initramfs8_trillium
   followkernel`) with the stock cmdline plus `panic=10 softlockup_panic=1 oops=panic`, so
   a bad boot reboots into the stock kernel instead of hanging.
6. Stage 2: add `nohz_full=3 rcu_nocbs=3`.
7. Commit only after stage 2 is healthy (tbased answers, DAC, Zero, sinks present): put the
   two kernel lines in `[pi5]` of `config.txt`, put the stage 2 cmdline in `cmdline.txt` (the
   committed one keeps only `panic=10` of the trial parameters), and remove any `[tryboot]`
   block from `config.txt`. `tryboot.txt` stays in the `trial-<date>/` folder, not at the top level.

Rollback: set `kernel=kernel8_rt.img` in `config.txt` (and drop the `initramfs` line), or copy the
`*.pre-trillium-<date>` files over `config.txt` and `cmdline.txt` from any computer.

## Building the Trillium kernel

`sh kernel/build-deb.sh WORKDIR` starts from the captured config and merges
`trillium-rt.fragment`. It fails if an option is lost, and builds `bindeb-pkg` with fixed
timestamps. The custom image does not replace `kernel8_rt.img`; it sits beside it as
`kernel8_trillium.img` and `config.txt` selects it. Install it through tryboot as above.
That step changes the boot partition and needs approval.

## In the image

`image/build.sh` ships this kernel as the default (`TBASE_KERNEL_DEB` = the .deb from `build-deb.sh`): the layer installs it beside the stock RT kernel and copies it to `kernel8_trillium.img` and `initramfs8_trillium`; `config.txt` selects it and the command line carries `nohz_full=3 rcu_nocbs=3 panic=10`. `TBASE_KERNEL=stock` builds the stock-kernel variant. The same rollback applies as above. Not yet built or boot-tested (see [../docs/image.md](../docs/image.md)).

## Measuring

- `tbase-bench` (installed at `/usr/local/bin`) runs cyclictest idle and under load and
  writes `bench/<date>-<kernel>.txt`. Compare max latency per CPU, especially CPU 3.
- Xruns: `/api/v1/status` `xruns` and `xrun_rate`, and `pw-top` ERR column. Target: zero
  xruns over a 1-hour soak at quantum 64 with the synth at 32 voices, then try 32.
- Before/after every kernel or cmdline change: same bench, same load, same temperature
  check (`vcgencmd measure_temp`, `get_throttled` = 0x0).
