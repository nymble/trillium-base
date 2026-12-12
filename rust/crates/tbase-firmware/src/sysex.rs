// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The two Trillium configuration SysEx messages a firmware update needs: HELLO (who are
//! you, which firmware) and ACTION 6 (restart into the UF2 bootloader, firmware 0.6+).
//! Frames: `F0 7D 54 52 <ver=1> <type> <req> <payload..> F7`.
//!
//! [`DeviceLink`] is how the updater reaches a running board. [`AlsaSeqLink`] uses the ALSA
//! sequencer through `aseqdump`/`aseqsend` (alsa-utils), so it works next to PipeWire's MIDI
//! bridge without opening the raw MIDI device. A front end that already talks to the board
//! (tbased's device manager) implements the trait itself.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::usb::UsbDevice;

pub const HEAD: [u8; 4] = [0xF0, 0x7D, 0x54, 0x52];
pub const PROTOCOL: u8 = 1;
pub const T_HELLO: u8 = 0x01;
pub const T_ACTION: u8 = 0x04;
pub const R_HELLO: u8 = 0x41;
pub const R_ACK: u8 = 0x44;
pub const R_ERROR: u8 = 0x7F;
/// HELLO capability: board features, including ACTION 6 (enter the bootloader).
pub const CAP_BOARD: u8 = 0x40;
pub const ACTION_BOOTLOADER: u8 = 6;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hello {
    pub protocol: u8,
    pub firmware: String,
    pub variant: u8,
    pub caps: u8,
    pub params: u8,
    pub uptime_s: u32,
    pub boot_id: u16,
}

impl Hello {
    pub fn can_enter_bootloader(&self) -> bool {
        self.caps & CAP_BOARD != 0
    }
}

fn frame(ty: u8, req: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = HEAD.to_vec();
    v.extend_from_slice(&[PROTOCOL, ty & 0x7F, req & 0x7F]);
    v.extend(payload.iter().map(|b| b & 0x7F));
    v.push(0xF7);
    v
}

pub fn hello_frame(req: u8) -> Vec<u8> {
    frame(T_HELLO, req, &[PROTOCOL])
}

pub fn bootloader_frame(req: u8) -> Vec<u8> {
    frame(T_ACTION, req, &[ACTION_BOOTLOADER])
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Hello(Hello),
    Ack(u8),
    Error(u8),
    Other(u8),
}

/// (request id, reply) of one reply frame.
pub fn parse(b: &[u8]) -> Option<(u8, Reply)> {
    if b.len() < 8 || b[..4] != HEAD || *b.last()? != 0xF7 || b[4] != PROTOCOL || b[5] & 0x40 == 0 {
        return None;
    }
    let (ty, req, p) = (b[5], b[6], &b[7..b.len() - 1]);
    let r = match ty {
        R_HELLO if p.len() >= 13 => Reply::Hello(Hello {
            protocol: p[0],
            firmware: format!("{}.{}.{}", p[1], p[2], p[3]),
            variant: p[4],
            caps: p[5],
            params: p[7],
            uptime_s: ((p[8] as u32 & 0x7F) << 14)
                | ((p[9] as u32 & 0x7F) << 7)
                | (p[10] as u32 & 0x7F),
            boot_id: ((p[11] as u16 & 0x7F) << 7) | (p[12] as u16 & 0x7F),
        }),
        R_ACK if !p.is_empty() => Reply::Ack(p[0]),
        R_ERROR => Reply::Error(p.first().copied().unwrap_or(0)),
        t => Reply::Other(t),
    };
    Some((req, r))
}

pub fn to_hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_hex(s: &str) -> Option<Vec<u8>> {
    s.split_whitespace()
        .map(|h| u8::from_str_radix(h, 16).ok())
        .collect()
}

/// How the updater talks to a running board.
pub trait DeviceLink {
    /// HELLO from the board's configuration port, None if it does not answer.
    fn hello(&self, dev: &UsbDevice, cable: u8) -> Option<Hello>;
    /// Send ACTION 6. Writes no flash: the board restarts into its UF2 bootloader.
    fn enter_bootloader(&self, dev: &UsbDevice, cable: u8) -> Result<(), String>;
}

/// ALSA sequencer transport (aseqdump + aseqsend).
pub struct AlsaSeqLink;

/// Kernel sequencer client of ALSA card N (16 + 4N), if present in /proc/asound/seq/clients.
pub fn seq_client(card: u32) -> Option<u32> {
    let want = 16 + 4 * card;
    let text = std::fs::read_to_string("/proc/asound/seq/clients").ok()?;
    text.lines()
        .any(|l| {
            l.trim_start()
                .strip_prefix("Client")
                .map(|r| r.trim_start().starts_with(&format!("{want} ")))
                .unwrap_or(false)
        })
        .then_some(want)
}

impl AlsaSeqLink {
    fn ask(
        &self,
        dev: &UsbDevice,
        cable: u8,
        frame: &[u8],
        timeout: Duration,
    ) -> Result<Reply, String> {
        let client = dev
            .cards
            .iter()
            .find_map(|&c| seq_client(c))
            .ok_or("no ALSA sequencer client for this board")?;
        let port = format!("{client}:{cable}");
        let mut child = Command::new("aseqdump")
            .args(["-p", &port])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("aseqdump: {e}"))?;
        let out = child.stdout.take().ok_or("aseqdump: no stdout")?;
        let (tx, rx) = channel::<Option<Vec<u8>>>();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let msg = if line.starts_with("Waiting") {
                    Some(None)
                } else {
                    line.find("F0 ")
                        .and_then(|i| parse_hex(&line[i..]))
                        .map(Some)
                };
                if let Some(m) = msg {
                    if tx.send(m).is_err() {
                        break;
                    }
                }
            }
        });
        let result = (|| {
            match rx.recv_timeout(Duration::from_millis(800)) {
                Ok(None) => {}
                _ => return Err("configuration port did not open".to_string()),
            }
            std::thread::sleep(Duration::from_millis(30));
            let st = Command::new("aseqsend")
                .args(["-p", &port, &to_hex(frame)])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| format!("aseqsend: {e}"))?;
            if !st.success() {
                return Err(format!("aseqsend failed ({st})"));
            }
            let end = Instant::now() + timeout;
            while let Some(left) = end.checked_duration_since(Instant::now()) {
                match rx.recv_timeout(left) {
                    Ok(Some(b)) => {
                        if let Some((req, r)) = parse(&b) {
                            if req == frame[6] {
                                return Ok(r);
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
            Err("no reply from the board".into())
        })();
        let _ = child.kill();
        let _ = child.wait();
        result
    }
}

impl DeviceLink for AlsaSeqLink {
    fn hello(&self, dev: &UsbDevice, cable: u8) -> Option<Hello> {
        match self
            .ask(dev, cable, &hello_frame(0x51), Duration::from_millis(700))
            .ok()?
        {
            Reply::Hello(h) => Some(h),
            _ => None,
        }
    }
    fn enter_bootloader(&self, dev: &UsbDevice, cable: u8) -> Result<(), String> {
        match self.ask(
            dev,
            cable,
            &bootloader_frame(0x52),
            Duration::from_millis(700),
        ) {
            Ok(Reply::Ack(ACTION_BOOTLOADER)) => Ok(()),
            // The board may restart before the ACK leaves; the drive appearing is the real check.
            Err(e) if e.starts_with("no reply") => Ok(()),
            Ok(other) => Err(format!(
                "unexpected reply to the bootloader action: {other:?}"
            )),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_hello() {
        assert_eq!(to_hex(&hello_frame(5)), "F0 7D 54 52 01 01 05 01 F7");
        assert_eq!(to_hex(&bootloader_frame(9)), "F0 7D 54 52 01 04 09 06 F7");
        let reply =
            parse_hex("F0 7D 54 52 01 41 05 01 00 08 00 02 7F 40 29 00 00 10 00 03 F7").unwrap();
        let (req, r) = parse(&reply).unwrap();
        assert_eq!(req, 5);
        let Reply::Hello(h) = r else { panic!() };
        assert_eq!(h.firmware, "0.8.0");
        assert!(h.can_enter_bootloader());
        assert_eq!(h.boot_id, 3);
        assert_eq!(
            parse(&parse_hex("F0 7D 54 52 01 44 09 06 F7").unwrap()),
            Some((9, Reply::Ack(6)))
        );
        assert_eq!(parse(&hello_frame(1)), None, "requests are not replies");
    }
}
