// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Fixture tests: a Pi 5 started from its SD card with an empty NVMe drive attached.

use std::path::PathBuf;

use super::*;
use crate::bootloader::{decode_boot_order, parse_eeprom_config, parse_version};
use crate::disks::parse_mountinfo;
use crate::health::{parse_smartctl, valid_nvme_name};

const GIB: u64 = 1024 * 1024 * 1024;

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Fixture {
        // Tests run in parallel and some share a tag: a counter keeps their trees apart.
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let root =
            std::env::temp_dir().join(format!("tbase-system-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Fixture { root }
    }
    fn put(&self, path: &str, body: &[u8]) {
        let p = self.root.join(path.trim_start_matches('/'));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    fn disk(&self, name: &str, dev: &str, bytes: u64, model: &str, serial: &str) {
        let b = format!("/sys/block/{name}");
        self.put(
            &format!("{b}/size"),
            format!("{}\n", bytes / 512).as_bytes(),
        );
        self.put(&format!("{b}/dev"), format!("{dev}\n").as_bytes());
        if name.starts_with("mmcblk") {
            self.put(&format!("{b}/device/name"), format!("{model}\n").as_bytes());
        } else {
            self.put(
                &format!("{b}/device/model"),
                format!("{model}   \n").as_bytes(),
            );
        }
        self.put(
            &format!("{b}/device/serial"),
            format!("{serial}\n").as_bytes(),
        );
    }
    fn part(&self, disk: &str, name: &str, n: u32, dev: &str, bytes: u64, fs: &str, label: &str) {
        let b = format!("/sys/block/{disk}/{name}");
        self.put(&format!("{b}/partition"), format!("{n}\n").as_bytes());
        self.put(&format!("{b}/dev"), format!("{dev}\n").as_bytes());
        self.put(
            &format!("{b}/size"),
            format!("{}\n", bytes / 512).as_bytes(),
        );
        self.put(
            &format!("/run/udev/data/b{dev}"),
            format!("E:ID_FS_TYPE={fs}\nE:ID_FS_LABEL={label}\n").as_bytes(),
        );
    }
    fn link(&self, disk: &str, speed: &str, width: u32) {
        let b = format!("/sys/block/{disk}/device/device");
        self.put(
            &format!("{b}/current_link_speed"),
            format!("{speed} GT/s PCIe\n").as_bytes(),
        );
        self.put(
            &format!("{b}/current_link_width"),
            format!("{width}\n").as_bytes(),
        );
        self.put(&format!("{b}/max_link_speed"), b"5.0 GT/s PCIe\n");
        self.put(&format!("{b}/max_link_width"), b"1\n");
    }
    fn host<'a>(&'a self, smart: &'a str, eeprom: &'a str) -> impl Host + 'a {
        FsHost {
            root: self.root.clone(),
            runner: move |p: Program, _a: &[&str]| match p {
                Program::Smartctl => Some(smart.to_string()).filter(|s| !s.is_empty()),
                Program::RpiEepromConfig => Some(eeprom.to_string()).filter(|s| !s.is_empty()),
                Program::Vcgencmd => Some(
                    "2025/11/05 17:37:18\nversion abc (release)\ntimestamp 1762364238\n".into(),
                ),
            },
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const SMART_OK: &str = r#"{"smart_status":{"passed":true},"firmware_version":"FW1",
 "nvme_smart_health_information_log":{"critical_warning":0,"temperature":38,"available_spare":100,
 "available_spare_threshold":10,"percentage_used":1,"data_units_written":2000,"power_on_hours":12,
 "unsafe_shutdowns":1,"media_errors":0,"num_err_log_entries":0}}"#;

const EEPROM_SD_FIRST: &str = "[all]\nBOOT_UART=1\nBOOT_ORDER=0xf461\nPOWER_OFF_ON_HALT=0\n";
const EEPROM_READY: &str = "[all]\nBOOT_ORDER=0xf416\nPCIE_PROBE=1\n[gpio4=1]\nBOOT_ORDER=0xf1\n";

/// A Pi 5 on its SD card (root on mmcblk0p2, firmware on p1), NVMe empty.
fn pi_on_sd(f: &Fixture) {
    f.disk("mmcblk0", "179:0", 32 * GIB, "SD32G", "0x1234abcd");
    f.part(
        "mmcblk0",
        "mmcblk0p1",
        1,
        "179:1",
        512 << 20,
        "vfat",
        "bootfs",
    );
    f.part(
        "mmcblk0",
        "mmcblk0p2",
        2,
        "179:2",
        29 * GIB,
        "ext4",
        "rootfs",
    );
    f.put("/sys/block/mmcblk0boot0/size", b"8192\n");
    f.put("/sys/block/loop0/size", b"100\n");
    f.put("/sys/block/zram0/size", b"4194304\n");
    f.disk(
        "nvme0n1",
        "259:0",
        256 * GIB,
        "Example NVMe 256GB",
        "S1N0EXAMPLE",
    );
    f.link("nvme0n1", "5.0", 1);
    f.put(
        "/proc/self/mountinfo",
        b"22 1 179:2 / / rw,noatime shared:1 - ext4 /dev/mmcblk0p2 rw\n\
          30 22 179:1 / /boot/firmware rw,relatime shared:2 - vfat /dev/mmcblk0p1 rw\n\
          31 22 0:30 / /tmp rw shared:3 - tmpfs tmpfs rw\n",
    );
    f.put(
        "/proc/device-tree/chosen/bootloader/boot-mode",
        &1u32.to_be_bytes(),
    );
    f.put(
        "/proc/device-tree/chosen/bootloader/partition",
        &1u32.to_be_bytes(),
    );
    f.put(
        "/proc/device-tree/chosen/bootloader/tryboot",
        &0u32.to_be_bytes(),
    );
}

#[test]
fn sd_boot_with_empty_nvme() {
    let f = Fixture::new("sd");
    pi_on_sd(&f);
    let r = inspect(&f.host(SMART_OK, EEPROM_SD_FIRST), &Layout::default());

    assert_eq!(r.schema, REPORT_SCHEMA);
    assert_eq!(r.boot.disk.as_deref(), Some("mmcblk0"));
    assert_eq!(r.boot.medium, Some(Medium::Sd));
    assert_eq!(r.boot.mode.as_deref(), Some("sd"));
    assert_eq!(r.boot.partition, Some(1));
    assert_eq!(r.boot.tryboot, Some(false));

    // loop, zram and the eMMC boot area are not drives.
    let names: Vec<&str> = r.drives.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["mmcblk0", "nvme0n1"]);

    let sd = &r.drives[0];
    assert!(sd.system && sd.mounted);
    assert_eq!(sd.model, "SD32G");
    assert_eq!(sd.verdict.state, VerdictState::System);
    assert_eq!(sd.partitions.len(), 2);
    assert_eq!(sd.partitions[1].mounts, ["/"]);
    assert_eq!(sd.partitions[0].label.as_deref(), Some("bootfs"));

    let nv = &r.drives[1];
    assert_eq!(nv.medium, Medium::Nvme);
    assert_eq!(nv.model, "Example NVMe 256GB");
    assert!(!nv.system && !nv.mounted && nv.partitions.is_empty());
    assert!(nv.id.starts_with("drv-") && nv.id.len() == 20);
    let link = nv.link.as_ref().unwrap();
    assert_eq!((link.speed_gts, link.width), (5.0, 1));
    let h = nv.health.as_ref().unwrap();
    assert_eq!(h.temperature_c, Some(38));
    assert_eq!(h.written_bytes, Some(1_024_000_000));
    assert_eq!(nv.verdict.state, VerdictState::Ready, "{:?}", nv.verdict);

    assert_eq!(r.bootloader.version.as_deref(), Some("2025/11/05 17:37:18"));
    assert_eq!(r.bootloader.timestamp, Some(1_762_364_238));
    assert_eq!(r.bootloader.boot_order_sources, ["sd", "nvme", "usb"]);
    assert_eq!(r.setup_needs.len(), 2, "{:?}", r.setup_needs);

    // The report is what the console receives: it must round-trip.
    let json = serde_json::to_string(&r).unwrap();
    let back: SystemReport = serde_json::from_str(&json).unwrap();
    assert_eq!(back, r);
    // No serial number leaves the unit.
    assert!(!json.contains("S1N0EXAMPLE"));

    let t = text::summary(&r);
    assert!(
        t.starts_with("Started from:  SD card (mmcblk0), boot partition 1\n"),
        "{t}"
    );
    assert!(
        t.contains("NVMe drive nvme0n1  256 GiB  Example NVMe 256GB  [ready to install]"),
        "{t}"
    );
    assert!(t.contains("PCIe link:   5 GT/s x1"), "{t}");
    assert!(t.contains("start-up order 0xf461 (sd, nvme, usb)"), "{t}");
    assert!(t.contains("An NVMe install would also:"), "{t}");
}

#[test]
fn nvme_boot_is_the_system_and_needs_nothing() {
    let f = Fixture::new("nvme");
    f.disk("nvme0n1", "259:0", 256 * GIB, "Example NVMe", "S1");
    f.link("nvme0n1", "5.0", 1);
    f.part(
        "nvme0n1",
        "nvme0n1p2",
        2,
        "259:2",
        256 << 20,
        "vfat",
        "TBBOOTA",
    );
    f.part(
        "nvme0n1",
        "nvme0n1p4",
        4,
        "259:4",
        10 * GIB,
        "ext4",
        "tbase-rootA",
    );
    f.put(
        "/proc/self/mountinfo",
        b"22 1 259:4 / / ro shared:1 - ext4 /dev/nvme0n1p4 ro\n\
          23 22 259:2 / /boot/firmware ro shared:2 - vfat /dev/nvme0n1p2 ro\n",
    );
    f.put(
        "/proc/device-tree/chosen/bootloader/boot-mode",
        &6u32.to_be_bytes(),
    );
    f.put(
        "/proc/device-tree/chosen/bootloader/partition",
        &2u32.to_be_bytes(),
    );
    let r = inspect(&f.host(SMART_OK, EEPROM_READY), &Layout::default());
    assert_eq!(r.boot.medium, Some(Medium::Nvme));
    assert_eq!(r.boot.mode.as_deref(), Some("nvme"));
    assert_eq!(r.boot.partition, Some(2));
    assert_eq!(r.boot.tryboot, None);
    assert_eq!(r.drives[0].verdict.state, VerdictState::System);
    assert!(
        r.setup_needs.is_empty(),
        "no candidate drive, nothing to set up"
    );
    assert!(r.bootloader.nvme_first());
    assert_eq!(r.bootloader.pcie_probe, Some(true));
}

#[test]
fn verdicts() {
    let f = Fixture::new("verdicts");
    pi_on_sd(&f);
    let layout = Layout::default();

    // Slow link.
    f.link("nvme0n1", "2.5", 1);
    let r = inspect(&f.host(SMART_OK, EEPROM_READY), &layout);
    assert_eq!(r.drives[1].verdict.state, VerdictState::SlowLink);
    assert!(r.setup_needs.is_empty());

    // Link down blocks.
    f.link("nvme0n1", "2.5", 0);
    let r = inspect(&f.host(SMART_OK, EEPROM_READY), &layout);
    assert_eq!(r.drives[1].verdict.state, VerdictState::NotUsable);
    f.link("nvme0n1", "5.0", 1);

    // No smartctl: a warning, not a block.
    let r = inspect(&f.host("", EEPROM_READY), &layout);
    assert_eq!(r.drives[1].verdict.state, VerdictState::HealthWarning);

    // Worn, hot and errors: a warning with every reason.
    let worn = SMART_OK
        .replace("\"percentage_used\":1", "\"percentage_used\":95")
        .replace("\"temperature\":38", "\"temperature\":74")
        .replace("\"media_errors\":0", "\"media_errors\":3");
    let r = inspect(&f.host(&worn, EEPROM_READY), &layout);
    let v = &r.drives[1].verdict;
    assert_eq!(v.state, VerdictState::HealthWarning);
    assert_eq!(v.reasons.len(), 3, "{v:?}");

    // Read-only or failing: not usable.
    let ro = SMART_OK.replace("\"critical_warning\":0", "\"critical_warning\":8");
    let r = inspect(&f.host(&ro, EEPROM_READY), &layout);
    assert_eq!(r.drives[1].verdict.state, VerdictState::NotUsable);
    let failing = SMART_OK.replace("\"passed\":true", "\"passed\":false");
    let r = inspect(&f.host(&failing, EEPROM_READY), &layout);
    assert_eq!(r.drives[1].verdict.state, VerdictState::NotUsable);

    // Too small for two 10 GiB slots.
    f.disk("nvme0n1", "259:0", 20 * GIB, "Small", "S2");
    let r = inspect(&f.host(SMART_OK, EEPROM_READY), &layout);
    assert_eq!(r.drives[1].verdict.state, VerdictState::NotUsable);
    assert!(r.drives[1].verdict.reasons[0].starts_with("too small"));
    // ...but fits 7 GiB slots.
    let small = Layout {
        slot_bytes: 7 * GIB,
        ..Layout::default()
    };
    let r = inspect(&f.host(SMART_OK, EEPROM_READY), &small);
    assert_eq!(r.drives[1].verdict.state, VerdictState::Ready);
}

#[test]
fn mounted_data_drive_is_not_usable_but_not_system() {
    let f = Fixture::new("mounted");
    pi_on_sd(&f);
    f.part(
        "nvme0n1",
        "nvme0n1p1",
        1,
        "259:1",
        200 * GIB,
        "ext4",
        "media",
    );
    f.put(
        "/proc/self/mountinfo",
        b"22 1 179:2 / / rw shared:1 - ext4 /dev/mmcblk0p2 rw\n\
          40 22 259:1 / /media/tbase/my\\040drive rw shared:9 - ext4 /dev/nvme0n1p1 rw\n",
    );
    let r = inspect(&f.host(SMART_OK, EEPROM_READY), &Layout::default());
    let nv = &r.drives[1];
    assert!(nv.mounted && !nv.system);
    assert_eq!(nv.partitions[0].mounts, ["/media/tbase/my drive"]);
    assert_eq!(nv.verdict.state, VerdictState::NotUsable);
}

#[test]
fn boot_order_decoding() {
    assert_eq!(decode_boot_order("0xf416"), ["nvme", "sd", "usb"]);
    assert_eq!(decode_boot_order("0xf461"), ["sd", "nvme", "usb"]);
    assert_eq!(decode_boot_order("0xf41"), ["sd", "usb"]);
    assert_eq!(decode_boot_order("0x1"), ["sd"]);
    assert_eq!(decode_boot_order("0xf9"), ["unknown-9"]);
    assert!(decode_boot_order("junk").is_empty());
}

#[test]
fn eeprom_config_reads_only_the_all_section() {
    let (o, p) = parse_eeprom_config(EEPROM_READY);
    assert_eq!(o.as_deref(), Some("0xf416"));
    assert_eq!(p, Some(true));
    let (o, p) = parse_eeprom_config("# c\n[gpio4=1]\nBOOT_ORDER=0xf1\n");
    assert_eq!((o, p), (None, None));
    let (_, p) = parse_eeprom_config("PCIE_PROBE=0\n");
    assert_eq!(p, Some(false));
}

#[test]
fn bootloader_version_parsing() {
    assert_eq!(parse_version("error=1 error_msg=\"x\"\n"), (None, None));
    assert_eq!(parse_version(""), (None, None));
}

#[test]
fn smartctl_without_nvme_log_is_none() {
    assert!(parse_smartctl("{\"smart_status\":{\"passed\":true}}").is_none());
    assert!(parse_smartctl("not json").is_none());
    let h = parse_smartctl(SMART_OK).unwrap();
    assert_eq!(h.firmware.as_deref(), Some("FW1"));
    assert!(h.warnings().is_empty());
}

#[test]
fn nvme_names() {
    for ok in ["nvme0n1", "nvme1n2", "nvme10n1"] {
        assert!(valid_nvme_name(ok), "{ok}");
    }
    for bad in [
        "nvme0n1p1",
        "nvme0",
        "sda",
        "nvme0n1;reboot",
        "nvmen1",
        "nvme0n",
        "../nvme0n1",
    ] {
        assert!(!valid_nvme_name(bad), "{bad}");
    }
}

#[test]
fn mountinfo_escapes() {
    let m = parse_mountinfo("1 2 8:1 / /a\\040b\\134c rw - ext4 /dev/sda1 rw\nshort line\n");
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].target, "/a b\\c");
    assert_eq!(m[0].dev, "8:1");
}

#[test]
fn ids_are_stable_and_distinct() {
    let a = disks::drive_id("M", "S", 1);
    assert_eq!(a, disks::drive_id("M", "S", 1));
    assert_ne!(a, disks::drive_id("M", "S", 2));
    assert_ne!(a, disks::drive_id("MS", "", 1));
}

mod plans {
    use super::*;
    use crate::plan::*;

    fn nvme(size: u64) -> Drive {
        let f = Fixture::new(&format!("plan-{size}"));
        pi_on_sd(&f);
        f.disk("nvme0n1", "259:0", size, "Example NVMe", "S9");
        let r = inspect(&f.host(SMART_OK, EEPROM_SD_FIRST), &Layout::default());
        r.drives.into_iter().find(|d| d.name == "nvme0n1").unwrap()
    }

    #[test]
    fn layout_is_aligned_contiguous_and_fits() {
        let d = nvme(256 * GIB);
        let p = plan(&d, &Layout::default(), vec!["x".into()]).unwrap();
        let labels: Vec<&str> = p.partitions.iter().map(|x| x.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                LABEL_CONFIG,
                LABEL_BOOT_A,
                LABEL_BOOT_B,
                LABEL_ROOT_A,
                LABEL_ROOT_B,
                LABEL_DATA
            ]
        );
        let mut at = ALIGN;
        for x in &p.partitions {
            assert_eq!(x.start_sector, at, "{x:?}");
            assert_eq!(x.start_sector % ALIGN, 0);
            assert_eq!(x.size_sectors % ALIGN, 0);
            at += x.size_sectors;
        }
        assert!(at + GPT_TAIL <= d.size_bytes / SECTOR);
        assert_eq!(p.partitions[3].size_sectors * SECTOR, 10 * GIB);
        assert!(p.erases.is_empty() && !p.needs_erase_confirmation());
        assert_eq!(p.hash.len(), 64);
        assert_eq!(p.hash, plan_hash(&p));
        assert_eq!(p.device(), "/dev/nvme0n1");
        assert_eq!(p.part_name(4), "nvme0n1p4");
    }

    #[test]
    fn hash_changes_with_the_drive() {
        let a = plan(&nvme(256 * GIB), &Layout::default(), vec![]).unwrap();
        let b = plan(&nvme(512 * GIB), &Layout::default(), vec![]).unwrap();
        assert_ne!(a.hash, b.hash);
        let mut d = nvme(256 * GIB);
        d.partitions.push(Partition {
            name: "nvme0n1p1".into(),
            number: 1,
            size_bytes: GIB,
            fstype: Some("ext4".into()),
            label: Some("old".into()),
            mounts: vec![],
        });
        let c = plan(&d, &Layout::default(), vec![]).unwrap();
        assert_ne!(a.hash, c.hash);
        assert_eq!(c.erases, ["nvme0n1p1 1024 MiB ext4 old"]);
        assert!(c.needs_erase_confirmation());
    }

    #[test]
    fn refuses_unfit_drives() {
        let mut d = nvme(256 * GIB);
        d.system = true;
        d.verdict.state = VerdictState::System;
        assert!(plan(&d, &Layout::default(), vec![]).is_err());
        let d = nvme(16 * GIB);
        assert!(plan(&d, &Layout::default(), vec![]).is_err());
        let mut d = nvme(256 * GIB);
        d.name = "nvme0n1;reboot".into();
        assert!(plan(&d, &Layout::default(), vec![]).is_err());
        let mut d = nvme(256 * GIB);
        d.medium = Medium::Usb;
        assert!(plan(&d, &Layout::default(), vec![]).is_err());
    }

    #[test]
    fn sfdisk_and_autoboot() {
        let p = plan(&nvme(256 * GIB), &Layout::default(), vec![]).unwrap();
        let g: Vec<String> = (0..6).map(|i| guid_from([i; 16])).collect();
        let s = sfdisk_script(&p, &guid_from([9; 16]), &g);
        assert!(s.starts_with("label: gpt\n"));
        assert_eq!(s.lines().filter(|l| l.starts_with("start=")).count(), 6);
        assert!(s.contains(&format!(
            "type={TYPE_FAT}, uuid={}, name=\"TBCONFIG\"",
            g[0]
        )));
        assert!(s.contains("name=\"tbase-data\""));
        let a = autoboot_txt(2);
        assert!(a.contains("[all]\ntryboot_a_b=1\nboot_partition=2\n[tryboot]\nboot_partition=3\n"));
        assert!(autoboot_txt(3).contains("[tryboot]\nboot_partition=2"));
        let id = guid_from([0xff; 16]);
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }

    #[test]
    fn cmdline_and_fstab_point_at_the_new_partitions() {
        let c = cmdline_with_root(
            "console=serial0,115200 console=tty1 root=PARTUUID=abcd-02 rootfstype=ext4 fsck.repair=yes rootwait quiet init=/usr/lib/raspberrypi-sys-mods/firstboot\n",
            "1111-4",
        );
        assert_eq!(
            c,
            "root=PARTUUID=1111-4 console=serial0,115200 console=tty1 rootfstype=ext4 fsck.repair=yes rootwait quiet\n"
        );
        assert!(cmdline_with_root("console=tty1", "x").ends_with("rootwait\n"));
        let f = fstab_for(
            "proc /proc proc defaults 0 0\nPARTUUID=abcd-01 /boot/firmware vfat defaults 0 2\nPARTUUID=abcd-02 / ext4 defaults,noatime 0 1\n# note\n",
            "R",
            "B",
            "D",
        );
        assert_eq!(f.lines().filter(|l| l.contains("abcd")).count(), 0);
        assert!(f.contains("proc /proc proc defaults 0 0\n# note\n"));
        assert!(f.contains("PARTUUID=R  /  ext4"));
        assert!(f.contains("PARTUUID=B  /boot/firmware  vfat"));
        assert!(f.contains("PARTUUID=D  /data  ext4  defaults,noatime,commit=60,nofail"));
    }

    #[test]
    fn eeprom_settings_replace_or_add_in_all() {
        let n = eeprom_config_with("[all]\nBOOT_UART=1\nBOOT_ORDER=0xf461\n", "0xf416", true);
        assert_eq!(n, "[all]\nBOOT_UART=1\nBOOT_ORDER=0xf416\nPCIE_PROBE=1\n");
        let n = eeprom_config_with(
            "BOOT_UART=1\nPCIE_PROBE=0\n[gpio4=1]\nBOOT_ORDER=0xf1\n",
            "0xf416",
            true,
        );
        assert_eq!(
            n,
            "BOOT_UART=1\nPCIE_PROBE=1\nBOOT_ORDER=0xf416\n[gpio4=1]\nBOOT_ORDER=0xf1\n"
        );
        let (o, p) = crate::bootloader::parse_eeprom_config(&n);
        assert_eq!((o.as_deref(), p), (Some("0xf416"), Some(true)));
    }
}
