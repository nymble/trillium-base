// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
use super::*;
use crate::server::{peer_allowed, Peer};

fn ok(r: Request) -> bool {
    r.validate(false).is_ok()
}

#[test]
fn units_are_allow_listed() {
    use UnitAction::*;
    assert!(unit_allowed("ssh.service", EnableNow));
    assert!(unit_allowed("ssh.service", DisableNow));
    assert!(!unit_allowed("ssh.service", Restart));
    assert!(unit_allowed("tbase-ptp4l@UDPv4-128.service", Start));
    assert!(unit_allowed("tbase-ptp4l@L2-0.service", Stop));
    assert!(!unit_allowed("tbase-ptp4l@L2-256.service", Start));
    assert!(!unit_allowed("tbase-ptp4l@UDPv6-1.service", Start));
    assert!(!unit_allowed("tbase-ptp4l@L2-1.service; reboot", Start));
    assert!(unit_allowed("tbased.service", Restart));
    assert!(!unit_allowed("tbased.service", DisableNow));
    for u in [
        "sshd.service",
        "systemd-logind.service",
        "getty@tty1.service",
        "nqptp",
        "../ssh.service",
        "",
    ] {
        assert!(
            !unit_allowed(u, Start) && !unit_allowed(u, EnableNow),
            "{u}"
        );
    }
}

#[test]
fn drive_requests_are_validated() {
    let m = |uuid: &str, path: &str| Request::Storage {
        cmd: StorageCmd::Mount {
            uuid: uuid.into(),
            path: path.into(),
            mode: MountMode::Rw,
        },
    };
    assert!(ok(m("1234-ABCD", "/media/tbase/music")));
    assert!(ok(m("1234-ABCD", "/data/tbase")));
    assert!(!ok(m("1234-ABCD", "/etc")));
    assert!(!ok(m("1234-ABCD", "/media/tbase/../../etc")));
    assert!(!ok(m("1234-ABCD", "/media/tbase/.hidden")));
    assert!(!ok(m("12;rm", "/media/tbase/music")));
    assert!(!ok(m("--force", "/media/tbase/music")));
    assert!(!ok(Request::Storage {
        cmd: StorageCmd::Busy {
            path: "/home".into()
        }
    }));
}

#[test]
fn library_requests_are_validated() {
    let t = |host: &str, share: &str, sub: &str| Request::Library {
        cmd: LibraryCmd::MountNow {
            id: "nas-music".into(),
            host: host.into(),
            share: share.into(),
            subpath: sub.into(),
        },
    };
    assert!(ok(t("nas-1.local", "Media", "Music/Albums")));
    assert!(ok(t("192.168.1.20", "Media", "")));
    assert!(!ok(t("-oexec", "Media", "")));
    assert!(!ok(t("nas", "Media;id", "")));
    assert!(!ok(t("nas", "Media", "../x")));
    assert!(!ok(t("nas", "Media", "/abs")));
    assert!(!ok(t("nas", "Media", "a/$(id)")));
    // write-cred needs a secret on stdin
    let w = Request::Library {
        cmd: LibraryCmd::WriteCred {
            id: "nas-music".into(),
        },
    };
    assert!(w.validate(false).is_err());
    assert!(w.validate(true).is_ok());
}

#[test]
fn uf2_paths() {
    assert!(valid_block_device("/dev/sda"));
    assert!(valid_block_device("/dev/sdb1"));
    assert!(!valid_block_device("/dev/mmcblk0p2"));
    assert!(!valid_block_device("/dev/sda/../mmcblk0"));
    assert!(!valid_block_device("/dev/sd"));
    assert!(valid_uf2_dir("/run/tbase-uf2/sda-12-3"));
    assert!(!valid_uf2_dir("/run/tbase-uf2/../../etc"));
    assert!(!valid_uf2_dir("/run/user/999/x"));
}

#[test]
fn only_root_and_the_service_account_may_connect() {
    let p = |uid| Peer {
        pid: 1,
        uid,
        gid: uid,
    };
    assert!(peer_allowed(&p(0), Some(999)));
    assert!(peer_allowed(&p(999), Some(999)));
    assert!(!peer_allowed(&p(1000), Some(999)));
    assert!(!peer_allowed(&p(1000), None));
}

#[test]
fn wire_format_is_stable() {
    let e = Envelope {
        principal: "device:abc".into(),
        request: Request::Unit {
            unit: "ssh.service".into(),
            action: UnitAction::EnableNow,
        },
        secret: None,
    };
    let j = serde_json::to_string(&e).unwrap();
    assert_eq!(
        j,
        r#"{"principal":"device:abc","request":{"op":"unit","unit":"ssh.service","action":"enable_now"}}"#
    );
    let back: Envelope = serde_json::from_str(&j).unwrap();
    assert_eq!(back, e);
    let s: Request = serde_json::from_str(r#"{"op":"storage","cmd":{"cmd":"mount","uuid":"1234-ABCD","path":"/data/tbase","mode":"ro"}}"#).unwrap();
    assert_eq!(
        s.clone_helper_args(),
        vec!["mount", "1234-ABCD", "/data/tbase", "ro"]
    );
    // Secrets never appear in the audit summary.
    let w = Envelope {
        principal: String::new(),
        request: Request::Library {
            cmd: LibraryCmd::WriteCred { id: "x".into() },
        },
        secret: Some("pw".into()),
    };
    assert!(!w.request.summary().contains("pw"));
}

#[test]
fn console_unit_is_hardened() {
    let u = provision::console_unit(990);
    for want in [
        "User=tbase",
        "NoNewPrivileges=yes",
        "CapabilityBoundingSet=\n",
        "ProtectSystem=strict",
        "ProtectHome=tmpfs",
        "BindPaths=/run/user/990",
        "SystemCallFilter=@system-service",
        "PrivateTmp=yes",
        "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK",
    ] {
        assert!(u.contains(want), "missing {want}");
    }
    assert!(!u
        .lines()
        .filter(|l| !l.starts_with('#'))
        .any(|l| l.contains("sudo")));
    // The console starts without waiting for the network.
    assert!(!u
        .lines()
        .filter(|l| !l.starts_with('#'))
        .any(|l| l.contains("network-online")));
    let s = provision::privd_socket_unit();
    assert!(s.contains("SocketMode=0660") && s.contains("SocketGroup=tbase"));
}

#[test]
fn rewrite_home_changes_only_text_paths() {
    let d = std::env::temp_dir().join(format!("tbase-priv-rw-{}", std::process::id()));
    std::fs::create_dir_all(d.join("a")).unwrap();
    std::fs::write(
        d.join("a/mpd.conf"),
        "music_directory \"/home/old/Music\"\nx /home/older/y\n",
    )
    .unwrap();
    std::fs::write(d.join("a/bin"), [0xffu8, 0xfe, 0x00]).unwrap();
    let changed = provision::rewrite_home(&d, "/home/old", "/var/lib/tbase");
    assert_eq!(changed.len(), 1);
    let t = std::fs::read_to_string(d.join("a/mpd.conf")).unwrap();
    assert!(t.contains("/var/lib/tbase/Music") && t.contains("/home/older/y"));
    std::fs::remove_dir_all(&d).ok();
}

impl Request {
    fn clone_helper_args(&self) -> Vec<String> {
        match self {
            Request::Storage { cmd } => cmd.helper_args(),
            Request::Library { cmd } => cmd.helper_args(),
            _ => vec![],
        }
    }
}

#[test]
fn drive_policy_keeps_the_console_off_system_disks() {
    use crate::drives::{decide, Facts};
    use std::collections::BTreeSet;
    let sys: BTreeSet<String> = ["mmcblk0".to_string()].into();
    let f = |disk: Option<&str>, mounts: &[&str], fstab: &[&str]| Facts {
        disk: disk.map(String::from),
        mounts: mounts.iter().map(|s| s.to_string()).collect(),
        fstab_targets: fstab.iter().map(|s| s.to_string()).collect(),
    };
    // a data drive, managed mount point: fine
    assert!(decide(&f(Some("sda"), &["/data/tbase"], &["/data/tbase"]), &sys).is_ok());
    assert!(decide(&f(Some("sda"), &[], &[]), &sys).is_ok());
    // not connected, no fstab line: nothing to refuse
    assert!(decide(&f(None, &[], &[]), &sys).is_ok());
    // the boot disk's partitions, whatever their mounts
    assert!(decide(&f(Some("mmcblk0"), &[], &[]), &sys).is_err());
    assert!(decide(
        &f(Some("mmcblk0"), &["/boot/firmware"], &["/boot/firmware"]),
        &sys
    )
    .is_err());
    // mounted somewhere unmanaged, or an fstab line for a system path
    assert!(decide(&f(Some("sdb"), &["/"], &[]), &sys).is_err());
    assert!(decide(&f(Some("sdb"), &["/home"], &[]), &sys).is_err());
    assert!(decide(&f(None, &[], &["/"]), &sys).is_err());
    assert!(decide(&f(None, &[], &["/media/tbase/../../etc"]), &sys).is_err());
}

#[test]
fn storage_commands_name_their_uuids() {
    let c = StorageCmd::UdisksRules {
        uuids: vec!["AAAA-AAAA".into(), "BBBB-BBBB".into()],
    };
    assert_eq!(c.uuids(), vec!["AAAA-AAAA", "BBBB-BBBB"]);
    assert!(StorageCmd::Busy {
        path: "/data/tbase".into()
    }
    .uuids()
    .is_empty());
    assert_eq!(
        StorageCmd::FstabRelease {
            uuid: "AAAA-AAAA".into()
        }
        .uuids(),
        vec!["AAAA-AAAA"]
    );
}

#[test]
fn audit_text_is_clipped() {
    let long = "x".repeat(5000);
    let c = crate::server::clip_for_test(&long);
    assert!(c.len() < 600 && c.ends_with("[clipped]"));
}

#[test]
fn system_inspect_is_a_plain_read() {
    assert!(ok(Request::SystemInspect));
    let wire = serde_json::to_string(&Request::SystemInspect).unwrap();
    assert_eq!(wire, r#"{"op":"system_inspect"}"#);
    // It takes no arguments: anything extra is not a SystemInspect.
    let e: Envelope = serde_json::from_str(r#"{"request":{"op":"system_inspect"}}"#).unwrap();
    assert_eq!(e.request, Request::SystemInspect);
}

#[test]
fn unit_names_are_single_dns_labels() {
    for good in ["studio", "tbase-e1a2", "a", "lab2"] {
        assert!(valid_hostname(good), "{good}");
    }
    let long = "a".repeat(41);
    for bad in [
        "",
        "Studio",
        "-x",
        "x-",
        "a.b",
        "a b",
        "x;reboot",
        long.as_str(),
    ] {
        assert!(!valid_hostname(bad), "{bad}");
    }
    assert!(!ok(Request::SetHostname {
        name: "../x".into()
    }));
    assert!(ok(Request::SetHostname {
        name: "studio".into()
    }));
}

#[test]
fn hosts_line_is_replaced_or_added() {
    let h = "127.0.0.1\tlocalhost\n127.0.1.1\ttbase-e1a2\n";
    assert_eq!(
        hosts_with_name(h, "studio"),
        "127.0.0.1\tlocalhost\n127.0.1.1\tstudio\n"
    );
    assert_eq!(
        hosts_with_name("127.0.0.1\tlocalhost\n", "studio"),
        "127.0.0.1\tlocalhost\n127.0.1.1\tstudio\n"
    );
}
