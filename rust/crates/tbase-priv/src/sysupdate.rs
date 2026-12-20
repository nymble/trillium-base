// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! A/B system updates (docs/system-updates.md).
//!
//! A signed system release (tbase_system::release) is placed in [INBOX] by the console or by
//! the owner. [check] copies it into a root-only directory on `/data` and verifies the copy:
//! signature, image sha256 and size, a newer version, and an A/B system. [apply] then runs the
//! job in its own transient unit (`tbase-system-update.service`, no network) as
//! `tbase-privd system-update-job`, which writes the release into the idle slot: the root file
//! system raw from the image (then checked and grown to the slot), the boot files copied onto
//! a fresh FAT, the slot pointed at its own partitions, and this unit's identity and settings
//! carried over. Nothing about the running slot or the start-up order changes.
//!
//! [try_now] restarts once into the new slot (`reboot "0 tryboot"`). At start,
//! `tbase-privd slot-commit` ([commit_at_boot]) waits for the console to answer with the new
//! version and only then makes that slot the normal start. If the console does not come up,
//! it restarts without committing, and the firmware starts the old slot again.
//!
//! The status file lives on `/data`, which both slots share, so the old slot can report a
//! failed trial. Side effects go through [Ops] so the order of steps is tested.

use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tbase_system::release::{self, SystemManifest};
use tbase_system::slots::{self, Running, Slot};

use crate::install::{run_code, run_with_timeout};
use crate::{PRIVD_BIN, SERVICE_USER};

/// Where a release is placed for the update (writable by the console's account).
pub const INBOX: &str = "/var/lib/tbase/system-update";
/// Root-only copy of the release and the status, on /data (shared by both slots).
pub const WORK: &str = "/data/.tbase-system-update";
pub const STATUS: &str = "/data/.tbase-system-update/status.json";
pub const MNT: &str = "/run/tbase-priv/sysupdate";
pub const UNIT: &str = "tbase-system-update.service";
/// How long a trial start may take before it counts as failed.
pub const TRIAL_HEALTH_SECS: u64 = 180;
const CONSOLE_PORT: u16 = 8410;

pub const STEPS: &[&str] = &[
    "Check the release again",
    "Write the system into the idle slot",
    "Check and grow the slot's file system",
    "Write the slot's start-up files",
    "Point the slot at its own partitions",
    "Carry over this unit's identity and settings",
    "Verify",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Checked and copied; nothing written to a slot yet.
    Checked,
    Writing,
    /// Written into the idle slot: restart to try it.
    Written,
    /// Restarting into the new slot for a trial.
    Trying,
    /// The new slot started, answered, and is now the normal start.
    Committed,
    /// The trial did not come up; the unit went back to the old slot.
    TrialFailed,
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
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Status {
    pub state: State,
    pub version: String,
    pub running_version: String,
    pub from_slot: Slot,
    pub to_slot: Slot,
    pub image_sha256: String,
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
    fn new(m: &SystemManifest, running_version: &str, run: &Running, state: State) -> Status {
        Status {
            state,
            version: m.version.clone(),
            running_version: running_version.into(),
            from_slot: run.slot,
            to_slot: run.slot.other(),
            image_sha256: m.image.sha256.clone(),
            steps: STEPS
                .iter()
                .map(|n| Step {
                    name: (*n).into(),
                    state: StepState::Pending,
                    detail: String::new(),
                })
                .collect(),
            error: String::new(),
            updated: now(),
        }
    }
}

// ------------------------------------------------------------------------------ side effects

pub trait Ops {
    fn run(&mut self, prog: &str, args: &[&str]) -> Result<String, String>;
    fn read(&mut self, path: &str) -> Result<String, String>;
    fn write(&mut self, path: &str, body: &str) -> Result<(), String>;
    fn exists(&mut self, path: &str) -> bool;
    fn mkdir(&mut self, path: &str) -> Result<(), String>;
    fn remove(&mut self, path: &str);
    /// SHA-256 and size of a file.
    fn sha256(&mut self, path: &str) -> Result<(String, u64), String>;
    /// Decompress `image` (xz) and write its boot partition to `boot_file` and its root
    /// partition to the block device `root_dev`. Returns the root file system's size in bytes.
    fn split(
        &mut self,
        image: &str,
        boot_file: &str,
        root_dev: &str,
        root_max: u64,
    ) -> Result<u64, String>;
    /// Size in bytes of a block device.
    fn dev_bytes(&mut self, dev: &str) -> Result<u64, String>;
    fn report(&mut self, st: &Status);
}

const MOUNT: &str = "/usr/bin/mount";
const UMOUNT: &str = "/usr/bin/umount";
const RSYNC: &str = "/usr/bin/rsync";
const BLKID: &str = "/usr/sbin/blkid";

fn partuuid(ops: &mut dyn Ops, dev: &str) -> Result<String, String> {
    let u = ops.run(BLKID, &["-s", "PARTUUID", "-o", "value", dev])?;
    let u = u.trim().to_string();
    if u.is_empty() {
        return Err(format!("{dev} has no PARTUUID"));
    }
    Ok(u)
}

fn umount_all(ops: &mut dyn Ops) {
    for d in ["src", "boot", "root", "config"] {
        let _ = ops.run(UMOUNT, &[&format!("{MNT}/{d}")]);
    }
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
                self.st.state = State::Failed;
                self.st.error = format!("{}: {e}", STEPS[i]);
                self.st.updated = now();
                self.ops.report(&self.st);
                Err(e)
            }
        }
    }
}

/// Write the checked release in [WORK] into the idle slot.
pub fn run_job(
    m: &SystemManifest,
    running_version: &str,
    run: &Running,
    ops: &mut dyn Ops,
    console_uid_gid: Option<(u32, u32)>,
) -> Status {
    let mut job = Job {
        st: Status::new(m, running_version, run, State::Writing),
        ops,
    };
    job.ops.report(&job.st);
    let r = steps(&mut job, m, run, console_uid_gid);
    umount_all(job.ops);
    job.ops.remove(&format!("{WORK}/boot.fat"));
    if r.is_ok() {
        job.st.state = State::Written;
        job.st.updated = now();
        job.ops.report(&job.st);
    }
    job.st
}

fn steps(
    job: &mut Job,
    m: &SystemManifest,
    run: &Running,
    console: Option<(u32, u32)>,
) -> Result<(), String> {
    let to = run.slot.other();
    let image = format!("{WORK}/{}", m.image.name);
    let boot_file = format!("{WORK}/boot.fat");
    let root_dev = run.part(to.root_partition());
    let boot_dev = run.part(to.boot_partition());
    let (src, boot, root) = (
        format!("{MNT}/src"),
        format!("{MNT}/boot"),
        format!("{MNT}/root"),
    );
    let letter = match to {
        Slot::A => "A",
        Slot::B => "B",
    };

    job.step(0, |ops| {
        let (sum, size) = ops.sha256(&image)?;
        if sum != m.image.sha256 || size != m.image.size {
            return Err("the image does not match the signed manifest; nothing was written".into());
        }
        // The slot being written must not be in use.
        let mounts = ops.read("/proc/self/mounts").unwrap_or_default();
        if mounts.lines().any(|l| {
            l.split(' ').next() == Some(root_dev.as_str())
                || l.split(' ').next() == Some(boot_dev.as_str())
        }) {
            return Err(format!("{root_dev} or {boot_dev} is mounted"));
        }
        Ok(())
    })?;

    job.step(1, |ops| {
        let max = ops.dev_bytes(&root_dev)?;
        ops.split(&image, &boot_file, &root_dev, max).map(|_| ())
    })?;

    job.step(2, |ops| {
        // e2fsck: 0 clean, 1 corrected (Real treats both as success).
        ops.run("/usr/sbin/e2fsck", &["-f", "-y", &root_dev])
            .or_else(|e| {
                if e.contains("exit 1") {
                    Ok(String::new())
                } else {
                    Err(e)
                }
            })?;
        ops.run("/usr/sbin/resize2fs", &[&root_dev])?;
        ops.run(
            "/usr/sbin/e2label",
            &[&root_dev, &format!("tbase-root{letter}")],
        )
        .map(|_| ())
    })?;

    job.step(3, |ops| {
        ops.run(
            "/usr/sbin/mkfs.vfat",
            &["-F", "32", "-n", &format!("TBBOOT{letter}"), &boot_dev],
        )?;
        ops.mkdir(&src)?;
        ops.mkdir(&boot)?;
        ops.run(MOUNT, &["-o", "loop,ro", "-t", "vfat", &boot_file, &src])?;
        ops.run(MOUNT, &["-t", "vfat", &boot_dev, &boot])?;
        ops.run(
            RSYNC,
            &[
                "-rt",
                "--no-perms",
                "--no-owner",
                "--no-group",
                "--modify-window=2",
                &format!("{src}/"),
                &format!("{boot}/"),
            ],
        )?;
        ops.run(UMOUNT, &[&src]).map(|_| ())
    })?;

    job.step(4, |ops| {
        let root_uuid = partuuid(ops, &root_dev)?;
        let boot_uuid = partuuid(ops, &boot_dev)?;
        let data_uuid = partuuid(ops, &run.part(6))?;
        ops.mkdir(&root)?;
        ops.run(MOUNT, &["-t", "ext4", &root_dev, &root])?;
        let cmd = ops.read(&format!("{boot}/cmdline.txt"))?;
        if !cmd.contains("root=") {
            return Err("the release's cmdline.txt has no root= to rewrite".into());
        }
        ops.write(
            &format!("{boot}/cmdline.txt"),
            &tbase_system::plan::cmdline_with_root(cmd.trim(), &root_uuid),
        )?;
        let fstab = ops.read(&format!("{root}/etc/fstab"))?;
        ops.write(
            &format!("{root}/etc/fstab"),
            &tbase_system::plan::fstab_for(&fstab, &root_uuid, &boot_uuid, &data_uuid),
        )?;
        ops.write(&format!("{root}/etc/growroot-disabled"), "")?;
        ops.mkdir(&format!("{root}/data"))
    })?;

    job.step(5, |ops| {
        for p in slots::CARRY_OVER {
            if ops.exists(p) {
                ops.run(RSYNC, &["-aHAXR", "--numeric-ids", p, &format!("{root}/")])?;
            }
        }
        for (dir, pat) in slots::CARRY_MATCHING {
            if ops.exists(dir) {
                ops.mkdir(&format!("{root}{dir}"))?;
                ops.run(
                    RSYNC,
                    &[
                        "-aHAX",
                        "--numeric-ids",
                        &format!("--include={pat}"),
                        "--exclude=*",
                        &format!("{dir}/"),
                        &format!("{root}{dir}/"),
                    ],
                )?;
            }
        }
        for p in slots::CARRY_EXACT {
            if ops.exists(p) {
                ops.mkdir(&format!("{root}{p}"))?;
                ops.run(
                    RSYNC,
                    &[
                        "-aHAX",
                        "--numeric-ids",
                        "--delete",
                        &format!("{p}/"),
                        &format!("{root}{p}/"),
                    ],
                )?;
            }
        }
        for f in slots::MERGE_ACCOUNTS {
            let (group, id) = match *f {
                "/etc/passwd" | "/etc/group" => (f.ends_with("group"), Some(2)),
                _ => (f.ends_with("gshadow"), None),
            };
            let merged =
                slots::merge_accounts(&ops.read(&format!("{root}{f}"))?, &ops.read(f)?, group, id)?;
            ops.write(&format!("{root}{f}"), &merged)?;
        }
        // The console runs its own copy of the programs (privilege separation): give it the
        // release's.
        let bin = format!("{root}/var/lib/tbase/.local/bin");
        if ops.exists(&bin) {
            for b in ["tbased", "tbasectl", "tbase-fw"] {
                let new = format!("{root}/usr/local/bin/{b}");
                if ops.exists(&new) {
                    ops.run(
                        "/usr/bin/install",
                        &["-m", "0755", &new, &format!("{bin}/{b}")],
                    )?;
                }
            }
            if let Some((u, g)) = console {
                ops.run("/usr/bin/chown", &["-R", &format!("{u}:{g}"), &bin])?;
            }
        }
        Ok(())
    })?;

    job.step(6, |ops| {
        if !ops.exists(&format!("{root}/usr/lib/systemd/systemd")) {
            return Err("the slot has no init".into());
        }
        if !ops.exists(&format!("{boot}/config.txt")) {
            return Err("the slot's boot partition has no config.txt".into());
        }
        let v = release::running_version(&ops.read(&format!("{root}/etc/trillium-release"))?);
        if v.as_deref() != Some(m.version.as_str()) {
            return Err(format!("the slot holds {v:?}, not {}", m.version));
        }
        let _ = ops.run("/usr/bin/sync", &[]);
        ops.run(UMOUNT, &[&boot])?;
        ops.run(UMOUNT, &[&root]).map(|_| ())
    })?;
    Ok(())
}

// ------------------------------------------------------------------------------ real machine

pub struct Real;

impl Ops for Real {
    fn run(&mut self, prog: &str, a: &[&str]) -> Result<String, String> {
        if prog == "/usr/sbin/e2fsck" {
            return run_code(prog, a, None, Duration::from_secs(900), &[0, 1]);
        }
        let t = if prog == RSYNC || prog == "/usr/sbin/resize2fs" {
            1800
        } else {
            300
        };
        run_with_timeout(prog, a, None, Duration::from_secs(t))
    }
    fn read(&mut self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
    }
    fn write(&mut self, path: &str, body: &str) -> Result<(), String> {
        let tmp = format!("{path}.tbase-new");
        std::fs::write(&tmp, body).map_err(|e| format!("{tmp}: {e}"))?;
        // Keep the mode and owner of the file being replaced (shadow is 0640 root:shadow).
        if let Ok(meta) = std::fs::metadata(path) {
            use std::os::unix::fs::MetadataExt;
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
            let c = std::ffi::CString::new(tmp.clone()).map_err(|e| e.to_string())?;
            unsafe {
                libc::chown(c.as_ptr(), meta.uid(), meta.gid());
            }
        }
        std::fs::rename(&tmp, path).map_err(|e| format!("{path}: {e}"))
    }
    fn exists(&mut self, path: &str) -> bool {
        Path::new(path).exists()
    }
    fn mkdir(&mut self, path: &str) -> Result<(), String> {
        std::fs::create_dir_all(path).map_err(|e| format!("{path}: {e}"))
    }
    fn remove(&mut self, path: &str) {
        let _ = std::fs::remove_file(path);
    }
    fn sha256(&mut self, path: &str) -> Result<(String, u64), String> {
        file_sha256(path)
    }
    fn split(
        &mut self,
        image: &str,
        boot_file: &str,
        root_dev: &str,
        root_max: u64,
    ) -> Result<u64, String> {
        split_real(image, boot_file, root_dev, root_max)
    }
    fn dev_bytes(&mut self, dev: &str) -> Result<u64, String> {
        let name = dev.trim_start_matches("/dev/");
        std::fs::read_to_string(format!("/sys/class/block/{name}/size"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|s| s * 512)
            .ok_or_else(|| format!("{dev}: size unknown"))
    }
    fn report(&mut self, st: &Status) {
        let _ = write_status(st);
    }
}

pub fn file_sha256(path: &str) -> Result<(String, u64), String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut n = 0u64;
    loop {
        let k = f.read(&mut buf).map_err(|e| e.to_string())?;
        if k == 0 {
            break;
        }
        h.update(&buf[..k]);
        n += k as u64;
    }
    Ok((h.finalize().iter().map(|b| format!("{b:02x}")).collect(), n))
}

/// `xz -dc` the image and split it: boot partition to a file, root partition onto the slot.
fn split_real(image: &str, boot_file: &str, root_dev: &str, root_max: u64) -> Result<u64, String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/xz")
        .args(["-dc", image])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("xz: {e}"))?;
    let mut out = child.stdout.take().ok_or("xz: no output")?;
    let r = (|| {
        let mut head = vec![0u8; 34 * 512];
        out.read_exact(&mut head)
            .map_err(|e| format!("image: {e}"))?;
        let parts = slots::image_partitions(&head)?;
        let (b, rt) = slots::image_boot_and_root(&parts)?;
        if rt.bytes() > root_max {
            return Err(format!(
                "the release's root file system ({} MiB) is larger than the slot ({} MiB)",
                rt.bytes() >> 20,
                root_max >> 20
            ));
        }
        let mut bf = std::fs::File::create(boot_file).map_err(|e| format!("{boot_file}: {e}"))?;
        let mut rd = std::fs::OpenOptions::new()
            .write(true)
            .open(root_dev)
            .map_err(|e| format!("{root_dev}: {e}"))?;
        let mut rest = std::io::Cursor::new(head).chain(&mut out);
        slots::split_image(&mut rest, b, rt, &mut bf, &mut rd)?;
        rd.flush().map_err(|e| e.to_string())?;
        rd.sync_all().map_err(|e| e.to_string())?;
        bf.sync_all().map_err(|e| e.to_string())?;
        Ok(rt.bytes())
    })();
    let _ = child.kill();
    let _ = child.wait();
    r
}

pub fn write_status(st: &Status) -> Result<(), String> {
    std::fs::create_dir_all(WORK).map_err(|e| e.to_string())?;
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(WORK, std::fs::Permissions::from_mode(0o700));
    let tmp = format!("{STATUS}.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(st).unwrap_or_default())
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, STATUS).map_err(|e| e.to_string())
}

pub fn read_status() -> Option<Status> {
    serde_json::from_slice(&std::fs::read(STATUS).ok()?).ok()
}

// ------------------------------------------------------------------------------ requests

fn deny(class: &str, e: impl Into<String>) -> Value {
    json!({ "ok": false, "class": class, "error": e.into() })
}

fn running() -> Result<Running, String> {
    let src = run_with_timeout(
        "/usr/bin/findmnt",
        &["-n", "-o", "SOURCE", "/"],
        None,
        Duration::from_secs(10),
    )?;
    slots::running_from_root(&src)
}

fn running_version() -> String {
    std::fs::read_to_string("/etc/trillium-release")
        .ok()
        .and_then(|s| release::running_version(&s))
        .unwrap_or_default()
}

/// Copy the release from the inbox (root-only), then verify the copy. Returns the manifest.
fn take_from_inbox(allow_downgrade: bool) -> Result<(SystemManifest, Running), String> {
    let run = running()?;
    if !Path::new("/data").is_dir() || !is_mountpoint("/data") {
        return Err("/data is not mounted".into());
    }
    std::fs::create_dir_all(WORK).map_err(|e| e.to_string())?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(WORK, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| e.to_string())?;
    let copy = |name: &str| -> Result<String, String> {
        let from = format!("{INBOX}/{name}");
        let meta = std::fs::symlink_metadata(&from).map_err(|_| format!("no {name} in {INBOX}"))?;
        if !meta.file_type().is_file() {
            return Err(format!("{from} is not a plain file"));
        }
        let to = format!("{WORK}/{name}");
        std::fs::copy(&from, &to).map_err(|e| format!("{from}: {e}"))?;
        Ok(to)
    };
    let mpath = copy(release::MANIFEST_NAME)?;
    let spath = copy(release::SIG_NAME)?;
    let m = release::verify(
        &std::fs::read(&mpath).map_err(|e| e.to_string())?,
        &std::fs::read_to_string(&spath).map_err(|e| e.to_string())?,
        release::BUILTIN_KEYS,
    )?;
    let have = running_version();
    if !allow_downgrade && !release::is_newer(&m.version, &have).unwrap_or(false) {
        return Err(format!(
            "{} is not newer than the running {have}",
            m.version
        ));
    }
    // Only one release image is kept.
    if let Ok(rd) = std::fs::read_dir(WORK) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.ends_with(".img.xz") && n != m.image.name {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let ipath = format!("{WORK}/{}", m.image.name);
    let need_copy = file_sha256(&ipath)
        .map(|(s, n)| s != m.image.sha256 || n != m.image.size)
        .unwrap_or(true);
    if need_copy {
        copy(&m.image.name)?;
    }
    let (sum, size) = file_sha256(&ipath)?;
    if sum != m.image.sha256 || size != m.image.size {
        let _ = std::fs::remove_file(&ipath);
        return Err("the image does not match the signed manifest".into());
    }
    Ok((m, run))
}

/// `tbase-privd system-update-stage DIR` (root, on the unit): copy a release's manifest,
/// signature and image from DIR into [INBOX], owned by the console's account. The release is
/// checked here only for a readable manifest; the console's Check verifies it fully.
pub fn stage_from(dir: &str) -> Result<String, String> {
    let mb = std::fs::read(format!("{dir}/{}", release::MANIFEST_NAME))
        .map_err(|e| format!("{dir}: {e}"))?;
    let m: SystemManifest = serde_json::from_slice(&mb).map_err(|e| format!("manifest: {e}"))?;
    release::validate(&m)?;
    std::fs::create_dir_all(INBOX).map_err(|e| e.to_string())?;
    for n in [
        release::MANIFEST_NAME,
        release::SIG_NAME,
        m.image.name.as_str(),
    ] {
        std::fs::copy(format!("{dir}/{n}"), format!("{INBOX}/{n}"))
            .map_err(|e| format!("{n}: {e}"))?;
    }
    if let Some((u, g)) = crate::server::lookup_user(SERVICE_USER) {
        run_with_timeout(
            "/usr/bin/chown",
            &["-R", &format!("{u}:{g}"), INBOX],
            None,
            Duration::from_secs(30),
        )?;
    }
    Ok(format!("staged {} in {INBOX}; check it in the console (Settings, System) or with: trillium-base system update check", m.version))
}

fn is_mountpoint(p: &str) -> bool {
    std::fs::read_to_string("/proc/self/mounts")
        .unwrap_or_default()
        .lines()
        .any(|l| l.split(' ').nth(1) == Some(p))
}

fn busy() -> bool {
    read_status().is_some_and(|s| matches!(s.state, State::Writing | State::Trying))
        && run_with_timeout(
            "/usr/bin/systemctl",
            &["is-active", "--quiet", UNIT],
            None,
            Duration::from_secs(10),
        )
        .is_ok()
}

/// Verify the release in the inbox and say what an update would do. Writes no slot.
pub fn check(allow_downgrade: bool) -> Value {
    if busy() {
        return deny("busy", "a system update is running");
    }
    match take_from_inbox(allow_downgrade) {
        Ok((m, run)) => {
            let st = Status::new(&m, &running_version(), &run, State::Checked);
            let _ = write_status(&st);
            json!({ "ok": true, "manifest": m, "status": st })
        }
        Err(e) => deny("denied", e),
    }
}

/// Write the checked release into the idle slot, in the background.
pub fn apply(version: &str, sha256: &str, allow_downgrade: bool) -> Value {
    if busy() {
        return deny("busy", "a system update is running");
    }
    let (m, run) = match take_from_inbox(allow_downgrade) {
        Ok(x) => x,
        Err(e) => return deny("denied", e),
    };
    if m.version != version || m.image.sha256 != sha256 {
        return deny(
            "denied",
            "the release changed since it was checked; check it again",
        );
    }
    let mut st = Status::new(&m, &running_version(), &run, State::Writing);
    st.updated = now();
    if let Err(e) = write_status(&st) {
        return deny("other", e);
    }
    let r = run_with_timeout(
        "/usr/bin/systemd-run",
        &[
            "--unit",
            UNIT,
            "--collect",
            "--no-block",
            "--description=Trillium Base: write a system release into the idle slot",
            "-p",
            "NoNewPrivileges=yes",
            "-p",
            "PrivateNetwork=yes",
            PRIVD_BIN,
            "system-update-job",
        ],
        None,
        Duration::from_secs(30),
    );
    if let Err(e) = r {
        st.state = State::Failed;
        st.error = format!("could not start the update job: {e}");
        let _ = write_status(&st);
        return deny("other", st.error);
    }
    json!({ "ok": true, "status": st })
}

pub fn status() -> Value {
    let run = running().ok();
    json!({
        "ok": true,
        "status": read_status(),
        "running_version": running_version(),
        "running_slot": run.as_ref().map(|r| r.slot),
        "ab": run.is_some(),
    })
}

/// `tbase-privd system-update-job`: what the transient unit runs.
pub fn job_main() -> i32 {
    let m = match std::fs::read(format!("{WORK}/{}", release::MANIFEST_NAME))
        .map_err(|e| e.to_string())
        .and_then(|b| {
            let sig = std::fs::read_to_string(format!("{WORK}/{}", release::SIG_NAME))
                .map_err(|e| e.to_string())?;
            release::verify(&b, &sig, release::BUILTIN_KEYS)
        }) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("tbase-privd system-update-job: {e}");
            return 2;
        }
    };
    let run = match running() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("tbase-privd system-update-job: {e}");
            return 2;
        }
    };
    let ids = crate::server::lookup_user(SERVICE_USER);
    let st = run_job(&m, &running_version(), &run, &mut Real, ids);
    eprintln!("tbase-privd system-update-job: {:?} {}", st.state, st.error);
    i32::from(st.state != State::Written)
}

/// Mount the config partition, run `f` on autoboot.txt's path, unmount.
fn with_autoboot<T>(run: &Running, f: impl FnOnce(&str) -> Result<T, String>) -> Result<T, String> {
    let dir = format!("{MNT}/config");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    run_with_timeout(
        MOUNT,
        &["-t", "vfat", &run.part(1), &dir],
        None,
        Duration::from_secs(30),
    )?;
    let r = f(&format!("{dir}/autoboot.txt"));
    let _ = run_with_timeout("/usr/bin/sync", &[], None, Duration::from_secs(30));
    let _ = run_with_timeout(UMOUNT, &[&dir], None, Duration::from_secs(30));
    r
}

/// Restart once into the slot just written. Only after a written update.
pub fn try_now() -> Value {
    let Some(mut st) = read_status() else {
        return deny("denied", "no system update has been written");
    };
    if st.state != State::Written {
        return deny(
            "denied",
            "a trial restart is offered only after an update was written",
        );
    }
    let run = match running() {
        Ok(r) => r,
        Err(e) => return deny("denied", e),
    };
    // Normal start stays on the running slot; the one-time trial goes to the other.
    let r = with_autoboot(&run, |p| {
        let want = slots::autoboot_for(run.slot);
        if std::fs::read_to_string(p).ok().as_deref() != Some(want.as_str()) {
            let tmp = format!("{p}.new");
            std::fs::write(&tmp, &want).map_err(|e| e.to_string())?;
            std::fs::rename(&tmp, p).map_err(|e| e.to_string())?;
        }
        Ok(())
    });
    if let Err(e) = r {
        return deny("other", e);
    }
    st.state = State::Trying;
    st.updated = now();
    let _ = write_status(&st);
    match run_with_timeout(
        "/usr/bin/systemctl",
        &["reboot", "--reboot-argument=0 tryboot"],
        None,
        Duration::from_secs(30),
    ) {
        Ok(_) => json!({ "ok": true }),
        Err(e) => deny("other", e),
    }
}

/// Does the console answer on its port with `version`?
pub fn console_healthy(version: &str) -> bool {
    let Ok(mut s) = std::net::TcpStream::connect_timeout(
        &([127, 0, 0, 1], CONSOLE_PORT).into(),
        Duration::from_secs(3),
    ) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    if s.write_all(b"GET /api/v1/info HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut b = Vec::new();
    let _ = s.take(64 * 1024).read_to_end(&mut b);
    let t = String::from_utf8_lossy(&b);
    let first = t.lines().next().unwrap_or("");
    first.split(' ').nth(1) == Some("200") && t.contains(&format!("\"{version}\""))
}

/// What to do at start, given the slot that started, whether this was the one-time trial, and
/// the committed slot. Pure, for tests.
#[derive(Debug, PartialEq, Eq)]
pub enum AtBoot {
    /// A normal start.
    Nothing,
    /// A trial of a new slot: commit it once healthy.
    CommitWhenHealthy,
    /// The old slot started after a trial was requested: the trial failed.
    ReportFailedTrial,
}

pub fn at_boot(
    booted: Slot,
    tryboot: bool,
    committed: Option<Slot>,
    last: Option<&Status>,
) -> AtBoot {
    if tryboot && committed != Some(booted) {
        return AtBoot::CommitWhenHealthy;
    }
    if last.is_some_and(|s| s.state == State::Trying && s.from_slot == booted) {
        return AtBoot::ReportFailedTrial;
    }
    AtBoot::Nothing
}

/// Written once this start needs no fallback: tbase-trial-fallback (image) then leaves it alone.
pub const COMMITTED_MARK: &str = "/run/tbase-slot-committed";

fn mark_committed() {
    let _ = std::fs::write(COMMITTED_MARK, b"");
}

/// `tbase-privd slot-commit`, run once at every start by tbase-slot-commit.service.
pub fn commit_at_boot() -> i32 {
    let tryboot_flag = std::fs::read("/proc/device-tree/chosen/bootloader/tryboot")
        .ok()
        .is_some_and(|b| b.len() >= 4 && b[..4] != [0, 0, 0, 0]);
    let Ok(run) = running() else {
        // Not an A/B system. On a trial start, leave the deadline fallback armed.
        if !tryboot_flag {
            mark_committed();
        }
        return 0;
    };
    let dt = |n: &str| -> Option<u32> {
        let b = std::fs::read(format!("/proc/device-tree/chosen/bootloader/{n}")).ok()?;
        (b.len() >= 4).then(|| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let booted = dt("partition")
        .and_then(Slot::from_boot_partition)
        .unwrap_or(run.slot);
    let tryboot = dt("tryboot").is_some_and(|v| v != 0);
    let committed = with_autoboot(&run, |p| {
        Ok(std::fs::read_to_string(p)
            .ok()
            .as_deref()
            .and_then(slots::committed_slot))
    })
    .unwrap_or(None);
    let last = read_status();
    match at_boot(booted, tryboot, committed, last.as_ref()) {
        AtBoot::Nothing => {
            mark_committed();
            0
        }
        AtBoot::ReportFailedTrial => {
            mark_committed();
            if let Some(mut s) = last {
                s.state = State::TrialFailed;
                s.error = format!(
                    "{} did not come up in slot {:?}; the unit is back on {}",
                    s.version, s.to_slot, s.running_version
                );
                s.updated = now();
                let _ = write_status(&s);
            }
            0
        }
        AtBoot::CommitWhenHealthy => {
            let version = running_version();
            let end = Instant::now() + Duration::from_secs(TRIAL_HEALTH_SECS);
            let mut ok = false;
            while Instant::now() < end {
                if console_healthy(&version) {
                    ok = true;
                    break;
                }
                std::thread::sleep(Duration::from_secs(3));
            }
            if !ok {
                eprintln!("tbase-privd slot-commit: the console did not answer with {version} within {TRIAL_HEALTH_SECS} s; restarting into the old slot");
                let _ = run_with_timeout(
                    "/usr/bin/systemctl",
                    &["reboot"],
                    None,
                    Duration::from_secs(30),
                );
                return 1;
            }
            let r = with_autoboot(&run, |p| {
                let tmp = format!("{p}.new");
                std::fs::write(&tmp, slots::autoboot_for(booted)).map_err(|e| e.to_string())?;
                std::fs::rename(&tmp, p).map_err(|e| e.to_string())
            });
            if r.is_ok() {
                mark_committed();
            }
            if let Some(mut s) = last {
                s.state = if r.is_ok() {
                    State::Committed
                } else {
                    State::Failed
                };
                s.error = r.as_ref().err().cloned().unwrap_or_default();
                s.updated = now();
                let _ = write_status(&s);
            }
            i32::from(r.is_err())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tbase_system::release::SystemImage;

    fn manifest() -> SystemManifest {
        SystemManifest {
            schema: 1,
            product: release::PRODUCT.into(),
            version: "0.4.0-beta.7".into(),
            channel: "beta".into(),
            commit: String::new(),
            released: String::new(),
            arch: release::ARCH.into(),
            notes: String::new(),
            image: SystemImage {
                name: "trillium-base-0.4.0-beta.7.img.xz".into(),
                sha256: "a".repeat(64),
                size: 100,
            },
        }
    }

    #[derive(Default)]
    struct Rec {
        calls: Vec<String>,
        files: HashMap<String, String>,
        fail_on: Option<String>,
        sum: Option<(String, u64)>,
        reports: Vec<Status>,
    }

    impl Ops for Rec {
        fn run(&mut self, prog: &str, a: &[&str]) -> Result<String, String> {
            let line = format!("{} {}", prog.rsplit('/').next().unwrap(), a.join(" "));
            self.calls.push(line.clone());
            if self
                .fail_on
                .as_ref()
                .is_some_and(|f| line.starts_with(f.as_str()))
            {
                return Err(format!("{line} failed"));
            }
            if prog == BLKID {
                return Ok(format!(
                    "uuid-{}\n",
                    a.last().unwrap().rsplit('p').next().unwrap()
                ));
            }
            Ok(String::new())
        }
        fn read(&mut self, path: &str) -> Result<String, String> {
            if let Some(b) = self.files.get(path) {
                return Ok(b.clone());
            }
            Ok(match path {
                p if p.ends_with("/cmdline.txt") => "console=tty1 root=PARTUUID=img-02 rootwait quiet".into(),
                p if p.ends_with("/etc/fstab") => "PARTUUID=img-02 / ext4 defaults 0 1\nPARTUUID=img-01 /boot/firmware vfat defaults 0 2\n".into(),
                p if p.ends_with("/etc/trillium-release") => "VERSION_ID=0.4.0-beta.7\n".into(),
                "/etc/passwd" => "root:x:0:0::/root:/bin/sh\ntbase:x:990:990::/var/lib/tbase:/usr/sbin/nologin\n".into(),
                "/etc/group" => "audio:x:29:tbase\ntbase:x:990:\n".into(),
                p if p.ends_with("/etc/passwd") => "root:x:0:0::/root:/bin/sh\n".into(),
                p if p.ends_with("/etc/group") => "audio:x:29:\n".into(),
                "/proc/self/mounts" => "/dev/nvme0n1p4 / ext4 rw 0 0\n".into(),
                _ => String::new(),
            })
        }
        fn write(&mut self, path: &str, body: &str) -> Result<(), String> {
            self.calls.push(format!("write {path}"));
            self.files.insert(path.into(), body.into());
            Ok(())
        }
        fn exists(&mut self, path: &str) -> bool {
            !path.contains("tbase-fw")
        }
        fn mkdir(&mut self, _path: &str) -> Result<(), String> {
            Ok(())
        }
        fn remove(&mut self, path: &str) {
            self.calls.push(format!("remove {path}"));
        }
        fn sha256(&mut self, _path: &str) -> Result<(String, u64), String> {
            Ok(self.sum.clone().unwrap_or(("a".repeat(64), 100)))
        }
        fn split(&mut self, image: &str, boot: &str, root: &str, _max: u64) -> Result<u64, String> {
            self.calls.push(format!("split {image} {boot} {root}"));
            Ok(1)
        }
        fn dev_bytes(&mut self, _dev: &str) -> Result<u64, String> {
            Ok(10 << 30)
        }
        fn report(&mut self, st: &Status) {
            self.reports.push(st.clone());
        }
    }

    fn running_a() -> Running {
        Running {
            disk: "nvme0n1".into(),
            slot: Slot::A,
        }
    }

    #[test]
    fn writes_only_the_idle_slot_in_order() {
        let mut r = Rec::default();
        let st = run_job(
            &manifest(),
            "0.4.0-beta.6",
            &running_a(),
            &mut r,
            Some((990, 990)),
        );
        assert_eq!(st.state, State::Written, "{}", st.error);
        assert_eq!((st.from_slot, st.to_slot), (Slot::A, Slot::B));
        // Slot B is p3 (boot) and p5 (root); slot A's partitions are never written.
        assert!(r
            .calls
            .iter()
            .any(|c| c.starts_with("split") && c.ends_with("/dev/nvme0n1p5")));
        assert!(r
            .calls
            .iter()
            .any(|c| c == "mkfs.vfat -F 32 -n TBBOOTB /dev/nvme0n1p3"));
        assert!(!r
            .calls
            .iter()
            .any(|c| c.contains("nvme0n1p4") || c.contains("nvme0n1p2") || c.contains("p1 ")));
        // No bootloader or start-up order change, no autoboot.txt.
        assert!(!r
            .calls
            .iter()
            .any(|c| c.contains("rpi-eeprom") || c.contains("autoboot")));
        let pos = |p: &str| {
            r.calls
                .iter()
                .position(|c| c.starts_with(p))
                .unwrap_or_else(|| panic!("{p}: {:#?}", r.calls))
        };
        assert!(pos("split") < pos("e2fsck") && pos("e2fsck") < pos("resize2fs"));
        assert!(
            pos("resize2fs") < pos("mkfs.vfat")
                && pos("mkfs.vfat") < pos("write /run/tbase-priv/sysupdate/boot/cmdline.txt")
        );
        let cmd = &r.files["/run/tbase-priv/sysupdate/boot/cmdline.txt"];
        assert!(cmd.starts_with("root=PARTUUID=uuid-5 "), "{cmd}");
        // Identity and accounts carried; the console gets the release's programs.
        assert!(r.files["/run/tbase-priv/sysupdate/root/etc/passwd"].contains("tbase:x:990"));
        assert!(r.files["/run/tbase-priv/sysupdate/root/etc/group"].contains("audio:x:29:tbase"));
        assert!(r
            .calls
            .iter()
            .any(|c| c.starts_with("rsync -aHAXR --numeric-ids /etc/machine-id")));
        assert!(r.calls.iter().any(|c| c
            .contains("--delete /var/lib/tbase/ /run/tbase-priv/sysupdate/root/var/lib/tbase/")));
        // Network library credentials and their mount units survive the update.
        assert!(r
            .calls
            .iter()
            .any(|c| c.starts_with("rsync -aHAXR --numeric-ids /etc/trillium-base ")));
        assert!(r.calls.iter().any(|c| c.contains(
            "--include=mnt-net-* --exclude=* /etc/systemd/system/ /run/tbase-priv/sysupdate/root/etc/systemd/system/"
        )));
        assert!(r.calls.iter().any(|c| c
            .starts_with("install -m 0755 /run/tbase-priv/sysupdate/root/usr/local/bin/tbased")));
        assert!(r
            .calls
            .iter()
            .any(|c| c == "remove /data/.tbase-system-update/boot.fat"));
    }

    #[test]
    fn a_changed_image_writes_nothing() {
        let mut r = Rec {
            sum: Some(("b".repeat(64), 100)),
            ..Default::default()
        };
        let st = run_job(&manifest(), "0.4.0-beta.6", &running_a(), &mut r, None);
        assert_eq!(st.state, State::Failed);
        assert!(!r
            .calls
            .iter()
            .any(|c| c.starts_with("split") || c.starts_with("mkfs") || c.starts_with("write")));
    }

    #[test]
    fn a_slot_with_the_wrong_release_fails_verification() {
        let mut r = Rec::default();
        r.files.insert(
            "/run/tbase-priv/sysupdate/root/etc/trillium-release".into(),
            "VERSION_ID=0.4.0-beta.6\n".into(),
        );
        let st = run_job(&manifest(), "0.4.0-beta.6", &running_a(), &mut r, None);
        assert_eq!(st.state, State::Failed);
        assert!(st.error.starts_with("Verify"), "{}", st.error);
        assert!(r
            .calls
            .iter()
            .any(|c| c.starts_with("umount /run/tbase-priv/sysupdate/root")));
    }

    #[test]
    fn boot_decisions() {
        let trying = Status::new(&manifest(), "0.4.0-beta.6", &running_a(), State::Trying);
        // Trial start of B while A is committed: commit once healthy.
        assert_eq!(
            at_boot(Slot::B, true, Some(Slot::A), Some(&trying)),
            AtBoot::CommitWhenHealthy
        );
        // Back on A after a requested trial: report the failure.
        assert_eq!(
            at_boot(Slot::A, false, Some(Slot::A), Some(&trying)),
            AtBoot::ReportFailedTrial
        );
        // Ordinary starts.
        assert_eq!(
            at_boot(Slot::A, false, Some(Slot::A), None),
            AtBoot::Nothing
        );
        let done = Status {
            state: State::Committed,
            ..trying.clone()
        };
        assert_eq!(
            at_boot(Slot::B, false, Some(Slot::B), Some(&done)),
            AtBoot::Nothing
        );
    }

    #[test]
    fn requests_are_validated() {
        use crate::Request;
        let ok = |r: Request| r.validate(false).is_ok();
        assert!(ok(Request::SystemUpdateCheck {
            allow_downgrade: false
        }));
        assert!(ok(Request::SystemUpdateApply {
            version: "0.4.0-beta.7".into(),
            sha256: "a".repeat(64),
            allow_downgrade: false
        }));
        assert!(!ok(Request::SystemUpdateApply {
            version: "0.4.0-beta.7".into(),
            sha256: "xyz".into(),
            allow_downgrade: false
        }));
        assert!(!ok(Request::SystemUpdateApply {
            version: "../x".into(),
            sha256: "a".repeat(64),
            allow_downgrade: false
        }));
        assert!(ok(Request::SystemUpdateStatus) && ok(Request::SystemUpdateTry));
    }
}
