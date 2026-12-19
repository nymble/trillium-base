// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! OS hardening baseline and read-only security status.
//!
//! The baseline is data: the sysctl values and modprobe blacklists a unit should have
//! (see `docs/assurance/kernel-baseline-2026-12-18.md`). Everything here reads; nothing
//! writes to the running system. The rendered files, the drift report and the dry-run
//! plan are what a later, explicitly confirmed apply step (through the privileged
//! helper) would use. Apply and revert never run from this module.
//!
//! Roots are injectable (`Roots`), so tests use fixture directories instead of `/proc`,
//! `/etc` and `/sys`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

/// File names this baseline owns under `/etc`.
pub const SYSCTL_FILE: &str = "etc/sysctl.d/90-trillium-hardening.conf";
pub const MODPROBE_FILE: &str = "etc/modprobe.d/trillium-hardening.conf";

/// Where the live state is read from. `/` on a unit; a fixture directory in tests.
#[derive(Clone, Debug)]
pub struct Roots {
    pub proc_sys: PathBuf,
    pub etc: PathBuf,
    pub sys_module: PathBuf,
}

impl Roots {
    pub fn live() -> Self {
        Roots {
            proc_sys: PathBuf::from("/proc/sys"),
            etc: PathBuf::from("/etc"),
            sys_module: PathBuf::from("/sys/module"),
        }
    }

    /// A fixture tree: `<dir>/proc/sys`, `<dir>/etc`, `<dir>/sys/module`.
    pub fn under(dir: &Path) -> Self {
        Roots {
            proc_sys: dir.join("proc/sys"),
            etc: dir.join("etc"),
            sys_module: dir.join("sys/module"),
        }
    }
}

/// Options that change the desired state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Options {
    /// BLE MIDI is enabled: Bluetooth modules are not blacklisted.
    pub ble_midi: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SysctlWant {
    pub key: String,
    pub value: String,
    pub why: String,
}

/// The sysctl baseline. Runtime only: none of these changes the audio path.
pub fn sysctl_baseline() -> Vec<SysctlWant> {
    let s = |key: &str, value: &str, why: &str| SysctlWant {
        key: key.into(),
        value: value.into(),
        why: why.into(),
    };
    vec![
        s(
            "kernel.kptr_restrict",
            "2",
            "hide kernel pointers from every user",
        ),
        s(
            "kernel.dmesg_restrict",
            "1",
            "kernel log readable by root only",
        ),
        s(
            "kernel.yama.ptrace_scope",
            "1",
            "ptrace only descendants (needs CONFIG_SECURITY_YAMA and yama in the LSM list)",
        ),
        s(
            "kernel.io_uring_disabled",
            "2",
            "io_uring off for everyone; nothing on the unit uses it (needs a 6.6+ kernel)",
        ),
        s(
            "net.ipv4.conf.all.rp_filter",
            "1",
            "drop packets with spoofed source addresses",
        ),
        s(
            "net.ipv4.conf.default.rp_filter",
            "1",
            "same for interfaces added later",
        ),
        s(
            "net.ipv4.conf.all.accept_redirects",
            "0",
            "ignore ICMP redirects",
        ),
        s(
            "net.ipv4.conf.default.accept_redirects",
            "0",
            "ignore ICMP redirects",
        ),
        s(
            "net.ipv4.conf.all.secure_redirects",
            "0",
            "ignore ICMP redirects",
        ),
        s(
            "net.ipv4.conf.default.secure_redirects",
            "0",
            "ignore ICMP redirects",
        ),
        s(
            "net.ipv4.conf.all.send_redirects",
            "0",
            "the unit is not a router",
        ),
        s(
            "net.ipv4.conf.default.send_redirects",
            "0",
            "the unit is not a router",
        ),
        s(
            "net.ipv6.conf.all.accept_redirects",
            "0",
            "ignore ICMPv6 redirects",
        ),
        s(
            "net.ipv6.conf.default.accept_redirects",
            "0",
            "ignore ICMPv6 redirects",
        ),
    ]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ModuleWant {
    pub module: String,
    pub why: String,
    /// Blacklisted only while BLE MIDI is disabled.
    pub bluetooth: bool,
}

/// Bluetooth modules: blacklisted unless BLE MIDI is enabled.
pub const BLUETOOTH_MODULES: &[&str] = &[
    "bluetooth",
    "btusb",
    "btbcm",
    "hci_uart",
    "bnep",
    "rfcomm",
    "hidp",
];

/// Protocol and filesystem modules the appliance does not use. Ham radio and AX.25 are
/// deliberately not listed: packet radio experiments may load them.
pub const UNUSED_MODULES: &[(&str, &str)] = &[
    ("dccp", "unused transport protocol"),
    ("sctp", "unused transport protocol"),
    ("rds", "unused transport protocol"),
    ("tipc", "unused transport protocol"),
    ("atm", "unused legacy network protocol"),
    ("n-hdlc", "unused line discipline"),
    ("cramfs", "unused filesystem"),
    ("freevxfs", "unused filesystem"),
    ("jffs2", "unused filesystem"),
    ("hfs", "unused filesystem"),
    ("hfsplus", "unused filesystem"),
    ("udf", "unused filesystem"),
];

pub fn module_baseline(opts: Options) -> Vec<ModuleWant> {
    let mut v: Vec<ModuleWant> = BLUETOOTH_MODULES
        .iter()
        .map(|m| ModuleWant {
            module: (*m).into(),
            why: if opts.ble_midi {
                "BLE MIDI enabled: Bluetooth allowed".into()
            } else {
                "Bluetooth off unless BLE MIDI is enabled".into()
            },
            bluetooth: true,
        })
        .filter(|_| !opts.ble_midi)
        .collect();
    v.extend(UNUSED_MODULES.iter().map(|(m, why)| ModuleWant {
        module: (*m).into(),
        why: (*why).into(),
        bluetooth: false,
    }));
    v
}

const HEADER: &str =
    "# Managed by Trillium Base hardening (tbase_core::hardening). Do not edit by hand.\n";

pub fn render_sysctl() -> String {
    let mut out = String::from(HEADER);
    for w in sysctl_baseline() {
        out.push_str(&format!("# {}\n{} = {}\n", w.why, w.key, w.value));
    }
    out
}

pub fn render_modprobe(opts: Options) -> String {
    let mut out = String::from(HEADER);
    if opts.ble_midi {
        out.push_str("# BLE MIDI enabled: Bluetooth modules are not blacklisted.\n");
    }
    for w in module_baseline(opts) {
        out.push_str(&format!(
            "# {}\nblacklist {}\ninstall {} /bin/false\n",
            w.why, w.module, w.module
        ));
    }
    out
}

/// `(relative path under /, contents)` of the files the baseline would install.
pub fn rendered_files(opts: Options) -> Vec<(String, String)> {
    vec![
        (SYSCTL_FILE.into(), render_sysctl()),
        (MODPROBE_FILE.into(), render_modprobe(opts)),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Drift {
    Ok,
    Differs,
    /// The kernel does not expose this key (feature not built or not enabled).
    Unavailable,
}

#[derive(Clone, Debug, Serialize)]
pub struct SysctlStatus {
    pub key: String,
    pub want: String,
    pub current: Option<String>,
    pub state: Drift,
    pub why: String,
}

fn sysctl_path(roots: &Roots, key: &str) -> PathBuf {
    roots.proc_sys.join(key.replace('.', "/"))
}

pub fn sysctl_status(roots: &Roots) -> Vec<SysctlStatus> {
    sysctl_baseline()
        .into_iter()
        .map(|w| {
            let current = std::fs::read_to_string(sysctl_path(roots, &w.key))
                .ok()
                .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "));
            let state = match &current {
                None => Drift::Unavailable,
                Some(c) if *c == w.value => Drift::Ok,
                Some(_) => Drift::Differs,
            };
            SysctlStatus {
                key: w.key,
                want: w.value,
                current,
                state,
                why: w.why,
            }
        })
        .collect()
}

#[derive(Clone, Debug, Serialize)]
pub struct ModuleStatus {
    pub module: String,
    pub loaded: bool,
    /// Listed as `blacklist` in any file under the modprobe directories.
    pub blacklisted: bool,
    pub bluetooth: bool,
    pub why: String,
}

fn modprobe_dirs(roots: &Roots) -> Vec<PathBuf> {
    // Later directories do not override earlier ones for blacklist lines: any blacklist counts.
    vec![
        roots.etc.join("modprobe.d"),
        roots.etc.join("../run/modprobe.d"),
        roots.etc.join("../usr/lib/modprobe.d"),
        roots.etc.join("../lib/modprobe.d"),
    ]
}

/// Modules blacklisted by `blacklist NAME` lines in modprobe configuration.
pub fn blacklisted_modules(roots: &Roots) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for d in modprobe_dirs(roots) {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            if f.extension().and_then(|e| e.to_str()) != Some("conf") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            for line in text.lines() {
                let line = line.split('#').next().unwrap_or("").trim();
                if let Some(rest) = line.strip_prefix("blacklist ") {
                    let name = rest.trim().replace('-', "_");
                    if !name.is_empty() {
                        out.insert(name, f.display().to_string());
                    }
                }
            }
        }
    }
    out
}

pub fn module_loaded(roots: &Roots, module: &str) -> bool {
    roots.sys_module.join(module.replace('-', "_")).exists()
}

pub fn module_status(roots: &Roots, opts: Options) -> Vec<ModuleStatus> {
    let bl = blacklisted_modules(roots);
    let mut v: Vec<ModuleStatus> = module_baseline(opts)
        .into_iter()
        .map(|w| ModuleStatus {
            loaded: module_loaded(roots, &w.module),
            blacklisted: bl.contains_key(&w.module.replace('-', "_")),
            module: w.module,
            bluetooth: w.bluetooth,
            why: w.why,
        })
        .collect();
    if opts.ble_midi {
        // Report Bluetooth as allowed, so the toggle is visible in the status.
        for m in BLUETOOTH_MODULES {
            v.push(ModuleStatus {
                module: (*m).into(),
                loaded: module_loaded(roots, m),
                blacklisted: bl.contains_key(*m),
                bluetooth: true,
                why: "BLE MIDI enabled: Bluetooth allowed".into(),
            });
        }
    }
    v
}

/// Is the BLE MIDI app enabled? Read-only: `bluetooth.service` enabled, or a stored
/// app state. `systemctl is-enabled` changes nothing.
pub fn detect_ble_midi() -> bool {
    for args in [
        vec!["is-enabled", "--quiet", "bluetooth.service"],
        vec!["--user", "is-enabled", "--quiet", "bluetooth.service"],
    ] {
        if let Ok(o) = Command::new("systemctl").args(&args).output() {
            if o.status.success() {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Debug, Serialize)]
pub struct PendingUpdate {
    pub package: String,
    pub suite: String,
    pub from: String,
    pub to: String,
    pub security: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PendingUpdates {
    /// `false` when the package manager could not be queried.
    pub available: bool,
    pub note: String,
    pub total: usize,
    pub security: usize,
    pub packages: Vec<PendingUpdate>,
}

/// Parse `apt list --upgradable` output:
/// `pkg/suite version arch [upgradable from: old]`
pub fn parse_apt_upgradable(text: &str) -> Vec<PendingUpdate> {
    let mut v = vec![];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("Listing") {
            continue;
        }
        let Some((name_suite, rest)) = line.split_once(' ') else {
            continue;
        };
        let Some((package, suite)) = name_suite.split_once('/') else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let to = parts.next().unwrap_or("").to_string();
        let from = rest
            .split("upgradable from: ")
            .nth(1)
            .map(|s| s.trim_end_matches(']').trim().to_string())
            .unwrap_or_default();
        v.push(PendingUpdate {
            package: package.to_string(),
            suite: suite.to_string(),
            from,
            to,
            security: suite.contains("security"),
        });
    }
    v
}

/// Pending package updates from the cached package lists. Read-only: it never runs
/// `apt update` and never installs anything. Approval and installation stay manual.
pub fn pending_updates() -> PendingUpdates {
    let out = Command::new("apt")
        .args(["list", "--upgradable"])
        .env("LC_ALL", "C")
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let packages = parse_apt_upgradable(&String::from_utf8_lossy(&o.stdout));
            PendingUpdates {
                available: true,
                note: "from the cached package lists; refresh them to see newer updates. Nothing is installed automatically.".into(),
                total: packages.len(),
                security: packages.iter().filter(|p| p.security).count(),
                packages,
            }
        }
        Ok(o) => PendingUpdates {
            note: format!(
                "apt list failed: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ),
            ..Default::default()
        },
        Err(e) => PendingUpdates {
            note: format!("apt not available: {e}"),
            ..Default::default()
        },
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct KernelInfo {
    pub release: String,
    pub preempt_rt: bool,
    pub lsm: Vec<String>,
    pub lockdown: Option<String>,
}

pub fn kernel_info(roots: &Roots) -> KernelInfo {
    let release = std::fs::read_to_string(roots.proc_sys.join("kernel/osrelease"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let rt_flag = std::fs::read_to_string(roots.sys_module.join("../kernel/realtime"))
        .map(|s| s.trim() == "1")
        .unwrap_or(false);
    let preempt_rt = rt_flag || release.contains("-rt");
    let sec = roots.sys_module.join("../kernel/security");
    let lsm = std::fs::read_to_string(sec.join("lsm"))
        .map(|s| s.trim().split(',').map(|x| x.to_string()).collect())
        .unwrap_or_default();
    let lockdown = std::fs::read_to_string(sec.join("lockdown"))
        .ok()
        .map(|s| s.trim().to_string());
    KernelInfo {
        release,
        preempt_rt,
        lsm,
        lockdown,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FilePlan {
    pub path: String,
    /// `absent`, `same` or `different`.
    pub state: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SecurityStatus {
    pub schema: u32,
    pub options: Options,
    pub kernel: KernelInfo,
    pub sysctl: Vec<SysctlStatus>,
    pub modules: Vec<ModuleStatus>,
    pub files: Vec<FilePlan>,
    pub updates: PendingUpdates,
    pub drift_count: usize,
    pub compliant: bool,
    pub apply_note: String,
}

/// Read-only status against the baseline.
pub fn status(roots: &Roots, opts: Options, updates: PendingUpdates) -> SecurityStatus {
    let sysctl = sysctl_status(roots);
    let modules = module_status(roots, opts);
    let files = rendered_files(opts)
        .into_iter()
        .map(|(rel, want)| {
            let p = roots.etc.join(rel.strip_prefix("etc/").unwrap_or(&rel));
            let state = match std::fs::read_to_string(&p) {
                Err(_) => "absent",
                Ok(c) if c == want => "same",
                Ok(_) => "different",
            };
            FilePlan {
                path: format!("/{rel}"),
                state: state.into(),
            }
        })
        .collect();
    let mut drift = sysctl.iter().filter(|s| s.state != Drift::Ok).count();
    drift += modules
        .iter()
        .filter(|m| {
            let wanted_blacklisted = !(opts.ble_midi && m.bluetooth);
            (wanted_blacklisted && !m.blacklisted) || (wanted_blacklisted && m.loaded)
        })
        .count();
    SecurityStatus {
        schema: 1,
        options: opts,
        kernel: kernel_info(roots),
        sysctl,
        modules,
        files,
        updates,
        drift_count: drift,
        compliant: drift == 0,
        apply_note: "Read-only. Applying the baseline is a separate, confirmed step and never runs automatically.".into(),
    }
}

/// Dry run: the files that would be written and the drift they address. Writes nothing.
pub fn dry_run(roots: &Roots, opts: Options) -> serde_json::Value {
    let st = status(roots, opts, PendingUpdates::default());
    let files: Vec<serde_json::Value> = rendered_files(opts)
        .into_iter()
        .zip(st.files.iter())
        .map(|((rel, contents), f)| {
            serde_json::json!({ "path": format!("/{rel}"), "state": f.state, "contents": contents })
        })
        .collect();
    serde_json::json!({
        "dry_run": true,
        "writes": false,
        "options": opts,
        "files": files,
        "steps_after_writing": [
            "sysctl --system (reload sysctl settings)",
            "blacklist lines take effect for modules loaded later; a reboot clears modules already loaded"
        ],
        "drift_count": st.drift_count,
    })
}

/// Human-readable status.
pub fn format_status(st: &SecurityStatus) -> String {
    let mut o = String::new();
    o.push_str(&format!(
        "kernel: {}{}\n",
        st.kernel.release,
        if st.kernel.preempt_rt {
            " (PREEMPT_RT)"
        } else {
            ""
        }
    ));
    o.push_str(&format!(
        "LSM: {}\n",
        if st.kernel.lsm.is_empty() {
            "unknown".to_string()
        } else {
            st.kernel.lsm.join(",")
        }
    ));
    o.push_str(&format!(
        "BLE MIDI: {}\n",
        if st.options.ble_midi {
            "enabled (Bluetooth allowed)"
        } else {
            "disabled (Bluetooth blacklisted)"
        }
    ));
    o.push_str("\nsysctl\n");
    for s in &st.sysctl {
        let mark = match s.state {
            Drift::Ok => "ok  ",
            Drift::Differs => "drift",
            Drift::Unavailable => "n/a ",
        };
        o.push_str(&format!(
            "  {mark} {:<42} want {:<3} now {}\n",
            s.key,
            s.want,
            s.current.clone().unwrap_or_else(|| "-".into())
        ));
    }
    o.push_str("\nmodules\n");
    for m in &st.modules {
        o.push_str(&format!(
            "  {:<18} loaded={:<5} blacklisted={:<5} {}\n",
            m.module, m.loaded, m.blacklisted, m.why
        ));
    }
    o.push_str("\nmanaged files\n");
    for f in &st.files {
        o.push_str(&format!("  {:<45} {}\n", f.path, f.state));
    }
    o.push_str("\npending package updates\n");
    if st.updates.available {
        o.push_str(&format!(
            "  {} pending, {} security\n",
            st.updates.total, st.updates.security
        ));
        for p in st.updates.packages.iter().filter(|p| p.security) {
            o.push_str(&format!(
                "  security  {:<40} {} -> {}\n",
                p.package, p.from, p.to
            ));
        }
    } else {
        o.push_str(&format!("  unavailable: {}\n", st.updates.note));
    }
    o.push_str(&format!(
        "\ndrift: {} ({})\n{}\n",
        st.drift_count,
        if st.compliant {
            "compliant"
        } else {
            "not compliant"
        },
        st.apply_note
    ));
    o
}

/// Write (`apply`) or remove (`revert`) the managed baseline files under `root`.
///
/// Gated: `root` must be an absolute staging directory other than `/`, so these helpers
/// can never change the running system by accident. Applying to a live unit is a later,
/// explicitly confirmed step through the privileged helper. Returns the paths written
/// or removed, relative to `root`.
pub fn stage_files(root: &Path, opts: Options, revert: bool) -> Result<Vec<String>, String> {
    if !root.is_absolute() {
        return Err(format!("staging root must be absolute: {}", root.display()));
    }
    if root == Path::new("/") || root.components().count() < 2 {
        return Err("refusing to write the live system (/); use a staging directory".into());
    }
    let mut done = vec![];
    for (rel, contents) in rendered_files(opts) {
        let p = root.join(&rel);
        if revert {
            match std::fs::remove_file(&p) {
                Ok(()) => done.push(rel),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", p.display())),
            }
        } else {
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&p, contents).map_err(|e| format!("{}: {e}", p.display()))?;
            done.push(rel);
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fx(PathBuf);
    impl Fx {
        fn new(name: &str) -> Fx {
            let d =
                std::env::temp_dir().join(format!("tbase-hardening-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("proc/sys")).unwrap();
            std::fs::create_dir_all(d.join("etc/modprobe.d")).unwrap();
            std::fs::create_dir_all(d.join("sys/module")).unwrap();
            Fx(d)
        }
        fn roots(&self) -> Roots {
            Roots::under(&self.0)
        }
        fn sysctl(&self, key: &str, val: &str) {
            let p = self.0.join("proc/sys").join(key.replace('.', "/"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, format!("{val}\n")).unwrap();
        }
        fn all_compliant(&self) {
            for w in sysctl_baseline() {
                self.sysctl(&w.key, &w.value);
            }
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }
    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn sysctl_render_has_every_baseline_key() {
        let r = render_sysctl();
        for w in sysctl_baseline() {
            assert!(
                r.contains(&format!("{} = {}\n", w.key, w.value)),
                "{}",
                w.key
            );
        }
        assert!(r.starts_with("# Managed by Trillium Base"));
        for key in [
            "kernel.kptr_restrict = 2",
            "kernel.dmesg_restrict = 1",
            "kernel.yama.ptrace_scope = 1",
            "kernel.io_uring_disabled = 2",
            "net.ipv4.conf.all.rp_filter = 1",
            "net.ipv4.conf.all.accept_redirects = 0",
            "net.ipv6.conf.all.accept_redirects = 0",
        ] {
            assert!(r.contains(key), "{key}");
        }
    }

    #[test]
    fn modprobe_render_blacklists_bluetooth_by_default() {
        let r = render_modprobe(Options { ble_midi: false });
        for m in BLUETOOTH_MODULES {
            assert!(r.contains(&format!("blacklist {m}\n")), "{m}");
            assert!(r.contains(&format!("install {m} /bin/false\n")), "{m}");
        }
        assert!(r.contains("blacklist dccp\n"));
        // packet radio modules stay available
        assert!(!r.contains("ax25"));
    }

    #[test]
    fn modprobe_render_allows_bluetooth_when_ble_midi_enabled() {
        let r = render_modprobe(Options { ble_midi: true });
        for m in BLUETOOTH_MODULES {
            assert!(!r.contains(&format!("blacklist {m}\n")), "{m}");
        }
        assert!(r.contains("BLE MIDI enabled"));
        assert!(r.contains("blacklist sctp\n"));
    }

    #[test]
    fn drift_detected_and_cleared() {
        let fx = Fx::new("drift");
        fx.sysctl("kernel.kptr_restrict", "0");
        fx.sysctl("kernel.dmesg_restrict", "0");
        let st = sysctl_status(&fx.roots());
        let kptr = st.iter().find(|s| s.key == "kernel.kptr_restrict").unwrap();
        assert_eq!(kptr.state, Drift::Differs);
        assert_eq!(kptr.current.as_deref(), Some("0"));
        let yama = st
            .iter()
            .find(|s| s.key == "kernel.yama.ptrace_scope")
            .unwrap();
        assert_eq!(yama.state, Drift::Unavailable);

        fx.all_compliant();
        let st = sysctl_status(&fx.roots());
        assert!(st.iter().all(|s| s.state == Drift::Ok), "{st:?}");
    }

    #[test]
    fn bluetooth_toggle_changes_module_drift() {
        let fx = Fx::new("bt");
        fx.all_compliant();
        fx.write(
            "etc/modprobe.d/trillium-hardening.conf",
            &render_modprobe(Options::default()),
        );
        for (m, _) in UNUSED_MODULES {
            let _ = m;
        }
        // Bluetooth loaded while it should be blacklisted (default): drift.
        std::fs::create_dir_all(fx.0.join("sys/module/bluetooth")).unwrap();
        let off = status(
            &fx.roots(),
            Options { ble_midi: false },
            PendingUpdates::default(),
        );
        let bt = off
            .modules
            .iter()
            .find(|m| m.module == "bluetooth")
            .unwrap();
        assert!(bt.loaded && bt.blacklisted);
        assert_eq!(
            off.drift_count, 1,
            "only the loaded bluetooth module drifts"
        );

        // BLE MIDI enabled: Bluetooth is allowed, so the same state is compliant.
        let on = status(
            &fx.roots(),
            Options { ble_midi: true },
            PendingUpdates::default(),
        );
        assert_eq!(on.drift_count, 0, "{:?}", on.modules);
        assert!(on.compliant);
    }

    #[test]
    fn missing_blacklist_is_drift() {
        let fx = Fx::new("nobl");
        fx.all_compliant();
        let st = status(&fx.roots(), Options::default(), PendingUpdates::default());
        let want = BLUETOOTH_MODULES.len() + UNUSED_MODULES.len();
        assert_eq!(st.drift_count, want);
        assert!(st.files.iter().all(|f| f.state == "absent"));
    }

    #[test]
    fn blacklist_parsing_reads_all_conf_files_and_ignores_comments() {
        let fx = Fx::new("parse");
        fx.write(
            "etc/modprobe.d/a.conf",
            "# blacklist dccp\nblacklist sctp\n",
        );
        fx.write(
            "etc/modprobe.d/b.conf",
            "  blacklist n-hdlc # inline\noptions foo x=1\n",
        );
        fx.write("etc/modprobe.d/ignore.txt", "blacklist atm\n");
        let bl = blacklisted_modules(&fx.roots());
        assert!(bl.contains_key("sctp"));
        assert!(bl.contains_key("n_hdlc"));
        assert!(!bl.contains_key("dccp"));
        assert!(!bl.contains_key("atm"));
    }

    #[test]
    fn dry_run_writes_nothing() {
        let fx = Fx::new("dry");
        let v = dry_run(&fx.roots(), Options::default());
        assert_eq!(v["writes"], false);
        assert_eq!(v["files"].as_array().unwrap().len(), 2);
        assert!(!fx.0.join(SYSCTL_FILE).exists());
        assert!(!fx.0.join(MODPROBE_FILE).exists());
    }

    #[test]
    fn apt_upgradable_parsing_flags_security() {
        let text = "Listing...\nlibdbus-1-3/stable-security 1.16.6-0+deb13u1 arm64 [upgradable from: 1.16.2-2]\nlibfoo/stable 2.0 arm64 [upgradable from: 1.0]\n";
        let v = parse_apt_upgradable(text);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].package, "libdbus-1-3");
        assert!(v[0].security);
        assert_eq!(v[0].from, "1.16.2-2");
        assert_eq!(v[0].to, "1.16.6-0+deb13u1");
        assert!(!v[1].security);
    }

    #[test]
    fn stage_apply_and_revert_only_in_staging_root() {
        let fx = Fx::new("stage");
        let root = fx.0.join("staging");
        assert!(stage_files(Path::new("/"), Options::default(), false).is_err());
        assert!(stage_files(Path::new("relative"), Options::default(), false).is_err());
        let w = stage_files(&root, Options::default(), false).unwrap();
        assert_eq!(w.len(), 2);
        let mp = std::fs::read_to_string(root.join(MODPROBE_FILE)).unwrap();
        assert!(mp.contains("blacklist bluetooth\n"));
        stage_files(&root, Options { ble_midi: true }, false).unwrap();
        let mp = std::fs::read_to_string(root.join(MODPROBE_FILE)).unwrap();
        assert!(!mp.contains("blacklist bluetooth\n"));
        let r = stage_files(&root, Options::default(), true).unwrap();
        assert_eq!(r.len(), 2);
        assert!(!root.join(SYSCTL_FILE).exists());
        assert!(stage_files(&root, Options::default(), true)
            .unwrap()
            .is_empty());
    }
}
