// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Proof that someone is at the unit: one short press of its power button.
//!
//! While waiting, a logind inhibitor (`handle-power-key`) keeps the press from shutting the
//! unit down. The button is found as any input device that reports KEY_POWER (on a Pi 5,
//! `pwr_button`; a USB keyboard with a power key also counts, since it too is at the unit).
//! Not yet tested on hardware.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub const EV_KEY: u16 = 1;
pub const KEY_POWER: u16 = 116;

/// Event devices (eventN) whose key bitmap has KEY_POWER, from /proc/bus/input/devices.
pub fn power_key_devices(devices: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in devices.split("\n\n") {
        let mut events = Vec::new();
        let mut has = false;
        for line in block.lines() {
            if let Some(h) = line.strip_prefix("H: Handlers=") {
                events = h
                    .split_whitespace()
                    .filter(|w| {
                        w.starts_with("event")
                            && w[5..].bytes().all(|b| b.is_ascii_digit())
                            && w.len() > 5
                    })
                    .map(str::to_string)
                    .collect();
            }
            if let Some(k) = line.strip_prefix("B: KEY=") {
                has = key_bit(k, KEY_POWER as usize);
            }
        }
        if has {
            out.extend(events);
        }
    }
    out
}

/// Is bit `n` set in a /proc key bitmap (hex words of 64 bits, most significant first)?
pub fn key_bit(bitmap: &str, n: usize) -> bool {
    let words: Vec<&str> = bitmap.split_whitespace().collect();
    let idx = n / 64;
    if idx >= words.len() {
        return false;
    }
    let w = words[words.len() - 1 - idx];
    u64::from_str_radix(w, 16)
        .map(|v| v & (1u64 << (n % 64)) != 0)
        .unwrap_or(false)
}

/// One input_event (64-bit Linux): a timeval, then type, code and value.
pub fn is_power_press(ev: &[u8; 24]) -> bool {
    let ty = u16::from_ne_bytes([ev[16], ev[17]]);
    let code = u16::from_ne_bytes([ev[18], ev[19]]);
    let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
    ty == EV_KEY && code == KEY_POWER && value == 1
}

struct Inhibit(Option<Child>);

impl Drop for Inhibit {
    fn drop(&mut self) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn inhibit(secs: u64) -> Inhibit {
    Inhibit(
        Command::new("/usr/bin/systemd-inhibit")
            .args([
                "--what=handle-power-key",
                "--who=tbase-privd",
                "--why=Press the power button to confirm the NVMe install",
                "--mode=block",
                "/usr/bin/sleep",
                &(secs + 5).to_string(),
            ])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok(),
    )
}

/// Wait for a power-button press. Gives up after `timeout`, or as soon as `keep_waiting`
/// says false (the owner cancelled).
pub fn wait_for_power_button(timeout: Duration, keep_waiting: &dyn Fn() -> bool) -> bool {
    let names = std::fs::read_to_string("/proc/bus/input/devices")
        .map(|t| power_key_devices(&t))
        .unwrap_or_default();
    let mut files = Vec::new();
    for n in names {
        if let Ok(f) = std::fs::File::open(format!("/dev/input/{n}")) {
            files.push(f);
        }
    }
    if files.is_empty() {
        return false;
    }
    let _guard = inhibit(timeout.as_secs());
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if !keep_waiting() {
            return false;
        }
        let mut fds: Vec<libc::pollfd> = files
            .iter()
            .map(|f| libc::pollfd {
                fd: f.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: fds is a valid array of pollfd for the duration of the call.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 500) };
        if n <= 0 {
            continue;
        }
        for (i, p) in fds.iter().enumerate() {
            if p.revents & libc::POLLIN != 0 {
                let mut ev = [0u8; 24];
                if files[i].read_exact(&mut ev).is_ok() && is_power_press(&ev) {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICES: &str = "I: Bus=0019 Vendor=0001 Product=0001 Version=0100
N: Name=\"pwr_button\"
H: Handlers=kbd event0
B: EV=3
B: KEY=10000000000000 0

I: Bus=0003 Vendor=046d Product=c31c Version=0110
N: Name=\"USB Keyboard\"
H: Handlers=sysrq kbd leds event1
B: EV=120013
B: KEY=1000000000007 ff9f207ac14057ff feaeffdfffefffff fffffffffffffffe
";

    #[test]
    fn finds_the_power_button() {
        // KEY_POWER is bit 116: word 1 (bits 64..127), bit 52 = 0x10000000000000.
        assert!(key_bit("10000000000000 0", 116));
        assert!(!key_bit("0", 116));
        assert!(!key_bit("zz 0", 116));
        assert_eq!(power_key_devices(DEVICES), vec!["event0".to_string()]);
    }

    #[test]
    fn only_a_press_of_the_power_key_counts() {
        let ev = |ty: u16, code: u16, value: i32| {
            let mut b = [0u8; 24];
            b[16..18].copy_from_slice(&ty.to_ne_bytes());
            b[18..20].copy_from_slice(&code.to_ne_bytes());
            b[20..24].copy_from_slice(&value.to_ne_bytes());
            b
        };
        assert!(is_power_press(&ev(EV_KEY, KEY_POWER, 1)));
        assert!(!is_power_press(&ev(EV_KEY, KEY_POWER, 0)));
        assert!(!is_power_press(&ev(EV_KEY, 28, 1)));
        assert!(!is_power_press(&ev(0, KEY_POWER, 1)));
    }
}
