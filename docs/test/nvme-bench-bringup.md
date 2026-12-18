<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Bring-up test plan: headless NVMe bench

For the unit in [hardware configuration C](../hardware.md#configurations): Pi 5, X1002 V1.1,
NVMe, RTC battery, P580 case, no DAC. Written 2026-12-18. **No step has been run yet.**

The plan answers one question: does the base system install from the image, start securely, move to
NVMe and take a signed update, on a unit nobody has set up by hand?

## Approvals

Each of these needs the owner's explicit OK at the time: building the image, flashing the card (T1),
provisioning the drive, which **erases it** (T3), changing the bootloader (T3), and battery charging (T4).

## Known problems to settle first

Found by reading the code and the Raspberry Pi documentation on 2026-12-18, not by testing.

| # | Problem | Effect on this bench | Until it is fixed |
| --- | --- | --- | --- |
| K1 | The image recipe has no `dtparam=pciex1` | The NVMe drive may be invisible to Linux | Add the line to `config.txt` on the card |
| K2 | `tbase-nvme boot-order` does not set `PCIE_PROBE=1` | The bootloader may skip the drive and start the SD card | Set it by hand in T3 |
| K3 | `trillium-pair-qr.service` and `trillium-base pair --qr` run as `lab` and write `lab`'s `pair-code`. Once first boot has moved the console to the account `tbase`, it reads its own | The QR code of the very first boot should work, because that file is copied in the move. Every later code is rejected: on HDMI after a reboot, and from the documented SSH command | Run the command as `tbase` (T1) |
| K4 | `trillium-base update` run as `lab` works on `lab`'s files and cannot reach `tbase-privd` | The update does not reach the running console | Run it as `tbase`, or use the console (T6) |
| K5 | `tbase-nvme` gives the `/data` folders to `lab` | The console account cannot write to them | Record it in T3; decide the owner before anything uses `/data` |

Pull request #37 fixes K3 and K4; they apply only to an image built without it.
K3 blocks a release: an owner who misses the first 5 minutes cannot pair.

In the steps below, `astbase` stands for:

```sh
astbase() { sudo -u tbase env HOME=/var/lib/tbase "$@"; }
```

## T0. Before power

1. Read the SSD model from its label and the cell type from the RTC battery. Record both.
2. Fit the X1002, the SSD and the cooler. Insulate the case where the PCIe ribbon passes.
3. On your computer, check the image file and look inside it, mounted read-only:

   ```sh
   shasum -a 256 -c trillium-base-<version>.img.xz.sha256
   ls etc/ssh/ssh_host_* ; wc -c etc/machine-id        # no host keys; empty or "uninitialized"
   find home root var/lib/tbase -name authorized_keys -size +0 -o -name console-token
   grep -rlE 'BEGIN (OPENSSH|RSA|EC|ENCRYPTED)? ?PRIVATE KEY' etc home root usr/local var/lib
   ```

**Pass:** checksum OK; no host key, machine id, token, authorized key or private key in the image.
Review any `grep` hit by hand: package test data can match.

## T1. First boot from the SD card, no DAC

1. Flash the card. Put one SSH public key in `authorized_keys` on the boot partition and, while K1 is
   open, add `dtparam=pciex1` to `config.txt`.
2. Connect Ethernet and HDMI and power on. Time it from power to login banner and to the console answering.
3. Check the unit:

   ```sh
   cat /etc/trillium-release; uname -r; cat /sys/devices/system/cpu/isolated
   systemctl --failed; systemctl is-system-running
   sudo /usr/local/libexec/trillium-base/tbase-privd provision --status
   curl -s http://localhost:8410/api/v1/info
   tbase-nvme status
   aplay -l; journalctl -b -p warning --no-pager
   ```

4. Pair with the HDMI code of the first boot. Then pair a second browser with a code from
   `ssh lab@<unit> trillium-base pair --qr`. While K3 is open the second one is rejected; use
   `astbase trillium-base pair --qr`.
5. Reboot twice. Each time pair with the new HDMI code, then repeat step 3.

**Pass:** hostname `tbase-xxxx`; kernel `6.18.60-trillium-rt+`; isolated CPU `3`; no failed units;
`console_user` is `tbase`; version and commit match the build; the DAC is reported as "overlay configured,
card not detected"; `tbased` does not restart or log errors in a loop without an audio output; every code pairs.

**Undo:** reflash the card. Nothing else was touched.

## T2. Security baseline

Run on the SD system before anything is installed by hand, and again after T3 on NVMe.

| Check | How | Pass |
| --- | --- | --- |
| Ports, from inside | `sudo ss -tulpn` | Beyond loopback and DHCP: TCP 22, TCP 8410, UDP 5353 and avahi's one random UDP port |
| Ports, from outside | `nmap -p- <unit>` from another machine, with the network owner's OK | Only 22 and 8410 |
| SSH is key only | `sudo sshd -T \| grep -Ei 'passwordauth\|kbdinter\|permitroot'`, then a login with `-o PubkeyAuthentication=no` | Password and keyboard-interactive off; login refused |
| Locked passwords | `sudo passwd -S lab; sudo passwd -S root` | Both `L` |
| Keys are per unit | Host key times and `/etc/machine-id`, compared with the image | Created at first boot |
| Key file removed | `ls /boot/firmware/authorized_keys` | Not there |
| Console access | `GET /api/v1/settings` without a token; with a foreign `Host` header | 401; 403 |
| Console privileges | `systemctl show tbased -p User -p NoNewPrivileges -p CapabilityBoundingSet`; `sudo -u tbase sudo -n true` | `tbase`, `yes`, empty; sudo refused |
| Bluetooth | `bluetoothctl show` | Powered: no |
| Before the first-start questions | `astbase trillium-base firstrun`; watch DNS and outgoing traffic for 10 minutes | Not answered; traffic is only DHCP, DNS, mDNS and time sync |
| After "Not now" to all five | Answer in the console, watch again | No new destinations |
| Installed packages | `tools/sbom.sh --unit lab@<unit>`, compared with the image SBOM | Same packages and versions |

**`tbase-privd` negative suite.** Copy `scripts/privd-negative-test.py` to `/tmp` on the unit, then:

```sh
S=$(date '+%F %T')
sudo -u tbase python3 /tmp/privd-negative-test.py cases
sudo python3 /tmp/privd-negative-test.py dropuid
sudo journalctl -u tbase-privd --since "$S" -o cat | grep -c audit
```

**Pass:** the same result as the record in
[privilege-separation.md](../assurance/privilege-separation.md): every request rejected except the one known no-op
(`fstab-release` of an unknown UUID), with one audit line per request that reached the daemon. On NVMe,
requests naming the root, boot **and `/data`** file systems are all refused, because they share the system disk.

Known and accepted for a test unit: `lab` has passwordless sudo, and the console is plain HTTP.

## T3. NVMe: A/B layout and `/data`

The SD card is only read. It stays in the slot as the rescue system.

1. Check the drive and the bootloader first:

   ```sh
   lspci; sudo lspci -vv | grep LnkSta; lsblk -o NAME,SIZE,MODEL,FSTYPE
   sudo smartctl -a /dev/nvme0
   vcgencmd bootloader_version; sudo rpi-eeprom-update; rpi-eeprom-config
   ```

2. Try the refusals: `provision` without `--confirm`, with the wrong name, and against `/dev/mmcblk0`.
3. Dry run, then provision (**erases the drive**):

   ```sh
   tbase-nvme plan --device /dev/nvme0n1
   sudo tbase-nvme provision --device /dev/nvme0n1 --confirm nvme0n1
   sudo systemctl stop tbased
   sudo tbase-nvme sync --device /dev/nvme0n1 --confirm nvme0n1
   ```

   If the drive already has partitions, stop and ask before adding `--wipe-confirmed nvme0n1`.

4. Save the bootloader configuration to a file off the unit. Add `PCIE_PROBE=1` with
   `sudo rpi-eeprom-config --edit` and reboot. Then set the order and reboot again:

   ```sh
   sudo tbase-nvme boot-order --set 0xf416 --confirm-boot-order
   ```

5. On NVMe: `tbase-nvme status`, `findmnt / /boot/firmware /data`, `lsblk -f`, `ls -ln /data`. Repeat T1 step 3 and T2.
6. Rescue: power off, disconnect the PCIe ribbon, boot. Power off, reconnect, boot.
7. Ten cold boots. Count the ones that start from NVMe.

**Pass:** link at 5 GT/s x1; SMART healthy; every wrong request refused with nothing written; root and boot on
`nvme0n1`; four partitions with the labels in the [guide](../install-and-first-boot.md#4-optional-move-the-system-to-nvme);
slot B formatted, empty and not mounted; `/data` mounted `noatime`; the SD card boots when the drive is absent;
10 of 10 cold boots from NVMe.

**Not covered:** updating slot B and switching slots. The layout exists but the update logic does not
([roadmap](../roadmap-base.md)), so this proves the layout, not A/B updates.

**Undo:** `sudo tbase-nvme boot-order --set 0xf461 --confirm-boot-order` and reboot.

## T4. Clock and RTC battery

1. `cat /proc/driver/rtc; grep . /sys/class/rtc/rtc0/{date,time,battery_voltage,charging_voltage}; timedatectl`.
2. Let the clock sync. Power off, unplug the supply **and** Ethernet, and wait an hour. Boot without
   Ethernet, on HDMI and a keyboard or by reconnecting a network with no internet access.
3. `journalctl -k -b | grep -i rtc`, then compare `date` with a reference clock. Repeat overnight.
4. **Charging, only if the cell is rechargeable.** The official Raspberry Pi battery is a rechargeable
   lithium-manganese cell. A CR2032 is not and must never be charged. With the cell type confirmed, add
   `dtparam=rtc_bbat_vchg=3000000` to `config.txt`, reboot, and check that `charging_voltage` reads 3000000.

**Pass:** the kernel sets the system clock from the RTC; the error after an hour is under 5 seconds; a
pairing code still works and expires on time with no network. `charging_voltage` stays 0 unless step 4 was approved.

## T5. Thermals in the closed case

1. Record idle values after 30 minutes with the lid on: `vcgencmd measure_temp`, `vcgencmd get_throttled`,
   the SSD temperature from `smartctl`, and the room temperature.
2. Load for one hour, sampling each minute: `stress-ng --cpu 4 --vm 2 --vm-bytes 2G --timeout 60m`, with
   reads from the drive at the same time.
3. Run `sudo tbase-bench` straight after, while warm, and `sudo trillium-irq-affinity status`.

**Pass:** `get_throttled` is `0x0` throughout; the SoC stays below 80 °C, where the Pi 5 begins to
throttle; the SSD stays below the warning temperature it reports; no NVMe errors in the kernel log; no NVMe
interrupts on CPU 3. Record CPU 3 latency next to the reference unit's numbers in [latency.md](../latency.md). Also
record whether the lid closes over the cooler and whether the SD slot and J5 can be reached.

## T6. Signed update and rollback

The updater only moves forward, so a unit on a newer image cannot install the published
`0.4.0-beta.4`. Use a local test release one version above the image, signed with the development key and
not published:

```sh
tools/release.sh --key <dev key> --version <image version + 1> --build-host <arm64 host> --local --out /tmp/rel
```

Copy it to the unit, serve it on loopback (`python3 -m http.server -b 127.0.0.1 8765`), answer the first-start
questions, then run `astbase trillium-base update apply --source http://127.0.0.1:8765/manifest.json --allow-http`.

| Case | Pass |
| --- | --- |
| Good release | Installed; `/api/v1/info` shows the new version; pairing and settings kept |
| `update rollback` | The earlier version answers; pairing and settings kept |
| One byte of `manifest.json` changed | Signature refused, nothing installed |
| Manifest signed with another key | Refused, nothing installed |
| One byte of `tbased` changed | Hash refused, nothing installed |
| Version below the installed one, correctly signed | Refused as a downgrade |
| `min_image` above the image, correctly signed | Refused |
| Correctly signed build that does not start | Rolled back by itself; console answers again |
| Power cut during the install | The unit boots and the console answers with one whole version |

After each refusal compare `sha256sum /var/lib/tbase/.local/bin/*` with the values from before. The
public path is tested later, with the first published release newer than the image.

## Order and record

T0, T1, T2, T3, T2 again, T4, T5, T6. Stop at a failure in T1 or T2: the later results depend on them.

Keep raw output outside the repository. Add a results table here with the date, image version, commit, kernel
`.deb` SHA-256, SSD model, bootloader version, and pass or fail per test. Leave out serials, addresses and codes.
