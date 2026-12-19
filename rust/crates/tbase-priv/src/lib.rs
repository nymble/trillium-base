// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Privilege separation for Trillium Base (docs/assurance/privilege-separation.md).
//!
//! The console daemon (tbased) runs as the unprivileged service account [SERVICE_USER].
//! Everything that needs root goes through tbase-privd, a small root daemon that accepts
//! one typed [Request] per connection on [SOCKET]. The daemon:
//! - accepts only peers whose kernel-reported uid (SO_PEERCRED) is root or the service
//!   account, so nothing else on the unit can drive it;
//! - accepts only the operations in [Request], each validated here ([Request::validate])
//!   before anything runs, with fixed program paths and no shell;
//! - writes one audit record per request to the journal (secrets are never logged).
//!
//! The protocol is client-agnostic: the browser console, a native app and the command line
//! all reach it through tbased's authorization check point, which forwards the caller's
//! principal (for the audit record only; the policy here is per peer account).

pub mod client;
pub mod drives;
pub mod install;
pub mod presence;
pub mod provision;
pub mod server;
pub mod sysupdate;

use serde::{Deserialize, Serialize};

/// The socket tbase-privd listens on (created by tbase-privd.socket: root:tbase 0660).
pub const SOCKET: &str = "/run/tbase-priv/priv.sock";
/// The unprivileged account the console runs as.
pub const SERVICE_USER: &str = "tbase";
/// The service account's home: state, library index, its own binaries and user units.
pub const SERVICE_HOME: &str = "/var/lib/tbase";
/// Where tbase-privd itself is installed (root-owned, not writable by the service account).
pub const PRIVD_BIN: &str = "/usr/local/libexec/trillium-base/tbase-privd";
/// Existing validated helpers (they validate every argument again).
pub const STORAGE_HELPER: &str = "/usr/local/sbin/tbase-storage-helper";
pub const LIBRARY_HELPER: &str = "/usr/local/sbin/tbase-library-helper";
/// UF2 bootloader drives are mounted only below this root-owned directory.
pub const UF2_ROOT: &str = "/run/tbase-uf2";
/// Bootloader drives are small; anything bigger is not one.
pub const UF2_MAX_BYTES: u64 = 128 * 1024 * 1024;
/// The only network interface whose Energy-Efficient Ethernet setting may be changed.
pub const EEE_IFACE: &str = "eth0";

/// One request: who asked (as seen by tbased's authorization check point), what, and an
/// optional secret that goes only to the helper's stdin.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Envelope {
    /// The authenticated principal behind the request, e.g. "device:<key id>" or "cli".
    /// Recorded in the audit log; not used for the decision here.
    #[serde(default)]
    pub principal: String,
    pub request: Request,
    /// Credentials for a library share (write-cred / test-mount). Never logged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Health check: returns the daemon version and the peer's uid.
    Ping,
    /// Drive manager (docs/storage.md), through tbase-storage-helper.
    Storage { cmd: StorageCmd },
    /// Network music library shares, through tbase-library-helper.
    Library { cmd: LibraryCmd },
    /// Start/stop/enable/disable one allow-listed system unit.
    Unit { unit: String, action: UnitAction },
    /// Energy-Efficient Ethernet on eth0: read it.
    EeeShow,
    /// Energy-Efficient Ethernet on eth0: switch it (AES67 multi-device mode turns it off).
    EeeSet { on: bool },
    /// Mount a UF2 bootloader drive (vfat, at most 128 MiB) below /run/tbase-uf2 for the
    /// peer, nosuid,nodev,noexec, 0700. Returns the mount directory.
    Uf2Mount { device: String, write: bool },
    /// Unmount a directory that Uf2Mount returned.
    Uf2Unmount { dir: String, lazy: bool },
    /// Read-only report on the system disks: boot source, NVMe drives with PCIe link and
    /// SMART health, bootloader settings (tbase_system::inspect). Root is needed for SMART
    /// and the bootloader. Never writes.
    SystemInspect,
    /// Plan for installing the system on an NVMe drive (A/B layout): partitions, what is erased,
    /// bootloader changes, and the plan's hash. Never writes.
    InstallPlan { drive_id: String },
    /// Arm the install for the plan with this hash. Erasing needs erase_confirmed, and nothing
    /// starts until the power button is pressed on the unit within 60 s (docs/system-drive.md).
    InstallArm {
        drive_id: String,
        plan_hash: String,
        erase_confirmed: bool,
    },
    /// Progress of the armed or running install.
    InstallStatus,
    /// Cancel an install that is still waiting for the power button.
    InstallCancel,
    /// Restart the unit after a finished install (onto the NVMe drive).
    InstallRestart,
    /// Verify the system release placed in the update inbox (signature, image, version, A/B
    /// layout) and say what an update would do. Writes no slot.
    SystemUpdateCheck {
        #[serde(default)]
        allow_downgrade: bool,
    },
    /// Write the checked release (named by version and image sha256) into the idle slot.
    SystemUpdateApply {
        version: String,
        sha256: String,
        #[serde(default)]
        allow_downgrade: bool,
    },
    /// The update's progress, the running version and slot.
    SystemUpdateStatus,
    /// Restart once into the slot just written; it becomes the normal start only if the
    /// console comes up there.
    SystemUpdateTry,
    /// Rename the unit: hostname, the 127.0.1.1 line of /etc/hosts and the mDNS name.
    SetHostname { name: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnitAction {
    Start,
    Stop,
    Restart,
    EnableNow,
    DisableNow,
}

impl UnitAction {
    pub fn systemctl_args(self) -> &'static [&'static str] {
        match self {
            UnitAction::Start => &["start"],
            UnitAction::Stop => &["stop"],
            UnitAction::Restart => &["restart"],
            UnitAction::EnableNow => &["enable", "--now"],
            UnitAction::DisableNow => &["disable", "--now"],
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MountMode {
    Ro,
    Rw,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum StorageCmd {
    Check {
        uuid: String,
    },
    Repair {
        uuid: String,
    },
    Mount {
        uuid: String,
        path: String,
        mode: MountMode,
    },
    Unmount {
        uuid: String,
    },
    UnmountStale {
        path: String,
    },
    PowerOff {
        uuid: String,
    },
    Busy {
        path: String,
    },
    Smart {
        uuid: String,
    },
    UdisksRules {
        uuids: Vec<String>,
    },
    FstabRelease {
        uuid: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum LibraryCmd {
    WriteCred {
        id: String,
    },
    RemoveCred {
        id: String,
    },
    TestMount {
        id: String,
        host: String,
        share: String,
        subpath: String,
    },
    InstallMount {
        id: String,
        host: String,
        share: String,
        subpath: String,
    },
    MountNow {
        id: String,
        host: String,
        share: String,
        subpath: String,
    },
    Unmount {
        id: String,
    },
    RemoveMount {
        id: String,
    },
    Status {
        id: String,
    },
}

/// What the daemon answers: {"ok":true, ...} or {"ok":false,"class":..,"error":..}.
pub type Reply = serde_json::Value;

// ------------------------------------------------------------------------------ validation

pub fn valid_uuid(s: &str) -> bool {
    (4..=64).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// Managed mount points: /data/tbase or /media/tbase/<name>.
pub fn valid_managed_path(p: &str) -> bool {
    if p == "/data/tbase" {
        return true;
    }
    match p.strip_prefix("/media/tbase/") {
        Some(n) => {
            let b = n.as_bytes();
            (1..=64).contains(&b.len())
                && b[0].is_ascii_alphanumeric()
                && b.iter()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'.' | b'_' | b'-'))
        }
        None => false,
    }
}

pub fn valid_source_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'-' | b'_' | b'.'))
}

pub fn valid_host(h: &str) -> bool {
    let b = h.as_bytes();
    (1..=253).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(*c, b'-' | b'_' | b'.'))
}

pub fn valid_share(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '$' | ' '))
}

/// A relative folder inside a share: no "..", no empty or "." parts, no shell metacharacters.
pub fn valid_subpath(p: &str) -> bool {
    p.is_empty()
        || (p.len() <= 512
            && !p.starts_with('/')
            && !p.split('/').any(|c| c == ".." || c == "." || c.is_empty())
            && !p
                .chars()
                .any(|c| c.is_control() || "&;|<>()\u{60}$\\\"".contains(c)))
}

/// A whole-disk or partition node of a USB/SATA disk: /dev/sdX or /dev/sdXN.
pub fn valid_block_device(d: &str) -> bool {
    let Some(n) = d.strip_prefix("/dev/sd") else {
        return false;
    };
    let letters = n.bytes().take_while(|c| c.is_ascii_lowercase()).count();
    let digits = &n[letters..];
    (1..=2).contains(&letters) && digits.len() <= 2 && digits.bytes().all(|c| c.is_ascii_digit())
}

/// The system units the console may switch, and how.
pub fn unit_allowed(unit: &str, action: UnitAction) -> bool {
    use UnitAction::*;
    match unit {
        "ssh.service" | "nqptp.service" => matches!(action, EnableNow | DisableNow),
        "tbase-phc2sys.service" => matches!(action, Start | Stop),
        // The console restarts itself after an update (never anything else).
        "tbased.service" => action == Restart,
        _ => ptp_instance_ok(unit) && matches!(action, Start | Stop),
    }
}

/// tbase-ptp4l@<L2|UDPv4>-<priority1 0..255>.service
fn ptp_instance_ok(unit: &str) -> bool {
    let Some(rest) = unit.strip_prefix("tbase-ptp4l@") else {
        return false;
    };
    let Some(inst) = rest.strip_suffix(".service") else {
        return false;
    };
    let Some((tr, prio)) = inst.split_once('-') else {
        return false;
    };
    matches!(tr, "L2" | "UDPv4")
        && (1..=3).contains(&prio.len())
        && prio.bytes().all(|c| c.is_ascii_digit())
        && prio.parse::<u16>().map(|p| p <= 255).unwrap_or(false)
}

/// A directory Uf2Mount returns: /run/tbase-uf2/<name>.
pub fn valid_uf2_dir(d: &str) -> bool {
    match d.strip_prefix("/run/tbase-uf2/") {
        Some(n) => {
            (1..=64).contains(&n.len())
                && n.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        }
        None => false,
    }
}

impl Request {
    /// Check every argument. Nothing runs unless this passes.
    pub fn validate(&self, has_secret: bool) -> Result<(), String> {
        let bad = |what: &str| Err(format!("invalid {what}"));
        match self {
            Request::Ping
            | Request::EeeShow
            | Request::EeeSet { .. }
            | Request::SystemInspect
            | Request::InstallStatus
            | Request::InstallCancel
            | Request::InstallRestart
            | Request::SystemUpdateCheck { .. }
            | Request::SystemUpdateStatus
            | Request::SystemUpdateTry => Ok(()),
            Request::SystemUpdateApply {
                version, sha256, ..
            } => {
                let version_ok = !version.is_empty()
                    && version.len() <= 64
                    && version
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b));
                if !version_ok {
                    bad("version")
                } else if !valid_plan_hash(sha256) {
                    bad("image sha256")
                } else {
                    Ok(())
                }
            }
            Request::SetHostname { name } => {
                if valid_hostname(name) {
                    Ok(())
                } else {
                    bad("name: 1 to 40 lower-case letters, digits and inner hyphens")
                }
            }
            Request::InstallPlan { drive_id } => {
                if valid_drive_id(drive_id) {
                    Ok(())
                } else {
                    bad("drive id")
                }
            }
            Request::InstallArm {
                drive_id,
                plan_hash,
                erase_confirmed,
            } => {
                if !valid_drive_id(drive_id) {
                    bad("drive id")
                } else if !valid_plan_hash(plan_hash) {
                    bad("plan hash")
                } else {
                    // erase_confirmed is checked against the plan when arming: a blank drive
                    // needs no erase confirmation.
                    let _ = erase_confirmed;
                    Ok(())
                }
            }
            Request::Unit { unit, action } => {
                if unit_allowed(unit, *action) {
                    Ok(())
                } else {
                    Err(format!(
                        "unit {unit} may not be {action:?} from the console"
                    ))
                }
            }
            Request::Uf2Mount { device, .. } => {
                if valid_block_device(device) {
                    Ok(())
                } else {
                    bad("device")
                }
            }
            Request::Uf2Unmount { dir, .. } => {
                if valid_uf2_dir(dir) {
                    Ok(())
                } else {
                    bad("UF2 mount directory")
                }
            }
            Request::Storage { cmd } => {
                use StorageCmd::*;
                let ok = match cmd {
                    Check { uuid }
                    | Repair { uuid }
                    | Unmount { uuid }
                    | PowerOff { uuid }
                    | Smart { uuid }
                    | FstabRelease { uuid } => valid_uuid(uuid),
                    Mount { uuid, path, .. } => valid_uuid(uuid) && valid_managed_path(path),
                    UnmountStale { path } | Busy { path } => valid_managed_path(path),
                    UdisksRules { uuids } => {
                        uuids.len() <= 256 && uuids.iter().all(|u| valid_uuid(u))
                    }
                };
                if ok {
                    Ok(())
                } else {
                    bad("drive request")
                }
            }
            Request::Library { cmd } => {
                use LibraryCmd::*;
                let ok = match cmd {
                    WriteCred { id } => valid_source_id(id) && has_secret,
                    TestMount {
                        id,
                        host,
                        share,
                        subpath,
                    }
                    | InstallMount {
                        id,
                        host,
                        share,
                        subpath,
                    }
                    | MountNow {
                        id,
                        host,
                        share,
                        subpath,
                    } => {
                        valid_source_id(id)
                            && valid_host(host)
                            && valid_share(share)
                            && valid_subpath(subpath)
                    }
                    RemoveCred { id } | Unmount { id } | RemoveMount { id } | Status { id } => {
                        valid_source_id(id)
                    }
                };
                if ok {
                    Ok(())
                } else {
                    bad("library request")
                }
            }
        }
    }

    /// A short description for the audit record (secrets are never part of a Request).
    pub fn summary(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| format!("{self:?}"))
    }
}

impl StorageCmd {
    /// Every filesystem UUID the command names.
    pub fn uuids(&self) -> Vec<&str> {
        use StorageCmd::*;
        match self {
            Check { uuid }
            | Repair { uuid }
            | Mount { uuid, .. }
            | Unmount { uuid }
            | PowerOff { uuid }
            | Smart { uuid }
            | FstabRelease { uuid } => vec![uuid.as_str()],
            UdisksRules { uuids } => uuids.iter().map(|u| u.as_str()).collect(),
            UnmountStale { .. } | Busy { .. } => Vec::new(),
        }
    }

    /// argv for tbase-storage-helper (after validation).
    pub fn helper_args(&self) -> Vec<String> {
        use StorageCmd::*;
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        match self {
            Check { uuid } => s(&["check", uuid]),
            Repair { uuid } => s(&["repair", uuid]),
            Mount { uuid, path, mode } => s(&[
                "mount",
                uuid,
                path,
                if *mode == MountMode::Rw { "rw" } else { "ro" },
            ]),
            Unmount { uuid } => s(&["unmount", uuid]),
            UnmountStale { path } => s(&["unmount-stale", path]),
            PowerOff { uuid } => s(&["power-off", uuid]),
            Busy { path } => s(&["busy", path]),
            Smart { uuid } => s(&["smart", uuid]),
            UdisksRules { uuids } => std::iter::once("udisks-rules".to_string())
                .chain(uuids.iter().cloned())
                .collect(),
            FstabRelease { uuid } => s(&["fstab-release", uuid]),
        }
    }

    /// How long the helper may run (a check or repair of a big drive takes a while).
    pub fn timeout_secs(&self) -> u64 {
        match self {
            StorageCmd::Check { .. } | StorageCmd::Repair { .. } => 6 * 3600,
            _ => 120,
        }
    }
}

impl LibraryCmd {
    pub fn helper_args(&self) -> Vec<String> {
        use LibraryCmd::*;
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        match self {
            WriteCred { id } => s(&["write-cred", id]),
            RemoveCred { id } => s(&["remove-cred", id]),
            TestMount {
                id,
                host,
                share,
                subpath,
            } => s(&["test-mount", id, host, share, subpath]),
            InstallMount {
                id,
                host,
                share,
                subpath,
            } => s(&["install-mount", id, host, share, subpath]),
            MountNow {
                id,
                host,
                share,
                subpath,
            } => s(&["mount-now", id, host, share, subpath]),
            Unmount { id } => s(&["unmount", id]),
            RemoveMount { id } => s(&["remove-mount", id]),
            Status { id } => s(&["status", id]),
        }
    }

    pub fn uses_secret(&self) -> bool {
        matches!(
            self,
            LibraryCmd::WriteCred { .. } | LibraryCmd::TestMount { .. }
        )
    }
}

/// A drive id from tbase_system: "drv-" and 16 lowercase hex digits.
pub fn valid_drive_id(s: &str) -> bool {
    s.strip_prefix("drv-")
        .is_some_and(|h| h.len() == 16 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A unit name: one DNS label of 1 to 40 lower-case letters, digits and hyphens, not starting
/// or ending with a hyphen (it is also the mDNS name, `<name>.local`).
pub fn valid_hostname(s: &str) -> bool {
    (1..=40).contains(&s.len())
        && s.bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
        && !s.starts_with('-')
        && !s.ends_with('-')
}

/// /etc/hosts with the 127.0.1.1 line naming `name` (added when missing).
pub fn hosts_with_name(hosts: &str, name: &str) -> String {
    let mut found = false;
    let mut out: Vec<String> = hosts
        .lines()
        .map(|l| {
            if l.starts_with("127.0.1.1") {
                found = true;
                format!("127.0.1.1\t{name}")
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        out.push(format!("127.0.1.1\t{name}"));
    }
    out.join("\n") + "\n"
}

/// A plan hash: 64 lowercase hex digits (SHA-256).
pub fn valid_plan_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests;
