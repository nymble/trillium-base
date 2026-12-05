<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
<!-- Copyright (C) 2026 Paul Lambert -->
# Update signing keys

`update-signing.pub` is the minisign (Ed25519) public key that every Trillium Base
build trusts for application updates. It is compiled into `tbasectl` and `tbased`
(`tbase-core/src/update.rs`) and installed by the image at
`/usr/share/trillium-base/update-signing.pub`.

The key here is a **development** key (id `7B5D612B01BC6B34`). Its secret half lives
only on the release machine, outside the repository. Before the first public release
it is replaced by a production key whose secret half is kept offline; see
[docs/updates.md](../docs/updates.md#signing-keys). Secret keys are never committed.
