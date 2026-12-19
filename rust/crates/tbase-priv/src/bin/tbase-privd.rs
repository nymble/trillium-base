// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! tbase-privd: the privileged helper and its provisioning routine.
//!
//!   tbase-privd serve                       run the helper (started by tbase-privd.socket)
//!   tbase-privd call '<request json>'       send one request (as the console's account)
//!   tbase-privd provision [--apply|--rollback|--status] [--from-user NAME] [--bin-dir DIR]
//!   tbase-privd units                       print the unit files provisioning writes
//!   tbase-privd install-job PLAN            run an armed NVMe install (only as tbase-install.service)
//!   tbase-privd system-update-job           write a checked system release into the idle slot
//!   tbase-privd system-update-stage DIR     (root) put a system release from DIR into the update inbox
//!   tbase-privd slot-commit                 at start: commit a healthy trial slot (tbase-slot-commit.service)

use std::path::PathBuf;
use std::time::Duration;

use tbase_priv::{client, provision, server, Request};

fn usage() -> ! {
    eprintln!("usage: tbase-privd serve | call '<request json>' [--principal P] | provision [--apply|--rollback|--status] [--from-user NAME] [--bin-dir DIR] | units | install-job PLAN | system-update-job | system-update-stage DIR | slot-commit");
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    match args.first().map(|s| s.as_str()) {
        Some("serve") => {
            if let Err(e) = server::serve() {
                eprintln!("tbase-privd: {e}");
                std::process::exit(1);
            }
        }
        Some("system-update-job") => std::process::exit(tbase_priv::sysupdate::job_main()),
        Some("system-update-stage") => {
            let Some(d) = args.get(1) else { usage() };
            match tbase_priv::sysupdate::stage_from(d) {
                Ok(m) => println!("{m}"),
                Err(e) => {
                    eprintln!("tbase-privd: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("slot-commit") => std::process::exit(tbase_priv::sysupdate::commit_at_boot()),
        Some("install-job") => {
            let Some(p) = args.get(1) else { usage() };
            std::process::exit(tbase_priv::install::job_main(p));
        }
        Some("call") => {
            let Some(j) = args.get(1) else { usage() };
            let req: Request = match serde_json::from_str(j) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("not a request: {e}");
                    std::process::exit(2);
                }
            };
            let principal = value("--principal").unwrap_or_else(|| "cli".into());
            match client::call(&principal, req, None, Duration::from_secs(600)) {
                Ok(v) => println!("{v}"),
                Err(e) => {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": false, "class": e.class, "error": e.error })
                    );
                    std::process::exit(1);
                }
            }
        }
        Some("provision") => {
            if flag("--status") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&provision::status()).unwrap()
                );
                return;
            }
            let r = if flag("--rollback") {
                provision::rollback()
            } else {
                provision::apply(&provision::Options {
                    from_user: value("--from-user").unwrap_or_else(|| "lab".into()),
                    bin_dir: value("--bin-dir").map(PathBuf::from),
                    apply: flag("--apply"),
                })
            };
            match r {
                Ok(steps) => {
                    if steps.is_empty() {
                        println!("nothing to do");
                    }
                    for s in steps {
                        println!("- {s}");
                    }
                    if !flag("--apply") && !flag("--rollback") {
                        println!("dry run: add --apply to make these changes");
                    }
                }
                Err(e) => {
                    eprintln!("provision: {e}");
                    std::process::exit(1);
                }
            }
        }
        Some("units") => {
            let uid = server::lookup_user(tbase_priv::SERVICE_USER)
                .map(|x| x.0)
                .unwrap_or(999);
            println!(
                "{}\n{}\n{}",
                provision::privd_socket_unit(),
                provision::privd_service_unit(),
                provision::console_unit(uid)
            );
        }
        _ => usage(),
    }
}
