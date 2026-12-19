// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Install the system on an NVMe drive (docs/system-drive.md).
//!
//! The console asks for a plan ([plan_for]), the owner confirms, and arming the install
//! ([arm]) waits up to [PRESENCE_SECS] for a press of the unit's power button: a stolen
//! console token is not enough to erase a drive. On the press, the job runs in its own
//! transient unit (`tbase-install.service`, so a console restart cannot stop it) as
//! `tbase-privd install-job`, which re-checks the drive against the plan's hash and then:
//! partitions (GPT, A/B), formats, writes autoboot.txt, copies the running system into slot A
//! (a live pass, then a final pass with the console stopped), points the copy at its own
//! partitions, prepares /data for the console's account, verifies, and sets the bootloader to
//! start from NVMe with the SD card as fallback. The SD card is only read.
//!
//! Progress is a JSON status file under [DIR], read by [status]. Side effects go through
//! [Ops] so the order of steps is tested without a drive.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tbase_system::plan::{self, Fs, Plan};
use tbase_system::{FsHost, Layout, Program};

use crate::{PRIVD_BIN, SERVICE_USER};

/// Root-only working directory for the plan and the status file.
pub const DIR: &str = "/run/tbase-priv/install";
pub const STATUS: &str = "/run/tbase-priv/install/status.json";
pub const PLAN: &str = "/run/tbase-priv/install/plan.json";
/// Where the job mounts the new partitions.
pub const MNT: &str = "/run/tbase-priv/install/mnt";
/// Kept across restarts: the bootloader configuration before the install changed it.
pub const EEPROM_BACKUP: &str = "/var/lib/tbase-priv/eeprom-before-nvme-install.conf";
pub const UNIT: &str = "tbase-install.service";
pub const PRESENCE_SECS: u64 = 60;
/// Start order after the install: NVMe, then SD, then USB.
pub const BOOT_ORDER_NVME_FIRST: &str = "0xf416";
/// /data folders, owned by the console's account.
pub const DATA_DIRS: &[&str] = &[
    "kg",
    "var",
    "cache",
    "media",
    "recordings",
    "apps",
    "addons",
    "packs",
    "log",
    "tbase",
];

pub const STEPS: &[&str] = &[
    "Check the drive again",
    "Erase and partition",
    "Format",
    "Write the start-up slot (autoboot.txt)",
    "Copy the system to slot A",
    "Final copy with the console stopped",
    "Point slot A at its own partitions",
    "Prepare /data",
    "Verify",
    "Set the start-up order (NVMe first, SD card as fallback)",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Waiting for the power-button press.
    WaitingForButton,
    /// No press in time; nothing was changed.
    Expired,
    /// Cancelled before it started; nothing was changed.
    Cancelled,
    Running,
    /// Installed: restart to start from NVMe.
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Step {
    pub name: String,
    pub state: StepState,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// 0-100 while a long step runs (the system copy), when it can be measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Status {
    pub state: JobState,
    pub drive_id: String,
    pub drive_name: String,
    pub model: String,
    pub plan_hash: String,
    /// Unix seconds when the button wait ends (WaitingForButton only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button_deadline: Option<u64>,
    pub steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub updated: u64,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Status {
    pub fn new(p: &Plan, state: JobState) -> Status {
        Status {
            state,
            drive_id: p.drive_id.clone(),
            drive_name: p.drive_name.clone(),
            model: p.model.clone(),
            plan_hash: p.hash.clone(),
            button_deadline: None,
            steps: STEPS
                .iter()
                .map(|n| Step {
                    name: (*n).into(),
                    state: StepState::Pending,
                    detail: String::new(),
                    percent: None,
                })
                .collect(),
            error: String::new(),
            updated: now(),
        }
    }
    pub fn active(&self) -> bool {
        matches!(self.state, JobState::WaitingForButton | JobState::Running)
    }
}

// ------------------------------------------------------------------------------ side effects

/// Everything the job does to the machine. [Real] runs programs; tests record calls.
pub trait Ops {
    /// Run a program by absolute path, with optional stdin. Err carries stderr.
    fn run(&mut self, prog: &str, args: &[&str], stdin: Option<&str>) -> Result<String, String>;
    fn write(&mut self, path: &str, body: &str) -> Result<(), String>;
    fn read(&mut self, path: &str) -> Result<String, String>;
    fn exists(&mut self, path: &str) -> bool;
    fn mkdir(&mut self, path: &str) -> Result<(), String>;
    /// 16 random bytes for a GUID.
    fn random16(&mut self) -> [u8; 16];
    /// Wait until a device node appears (after partitioning).
    fn wait_for(&mut self, path: &str, secs: u64) -> bool;
    /// Report progress (written to the status file by the real job).
    fn report(&mut self, status: &Status);
    /// Bytes in use on the filesystem holding `path`, for copy progress.
    fn used_bytes(&mut self, _path: &str) -> Option<u64> {
        None
    }
    /// Run a long copy into `dst`. The real job reports progress every few seconds as
    /// `status.steps[step]` (bytes used on `dst` against `total`); tests just run it.
    fn copy(
        &mut self,
        prog: &str,
        args: &[&str],
        _dst: &str,
        _total: u64,
        _status: &Status,
        _step: usize,
    ) -> Result<String, String> {
        self.run(prog, args, None)
    }
}

/// "3.2 of 4.1 GB copied" and a percent (held below 100 until the copy ends).
pub fn copy_progress(done: u64, total: u64) -> (String, Option<u8>) {
    if total == 0 {
        return (format!("{:.1} GB copied", done as f64 / 1e9), None);
    }
    let pct = (done.saturating_mul(100) / total).min(99) as u8;
    (
        format!(
            "{:.1} of {:.1} GB copied",
            done.min(total) as f64 / 1e9,
            total as f64 / 1e9
        ),
        Some(pct),
    )
}

const RSYNC: &str = "/usr/bin/rsync";
const MOUNT: &str = "/usr/bin/mount";
const UMOUNT: &str = "/usr/bin/umount";
const SYSTEMCTL: &str = "/usr/bin/systemctl";
const EEPROM: &str = "/usr/bin/rpi-eeprom-config";

/// Left out of the system copy: run-time and per-boot state, caches, swap, build output.
pub const COPY_EXCLUDES: &[&str] = &[
    "/tmp/*",
    "/var/tmp/*",
    "/var/swap",
    "/swapfile",
    "/var/cache/apt/archives/*.deb",
    "/home/*/.cache/trillium-base/target",
    "/lost+found",
    "/data/*",
];

fn rsync_root_args(dst: &str) -> Vec<String> {
    let mut a: Vec<String> = ["-aHAXx", "--numeric-ids", "--delete"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    for e in COPY_EXCLUDES {
        a.push(format!("--exclude={e}"));
    }
    a.push("/".into());
    a.push(format!("{dst}/"));
    a
}

fn rsync_boot_args(dst: &str) -> Vec<String> {
    [
        "-rtx",
        "--no-perms",
        "--no-owner",
        "--no-group",
        "--modify-window=2",
        "--delete",
        "--exclude=trial-*",
        "--exclude=backup-*",
        "/boot/firmware/",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain(std::iter::once(format!("{dst}/")))
    .collect()
}

fn args(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

struct Job<'a> {
    ops: &'a mut dyn Ops,
    st: Status,
}

impl Job<'_> {
    fn step<T>(
        &mut self,
        i: usize,
        f: impl FnOnce(&mut dyn Ops) -> Result<T, String>,
    ) -> Result<T, String> {
        self.st.steps[i].state = StepState::Running;
        self.st.updated = now();
        self.ops.report(&self.st);
        match f(self.ops) {
            Ok(v) => {
                self.st.steps[i].state = StepState::Done;
                self.st.updated = now();
                self.ops.report(&self.st);
                Ok(v)
            }
            Err(e) => {
                self.st.steps[i].state = StepState::Failed;
                self.st.steps[i].detail = e.clone();
                self.st.state = JobState::Failed;
                self.st.error = format!("{}: {e}", STEPS[i]);
                self.st.updated = now();
                self.ops.report(&self.st);
                Err(e)
            }
        }
    }
}

fn mount(ops: &mut dyn Ops, dev: &str, dir: &str, fs: Fs) -> Result<(), String> {
    ops.mkdir(dir)?;
    let t = match fs {
        Fs::Vfat => "vfat",
        Fs::Ext4 => "ext4",
    };
    ops.run(MOUNT, &["-t", t, dev, dir], None).map(|_| ())
}

fn umount_all(ops: &mut dyn Ops) {
    for d in ["root", "boot", "data", "config"] {
        let _ = ops.run(UMOUNT, &[&format!("{MNT}/{d}")], None);
    }
}

/// Run an armed, confirmed plan. `fresh` re-inspects the drive and returns the plan as it
/// would be computed now; the job stops unless its hash still matches.
pub fn run_job(
    p: &Plan,
    ops: &mut dyn Ops,
    fresh: &dyn Fn() -> Result<Plan, String>,
    console_uid_gid: Option<(u32, u32)>,
) -> Status {
    let mut job = Job {
        st: Status::new(p, JobState::Running),
        ops,
    };
    job.ops.report(&job.st);
    let r = run_steps(&mut job, p, fresh, console_uid_gid);
    umount_all(job.ops);
    if r.is_ok() {
        job.st.state = JobState::Done;
        job.st.updated = now();
        job.ops.report(&job.st);
    }
    job.st
}

fn run_steps(
    job: &mut Job,
    p: &Plan,
    fresh: &dyn Fn() -> Result<Plan, String>,
    console: Option<(u32, u32)>,
) -> Result<(), String> {
    let dev = p.device();
    let pdev = |n: u32| format!("/dev/{}", p.part_name(n));

    job.step(0, |_| {
        let now = fresh()?;
        if now.hash != p.hash {
            return Err(
                "the drive changed since the plan was made; nothing was written. Start again"
                    .into(),
            );
        }
        Ok(())
    })?;

    let guids: Vec<String> = {
        let mut g = Vec::new();
        for _ in 0..7 {
            g.push(plan::guid_from(job.ops.random16()));
        }
        g
    };
    let (disk_guid, part_guids) = (guids[0].clone(), guids[1..].to_vec());
    job.step(1, |ops| {
        ops.run("/usr/sbin/wipefs", &["-a", &dev], None)?;
        let script = plan::sfdisk_script(p, &disk_guid, &part_guids);
        ops.run(
            "/usr/sbin/sfdisk",
            &["--quiet", "--wipe", "always", &dev],
            Some(&script),
        )?;
        let _ = ops.run("/usr/sbin/partprobe", &[&dev], None);
        let _ = ops.run("/usr/bin/udevadm", &["settle", "--timeout=20"], None);
        if !ops.wait_for(&pdev(6), 20) {
            return Err(format!("the new partitions did not appear on {dev}"));
        }
        Ok(())
    })?;

    job.step(2, |ops| {
        for part in &p.partitions {
            let d = pdev(part.number);
            match part.fs {
                Fs::Vfat => ops.run(
                    "/usr/sbin/mkfs.vfat",
                    &["-F", "32", "-n", &part.label, &d],
                    None,
                )?,
                Fs::Ext4 => {
                    let mut a = vec!["-q", "-F", "-b", "4096", "-L", &part.label];
                    if part.label == plan::LABEL_DATA {
                        a.extend(["-m", "1"]);
                    }
                    a.push(&d);
                    ops.run("/usr/sbin/mkfs.ext4", &a, None)?
                }
            };
        }
        Ok(())
    })?;

    let cfg_dir = format!("{MNT}/config");
    job.step(3, |ops| {
        mount(ops, &pdev(1), &cfg_dir, Fs::Vfat)?;
        ops.write(&format!("{cfg_dir}/autoboot.txt"), &plan::autoboot_txt(2))?;
        ops.run(UMOUNT, &[&cfg_dir], None).map(|_| ())
    })?;

    let root = format!("{MNT}/root");
    let boot = format!("{MNT}/boot");
    // What the copy will roughly fill: the running system's used space.
    let total = job.ops.used_bytes("/").unwrap_or(0);
    let snap = {
        let mut s = job.st.clone();
        s.steps[4].state = StepState::Running;
        s
    };
    job.step(4, |ops| {
        mount(ops, &pdev(4), &root, Fs::Ext4)?;
        mount(ops, &pdev(2), &boot, Fs::Vfat)?;
        ops.copy(
            RSYNC,
            &args(&rsync_root_args(&root)),
            &root,
            total,
            &snap,
            4,
        )?;
        ops.run(RSYNC, &args(&rsync_boot_args(&boot)), None)
            .map(|_| ())
    })?;

    job.step(5, |ops| {
        // The indexes are SQLite files: copy them while nothing writes. The console comes
        // back even if the copy fails.
        let _ = ops.run(SYSTEMCTL, &["stop", "tbased.service"], None);
        let r = ops
            .run(RSYNC, &args(&rsync_root_args(&root)), None)
            .and_then(|_| ops.run(RSYNC, &args(&rsync_boot_args(&boot)), None));
        let _ = ops.run(SYSTEMCTL, &["start", "--no-block", "tbased.service"], None);
        r.map(|_| ())
    })?;

    let (root_uuid, boot_uuid, data_uuid) = (
        part_guids[3].clone(),
        part_guids[1].clone(),
        part_guids[5].clone(),
    );
    job.step(6, |ops| {
        let cmd = ops.read(&format!("{boot}/cmdline.txt"))?;
        if !cmd.contains("root=") {
            return Err("cmdline.txt has no root= to rewrite".into());
        }
        ops.write(
            &format!("{boot}/cmdline.txt"),
            &plan::cmdline_with_root(cmd.trim(), &root_uuid),
        )?;
        let fstab = ops.read(&format!("{root}/etc/fstab"))?;
        ops.write(
            &format!("{root}/etc/fstab"),
            &plan::fstab_for(&fstab, &root_uuid, &boot_uuid, &data_uuid),
        )?;
        // The SD image grows its root at boot; on NVMe the root partition has a fixed size.
        ops.write(&format!("{root}/etc/growroot-disabled"), "")?;
        ops.mkdir(&format!("{root}/data"))
    })?;

    let data = format!("{MNT}/data");
    job.step(7, |ops| {
        mount(ops, &pdev(6), &data, Fs::Ext4)?;
        for d in DATA_DIRS {
            ops.mkdir(&format!("{data}/{d}"))?;
        }
        if let Some((u, g)) = console {
            ops.run("/usr/bin/chown", &["-R", &format!("{u}:{g}"), &data], None)?;
        }
        ops.run(UMOUNT, &[&data], None).map(|_| ())
    })?;

    job.step(8, |ops| {
        if !ops.exists(&format!("{root}/usr/lib/systemd/systemd"))
            && !ops.exists(&format!("{root}/sbin/init"))
        {
            return Err("the copy has no init".into());
        }
        if !ops.exists(&format!("{boot}/config.txt")) {
            return Err("the boot partition has no config.txt".into());
        }
        let c = ops.read(&format!("{boot}/cmdline.txt"))?;
        if !c.starts_with(&format!("root=PARTUUID={root_uuid} ")) {
            return Err("cmdline.txt does not point at slot A".into());
        }
        let _ = ops.run("/usr/bin/sync", &[], None);
        ops.run(UMOUNT, &[&boot], None)?;
        ops.run(UMOUNT, &[&root], None).map(|_| ())
    })?;

    job.step(9, |ops| {
        let old = ops.run(EEPROM, &[], None)?;
        if !ops.exists(EEPROM_BACKUP) {
            ops.write(EEPROM_BACKUP, &old)?;
        }
        let new = plan::eeprom_config_with(&old, BOOT_ORDER_NVME_FIRST, true);
        if new == old {
            return Ok(());
        }
        let tmp = format!("{DIR}/eeprom.conf");
        ops.write(&tmp, &new)?;
        ops.run(EEPROM, &["--apply", &tmp], None).map(|_| ())
    })?;
    Ok(())
}

// ------------------------------------------------------------------------------ real machine

/// The real [Ops]: programs with a clean environment and a deadline, files as root.
pub struct Real;

pub(crate) fn run_with_timeout(
    prog: &str,
    a: &[&str],
    stdin: Option<&str>,
    timeout: Duration,
) -> Result<String, String> {
    run_code(prog, a, stdin, timeout, &[0])
}

/// Run `prog` with a deadline. Exit codes in `ok_codes` count as success. stdout and stderr are
/// read on their own threads, so a chatty program cannot block on a full pipe.
pub(crate) fn run_code(
    prog: &str,
    a: &[&str],
    stdin: Option<&str>,
    timeout: Duration,
    ok_codes: &[i32],
) -> Result<String, String> {
    let mut c = Command::new(prog);
    c.args(a)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LANG", "C.UTF-8")
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("{prog}: {e}"))?;
    if let (Some(t), Some(mut w)) = (stdin, child.stdin.take()) {
        use std::io::Write;
        let _ = w.write_all(t.as_bytes());
    }
    let drain = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut b);
            }
            String::from_utf8_lossy(&b).into_owned()
        })
    };
    let out_t = drain(
        child
            .stdout
            .take()
            .map(|o| Box::new(o) as Box<dyn Read + Send>),
    );
    let err_t = drain(
        child
            .stderr
            .take()
            .map(|e| Box::new(e) as Box<dyn Read + Send>),
    );
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{prog} took longer than {} s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(format!("{prog}: {e}")),
        }
    };
    let out = out_t.join().unwrap_or_default();
    let err = err_t.join().unwrap_or_default();
    if status.code().is_some_and(|c| ok_codes.contains(&c)) {
        return Ok(out);
    }
    let msg = if err.trim().is_empty() { out } else { err };
    let t = msg.trim();
    let n = t.chars().count();
    Err(format!(
        "{} failed: {}",
        prog.rsplit('/').next().unwrap_or(prog),
        t.chars().skip(n.saturating_sub(300)).collect::<String>()
    ))
}

impl Ops for Real {
    fn run(&mut self, prog: &str, a: &[&str], stdin: Option<&str>) -> Result<String, String> {
        // A system copy of a few GB takes minutes; everything else is quick.
        if prog == RSYNC {
            // 24: files vanished during the copy, normal for a running system; the final
            // pass runs with the console stopped.
            return run_code(prog, a, stdin, Duration::from_secs(3600), &[0, 24]);
        }
        run_with_timeout(prog, a, stdin, Duration::from_secs(300))
    }
    fn write(&mut self, path: &str, body: &str) -> Result<(), String> {
        if let Some(d) = Path::new(path).parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(path, body).map_err(|e| format!("{path}: {e}"))
    }
    fn read(&mut self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
    }
    fn exists(&mut self, path: &str) -> bool {
        Path::new(path).exists()
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        std::fs::create_dir_all(path).map_err(|e| format!("{path}: {e}"))
    }
    fn random16(&mut self) -> [u8; 16] {
        let mut b = [0u8; 16];
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            let _ = f.read_exact(&mut b);
        }
        b
    }
    fn wait_for(&mut self, path: &str, secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if Path::new(path).exists() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        false
    }
    fn report(&mut self, status: &Status) {
        let _ = write_status(status);
    }
    fn used_bytes(&mut self, path: &str) -> Option<u64> {
        fs_used(path)
    }
    fn copy(
        &mut self,
        prog: &str,
        a: &[&str],
        dst: &str,
        total: u64,
        status: &Status,
        step: usize,
    ) -> Result<String, String> {
        let base = fs_used(dst).unwrap_or(0);
        let (prog_s, a_s): (String, Vec<String>) =
            (prog.into(), a.iter().map(|s| s.to_string()).collect());
        let worker = std::thread::spawn(move || {
            let a: Vec<&str> = a_s.iter().map(|s| s.as_str()).collect();
            run_code(&prog_s, &a, None, Duration::from_secs(3600), &[0, 24])
        });
        let start = Instant::now();
        let mut st = status.clone();
        while !worker.is_finished() {
            std::thread::sleep(Duration::from_millis(500));
            if start.elapsed().as_millis() % 2000 < 500 {
                let done = fs_used(dst).unwrap_or(base).saturating_sub(base);
                let (detail, pct) = copy_progress(done, total);
                st.steps[step].detail = detail;
                st.steps[step].percent = pct;
                st.updated = now();
                let _ = write_status(&st);
            }
        }
        worker
            .join()
            .unwrap_or_else(|_| Err("the copy stopped".into()))
    }
}

/// Bytes in use on the filesystem holding `path`.
fn fs_used(path: &str) -> Option<u64> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid C string and `s` a writable statvfs.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let f = s.f_frsize as u64;
    Some((s.f_blocks as u64).saturating_sub(s.f_bfree as u64) * f)
}

pub fn write_status(st: &Status) -> Result<(), String> {
    std::fs::create_dir_all(DIR).map_err(|e| e.to_string())?;
    let _ = std::fs::set_permissions(DIR, std::fs::Permissions::from_mode(0o700));
    let tmp = format!("{STATUS}.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(st).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, STATUS).map_err(|e| e.to_string())
}

pub fn read_status() -> Option<Status> {
    serde_json::from_slice(&std::fs::read(STATUS).ok()?).ok()
}

/// The report on this machine (as root), with programs run by `runner`.
pub fn fresh_plan_for(
    drive_id: &str,
    runner: &dyn Fn(Program, &[&str]) -> Option<String>,
) -> Result<Plan, String> {
    let host = FsHost {
        root: std::path::PathBuf::from("/"),
        runner,
    };
    let layout = Layout::default();
    let r = tbase_system::inspect(&host, &layout);
    let d = r
        .drives
        .iter()
        .find(|d| d.id == drive_id)
        .ok_or_else(|| "that drive is not attached any more".to_string())?;
    plan::plan(d, &layout, r.setup_needs.clone())
}

/// Simple runner for the inspection programs (fixed paths, deadline).
pub fn inspect_runner(p: Program, a: &[&str]) -> Option<String> {
    let prog = p.path();
    if !Path::new(prog).is_file() {
        return None;
    }
    // smartctl exits non-zero for drives with warnings: keep its output either way.
    let out = Command::new(prog)
        .args(a)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `tbase-privd install-job PLAN`: what the transient unit runs.
pub fn job_main(plan_path: &str) -> i32 {
    let p: Plan = match std::fs::read(plan_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
    {
        Some(p) => p,
        None => {
            eprintln!("tbase-privd install-job: cannot read {plan_path}");
            return 2;
        }
    };
    let fresh = || fresh_plan_for(&p.drive_id, &inspect_runner);
    let ids = crate::server::lookup_user(SERVICE_USER);
    let st = run_job(&p, &mut Real, &fresh, ids);
    eprintln!("tbase-privd install-job: {:?} {}", st.state, st.error);
    if st.state == JobState::Done {
        0
    } else {
        1
    }
}

// ------------------------------------------------------------------------------ arming

static ARM: Mutex<()> = Mutex::new(());

/// The plan the console shows before the owner confirms.
pub fn plan_for(drive_id: &str) -> Value {
    match fresh_plan_for(drive_id, &inspect_runner) {
        Ok(p) => json!({ "ok": true, "plan": p, "presence_secs": PRESENCE_SECS }),
        Err(e) => json!({ "ok": false, "class": "denied", "error": e }),
    }
}

pub fn status() -> Value {
    match read_status() {
        Some(s) => json!({ "ok": true, "status": s }),
        None => json!({ "ok": true, "status": null }),
    }
}

/// Check the plan again and wait for the power button in the background.
pub fn arm(drive_id: &str, plan_hash: &str, erase_confirmed: bool) -> Value {
    let Ok(_g) = ARM.try_lock() else {
        return json!({ "ok": false, "class": "busy", "error": "an install is already being armed" });
    };
    if let Some(s) = read_status() {
        if s.active()
            && !(s.state == JobState::WaitingForButton
                && s.button_deadline.is_some_and(|d| d < now()))
        {
            return json!({ "ok": false, "class": "busy", "error": "an install is already waiting or running" });
        }
    }
    let p = match fresh_plan_for(drive_id, &inspect_runner) {
        Ok(p) => p,
        Err(e) => return json!({ "ok": false, "class": "denied", "error": e }),
    };
    if p.hash != plan_hash {
        return json!({ "ok": false, "class": "denied", "error": "the drive changed since the plan was shown; look at the new plan" });
    }
    if p.needs_erase_confirmation() && !erase_confirmed {
        return json!({ "ok": false, "class": "denied", "error": "the drive is not empty: confirm that it will be erased" });
    }
    let mut st = Status::new(&p, JobState::WaitingForButton);
    st.button_deadline = Some(now() + PRESENCE_SECS);
    if let Err(e) = write_status(&st) {
        return json!({ "ok": false, "class": "other", "error": e });
    }
    if let Err(e) = std::fs::write(PLAN, serde_json::to_vec(&p).unwrap_or_default()) {
        return json!({ "ok": false, "class": "other", "error": e.to_string() });
    }
    std::thread::spawn(move || wait_and_launch(p, st));
    json!({ "ok": true, "status": read_status() })
}

/// Cancel an install that is still waiting for the button.
pub fn cancel() -> Value {
    match read_status() {
        Some(mut s) if s.state == JobState::WaitingForButton => {
            s.state = JobState::Cancelled;
            s.updated = now();
            let _ = write_status(&s);
            json!({ "ok": true })
        }
        Some(s) if s.state == JobState::Running => {
            json!({ "ok": false, "class": "busy", "error": "the install is running and cannot be stopped safely" })
        }
        _ => json!({ "ok": true }),
    }
}

/// Restart after a finished install (only then).
pub fn restart() -> Value {
    match read_status() {
        Some(s) if s.state == JobState::Done => {
            match run_with_timeout(SYSTEMCTL, &["reboot"], None, Duration::from_secs(30)) {
                Ok(_) => json!({ "ok": true }),
                Err(e) => json!({ "ok": false, "class": "other", "error": e }),
            }
        }
        _ => {
            json!({ "ok": false, "class": "denied", "error": "restart is offered only after a finished install" })
        }
    }
}

fn wait_and_launch(p: Plan, mut st: Status) {
    let still_waiting = || {
        read_status()
            .is_some_and(|s| s.state == JobState::WaitingForButton && s.plan_hash == p.hash)
    };
    let pressed =
        crate::presence::wait_for_power_button(Duration::from_secs(PRESENCE_SECS), &still_waiting);
    if !still_waiting() {
        return; // cancelled
    }
    if !pressed {
        st.state = JobState::Expired;
        st.button_deadline = None;
        st.updated = now();
        let _ = write_status(&st);
        return;
    }
    st.state = JobState::Running;
    st.button_deadline = None;
    st.updated = now();
    let _ = write_status(&st);
    let r = run_with_timeout(
        "/usr/bin/systemd-run",
        &[
            "--unit",
            UNIT,
            "--collect",
            "--no-block",
            "--description=Trillium Base: install the system on NVMe",
            "-p",
            "NoNewPrivileges=yes",
            "-p",
            "PrivateNetwork=yes",
            PRIVD_BIN,
            "install-job",
            PLAN,
        ],
        None,
        Duration::from_secs(30),
    );
    if let Err(e) = r {
        st.state = JobState::Failed;
        st.error = format!("could not start the install job: {e}");
        st.updated = now();
        let _ = write_status(&st);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn copy_progress_is_readable_and_never_claims_done_early() {
        assert_eq!(
            super::copy_progress(1_500_000_000, 3_000_000_000),
            ("1.5 of 3.0 GB copied".to_string(), Some(50))
        );
        // More copied than estimated: held at 99 % until the step finishes.
        assert_eq!(
            super::copy_progress(4_000_000_000, 3_000_000_000).1,
            Some(99)
        );
        assert_eq!(super::copy_progress(2_000_000_000, 0).1, None);
    }

    use super::*;
    use std::collections::HashMap;
    use tbase_system::plan::{
        plan_hash, PlanPart, LABEL_BOOT_A, LABEL_BOOT_B, LABEL_CONFIG, LABEL_DATA, LABEL_ROOT_A,
        LABEL_ROOT_B,
    };

    fn plan(erases: Vec<String>) -> Plan {
        let parts = [
            (LABEL_CONFIG, Fs::Vfat),
            (LABEL_BOOT_A, Fs::Vfat),
            (LABEL_BOOT_B, Fs::Vfat),
            (LABEL_ROOT_A, Fs::Ext4),
            (LABEL_ROOT_B, Fs::Ext4),
            (LABEL_DATA, Fs::Ext4),
        ];
        let mut p = Plan {
            drive_id: "drv-0123456789abcdef".into(),
            drive_name: "nvme0n1".into(),
            model: "Example NVMe".into(),
            size_bytes: 256 << 30,
            layout: Layout::default(),
            partitions: parts
                .iter()
                .enumerate()
                .map(|(i, (l, fs))| PlanPart {
                    number: i as u32 + 1,
                    label: (*l).into(),
                    fs: *fs,
                    start_sector: 2048 * (i as u64 + 1),
                    size_sectors: 2048,
                    purpose: String::new(),
                })
                .collect(),
            erases,
            boot_changes: vec![],
            hash: String::new(),
        };
        p.hash = plan_hash(&p);
        p
    }

    #[derive(Default)]
    struct Rec {
        calls: Vec<String>,
        files: HashMap<String, String>,
        fail_on: Option<String>,
        reports: Vec<Status>,
    }

    impl Ops for Rec {
        fn run(&mut self, prog: &str, a: &[&str], _stdin: Option<&str>) -> Result<String, String> {
            let line = format!("{} {}", prog.rsplit('/').next().unwrap(), a.join(" "));
            self.calls.push(line.clone());
            if self
                .fail_on
                .as_ref()
                .is_some_and(|f| line.starts_with(f.as_str()))
            {
                return Err(format!("{line} failed"));
            }
            if prog == EEPROM && a.is_empty() {
                return Ok("[all]\nBOOT_ORDER=0xf41\n".into());
            }
            Ok(String::new())
        }
        fn write(&mut self, path: &str, body: &str) -> Result<(), String> {
            self.calls.push(format!("write {path}"));
            self.files.insert(path.into(), body.into());
            Ok(())
        }
        fn read(&mut self, path: &str) -> Result<String, String> {
            if let Some(b) = self.files.get(path) {
                return Ok(b.clone());
            }
            if path.ends_with("/cmdline.txt") {
                return Ok(
                    "console=tty1 root=PARTUUID=abcd-02 rootfstype=ext4 rootwait quiet".into(),
                );
            }
            if path.ends_with("/etc/fstab") {
                return Ok("PARTUUID=abcd-02 / ext4 defaults,noatime 0 1\nPARTUUID=abcd-01 /boot/firmware vfat defaults 0 2\n".into());
            }
            Err(format!("{path}: not found"))
        }
        fn exists(&mut self, path: &str) -> bool {
            path.ends_with("/usr/lib/systemd/systemd")
                || path.ends_with("/config.txt")
                || self.files.contains_key(path)
        }
        fn mkdir(&mut self, path: &str) -> Result<(), String> {
            self.calls.push(format!("mkdir {path}"));
            Ok(())
        }
        fn random16(&mut self) -> [u8; 16] {
            [7; 16]
        }
        fn wait_for(&mut self, _path: &str, _secs: u64) -> bool {
            true
        }
        fn report(&mut self, s: &Status) {
            self.reports.push(s.clone());
        }
    }

    fn pos(r: &Rec, prefix: &str) -> usize {
        r.calls
            .iter()
            .position(|c| c.starts_with(prefix))
            .unwrap_or_else(|| panic!("no call {prefix}: {:#?}", r.calls))
    }

    #[test]
    fn job_runs_every_step_in_order() {
        let p = plan(vec![]);
        let same = p.clone();
        let mut r = Rec::default();
        let st = run_job(&p, &mut r, &|| Ok(same.clone()), Some((990, 990)));
        assert_eq!(st.state, JobState::Done, "{}", st.error);
        assert!(st.steps.iter().all(|s| s.state == StepState::Done));
        // Partition before format, format before copy, copy before the bootloader change.
        let order = [
            "wipefs -a /dev/nvme0n1",
            "sfdisk --quiet --wipe always /dev/nvme0n1",
            "mkfs.vfat -F 32 -n TBCONFIG /dev/nvme0n1p1",
            "mkfs.ext4 -q -F -b 4096 -L tbase-data -m 1 /dev/nvme0n1p6",
            "write /run/tbase-priv/install/mnt/config/autoboot.txt",
            "rsync -aHAXx",
            "systemctl stop tbased.service",
            "systemctl start --no-block tbased.service",
            "write /run/tbase-priv/install/mnt/boot/cmdline.txt",
            "chown -R 990:990 /run/tbase-priv/install/mnt/data",
            "rpi-eeprom-config --apply",
        ];
        let at: Vec<usize> = order.iter().map(|o| pos(&r, o)).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?} {:#?}", r.calls);
        // Never touches the SD card or anything but the planned drive.
        assert!(!r.calls.iter().any(|c| c.contains("mmcblk")));
        // The copy boots from its own partition, and the old bootloader config is kept.
        let cmd = &r.files["/run/tbase-priv/install/mnt/boot/cmdline.txt"];
        assert!(cmd.starts_with("root=PARTUUID="), "{cmd}");
        assert!(!cmd.contains("abcd-02"));
        assert!(r.files.contains_key(EEPROM_BACKUP));
        assert!(r.files["/run/tbase-priv/install/eeprom.conf"].contains("BOOT_ORDER=0xf416"));
        assert!(r
            .files
            .contains_key("/run/tbase-priv/install/mnt/root/etc/growroot-disabled"));
        assert!(
            r.files["/run/tbase-priv/install/mnt/config/autoboot.txt"].contains("tryboot_a_b=1")
        );
    }

    #[test]
    fn a_changed_drive_stops_before_anything_is_written() {
        let p = plan(vec![]);
        let other = plan(vec!["p1 ext4 something".into()]);
        let mut r = Rec::default();
        let st = run_job(&p, &mut r, &|| Ok(other.clone()), None);
        assert_eq!(st.state, JobState::Failed);
        assert_eq!(st.steps[0].state, StepState::Failed);
        assert!(!r
            .calls
            .iter()
            .any(|c| c.starts_with("wipefs") || c.starts_with("sfdisk") || c.starts_with("write")));
    }

    #[test]
    fn a_failed_copy_leaves_the_bootloader_alone() {
        let p = plan(vec![]);
        let same = p.clone();
        let mut r = Rec {
            fail_on: Some("rsync".into()),
            ..Default::default()
        };
        let st = run_job(&p, &mut r, &|| Ok(same.clone()), None);
        assert_eq!(st.state, JobState::Failed);
        assert!(
            st.error.starts_with("Copy the system to slot A"),
            "{}",
            st.error
        );
        assert!(!r.calls.iter().any(|c| c.starts_with("rpi-eeprom-config")));
        // Mounts are released on the way out.
        assert!(r
            .calls
            .iter()
            .any(|c| c.starts_with("umount /run/tbase-priv/install/mnt/root")));
        assert_eq!(r.reports.last().unwrap().state, JobState::Failed);
    }

    #[test]
    fn the_console_comes_back_when_the_final_copy_fails() {
        let p = plan(vec![]);
        let same = p.clone();
        // Fail only the second rsync of the root (the final pass).
        struct Second(Rec, u32);
        impl Ops for Second {
            fn run(&mut self, prog: &str, a: &[&str], s: Option<&str>) -> Result<String, String> {
                if prog == RSYNC && a.contains(&"/") {
                    self.1 += 1;
                    if self.1 == 2 {
                        self.0.calls.push("rsync (failed)".into());
                        return Err("rsync failed".into());
                    }
                }
                self.0.run(prog, a, s)
            }
            fn write(&mut self, p: &str, b: &str) -> Result<(), String> {
                self.0.write(p, b)
            }
            fn read(&mut self, p: &str) -> Result<String, String> {
                self.0.read(p)
            }
            fn exists(&mut self, p: &str) -> bool {
                self.0.exists(p)
            }
            fn mkdir(&mut self, p: &str) -> Result<(), String> {
                self.0.mkdir(p)
            }
            fn random16(&mut self) -> [u8; 16] {
                self.0.random16()
            }
            fn wait_for(&mut self, p: &str, s: u64) -> bool {
                self.0.wait_for(p, s)
            }
            fn report(&mut self, s: &Status) {
                self.0.report(s)
            }
        }
        let mut r = Second(Rec::default(), 0);
        let st = run_job(&p, &mut r, &|| Ok(same.clone()), None);
        assert_eq!(st.state, JobState::Failed);
        let stop = pos(&r.0, "systemctl stop tbased.service");
        let start = pos(&r.0, "systemctl start --no-block tbased.service");
        assert!(stop < start);
        assert!(!r.0.calls.iter().any(|c| c.starts_with("rpi-eeprom-config")));
    }

    #[test]
    fn requests_are_validated() {
        use crate::Request;
        let ok = |r: Request| r.validate(false).is_ok();
        assert!(ok(Request::InstallPlan {
            drive_id: "drv-0123456789abcdef".into()
        }));
        assert!(!ok(Request::InstallPlan {
            drive_id: "/dev/nvme0n1".into()
        }));
        assert!(!ok(Request::InstallPlan {
            drive_id: "drv-0123456789ABCDEF".into()
        }));
        let h = "a".repeat(64);
        assert!(ok(Request::InstallArm {
            drive_id: "drv-0123456789abcdef".into(),
            plan_hash: h.clone(),
            erase_confirmed: false
        }));
        assert!(!ok(Request::InstallArm {
            drive_id: "drv-0123456789abcdef".into(),
            plan_hash: "abc".into(),
            erase_confirmed: true
        }));
        assert!(!ok(Request::InstallArm {
            drive_id: "drv-x".into(),
            plan_hash: h,
            erase_confirmed: true
        }));
        assert!(
            ok(Request::InstallStatus) && ok(Request::InstallCancel) && ok(Request::InstallRestart)
        );
        let wire = serde_json::to_string(&Request::InstallStatus).unwrap();
        assert_eq!(wire, r#"{"op":"install_status"}"#);
    }
}
