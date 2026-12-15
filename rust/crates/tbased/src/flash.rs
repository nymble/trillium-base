// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! SD card wear: write-rate telemetry and the repeatable flash-longevity settings.
//!
//! status() reads the kernel's block counters and reports what the root card has taken
//! since boot, the average per day, how full it is, and the settings that limit writes.
//! apply() makes those settings true (sysctl dirty limits, a capped journal, a quiet
//! avahi log, no zram writeback to the card, ext4 commit=60). It only changes a file when
//! the content differs, so running it twice is a no-op. Root-owned files go through
//! "sudo -n", and only when the owner runs "trillium-base flash apply --apply".
//! Shared by tbased (GET /api/v1/system/flash) and tbasectl ("trillium-base flash").
#![allow(dead_code)]

use serde_json::{json, Value};
use std::process::{Command, Stdio};

/// Above this average the console warns: an appliance should write far less.
pub const WARN_GB_PER_DAY: f64 = 0.5;
/// Root filesystem fill that warns.
pub const WARN_FILL_PCT: f64 = 80.0;

pub const SYSCTL_PATH: &str = "/etc/sysctl.d/90-tbase-flash.conf";
pub const SYSCTL_CONF: &str =
    "# Trillium Base: start writeback early and cap dirty data, so a large write\n\
# cannot stall a small fsync for seconds (SD card wear and latency).\n\
vm.dirty_background_bytes = 33554432\n\
vm.dirty_bytes = 134217728\n";
pub const JOURNALD_PATH: &str = "/etc/systemd/journald.conf.d/90-tbase-flash.conf";
pub const JOURNALD_CONF: &str =
    "# Trillium Base: a small persistent journal, synced every 5 min, rate limited.\n\
[Journal]\n\
Storage=persistent\n\
SystemMaxUse=32M\n\
RuntimeMaxUse=64M\n\
SyncIntervalSec=5min\n\
RateLimitIntervalSec=30s\n\
RateLimitBurst=200\n";
pub const AVAHI_PATH: &str = "/etc/systemd/system/avahi-daemon.service.d/90-tbase-quiet.conf";
pub const AVAHI_CONF: &str = "# Trillium Base: keep avahi errors, drop its per-query warnings\n\
# (\"not fitting in legacy unicast packet\" repeats tens of thousands of times a day).\n\
# mDNS itself is unchanged.\n\
[Service]\n\
LogLevelMax=err\n";
pub const ZRAM_TIMER: &str = "rpi-zram-writeback.timer";
pub const COMMIT_SECS: u32 = 60;

/// Sectors written from /sys/block/DEV/stat (field 7, 512-byte units).
pub fn parse_sectors_written(stat: &str) -> Option<u64> {
    stat.split_whitespace().nth(6)?.parse().ok()
}

/// Seconds since boot from /proc/uptime.
pub fn parse_uptime(s: &str) -> Option<f64> {
    s.split_whitespace().next()?.parse().ok()
}

/// A /proc/meminfo value in kB.
pub fn meminfo_kb(s: &str, key: &str) -> Option<u64> {
    s.lines()
        .find(|l| l.split(':').next() == Some(key))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// The mount options of / from /proc/mounts.
pub fn root_mount_options(mounts: &str) -> Option<String> {
    mounts.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() >= 4 && f[1] == "/").then(|| f[3].to_string())
    })
}

/// Average gigabytes (10^9 bytes) per day.
pub fn gb_per_day(bytes: u64, uptime_s: f64) -> f64 {
    if uptime_s <= 0.0 {
        return 0.0;
    }
    bytes as f64 / 1e9 / (uptime_s / 86400.0)
}

/// /etc/fstab with commit=SECS added to the root ext4 line, or None when nothing should
/// change. Changes only a line whose mount point is /, type ext4, whose options contain
/// noatime and no commit=; everything else (comments, spacing, other lines) is kept
/// byte for byte. Refuses (None) if there is not exactly one active root line.
pub fn fstab_with_commit(text: &str, secs: u32) -> Option<String> {
    let mut out = String::with_capacity(text.len() + 16);
    let mut edited = 0;
    let mut roots = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\n', '\r']);
        let t = body.trim_start();
        if t.starts_with('#') || t.is_empty() {
            out.push_str(line);
            continue;
        }
        let f: Vec<&str> = t.split_whitespace().collect();
        if f.len() >= 4 && f[1] == "/" {
            roots += 1;
            let opts: Vec<&str> = f[3].split(',').collect();
            if f[2] == "ext4"
                && opts.contains(&"noatime")
                && !opts.iter().any(|o| o.starts_with("commit="))
            {
                // Byte offset of the options field: skip the first three fields.
                let mut pos = body.len() - t.len();
                for fld in &f[..3] {
                    pos += body[pos..].find(fld)? + fld.len();
                }
                let start = pos + body[pos..].find(f[3])?;
                out.push_str(&body[..start]);
                out.push_str(&format!("{},commit={secs}", f[3]));
                out.push_str(&body[start + f[3].len()..]);
                out.push_str(&line[body.len()..]);
                edited += 1;
                continue;
            }
        }
        out.push_str(line);
    }
    (roots == 1 && edited == 1).then_some(out)
}

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(format!(
            "{cmd} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

/// The block device that holds / (mmcblk0p2 -> mmcblk0, nvme0n1p2 -> nvme0n1, sda2 -> sda).
pub fn base_device(part: &str) -> String {
    let dev = part.trim_start_matches("/dev/");
    if dev.contains("mmcblk") || dev.contains("nvme") {
        match dev.rsplit_once('p') {
            Some((a, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => a.to_string(),
            _ => dev.to_string(),
        }
    } else {
        dev.trim_end_matches(|c: char| c.is_ascii_digit())
            .to_string()
    }
}

fn root_device() -> String {
    let m = read("/proc/mounts");
    let part = m
        .lines()
        .find_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 2 && f[1] == "/").then(|| f[0].to_string())
        })
        .unwrap_or_else(|| "mmcblk0p2".into());
    base_device(&part)
}

/// Loop devices whose backing file was deleted (for example an old /var/swap).
pub fn deleted_loops() -> Vec<(String, String)> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir("/sys/block") {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if !n.starts_with("loop") {
                continue;
            }
            let back = read(&format!("/sys/block/{n}/loop/backing_file"));
            let back = back.trim();
            if back.ends_with("(deleted)") {
                v.push((n, back.to_string()));
            }
        }
    }
    v.sort();
    v
}

fn statvfs_pct(path: &str) -> Option<(f64, u64, u64)> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let fr = s.f_frsize as u64;
    let total = s.f_blocks as u64 * fr;
    let avail = s.f_bavail as u64 * fr;
    let used = total.saturating_sub(s.f_bfree as u64 * fr);
    let pct = if used + avail > 0 {
        used as f64 * 100.0 / (used + avail) as f64
    } else {
        0.0
    };
    Some((pct, used, avail))
}

fn journal_bytes() -> u64 {
    let mut t = 0;
    for base in ["/var/log/journal", "/run/log/journal"] {
        if let Ok(rd) = std::fs::read_dir(base) {
            for e in rd.flatten() {
                if let Ok(files) = std::fs::read_dir(e.path()) {
                    t += files
                        .flatten()
                        .filter_map(|f| f.metadata().ok())
                        .filter(|m| m.is_file())
                        .map(|m| m.len())
                        .sum::<u64>();
                }
            }
        }
    }
    t
}

/// True unless the unit is masked, disabled or missing. A unit made by a generator
/// ("generated", as rpi-swap does for the zram timer) cannot be disabled, only masked.
fn timer_enabled(name: &str) -> bool {
    let state = Command::new("systemctl")
        .args(["is-enabled", name])
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    unit_file_on(&state)
}

/// systemctl is-enabled output that means the unit can still start.
pub fn unit_file_on(state: &str) -> bool {
    !matches!(
        state,
        "" | "masked" | "masked-runtime" | "disabled" | "not-found"
    )
}

fn zram_bd_stat(field: usize) -> u64 {
    read("/sys/block/zram0/bd_stat")
        .split_whitespace()
        .nth(field)
        .and_then(|x| x.parse().ok())
        .unwrap_or(0)
}

/// Current wear figures and which longevity settings are in force.
pub fn status() -> Value {
    let dev = root_device();
    let sectors = parse_sectors_written(&read(&format!("/sys/block/{dev}/stat"))).unwrap_or(0);
    let bytes = sectors * 512;
    let up = parse_uptime(&read("/proc/uptime")).unwrap_or(0.0);
    let rate = gb_per_day(bytes, up);
    let (fill, used, avail) = statvfs_pct("/").unwrap_or((0.0, 0, 0));
    let mem = read("/proc/meminfo");
    let vm = |k: &str| {
        read(&format!("/proc/sys/vm/{k}"))
            .trim()
            .parse::<u64>()
            .unwrap_or(0)
    };
    let opts = root_mount_options(&read("/proc/mounts")).unwrap_or_default();
    let journal = journal_bytes();
    let mut warnings = vec![];
    if rate > WARN_GB_PER_DAY {
        warnings.push(format!(
            "{rate:.2} GB/day written to {dev} since boot (aim: under {WARN_GB_PER_DAY} GB/day)"
        ));
    }
    if fill > WARN_FILL_PCT {
        warnings.push(format!("root filesystem {fill:.0}% full"));
    }
    if journal > 64 * 1024 * 1024 {
        warnings.push(format!("journal uses {} MB", journal / 1_000_000));
    }
    let loops: Vec<String> = deleted_loops()
        .into_iter()
        .map(|(n, b)| format!("{n}: {b}"))
        .collect();
    json!({
        "device": dev,
        "written_bytes_since_boot": bytes,
        "written_gb_since_boot": (bytes as f64 / 1e7).round() / 100.0,
        "uptime_days": (up / 864.0).round() / 100.0,
        "gb_per_day": (rate * 1000.0).round() / 1000.0,
        "root_fill_pct": (fill * 10.0).round() / 10.0,
        "root_used_bytes": used,
        "root_avail_bytes": avail,
        "dirty_kb": meminfo_kb(&mem, "Dirty").unwrap_or(0),
        "writeback_kb": meminfo_kb(&mem, "Writeback").unwrap_or(0),
        "journal_bytes": journal,
        "settings": {
            "dirty_background_bytes": vm("dirty_background_bytes"),
            "dirty_bytes": vm("dirty_bytes"),
            "dirty_ratio": vm("dirty_ratio"),
            "dirty_background_ratio": vm("dirty_background_ratio"),
            "sysctl_file": std::path::Path::new(SYSCTL_PATH).exists(),
            "journald_file": std::path::Path::new(JOURNALD_PATH).exists(),
            "avahi_quiet_file": std::path::Path::new(AVAHI_PATH).exists(),
            "root_options": opts,
            "commit_60": opts.split(',').any(|o| o == "commit=60"),
            "noatime": opts.split(',').any(|o| o == "noatime"),
            "zram_writeback_timer_enabled": timer_enabled(ZRAM_TIMER),
            "zram_backing_dev": read("/sys/block/zram0/backing_dev").trim(),
            "zram_pages_on_backing_dev": zram_bd_stat(0),
            "deleted_loop_devices": loops,
        },
        "warnings": warnings,
        "ok": warnings.is_empty(),
    })
}

/// One step of apply: whether it was already in place, and what it covers.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub name: &'static str,
    pub done: bool,
    pub detail: String,
}

fn sudo(args: &[&str]) -> Result<String, String> {
    let mut a = vec!["-n"];
    a.extend_from_slice(args);
    run("sudo", &a)
}

fn sudo_write(path: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    if let Some(d) = std::path::Path::new(path).parent() {
        sudo(&["mkdir", "-p", &d.to_string_lossy()])?;
    }
    let mut c = Command::new("sudo")
        .args(["-n", "tee", path])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("sudo tee {path}: {e}"))?;
    c.stdin
        .take()
        .ok_or("no stdin")?
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())?;
    let o = c.wait_with_output().map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!(
            "sudo tee {path}: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

fn ensure_file(path: &str, want: &str, really: bool) -> Result<bool, String> {
    if read(path) == want {
        return Ok(false);
    }
    if really {
        sudo_write(path, want)?;
    }
    Ok(true)
}

type StepFn = Box<dyn Fn(bool) -> Result<(bool, String), String>>;

fn steps() -> Vec<(&'static str, StepFn)> {
    vec![
        (
            "sysctl dirty limits",
            Box::new(|really| {
                let ch = ensure_file(SYSCTL_PATH, SYSCTL_CONF, really)?;
                let live = read("/proc/sys/vm/dirty_bytes").trim() == "134217728"
                    && read("/proc/sys/vm/dirty_background_bytes").trim() == "33554432";
                if really && (ch || !live) {
                    sudo(&["/usr/sbin/sysctl", "-q", "-p", SYSCTL_PATH])?;
                }
                Ok((
                    ch || !live,
                    format!("{SYSCTL_PATH}: dirty_background_bytes 32 MiB, dirty_bytes 128 MiB"),
                ))
            }),
        ),
        (
            "journald cap",
            Box::new(|really| {
                let ch = ensure_file(JOURNALD_PATH, JOURNALD_CONF, really)?;
                // The active files cannot be vacuumed, so only a journal well past the cap counts.
                let big = journal_bytes() > 64 * 1024 * 1024;
                if really && ch {
                    sudo(&["systemctl", "restart", "systemd-journald"])?;
                }
                if really && (ch || big) {
                    sudo(&["journalctl", "--vacuum-size=32M"])?;
                }
                Ok((
                    ch || big,
                    format!(
                        "{JOURNALD_PATH}: SystemMaxUse=32M, SyncIntervalSec=5min, 200 lines/30 s"
                    ),
                ))
            }),
        ),
        (
            "avahi log level",
            Box::new(|really| {
                let ch = ensure_file(AVAHI_PATH, AVAHI_CONF, really)?;
                if really && ch {
                    sudo(&["systemctl", "daemon-reload"])?;
                    sudo(&["systemctl", "try-restart", "avahi-daemon.service"])?;
                }
                Ok((
                    ch,
                    format!("{AVAHI_PATH}: LogLevelMax=err (mDNS unchanged)"),
                ))
            }),
        ),
        (
            "zram writeback timer",
            Box::new(|really| {
                let on = timer_enabled(ZRAM_TIMER);
                if really && on {
                    sudo(&["systemctl", "mask", "--now", ZRAM_TIMER])?;
                }
                Ok((
                    on,
                    format!("{ZRAM_TIMER} masked (idle swap pages stay in RAM)"),
                ))
            }),
        ),
        (
            "deleted loop files",
            Box::new(|really| {
                let loops = deleted_loops();
                if really && !loops.is_empty() {
                    let pages = zram_bd_stat(0);
                    if pages > 0 {
                        return Err(format!(
                            "zram keeps {pages} pages on its backing device; not detaching"
                        ));
                    }
                    for (n, _) in &loops {
                        // A loop still held by zram is marked autoclear and goes at the next reboot.
                        sudo(&["losetup", "-d", &format!("/dev/{n}")])?;
                    }
                }
                let what = if loops.is_empty() {
                    "no loop device holds a deleted file".to_string()
                } else {
                    loops
                        .iter()
                        .map(|l| format!("detach {} ({})", l.0, l.1))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                Ok((!loops.is_empty(), what))
            }),
        ),
        (
            "ext4 commit=60",
            Box::new(|really| {
                let fstab = read("/etc/fstab");
                let new = fstab_with_commit(&fstab, COMMIT_SECS);
                let live = root_mount_options(&read("/proc/mounts"))
                    .unwrap_or_default()
                    .split(',')
                    .any(|o| o == "commit=60");
                let has = fstab.lines().any(|l| {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    !l.trim_start().starts_with('#')
                        && f.len() >= 4
                        && f[1] == "/"
                        && f[3].split(',').any(|o| o == "commit=60")
                });
                if !has && new.is_none() {
                    return Err("/etc/fstab root line is not the expected ext4 noatime form; left unchanged".into());
                }
                if really {
                    if let Some(ref n) = new {
                        sudo(&["cp", "-p", "/etc/fstab", "/etc/fstab.tbase-flash.bak"])?;
                        sudo_write("/etc/fstab", n)?;
                        if read("/etc/fstab") != *n {
                            sudo(&["cp", "-p", "/etc/fstab.tbase-flash.bak", "/etc/fstab"])?;
                            return Err(
                                "fstab did not verify after writing; restored the backup".into()
                            );
                        }
                    }
                    if !live {
                        sudo(&["mount", "-o", "remount,commit=60", "/"])?;
                    }
                }
                Ok((
                    new.is_some() || !live,
                    "root ext4 noatime,commit=60 (fstab and live mount)".into(),
                ))
            }),
        ),
    ]
}

/// Bring the unit to the flash-longevity settings. Dry run unless really.
pub fn apply(really: bool) -> Vec<Result<Step, String>> {
    steps()
        .into_iter()
        .map(|(name, f)| {
            f(really)
                .map(|(changed, detail)| Step {
                    name,
                    done: !changed,
                    detail,
                })
                .map_err(|e| format!("{name}: {e}"))
        })
        .collect()
}

pub const USAGE: &str = "flash [status | apply [--apply]]";

/// trillium-base flash [status | apply [--apply]]
pub fn cli(args: &[&str]) -> i32 {
    match args {
        [] | ["status"] => {
            let s = status();
            println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default());
            0
        }
        ["apply", rest @ ..] => {
            let really = rest.contains(&"--apply");
            let mut rc = 0;
            for r in apply(really) {
                match r {
                    Ok(s) => println!(
                        "{:<22} {:<13} {}",
                        s.name,
                        if s.done {
                            "ok"
                        } else if really {
                            "applied"
                        } else {
                            "would change"
                        },
                        s.detail
                    ),
                    Err(e) => {
                        rc = 1;
                        println!("error: {e}");
                    }
                }
            }
            if !really {
                println!("dry run: add --apply to make these changes (sudo -n for files in /etc)");
            }
            rc
        }
        _ => {
            eprintln!("usage: {USAGE}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_block_stat_and_uptime() {
        let stat = "  119126    21967 13448347  1253047   881031   134211 25550714 243398631        0  6752128 244651679        0        0        0        0        0        0\n";
        assert_eq!(parse_sectors_written(stat), Some(25550714));
        assert_eq!(parse_uptime("366995.62 1060762.17\n"), Some(366995.62));
        let rate = gb_per_day(25550714 * 512, 366995.62);
        assert!((rate - 3.08).abs() < 0.01, "{rate}");
        assert_eq!(parse_sectors_written(""), None);
        assert_eq!(gb_per_day(1, 0.0), 0.0);
    }

    #[test]
    fn reads_meminfo_root_options_and_devices() {
        let mi = "MemTotal:       16382268 kB\nDirty:              3376 kB\nWriteback:             0 kB\nWritebackTmp:          0 kB\n";
        assert_eq!(meminfo_kb(mi, "Dirty"), Some(3376));
        assert_eq!(meminfo_kb(mi, "Writeback"), Some(0));
        let m = "proc /proc proc rw 0 0\n/dev/mmcblk0p2 / ext4 rw,noatime 0 0\n/dev/sdb1 /data/tbase exfat rw 0 0\n";
        assert_eq!(root_mount_options(m).as_deref(), Some("rw,noatime"));
        assert_eq!(base_device("/dev/mmcblk0p2"), "mmcblk0");
        assert_eq!(base_device("nvme0n1p2"), "nvme0n1");
        assert_eq!(base_device("/dev/sda2"), "sda");
    }

    const FSTAB: &str = "proc            /proc           proc    defaults          0       0\n\
PARTUUID=2471e4de-01  /boot/firmware  vfat    defaults          0       2\n\
PARTUUID=2471e4de-02  /               ext4    defaults,noatime  0       1\n\
# moved: UUID=6B0F-5BBD /data/tbase exfat defaults,nofail,noatime 0 0\n";

    #[test]
    fn fstab_adds_commit_only_to_root_and_keeps_the_rest() {
        let n = fstab_with_commit(FSTAB, 60).unwrap();
        assert!(
            n.contains("PARTUUID=2471e4de-02  /               ext4    defaults,noatime,commit=60  0       1\n"),
            "{n}"
        );
        assert_eq!(n.replace(",commit=60", ""), FSTAB);
        // Idempotent: a second pass changes nothing.
        assert_eq!(fstab_with_commit(&n, 60), None);
    }

    #[test]
    fn fstab_refuses_unexpected_forms() {
        assert_eq!(
            fstab_with_commit("/dev/root / ext4 defaults 0 1\n", 60),
            None
        );
        assert_eq!(
            fstab_with_commit("/dev/root / btrfs noatime 0 1\n", 60),
            None
        );
        assert_eq!(
            fstab_with_commit("/dev/a / ext4 noatime 0 1\n/dev/b / ext4 noatime 0 1\n", 60),
            None
        );
        assert_eq!(fstab_with_commit("# /dev/a / ext4 noatime 0 1\n", 60), None);
        assert_eq!(fstab_with_commit("", 60), None);
        // A device name that also appears later in the line does not confuse the offset.
        let n = fstab_with_commit("/ / ext4 noatime 0 1\n", 60).unwrap();
        assert_eq!(n, "/ / ext4 noatime,commit=60 0 1\n");
        // Tabs and a missing final newline survive.
        let n = fstab_with_commit("/dev/a\t/\text4\tnoatime\t0\t1", 60).unwrap();
        assert_eq!(n, "/dev/a\t/\text4\tnoatime,commit=60\t0\t1");
    }

    #[test]
    fn settings_text_is_exact() {
        assert!(SYSCTL_CONF
            .lines()
            .any(|l| l == "vm.dirty_background_bytes = 33554432"));
        assert!(SYSCTL_CONF
            .lines()
            .any(|l| l == "vm.dirty_bytes = 134217728"));
        for k in [
            "Storage=persistent",
            "SystemMaxUse=32M",
            "RuntimeMaxUse=64M",
            "SyncIntervalSec=5min",
            "RateLimitIntervalSec=30s",
            "RateLimitBurst=200",
        ] {
            assert!(JOURNALD_CONF.lines().any(|l| l == k), "{k}");
        }
        assert!(AVAHI_CONF.lines().any(|l| l == "LogLevelMax=err"));
    }

    #[test]
    fn generated_units_count_as_on() {
        assert!(unit_file_on("enabled"));
        assert!(unit_file_on("generated"));
        assert!(unit_file_on("static"));
        assert!(!unit_file_on("masked"));
        assert!(!unit_file_on("disabled"));
        assert!(!unit_file_on(""));
    }
}
