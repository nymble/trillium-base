// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! UF2 image checks, ported rule for rule from the Trillium repository's
//! `tools/xiao_uf2.py` (and its Swift port `TrillKit/UF2.swift`):
//!
//! - every block is a well-formed 512-byte UF2 block, numbered 0..n-1, payload <= 476;
//! - every main-flash block carries a family id, and it is the board's family;
//! - a bootloader-family image (0xD663823C) is always refused, whatever the config says;
//! - every byte lands inside the board's application window (for the XIAO nRF52840 Sense
//!   with SoftDevice S140 v7: 0x27000..0xEC000, after the MBR and SoftDevice, before the
//!   storage partition and the bootloader);
//! - the vector table at the window start has a stack pointer in RAM and a Thumb reset
//!   vector inside the application.
//!
//! The same module rebuilds an application-only image from a bootloader read-back
//! (`CURRENT.UF2`), which is what a backup restores. Nothing here touches a device.

use serde::{Deserialize, Serialize};

use crate::sha256;

pub const MAGIC0: u32 = 0x0A32_4655;
pub const MAGIC1: u32 = 0x9E5D_5157;
pub const MAGIC_END: u32 = 0x0AB1_6F30;
pub const FLAG_NOT_MAIN_FLASH: u32 = 0x0000_0001;
pub const FLAG_FAMILY: u32 = 0x0000_2000;
pub const FAMILY_NRF52840: u32 = 0xADA5_2840;
/// UF2 family of bootloader update images. Never written, never configurable.
pub const FAMILY_BOOTLOADER: u32 = 0xD663_823C;
pub const PAGE: usize = 256;

/// Where an application image may go on one kind of board, and what its bootloader must say.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Exact `Board-ID:` in the drive's INFO_UF2.TXT.
    pub board_id: String,
    /// Text that must appear (case-insensitive) in Board-ID or Model, e.g. "nRF52840".
    pub chip: String,
    pub family: u32,
    pub app_start: u32,
    pub app_end: u32,
    /// First address of the bootloader; `app_end` must not exceed it.
    pub bootloader_start: u32,
    pub ram_start: u32,
    pub ram_end: u32,
    /// Expected `SoftDevice:` line ("" = the board has none).
    pub softdevice: String,
    /// Largest file accepted.
    pub max_file: usize,
    /// File name the image is copied to on the drive (any name works for the bootloader).
    pub target_name: String,
}

impl Default for Profile {
    /// The Seeed XIAO nRF52840 Sense with the Adafruit-derived UF2 bootloader and S140 7.3.0.
    fn default() -> Self {
        Profile {
            board_id: "nRF52840-SeeedXiaoSense-v1".into(),
            chip: "nRF52840".into(),
            family: FAMILY_NRF52840,
            app_start: 0x0002_7000,
            app_end: 0x000E_C000,
            bootloader_start: 0x000F_4000,
            ram_start: 0x2000_0000,
            ram_end: 0x2004_0000,
            softdevice: "S140 7.3.0".into(),
            max_file: 2 * 1024 * 1024,
            target_name: "TRILLIUM.UF2".into(),
        }
    }
}

impl Profile {
    /// Rules a profile itself must satisfy before any image is checked against it. These are
    /// fixed in code so a config edit cannot open the MBR, SoftDevice or bootloader.
    pub fn sane(&self) -> Result<(), String> {
        if self.family == FAMILY_BOOTLOADER {
            return Err("profile names the bootloader family; refused".into());
        }
        if self.board_id.trim().is_empty() {
            return Err("profile has no board_id".into());
        }
        if self.app_start < 0x1000 || self.app_start >= self.app_end {
            return Err(format!(
                "application window 0x{:X}..0x{:X} is invalid (must start after the MBR)",
                self.app_start, self.app_end
            ));
        }
        if self.bootloader_start == 0 || self.app_end > self.bootloader_start {
            return Err(format!(
                "application window ends at 0x{:X}, past the bootloader at 0x{:X}",
                self.app_end, self.bootloader_start
            ));
        }
        if self.family == FAMILY_NRF52840
            && self.softdevice.to_uppercase().starts_with("S140 7")
            && self.app_start < 0x27000
        {
            return Err(
                "with SoftDevice S140 v7 the application starts at 0x27000 or later".into(),
            );
        }
        if self.max_file == 0 || self.max_file > 4 * 1024 * 1024 {
            return Err("max_file must be 1..4 MiB".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Block {
    pub flags: u32,
    pub addr: u32,
    pub size: u32,
    pub no: u32,
    pub total: u32,
    pub family: u32,
    pub data: Vec<u8>,
}

/// Result of checking an image: `ok` with a summary, or the first problem found.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub ok: bool,
    pub blocks: usize,
    pub bytes: usize,
    pub payload: usize,
    pub start: u32,
    pub end: u32,
    pub family: String,
    pub sha256: String,
    pub problem: Option<String>,
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

pub fn parse(blob: &[u8]) -> Result<Vec<Block>, String> {
    if blob.is_empty() || blob.len() % 512 != 0 {
        return Err("UF2 size is not a non-zero multiple of 512".into());
    }
    let mut v = Vec::with_capacity(blob.len() / 512);
    for off in (0..blob.len()).step_by(512) {
        if u32le(blob, off) != MAGIC0
            || u32le(blob, off + 4) != MAGIC1
            || u32le(blob, off + 508) != MAGIC_END
        {
            return Err(format!("bad UF2 magic in block at offset {off}"));
        }
        let size = u32le(blob, off + 16);
        let no = u32le(blob, off + 20);
        if size > 476 {
            return Err(format!("block {no}: payload {size} > 476"));
        }
        v.push(Block {
            flags: u32le(blob, off + 8),
            addr: u32le(blob, off + 12),
            size,
            no,
            total: u32le(blob, off + 24),
            family: u32le(blob, off + 28),
            data: blob[off + 32..off + 32 + size as usize].to_vec(),
        });
    }
    Ok(v)
}

fn check_range(p: &Profile, addr: u32, len: u32) -> Result<(), String> {
    let end = addr.checked_add(len).ok_or("address overflow")?;
    if addr < p.app_start || end > p.app_end {
        return Err(format!(
            "data at 0x{addr:08X}..0x{end:08X} is outside the application window 0x{:08X}..0x{:08X} (would touch SoftDevice/MBR, storage or bootloader)",
            p.app_start, p.app_end
        ));
    }
    Ok(())
}

fn check_vectors(p: &Profile, sp: u32, reset: u32) -> Result<(), String> {
    if !(p.ram_start < sp && sp <= p.ram_end) {
        return Err(format!("initial stack pointer 0x{sp:08X} is not in RAM"));
    }
    if reset & 1 == 0 || !(p.app_start <= (reset & !1) && (reset & !1) < p.app_end) {
        return Err(format!(
            "reset vector 0x{reset:08X} is not a Thumb address in the application"
        ));
    }
    Ok(())
}

/// Same as `xiao_uf2.py validate_blocks`: Err unless this is an application-only image.
pub fn validate_blocks(p: &Profile, blocks: &[Block]) -> Result<(u32, u32, usize), String> {
    let n = blocks.len() as u32;
    if blocks.iter().any(|b| b.total != n) {
        return Err("numBlocks inconsistent with block count".into());
    }
    let mut nos: Vec<u32> = blocks.iter().map(|b| b.no).collect();
    nos.sort_unstable();
    if nos.iter().enumerate().any(|(i, &x)| x != i as u32) {
        return Err("block numbers are not 0..n-1".into());
    }
    let (mut lo, mut hi) = (None::<u32>, 0u32);
    let mut vectors = None;
    for b in blocks {
        if b.flags & FLAG_NOT_MAIN_FLASH != 0 {
            continue;
        }
        if b.flags & FLAG_FAMILY == 0 {
            return Err(format!(
                "block {}: no family ID (refusing untyped image)",
                b.no
            ));
        }
        if b.family == FAMILY_BOOTLOADER {
            return Err("this is a BOOTLOADER update image; refusing".into());
        }
        if b.family != p.family {
            return Err(format!(
                "block {}: family 0x{:08X} is not the board's family 0x{:08X}",
                b.no, b.family, p.family
            ));
        }
        check_range(p, b.addr, b.size)?;
        lo = Some(lo.map_or(b.addr, |l| l.min(b.addr)));
        hi = hi.max(b.addr + b.size);
        if b.addr == p.app_start && b.size >= 8 {
            vectors = Some((u32le(&b.data, 0), u32le(&b.data, 4)));
        }
    }
    let lo = lo.ok_or("no main-flash blocks")?;
    let (sp, reset) =
        vectors.ok_or_else(|| format!("no vector table block at 0x{:08X}", p.app_start))?;
    check_vectors(p, sp, reset)?;
    Ok((lo, hi, blocks.iter().map(|b| b.size as usize).sum()))
}

/// Full check of an image file against a board profile. Never panics on bad input.
pub fn check(p: &Profile, blob: &[u8]) -> Report {
    let mut r = Report {
        ok: false,
        blocks: blob.len() / 512,
        bytes: blob.len(),
        payload: 0,
        start: 0,
        end: 0,
        family: String::new(),
        sha256: sha256::hex(blob),
        problem: None,
    };
    let res = (|| {
        p.sane()?;
        if blob.len() > p.max_file {
            return Err(format!(
                "file is {} bytes, larger than any application image ({} max)",
                blob.len(),
                p.max_file
            ));
        }
        let blocks = parse(blob)?;
        let mut fams: Vec<u32> = blocks
            .iter()
            .filter(|b| b.flags & FLAG_FAMILY != 0)
            .map(|b| b.family)
            .collect();
        fams.sort_unstable();
        fams.dedup();
        r.family = fams
            .iter()
            .map(|f| family_name(*f))
            .collect::<Vec<_>>()
            .join(", ");
        validate_blocks(p, &blocks)
    })();
    match res {
        Ok((lo, hi, payload)) => {
            r.ok = true;
            r.start = lo;
            r.end = hi;
            r.payload = payload;
        }
        Err(e) => r.problem = Some(e),
    }
    r
}

pub fn family_name(f: u32) -> String {
    match f {
        FAMILY_NRF52840 => "nRF52840".into(),
        FAMILY_BOOTLOADER => "bootloader".into(),
        x => format!("0x{x:08X}"),
    }
}

/// UF2 image from 256-byte pages.
pub fn build(p: &Profile, pages: &std::collections::BTreeMap<u32, [u8; PAGE]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(pages.len() * 512);
    let n = pages.len() as u32;
    for (i, (addr, data)) in pages.iter().enumerate() {
        for v in [
            MAGIC0,
            MAGIC1,
            FLAG_FAMILY,
            *addr,
            PAGE as u32,
            i as u32,
            n,
            p.family,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(data);
        out.extend(std::iter::repeat_n(0u8, 476 - PAGE));
        out.extend_from_slice(&MAGIC_END.to_le_bytes());
    }
    out
}

/// Application-only image rebuilt from a bootloader read-back (CURRENT.UF2 also holds the
/// MBR and SoftDevice). Same result as `xiao_uf2.py backup`'s `*-app-only.uf2`: erased
/// (all 0xFF) pages are dropped.
pub fn app_only(p: &Profile, current: &[u8]) -> Result<Vec<u8>, String> {
    let blocks = parse(current)?;
    let mut pages: std::collections::BTreeMap<u32, [u8; PAGE]> = Default::default();
    for b in &blocks {
        if b.flags & FLAG_NOT_MAIN_FLASH != 0
            || (b.flags & FLAG_FAMILY != 0 && b.family == FAMILY_BOOTLOADER)
        {
            continue;
        }
        for (i, &byte) in b.data.iter().enumerate() {
            let a = b.addr.wrapping_add(i as u32);
            if a >= p.app_start && a < p.app_end {
                let base = a - a % PAGE as u32;
                pages.entry(base).or_insert([0xFF; PAGE])[(a - base) as usize] = byte;
            }
        }
    }
    pages.retain(|_, pg| pg.iter().any(|&x| x != 0xFF));
    if pages.is_empty() {
        return Err("backup has no application data".into());
    }
    let img = build(p, &pages);
    validate_blocks(p, &parse(&img)?)?;
    Ok(img)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal valid application image (vector table at 0x27000) plus `extra` pages.
    pub fn image(p: &Profile, extra: &[u32]) -> Vec<u8> {
        let mut pages: std::collections::BTreeMap<u32, [u8; PAGE]> = Default::default();
        let mut first = [0xAAu8; PAGE];
        first[0..4].copy_from_slice(&0x2003_F000u32.to_le_bytes());
        first[4..8].copy_from_slice(&(p.app_start + 0x101).to_le_bytes());
        pages.insert(p.app_start, first);
        for &a in extra {
            pages.insert(a, [0x55; PAGE]);
        }
        build(p, &pages)
    }

    fn set_u32(img: &mut [u8], block: usize, off: usize, v: u32) {
        img[block * 512 + off..block * 512 + off + 4].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn accepts_an_application_image() {
        let p = Profile::default();
        let r = check(&p, &image(&p, &[0x27100, 0x30000]));
        assert!(r.ok, "{:?}", r.problem);
        assert_eq!((r.start, r.end), (0x27000, 0x30100));
        assert_eq!(r.family, "nRF52840");
    }

    #[test]
    fn refuses_what_xiao_uf2_refuses() {
        let p = Profile::default();
        let bad = |img: Vec<u8>, want: &str| {
            let r = check(&p, &img);
            assert!(!r.ok, "accepted: {want}");
            assert!(
                r.problem.as_deref().unwrap().contains(want),
                "{:?} lacks {want}",
                r.problem
            );
        };
        bad(b"hello".to_vec(), "multiple of 512");
        bad(image(&p, &[0x1000]), "outside the application window"); // SoftDevice / MBR
        bad(image(&p, &[0xF4000]), "outside the application window"); // bootloader
        bad(image(&p, &[0xEC000]), "outside the application window"); // storage
        let mut boot = image(&p, &[]);
        set_u32(&mut boot, 0, 28, FAMILY_BOOTLOADER);
        bad(boot, "BOOTLOADER");
        let mut fam = image(&p, &[]);
        set_u32(&mut fam, 0, 28, 0x1234_5678);
        bad(fam, "family");
        let mut untyped = image(&p, &[]);
        set_u32(&mut untyped, 0, 8, 0);
        bad(untyped, "no family ID");
        let mut count = image(&p, &[0x27100]);
        set_u32(&mut count, 1, 24, 3);
        bad(count, "numBlocks");
        let mut sp = image(&p, &[]);
        set_u32(&mut sp, 0, 32, 0x1000);
        bad(sp, "stack pointer");
        let mut rv = image(&p, &[]);
        set_u32(&mut rv, 0, 36, 0x27100); // not Thumb
        bad(rv, "reset vector");
        let mut magic = image(&p, &[]);
        set_u32(&mut magic, 0, 0, 0);
        bad(magic, "magic");
        let no_vec = build(&p, &[(0x28000u32, [0u8; PAGE])].into_iter().collect());
        bad(no_vec, "vector table");
    }

    #[test]
    fn a_config_cannot_open_the_softdevice_or_bootloader() {
        let mut p = Profile::default();
        p.app_start = 0x1000;
        assert!(p.sane().is_err());
        let mut p = Profile::default();
        p.app_end = 0xF8000;
        assert!(p.sane().is_err());
        let mut p = Profile::default();
        p.family = FAMILY_BOOTLOADER;
        assert!(p.sane().is_err());
        assert!(!check(&p, &image(&Profile::default(), &[])).ok);
    }

    #[test]
    fn app_only_drops_softdevice_and_erased_pages() {
        let p = Profile::default();
        let app = image(&p, &[0x27100]);
        // A read-back also carries the MBR/SoftDevice region and erased pages.
        let mut pages: std::collections::BTreeMap<u32, [u8; PAGE]> = Default::default();
        pages.insert(0x1000, [0x11; PAGE]);
        pages.insert(0x40000, [0xFF; PAGE]);
        for b in parse(&app).unwrap() {
            let mut pg = [0u8; PAGE];
            pg.copy_from_slice(&b.data[..PAGE]);
            pages.insert(b.addr, pg);
        }
        let current = build(&p, &pages);
        let restored = app_only(&p, &current).unwrap();
        assert_eq!(restored, app);
        assert!(check(&p, &restored).ok);
    }
}
