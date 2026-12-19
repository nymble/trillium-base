// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! `trillium-base security ...`: read-only hardening status, dry run, rendered baseline
//! files, pending security updates, and CVE gate / VEX validation. Included into tbasectl.
//! Nothing here changes the system, installs packages or contacts the network.

use std::path::{Path, PathBuf};

use tbase_core::hardening::{self, Options, Roots};

const USAGE: &str = "usage: trillium-base security [status | dry-run | render | updates | gate] [--json] [--ble-midi on|off]
  status     kernel, sysctl and module drift from the hardening baseline, managed files, pending updates (read-only)
  dry-run    the baseline files that would be written and the drift they address; writes nothing
  render     print the baseline sysctl and modprobe files
  updates    pending package updates from the cached lists, security updates marked (read-only, never installs)
  stage-apply DIR [--ble-midi on|off]    write the baseline files under staging directory DIR (never /)
  stage-revert DIR                       remove the staged baseline files under DIR (never /)
  gate       validate the CVE gate policy, the VEX file and cargo-deny ignore review dates
             [--policy FILE] [--vex FILE] [--deny FILE] [--today YYYY-MM-DD]
  --ble-midi on|off   override the detected BLE MIDI state (Bluetooth is blacklisted unless BLE MIDI is enabled)";

fn repo_file(rel: &str) -> PathBuf {
    // Look in the current directory and its parents, so the gate runs from the repo root or rust/.
    let mut d = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    loop {
        let p = d.join(rel);
        if p.exists() {
            return p;
        }
        if !d.pop() {
            return PathBuf::from(rel);
        }
    }
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut ble = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ble-midi" => {
                ble = Some(match args.get(i + 1).map(|s| s.as_str()) {
                    Some("on") => true,
                    Some("off") => false,
                    _ => return Err("--ble-midi needs on or off".into()),
                });
                i += 1;
            }
            "--json" => {}
            other
                if other.starts_with("--")
                    && !matches!(
                        other,
                        "--policy" | "--vex" | "--deny" | "--today" | "--root"
                    ) =>
            {
                return Err(format!("unknown option {other}"));
            }
            "--policy" | "--vex" | "--deny" | "--today" => i += 1,
            _ => {}
        }
        i += 1;
    }
    Ok(Options {
        ble_midi: ble.unwrap_or_else(hardening::detect_ble_midi),
    })
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn gate(args: &[String], json: bool) -> Result<bool, String> {
    let policy_path = flag_value(args, "--policy")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_file("security/cve-gate.toml"));
    let vex_path = flag_value(args, "--vex")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_file("security/vex.openvex.json"));
    let deny_path = flag_value(args, "--deny")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_file("rust/deny.toml"));
    let today = match flag_value(args, "--today") {
        Some(d) => tbase_core::cve_gate::parse_date(&d).ok_or("--today must be YYYY-MM-DD")?,
        None => tbase_core::cve_gate::today_utc(),
    };
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let policy = tbase_core::cve_gate::parse_policy(&read(&policy_path)?)?;
    let vex = tbase_core::cve_gate::validate_vex(&read(&vex_path)?, &policy, today)?;
    let deny_errors = tbase_core::cve_gate::check_deny_ignores(&read(&deny_path)?, today);
    let ok = vex.errors.is_empty() && deny_errors.is_empty();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": ok,
                "mode": policy.mode,
                "vex_statements": vex.statements,
                "vex_expired": vex.expired,
                "vex_errors": vex.errors,
                "vex_warnings": vex.warnings,
                "deny_errors": deny_errors,
            }))
            .unwrap_or_default()
        );
    } else {
        println!("policy: {} (mode {})", policy_path.display(), policy.mode);
        println!(
            "vex: {} ({} statements, {} expired)",
            vex_path.display(),
            vex.statements,
            vex.expired
        );
        for w in &vex.warnings {
            println!("  warning: {w}");
        }
        for e in vex.errors.iter().chain(deny_errors.iter()) {
            println!("  error: {e}");
        }
        println!("gate files: {}", if ok { "valid" } else { "INVALID" });
    }
    // The validator fails on invalid or expired files in both modes. Report-only
    // behaviour is the CI caller's choice (continue-on-error), not a silent pass here.
    let _ = &policy.mode;
    Ok(ok)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let json = args.iter().any(|a| a == "--json");
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("status");
    let rest = if args.is_empty() { args } else { &args[1..] };
    match cmd {
        "status" => {
            let opts = options(rest)?;
            let st = hardening::status(&Roots::live(), opts, hardening::pending_updates());
            if json {
                println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
            } else {
                print!("{}", hardening::format_status(&st));
            }
            Ok(())
        }
        "dry-run" => {
            let opts = options(rest)?;
            let v = hardening::dry_run(&Roots::live(), opts);
            if json {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                println!("dry run: nothing is written");
                for f in v["files"].as_array().into_iter().flatten() {
                    println!(
                        "\n== {} ({}) ==",
                        f["path"].as_str().unwrap_or(""),
                        f["state"].as_str().unwrap_or("")
                    );
                    print!("{}", f["contents"].as_str().unwrap_or(""));
                }
                println!("\ndrift now: {}", v["drift_count"]);
            }
            Ok(())
        }
        "render" => {
            let opts = options(rest)?;
            for (rel, contents) in hardening::rendered_files(opts) {
                println!("== /{rel} ==");
                print!("{contents}");
            }
            Ok(())
        }
        "updates" => {
            let u = hardening::pending_updates();
            if json {
                println!("{}", serde_json::to_string_pretty(&u).unwrap_or_default());
            } else if u.available {
                println!("{} pending, {} security ({})", u.total, u.security, u.note);
                for p in &u.packages {
                    println!(
                        "  {:<9} {:<40} {} -> {}  [{}]",
                        if p.security { "security" } else { "" },
                        p.package,
                        p.from,
                        p.to,
                        p.suite
                    );
                }
            } else {
                println!("unavailable: {}", u.note);
            }
            Ok(())
        }
        "stage-apply" | "stage-revert" => {
            let dir = rest
                .iter()
                .find(|a| !a.starts_with("--") && !matches!(a.as_str(), "on" | "off"))
                .ok_or("stage-apply and stage-revert need a staging directory")?;
            let opts = options(rest)?;
            let done = hardening::stage_files(Path::new(dir), opts, cmd == "stage-revert")?;
            let verb = if cmd == "stage-revert" {
                "removed"
            } else {
                "wrote"
            };
            for f in &done {
                println!("{verb} {}", Path::new(dir).join(f).display());
            }
            if done.is_empty() {
                println!("nothing to remove");
            }
            println!("staging only: the running system is unchanged");
            Ok(())
        }
        "gate" => {
            if gate(rest, json)? {
                Ok(())
            } else {
                Err("CVE gate files are invalid (enforce mode)".into())
            }
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown security command {other}\n{USAGE}")),
    }
}
