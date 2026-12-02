// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! tbase-fw: stand-alone firmware updater for Trillium USB boards (see the crate docs).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = tbase_firmware::cli::run(&args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
