// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Registered drives (docs/storage.md): the registry in
//! `~/.config/trillium-base/storage.toml`, the observed block devices (from `lsblk -J`),
//! and the state machine the drive manager in tbased runs on every poll. Pure logic,
//! so the transitions are unit-tested without hardware.
//!
//! ```toml
//! [[drive]]
//! uuid = "1A2B-3C4D"          # filesystem UUID: the identity of a drive
//! name = "music_1TB"              # shown in the console; also the default mount folder
//! role = "library"            # library | staging | archive | capture
//! access = "rw"               # ro | rw
//! mount = "/data/tbase"       # default /media/tbase/<name>
//! ignored = ["5E6F-7A8B"]     # (top level) unknown drives the user chose to ignore
//! ```

use serde::{Deserialize, Serialize};

pub const ROLES: &[&str] = &["library", "staging", "archive", "capture"];
pub const MOUNT_ROOT: &str = "/media/tbase";
/// The one mount point outside MOUNT_ROOT (the original library drive).
pub const LEGACY_MOUNT: &str = "/data/tbase";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DriveCfg {
    pub uuid: String,
    pub name: String,
    #[serde(default = "library")]
    pub role: String,
    /// "ro" or "rw".
    #[serde(default = "ro")]
    pub access: String,
    /// Empty: /media/tbase/<name>.
    #[serde(default)]
    pub mount: String,
    /// Mount automatically when plugged in (default true).
    #[serde(default = "yes")]
    pub auto: bool,
}

fn library() -> String {
    "library".into()
}
fn ro() -> String {
    "ro".into()
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub drive: Vec<DriveCfg>,
    #[serde(default)]
    pub ignored: Vec<String>,
}

impl Registry {
    pub fn parse(t: &str) -> Result<Registry, String> {
        let r: Registry = toml::from_str(t).map_err(|e| e.to_string())?;
        for d in &r.drive {
            d.validate()?;
        }
        Ok(r)
    }
    pub fn to_toml(&self) -> String {
        format!("# Registered drives. Managed by the console (Settings > Drives); see docs/storage.md.\n{}", toml::to_string(self).unwrap_or_default())
    }
    pub fn get(&self, uuid: &str) -> Option<&DriveCfg> {
        self.drive
            .iter()
            .find(|d| d.uuid.eq_ignore_ascii_case(uuid))
    }
    pub fn by_name(&self, name: &str) -> Option<&DriveCfg> {
        self.drive.iter().find(|d| d.name == name)
    }
    /// Add or replace one drive; names and mount points must stay unique.
    pub fn upsert(&mut self, d: DriveCfg) -> Result<(), String> {
        d.validate()?;
        for o in self
            .drive
            .iter()
            .filter(|o| !o.uuid.eq_ignore_ascii_case(&d.uuid))
        {
            if o.name == d.name {
                return Err(format!("another drive is already called {:?}", d.name));
            }
            if o.mount_path() == d.mount_path() {
                return Err(format!(
                    "another drive already mounts at {}",
                    d.mount_path()
                ));
            }
        }
        self.ignored.retain(|u| !u.eq_ignore_ascii_case(&d.uuid));
        match self
            .drive
            .iter_mut()
            .find(|o| o.uuid.eq_ignore_ascii_case(&d.uuid))
        {
            Some(o) => *o = d,
            None => self.drive.push(d),
        }
        Ok(())
    }
}

pub fn valid_uuid(u: &str) -> bool {
    (4..=64).contains(&u.len()) && u.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c))
}

impl DriveCfg {
    pub fn mount_path(&self) -> String {
        if self.mount.is_empty() {
            format!("{MOUNT_ROOT}/{}", self.name)
        } else {
            self.mount.clone()
        }
    }
    pub fn writable(&self) -> bool {
        self.access == "rw"
    }
    pub fn validate(&self) -> Result<(), String> {
        if !valid_uuid(&self.uuid) {
            return Err(format!("bad filesystem id {:?}", self.uuid));
        }
        if !valid_name(&self.name) {
            return Err(format!("name {:?}: use letters, digits, dot, dash or underscore (up to 64), starting with a letter or digit", self.name));
        }
        if !ROLES.contains(&self.role.as_str()) {
            return Err(format!("role must be one of {}", ROLES.join(", ")));
        }
        if !["ro", "rw"].contains(&self.access.as_str()) {
            return Err("access must be ro or rw".into());
        }
        let m = self.mount_path();
        let ok = m == LEGACY_MOUNT
            || m.strip_prefix(&format!("{MOUNT_ROOT}/"))
                .is_some_and(valid_name);
        if !ok {
            return Err(format!(
                "mount point must be {MOUNT_ROOT}/<name> or {LEGACY_MOUNT}"
            ));
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ observed devices

/// One filesystem seen by `lsblk`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Seen {
    pub uuid: String,
    pub label: String,
    pub fstype: String,
    pub dev: String,
    pub disk: String,
    pub size: u64,
    pub model: String,
    pub tran: String,
    pub mountpoint: String,
    pub fsavail: Option<u64>,
    pub fssize: Option<u64>,
}

fn s(v: &serde_json::Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}
fn n(v: &serde_json::Value, k: &str) -> Option<u64> {
    let x = v.get(k)?;
    x.as_u64()
        .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
}

/// Partition labels of the Trillium Base system layout (see tbase-system's plan). A disk
/// that carries any of them holds the system, so none of its partitions is offered as a drive.
pub const SYSTEM_LABELS: &[&str] = &[
    "TBCONFIG",
    "TBBOOTA",
    "TBBOOTB",
    "tbase-rootA",
    "tbase-rootB",
    "tbase-data",
];

/// Mount points that only a system disk has.
const SYSTEM_MOUNTS: &[&str] = &["/", "/boot/firmware", "/data"];

/// True when this lsblk disk entry (with its children) holds the running system or a
/// Trillium Base system layout.
fn is_system_disk(d: &serde_json::Value) -> bool {
    let label = s(d, "label");
    let mount = s(d, "mountpoint");
    SYSTEM_LABELS.contains(&label.as_str())
        || SYSTEM_MOUNTS.contains(&mount.as_str())
        || d.get("children")
            .and_then(|c| c.as_array())
            .into_iter()
            .flatten()
            .any(is_system_disk)
}

/// Parse `lsblk -J -b -o NAME,PATH,UUID,LABEL,FSTYPE,SIZE,FSAVAIL,FSSIZE,MOUNTPOINT,TRAN,MODEL,PKNAME`.
/// Only filesystems on USB disks (and other non-system disks) are returned; the SD card,
/// a disk holding the system layout (an NVMe the system was installed on), swap and loop
/// devices are left out.
pub fn parse_lsblk(json: &str) -> Vec<Seen> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let mut out = Vec::new();
    fn walk(d: &serde_json::Value, disk: &serde_json::Value, out: &mut Vec<Seen>) {
        let fstype = s(d, "fstype");
        let uuid = s(d, "uuid");
        let name = s(disk, "name");
        let system =
            name.starts_with("mmcblk") || name.starts_with("zram") || name.starts_with("loop");
        // The EFI system partition that some drives carry is never a library.
        let esp = fstype == "vfat"
            && matches!(s(d, "label").to_ascii_uppercase().as_str(), "EFI" | "ESP");
        if !system
            && !esp
            && !uuid.is_empty()
            && !fstype.is_empty()
            && fstype != "swap"
            && !s(d, "path").is_empty()
        {
            out.push(Seen {
                uuid,
                label: s(d, "label"),
                fstype,
                dev: s(d, "path"),
                disk: s(disk, "path"),
                size: n(d, "size").unwrap_or(0),
                model: s(disk, "model").trim().to_string(),
                tran: s(disk, "tran"),
                mountpoint: s(d, "mountpoint"),
                fsavail: n(d, "fsavail"),
                fssize: n(d, "fssize"),
            });
        }
        for c in d
            .get("children")
            .and_then(|c| c.as_array())
            .into_iter()
            .flatten()
        {
            walk(c, disk, out);
        }
    }
    for d in v
        .get("blockdevices")
        .and_then(|b| b.as_array())
        .into_iter()
        .flatten()
    {
        if !is_system_disk(d) {
            walk(d, d, &mut out);
        }
    }
    out
}

// ------------------------------------------------------------------ state machine

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// Not connected.
    Offline,
    /// Connected, filesystem check running before the mount.
    Checking,
    /// Mounted as registered.
    Online,
    /// Mounted read-only although registered writable (check found problems, or the kernel
    /// remounted it read-only after errors).
    ReadOnlyFallback,
    /// Eject in progress (stopping playback, waiting for open files, unmounting).
    Ejecting,
    /// Unmounted by the user; safe to unplug. Not mounted again until it is unplugged and
    /// plugged back in, or Attach is pressed.
    Ejected,
    /// Disappeared while mounted (unplugged without Eject).
    Removed,
    /// Connected but mounted somewhere else (the desktop automounter, by hand).
    Foreign,
    /// Connected, not mounted; an attach failed or auto-mount is off.
    Error,
    /// Connected, not mounted, auto-mount off (waiting for Attach).
    Idle,
}

/// What the manager should do after a poll.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    None,
    /// Check, then mount (rw if registered rw and the check is clean, else ro).
    Attach,
    /// Lazy-unmount the stale mount point of a drive that went away.
    CleanupStale,
    /// Tell the libraries the drive went offline / came back.
    NotifyOffline,
}

/// The poll observation for one registered drive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Obs {
    pub present: bool,
    /// Where it is mounted now (empty: not mounted).
    pub mounted_at: String,
    /// Mounted read-only right now.
    pub mounted_ro: bool,
}

/// One step of the per-drive state machine. Busy states (Checking, Ejecting) belong to a
/// running operation and are left alone by the poll, except that a vanished device ends
/// them.
pub fn step(prev: &State, o: &Obs, cfg: &DriveCfg) -> (State, Action) {
    use State::*;
    let ours = !o.mounted_at.is_empty() && o.mounted_at == cfg.mount_path();
    if !o.present {
        return match prev {
            Online | ReadOnlyFallback | Foreign => (Removed, Action::CleanupStale),
            Checking | Ejecting => (Removed, Action::CleanupStale),
            Removed => (Removed, Action::None),
            _ => (Offline, Action::None),
        };
    }
    match prev {
        Checking | Ejecting => (prev.clone(), Action::None),
        _ if ours => {
            let st = if cfg.writable() && o.mounted_ro {
                ReadOnlyFallback
            } else {
                Online
            };
            (st, Action::None)
        }
        _ if !o.mounted_at.is_empty() => (Foreign, Action::None),
        // Present and not mounted.
        Ejected => (Ejected, Action::None),
        Error => (Error, Action::None),
        Online | ReadOnlyFallback => (Offline, Action::NotifyOffline), // unmounted behind our back
        _ if cfg.auto => (Checking, Action::Attach),
        _ => (Idle, Action::None),
    }
}

/// The mount mode after a filesystem check.
pub fn mount_mode(cfg: &DriveCfg, check_clean: bool) -> (&'static str, bool) {
    match (cfg.writable(), check_clean) {
        (true, true) => ("rw", false),
        (true, false) => ("ro", true),
        (false, _) => ("ro", false),
    }
}

pub fn label(st: &State) -> &'static str {
    match st {
        State::Offline => "offline",
        State::Checking => "checking",
        State::Online => "online",
        State::ReadOnlyFallback => "read-only fallback",
        State::Ejecting => "ejecting",
        State::Ejected => "safe to unplug",
        State::Removed => "removed without eject",
        State::Foreign => "mounted elsewhere",
        State::Error => "error",
        State::Idle => "not mounted",
    }
}

/// True when `path` is on the drive mounted at `mount` (same folder or below it).
pub fn under(path: &str, mount: &str) -> bool {
    let (p, m) = (path.trim_end_matches('/'), mount.trim_end_matches('/'));
    !m.is_empty() && (p == m || p.starts_with(&format!("{m}/")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use State::*;

    fn cfg(rw: bool) -> DriveCfg {
        DriveCfg {
            uuid: "1A2B-3C4D".into(),
            name: "music_1TB".into(),
            role: "library".into(),
            access: if rw { "rw" } else { "ro" }.into(),
            mount: LEGACY_MOUNT.into(),
            auto: true,
        }
    }
    fn obs(present: bool, at: &str, ro: bool) -> Obs {
        Obs {
            present,
            mounted_at: at.into(),
            mounted_ro: ro,
        }
    }

    #[test]
    fn plug_in_attaches() {
        assert_eq!(
            step(&Offline, &obs(true, "", false), &cfg(true)),
            (Checking, Action::Attach)
        );
    }
    #[test]
    fn no_auto_waits() {
        let mut c = cfg(true);
        c.auto = false;
        assert_eq!(step(&Offline, &obs(true, "", false), &c).0, Idle);
    }
    #[test]
    fn mounted_at_start_is_online() {
        assert_eq!(
            step(&Offline, &obs(true, "/data/tbase", false), &cfg(true)).0,
            Online
        );
    }
    #[test]
    fn rw_drive_mounted_ro_is_fallback() {
        assert_eq!(
            step(&Online, &obs(true, "/data/tbase", true), &cfg(true)).0,
            ReadOnlyFallback
        );
        assert_eq!(
            step(&Online, &obs(true, "/data/tbase", true), &cfg(false)).0,
            Online
        );
    }
    #[test]
    fn surprise_removal() {
        assert_eq!(
            step(&Online, &obs(false, "", false), &cfg(true)),
            (Removed, Action::CleanupStale)
        );
        assert_eq!(
            step(&Removed, &obs(false, "", false), &cfg(true)),
            (Removed, Action::None)
        );
        // and it comes back
        assert_eq!(
            step(&Removed, &obs(true, "", false), &cfg(true)),
            (Checking, Action::Attach)
        );
    }
    #[test]
    fn ejected_stays_until_unplugged() {
        assert_eq!(step(&Ejected, &obs(true, "", false), &cfg(true)).0, Ejected);
        assert_eq!(
            step(&Ejected, &obs(false, "", false), &cfg(true)).0,
            Offline
        );
        assert_eq!(
            step(&Offline, &obs(true, "", false), &cfg(true)).1,
            Action::Attach
        );
    }
    #[test]
    fn busy_states_left_alone() {
        assert_eq!(
            step(&Checking, &obs(true, "", false), &cfg(true)),
            (Checking, Action::None)
        );
        assert_eq!(
            step(&Ejecting, &obs(true, "/data/tbase", false), &cfg(true)),
            (Ejecting, Action::None)
        );
        assert_eq!(
            step(&Ejecting, &obs(false, "", false), &cfg(true)).0,
            Removed
        );
    }
    #[test]
    fn foreign_mount() {
        assert_eq!(
            step(
                &Offline,
                &obs(true, "/media/lab/music_1TB", false),
                &cfg(true)
            )
            .0,
            Foreign
        );
        assert_eq!(
            step(&Foreign, &obs(false, "", false), &cfg(true)).0,
            Removed
        );
    }
    #[test]
    fn unmounted_behind_our_back() {
        assert_eq!(
            step(&Online, &obs(true, "", false), &cfg(true)),
            (Offline, Action::NotifyOffline)
        );
    }
    #[test]
    fn errors_wait_for_attach() {
        assert_eq!(step(&Error, &obs(true, "", false), &cfg(true)).0, Error);
    }
    #[test]
    fn check_result_sets_mode() {
        assert_eq!(mount_mode(&cfg(true), true), ("rw", false));
        assert_eq!(mount_mode(&cfg(true), false), ("ro", true));
        assert_eq!(mount_mode(&cfg(false), true), ("ro", false));
    }
    #[test]
    fn registry_rules() {
        let mut r = Registry::default();
        r.ignored.push("1A2B-3C4D".into());
        r.upsert(cfg(true)).unwrap();
        assert!(r.ignored.is_empty());
        let mut b = cfg(true);
        b.uuid = "AAAA-BBBB".into();
        assert!(r.upsert(b.clone()).unwrap_err().contains("called"));
        b.name = "other".into();
        assert!(r.upsert(b.clone()).unwrap_err().contains("mounts at"));
        b.mount = String::new();
        r.upsert(b).unwrap();
        assert_eq!(
            r.get("aaaa-bbbb").unwrap().mount_path(),
            "/media/tbase/other"
        );
        let t = r.to_toml();
        assert_eq!(Registry::parse(&t).unwrap(), r);
        let mut bad = cfg(true);
        bad.mount = "/etc".into();
        assert!(bad.validate().is_err());
        bad.mount = "/media/tbase/../x".into();
        assert!(bad.validate().is_err());
        bad.mount = String::new();
        bad.name = "../x".into();
        assert!(bad.validate().is_err());
    }
    #[test]
    fn lsblk_parsing_skips_system_disks() {
        let j = r#"{"blockdevices":[
          {"name":"sda","path":"/dev/sda","uuid":null,"fstype":null,"size":1000204886016,"tran":"usb","model":"ST1000LM024 HN-M101MBB","children":[
            {"name":"sda1","path":"/dev/sda1","uuid":"1A2B-3C4D","label":"music_1TB","fstype":"exfat","size":1000203837440,"fsavail":"800000000000","fssize":"1000202788864","mountpoint":"/data/tbase"}]},
          {"name":"mmcblk0","path":"/dev/mmcblk0","children":[{"name":"mmcblk0p2","path":"/dev/mmcblk0p2","uuid":"02f6","fstype":"ext4","mountpoint":"/"}]},
          {"name":"sdb","path":"/dev/sdb","children":[{"name":"sdb1","path":"/dev/sdb1","uuid":"9C0D-1E2F","label":"EFI","fstype":"vfat"}]},
          {"name":"zram0","path":"/dev/zram0","uuid":"x","fstype":"swap"}]}"#;
        let v = parse_lsblk(j);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].uuid, "1A2B-3C4D");
        assert_eq!(v[0].disk, "/dev/sda");
        assert_eq!(v[0].fsavail, Some(800000000000));
        assert_eq!(v[0].mountpoint, "/data/tbase");
    }
    #[test]
    fn lsblk_parsing_skips_a_disk_with_the_system_layout() {
        let part = |n: u32, label: &str, fs: &str, mnt: &str| {
            format!(
                r#"{{"name":"nvme0n1p{n}","path":"/dev/nvme0n1p{n}","uuid":"u{n}","label":"{label}","fstype":"{fs}","mountpoint":{mnt}}}"#
            )
        };
        // Installed but not started from yet: nothing mounted, only the labels say so.
        let parts = [
            part(1, "TBCONFIG", "vfat", "null"),
            part(2, "TBBOOTA", "vfat", "null"),
            part(3, "TBBOOTB", "vfat", "null"),
            part(4, "tbase-rootA", "ext4", "null"),
            part(5, "tbase-rootB", "ext4", "null"),
            part(6, "tbase-data", "ext4", "null"),
        ]
        .join(",");
        let j = format!(
            r#"{{"blockdevices":[
              {{"name":"nvme0n1","path":"/dev/nvme0n1","tran":"nvme","model":"Example 1TB","children":[{parts}]}},
              {{"name":"sda","path":"/dev/sda","tran":"usb","children":[{{"name":"sda1","path":"/dev/sda1","uuid":"AB","label":"music","fstype":"exfat"}}]}}]}}"#
        );
        let v = parse_lsblk(&j);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].label, "music");
        // Started from it: an unlabelled disk mounted at / is skipped too.
        let j = r#"{"blockdevices":[{"name":"sdb","path":"/dev/sdb","children":[
            {"name":"sdb1","path":"/dev/sdb1","uuid":"r","fstype":"ext4","mountpoint":"/"},
            {"name":"sdb2","path":"/dev/sdb2","uuid":"d","fstype":"ext4","label":"spare"}]}]}"#;
        assert!(parse_lsblk(j).is_empty());
    }
    #[test]
    fn path_under_mount() {
        assert!(under("/data/tbase/library/spoken", "/data/tbase"));
        assert!(under("/data/tbase", "/data/tbase/"));
        assert!(!under("/data/tbase2/x", "/data/tbase"));
    }
}
