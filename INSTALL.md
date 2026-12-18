<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# Install Trillium Base

> The SD card image is in beta and **has not been tested on hardware yet**. Use a spare card.

**You need:** a Raspberry Pi 5 with its 27 W power supply, a microSD card (16 GB or larger), an Ethernet
cable, and an HDMI monitor for the first start. A DAC is optional, but needed for sound.

1. **Download** the `.img.xz` image and its `.sha256` file from
   [Releases](https://github.com/nymble/trillium-base/releases). Check it in the download folder:

   ```sh
   shasum -a 256 -c trillium-base-*.img.xz.sha256
   ```

2. **Write the card** with [Raspberry Pi Imager](https://www.raspberrypi.com/software/): choose
   *Use custom*, the image, then your card. This erases the card.
3. **Start.** Put the card in the Pi, connect Ethernet and HDMI, then power. The first start takes a few minutes.
4. **Pair.** Scan the QR code on the monitor with a phone on the same network, or open the address shown
   there and type the code. A code lasts 5 minutes; restart the Pi for a new one.
5. **Choose.** Trillium Console opens and asks which network features to allow. Nothing is fetched for a feature until you answer.

## No monitor?

Before step 3, copy your SSH **public** key to the card's boot partition as `authorized_keys`
(on a Mac: `cp ~/.ssh/id_ed25519.pub /Volumes/BOOT/authorized_keys`). After the first start, find the unit's name
with `dns-sd -B _trillium-base._tcp` and ask it for a code:

```sh
ssh lab@tbase-xxxx.local trillium-base pair --qr
```

## Next

- [First start and first sound](docs/first-run.md)
- [Move the system to an NVMe drive](docs/install-and-first-boot.md#4-optional-move-the-system-to-nvme)
- [Updates](docs/updates.md) and [security](docs/security.md): keep the unit on a network you trust
- [Image details](docs/image.md), or [build everything yourself](BUILD.md)
