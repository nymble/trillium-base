<!-- Copyright (C) 2026 Paul Lambert -->
<!-- SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial -->
# tbase-spoken-model

The Spoken data model shared by the Trillium Base and the ZPOD: library items, the local-library
manifest (v1), listening state, a hybrid logical clock, and last-write-wins merge of listening
records. Pure Rust, `serde` and `serde_json` only, no C code; checked for
`arm-unknown-linux-musleabihf`.

```toml
# Cargo.toml of a dependent (pin a commit on main; cargo finds the crate by name in the repo)
tbase-spoken-model = { git = "https://github.com/nymble/trillium-base", rev = "<commit>" }
```

Module list, versions and the format rules are in the crate docs (`cargo doc -p tbase-spoken-model`)
and in [`docs/spoken-shared-model.md`](../../../docs/spoken-shared-model.md).

```sh
cargo test -p tbase-spoken-model
cargo check -p tbase-spoken-model --target arm-unknown-linux-musleabihf
```
