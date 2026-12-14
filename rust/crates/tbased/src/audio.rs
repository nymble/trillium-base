// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Audio backends behind one trait.
//!
//! * `JackBackend`: a JACK client. On the Base it runs under `pw-jack`, so the synth is a
//!   normal PipeWire node ("Trillium Synth") with a MIDI input per source slot and a stereo
//!   output, patchable next to SuperCollider, Faust, Csound or AirPlay. It also has
//!   hidden meter inputs (`meter_N`) that tbased links to outputs it wants to meter.
//! * `NullBackend`: renders on a timer with no device (development, CI, screenshots).

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tbase_core::input::{slot_port_names, INPUT_SLOTS};
use tbase_synth::{Cmd, Engine, Garbage, Stats};

pub const CLIENT_NAME: &str = crate::brand::SYNTH_NAME;
/// Hidden meter inputs (4 stereo pairs). Never shown in the graph.
pub const METER_PORTS: usize = 8;
pub const METER_PREFIX: &str = "meter_";

/// Port name with the pre-rename client name mapped to the current one.
pub fn canon_port(name: &str) -> String {
    match name
        .strip_prefix(crate::brand::LEGACY_SYNTH_CLIENT)
        .and_then(|r| r.strip_prefix(':'))
    {
        Some(rest) => format!("{CLIENT_NAME}:{rest}"),
        None => name.to_string(),
    }
}

fn is_meter_port(name: &str) -> bool {
    name.strip_prefix(CLIENT_NAME)
        .and_then(|r| r.strip_prefix(':'))
        .is_some_and(|p| p.starts_with(METER_PREFIX))
}
/// JACK MIDI input ports, by input slot. Slot 0 is the virtual port other apps connect to.
/// Audio input strip ports (an external source such as a USB microphone).
pub const MIDI_PORTS: [&str; 8] = [
    "midi_in", "in_1", "in_2", "in_3", "in_4", "in_5", "in_6", "in_7",
];
/// MIDI output: live Trillium Zero motion and touch, for the patch panel (not auto-routed).
pub const ZERO_MOTION_PORT: &str = "zero_motion";
/// MIDI outputs driven by the MIDI router (FluidSynth, ZynAddSubFX, USB MIDI devices).
pub const ROUTER_OUT_PREFIX: &str = "midi_out_";
/// Stereo input for external engines (FluidSynth, ZynAddSubFX); mixed before the master
/// level and limiter, so the master and the headphone-safety ceiling apply to them too.
pub const ENGINE_PORTS: [&str; 2] = ["engine_l", "engine_r"];
use tbase_core::midi_router::{
    Table as RouterTable, DST_SYNTH, MAX_OUTS as ROUTER_OUTS, SRC_ZERO_MOTION,
};

#[derive(Clone, Copy)]
pub struct MidiEv {
    pub port: u8,
    pub len: u8,
    pub b: [u8; 3],
    /// CLOCK_MONOTONIC nanoseconds when the realtime thread saw the event.
    pub t_ns: u64,
    /// Router destinations it reached (bit 0 the synth, bit k external output k); 0 = dropped.
    pub to: u32,
}

/// Rings between the realtime thread and the rest of the service.
pub struct RtLinks {
    pub cmd_tx: rtrb::Producer<Cmd>,
    pub gc_rx: rtrb::Consumer<Garbage>,
    pub mon_rx: rtrb::Consumer<MidiEv>,
    pub rec_rx: rtrb::Consumer<f32>,
    /// One stereo ring per input slot (armed stems). Same layout as `rec_rx`.
    pub rec_stem_rx: [rtrb::Consumer<f32>; INPUT_SLOTS],
    pub router_tx: rtrb::Producer<Box<RouterTable>>,
    pub router_gc: rtrb::Consumer<Box<RouterTable>>,
    /// Direct sends to a router output: [dst, len, b0, b1, b2] (engine program changes).
    pub direct_tx: rtrb::Producer<[u8; 5]>,
}

/// Shared flags/counters written by the realtime side.
#[derive(Default)]
pub struct RtShared {
    pub rec_armed: AtomicBool,
    pub rec_dropped: AtomicU64,
    pub xruns: AtomicU64,
    /// 1 = pinned to the audio CPU, 0 = not yet, <0 = -errno.
    pub pinned: AtomicI32,
    /// Scheduling policy of the audio thread (SCHED_FIFO = 1).
    pub policy: AtomicI32,
    pub rt_prio: AtomicI32,
    /// Peak (f32 bits, max-hold until read) of each meter input.
    pub meters: [AtomicU32; METER_PORTS],
    /// Per input slot (up to INPUT_SLOTS): gain (linear, f32 bits), monitor, record arm.
    pub in_gain: [AtomicU32; INPUT_SLOTS],
    pub in_monitor: [AtomicBool; INPUT_SLOTS],
    pub in_record: [AtomicBool; INPUT_SLOTS],
    /// Input peak per slot, L then R (f32 bits, max-hold until read), after gain.
    pub in_peak: [AtomicU32; INPUT_SLOTS * 2],
    /// Packed Trillium Zero motion CCs for the `zero_motion` MIDI port: pitch, roll, touch, flags.
    pub zero_cc: AtomicU32,
    pub zero_cc_gen: AtomicU32,
}

impl RtShared {
    /// Reads and resets every input slot's peaks (linear, after gain).
    pub fn take_input_peaks(&self) -> [[f32; 2]; INPUT_SLOTS] {
        let mut out = [[0.0f32; 2]; INPUT_SLOTS];
        for s in 0..INPUT_SLOTS {
            out[s] = [
                f32::from_bits(self.in_peak[s * 2].swap(0, Ordering::Relaxed)),
                f32::from_bits(self.in_peak[s * 2 + 1].swap(0, Ordering::Relaxed)),
            ];
        }
        out
    }

    /// pitch/roll in degrees, touch 0..1. Written from the devices thread; read in the process callback.
    pub fn set_zero_motion(&self, pitch: f32, roll: f32, touch: f32, touching: bool) {
        let p = ((pitch + 90.0) / 180.0 * 127.0).clamp(0.0, 127.0) as u32;
        let r = ((roll + 90.0) / 180.0 * 127.0).clamp(0.0, 127.0) as u32;
        let t = if touching {
            (touch.clamp(0.0, 1.0) * 127.0) as u32
        } else {
            0
        };
        let f = u32::from(touching);
        let packed = p | (r << 8) | (t << 16) | (f << 24);
        self.zero_cc.store(packed, Ordering::Relaxed);
        self.zero_cc_gen.fetch_add(1, Ordering::Relaxed);
    }

    pub fn take_meters(&self) -> [f32; METER_PORTS] {
        let mut v = [0.0; METER_PORTS];
        for (i, m) in self.meters.iter().enumerate() {
            v[i] = f32::from_bits(m.swap(0, Ordering::Relaxed));
        }
        v
    }
}

/// Owns the engine inside the realtime callback.
pub struct RtHost {
    engine: Engine,
    cmd_rx: rtrb::Consumer<Cmd>,
    gc_tx: rtrb::Producer<Garbage>,
    mon_tx: rtrb::Producer<MidiEv>,
    rec_tx: rtrb::Producer<f32>,
    rec_stem_tx: [rtrb::Producer<f32>; INPUT_SLOTS],
    shared: Arc<RtShared>,
    audio_cpu: usize,
    pinned: bool,
    router: Box<RouterTable>,
    router_rx: rtrb::Consumer<Box<RouterTable>>,
    router_gc: rtrb::Producer<Box<RouterTable>>,
    direct_rx: rtrb::Consumer<[u8; 5]>,
}

pub fn rt_pair(
    engine: Engine,
    shared: Arc<RtShared>,
    audio_cpu: usize,
    sr: f32,
) -> (RtHost, RtLinks) {
    let (cmd_tx, cmd_rx) = rtrb::RingBuffer::new(2048);
    let (gc_tx, gc_rx) = rtrb::RingBuffer::new(256);
    let (mon_tx, mon_rx) = rtrb::RingBuffer::new(1024);
    let rec_cap = (sr as usize) * 2 * 4; // 4 s stereo
    let (rec_tx, rec_rx) = rtrb::RingBuffer::new(rec_cap);
    let mut stem_tx = Vec::with_capacity(INPUT_SLOTS);
    let mut stem_rx = Vec::with_capacity(INPUT_SLOTS);
    for _ in 0..INPUT_SLOTS {
        let (tx, rx) = rtrb::RingBuffer::new(rec_cap);
        stem_tx.push(tx);
        stem_rx.push(rx);
    }
    let rec_stem_tx: [rtrb::Producer<f32>; INPUT_SLOTS] = stem_tx.try_into().ok().unwrap();
    let rec_stem_rx: [rtrb::Consumer<f32>; INPUT_SLOTS] = stem_rx.try_into().ok().unwrap();
    let (router_tx, router_rx) = rtrb::RingBuffer::new(8);
    let (router_gc_tx, router_gc) = rtrb::RingBuffer::new(16);
    let (direct_tx, direct_rx) = rtrb::RingBuffer::new(256);
    (
        RtHost {
            engine,
            cmd_rx,
            gc_tx,
            mon_tx,
            rec_tx,
            rec_stem_tx,
            shared,
            audio_cpu,
            pinned: false,
            router: Box::default(),
            router_rx,
            router_gc: router_gc_tx,
            direct_rx,
        },
        RtLinks {
            cmd_tx,
            gc_rx,
            mon_rx,
            rec_rx,
            rec_stem_rx,
            router_tx,
            router_gc,
            direct_tx,
        },
    )
}

impl RtHost {
    #[inline]
    fn begin(&mut self) {
        self.begin_with(&mut |_, _, _| {});
    }

    /// Applies queued commands; console MIDI goes through the router like device input.
    /// `out(dst, bytes, time)` writes to external router output `dst` (1-based).
    #[inline]
    fn begin_with(&mut self, out: &mut dyn FnMut(u8, &[u8], u32)) {
        if !self.pinned {
            self.pinned = true;
            self.pin();
        }
        // A new router table: swap it in and hand the old one back to be freed outside.
        while let Ok(t) = self.router_rx.pop() {
            let old = std::mem::replace(&mut self.router, t);
            let _ = self.router_gc.push(old);
        }
        while let Ok(d) = self.direct_rx.pop() {
            let n = (d[1] as usize).min(3);
            if d[0] >= 1 && n > 0 {
                out(d[0], &d[2..2 + n], 0);
            }
        }
        while let Ok(c) = self.cmd_rx.pop() {
            if let Cmd::Midi { port, len, bytes } = c {
                if port != tbase_synth::PORT_AUDITION && (len as usize) <= 3 {
                    self.midi(port, &bytes[..len as usize], 0, out);
                    continue;
                }
            }
            if let Some(g) = self.engine.apply(c) {
                let _ = self.gc_tx.push(g);
            }
        }
    }

    /// Pins the calling (audio) thread to the reserved CPU once, and records its policy.
    fn pin(&mut self) {
        unsafe {
            let mut set: libc::cpu_set_t = core::mem::zeroed();
            libc::CPU_SET(self.audio_cpu, &mut set);
            let r = libc::sched_setaffinity(0, core::mem::size_of::<libc::cpu_set_t>(), &set);
            let v = if r == 0 {
                1
            } else {
                -*libc::__errno_location()
            };
            self.shared.pinned.store(v, Ordering::Relaxed);
            let pol = libc::sched_getscheduler(0);
            self.shared.policy.store(pol, Ordering::Relaxed);
            let mut sp: libc::sched_param = core::mem::zeroed();
            libc::sched_getparam(0, &mut sp);
            self.shared
                .rt_prio
                .store(sp.sched_priority, Ordering::Relaxed);
        }
    }

    /// One channel message from source `port` through the router.
    #[inline]
    fn midi(&mut self, port: u8, bytes: &[u8], time: u32, out: &mut dyn FnMut(u8, &[u8], u32)) {
        if bytes.is_empty() || bytes.len() > 3 || bytes[0] < 0x80 || bytes[0] >= 0xF0 {
            return;
        }
        let (router, engine) = (&self.router, &mut self.engine);
        let to = router.route(port, bytes, |d, b, n| {
            if d == DST_SYNTH {
                engine.midi(port, &b[..n]);
            } else {
                out(d, &b[..n], time);
            }
        });
        let mut b = [0u8; 3];
        b[..bytes.len()].copy_from_slice(bytes);
        let _ = self.mon_tx.push(MidiEv {
            port,
            len: bytes.len() as u8,
            b,
            t_ns: crate::measure::now_ns(),
            to,
        });
    }

    /// Zero motion CCs into the router (source `zero-motion`); not logged (they are continuous).
    #[inline]
    fn motion(&mut self, bytes: &[u8], out: &mut dyn FnMut(u8, &[u8], u32)) {
        let (router, engine) = (&self.router, &mut self.engine);
        router.route(SRC_ZERO_MOTION, bytes, |d, b, n| {
            if d == DST_SYNTH {
                // into the synth as its own (virtual) port
                engine.midi(tbase_synth::PORT_VIRTUAL, &b[..n]);
            } else {
                out(d, &b[..n], 0);
            }
        });
    }

    /// Renders one block. `input` is a single stereo source (the first slot), used
    /// by the null backend. Prefer [`Self::render_ext`].
    #[inline]
    fn render(&mut self, l: &mut [f32], r: &mut [f32], input: Option<(&[f32], &[f32])>) {
        match input {
            Some(p) => self.render_ext(l, r, &[p], None),
            None => self.render_ext(l, r, &[], None),
        }
    }

    /// Mixes each input slot: meter after gain, add to the DAC path when that
    /// slot's monitor flag is on, write a stem when recording is armed and the
    /// slot is record-armed, and always write a master mix (synth + monitored
    /// slots + record-only slots). Sums are clamped to ±1.
    #[inline]
    fn render_ext(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        inputs: &[(&[f32], &[f32])],
        ext: Option<(&[f32], &[f32])>,
    ) {
        self.engine.process_ext(l, r, ext);
        let n = l.len();
        let rec = self.shared.rec_armed.load(Ordering::Relaxed);
        let slots = inputs.len().min(INPUT_SLOTS);
        for slot in 0..slots {
            let (il, ir) = inputs[slot];
            if il.len() < n || ir.len() < n {
                continue;
            }
            let g = f32::from_bits(self.shared.in_gain[slot].load(Ordering::Relaxed));
            let g = if g.is_finite() && g > 0.0 { g } else { 0.0 };
            let (mut pl, mut pr) = (0.0f32, 0.0f32);
            for i in 0..n {
                pl = pl.max((il[i] * g).abs());
                pr = pr.max((ir[i] * g).abs());
            }
            self.shared.in_peak[slot * 2].fetch_max(pl.to_bits(), Ordering::Relaxed);
            self.shared.in_peak[slot * 2 + 1].fetch_max(pr.to_bits(), Ordering::Relaxed);
            if self.shared.in_monitor[slot].load(Ordering::Relaxed) && g > 0.0 {
                for i in 0..n {
                    l[i] = (l[i] + il[i] * g).clamp(-1.0, 1.0);
                    r[i] = (r[i] + ir[i] * g).clamp(-1.0, 1.0);
                }
            }
            if rec && self.shared.in_record[slot].load(Ordering::Relaxed) {
                let tx = &mut self.rec_stem_tx[slot];
                if tx.slots() >= n * 2 {
                    for i in 0..n {
                        let _ = tx.push((il[i] * g).clamp(-1.0, 1.0));
                        let _ = tx.push((ir[i] * g).clamp(-1.0, 1.0));
                    }
                } else {
                    self.shared
                        .rec_dropped
                        .fetch_add(n as u64, Ordering::Relaxed);
                }
            }
        }
        if rec {
            if self.rec_tx.slots() >= n * 2 {
                for i in 0..n {
                    let mut a = l[i];
                    let mut b = r[i];
                    for slot in 0..slots {
                        let (il, ir) = inputs[slot];
                        if il.len() < n || ir.len() < n {
                            continue;
                        }
                        if self.shared.in_record[slot].load(Ordering::Relaxed)
                            && !self.shared.in_monitor[slot].load(Ordering::Relaxed)
                        {
                            let g =
                                f32::from_bits(self.shared.in_gain[slot].load(Ordering::Relaxed));
                            if g.is_finite() && g > 0.0 {
                                a = (a + il[i] * g).clamp(-1.0, 1.0);
                                b = (b + ir[i] * g).clamp(-1.0, 1.0);
                            }
                        }
                    }
                    let _ = self.rec_tx.push(a);
                    let _ = self.rec_tx.push(b);
                }
            } else {
                self.shared
                    .rec_dropped
                    .fetch_add(n as u64, Ordering::Relaxed);
            }
        }
    }

    pub fn stats(&self) -> Arc<Stats> {
        self.engine.stats.clone()
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct GraphPort {
    pub name: String,
    pub client: String,
    pub short: String,
    /// "audio" | "midi" | other type string
    pub kind: String,
    /// "out" | "in"
    pub dir: &'static str,
    pub physical: bool,
    pub connections: Vec<String>,
}

pub trait AudioBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn sample_rate(&self) -> f32;
    fn buffer_size(&self) -> u32;
    fn cpu_load(&self) -> f32;
    fn graph(&self) -> Vec<GraphPort>;
    fn connect(&self, from: &str, to: &str) -> Result<(), String>;
    fn disconnect(&self, from: &str, to: &str) -> Result<(), String>;
    /// MIDI output ports in the graph that are not ours.
    fn midi_sources(&self) -> Vec<String>;
    /// Full name of our input port for slot `k`.
    fn input_port(&self, k: usize) -> Option<String>;
    /// MIDI input ports in the graph that are not ours (router destinations).
    fn midi_sinks(&self) -> Vec<String> {
        vec![]
    }
    fn output_ports(&self) -> [String; 2];
    /// Full name of meter input `k` (0..METER_PORTS), if the backend has meters.
    fn meter_port(&self, _k: usize) -> Option<String> {
        None
    }
    /// Full names of the input strip's ports (left, right), if the backend has them.
    fn input_strip_ports(&self) -> Option<[String; 2]> {
        self.input_slot_ports(0)
    }
    /// Full names of input slot `k` (left, right). Slot 0 is `input_l` / `input_r`.
    fn input_slot_ports(&self, _k: usize) -> Option<[String; 2]> {
        None
    }
}

// ---------------------------------------------------------------- JACK

struct Proc {
    host: RtHost,
    midi: Vec<jack::Port<jack::MidiIn>>,
    out_l: jack::Port<jack::AudioOut>,
    out_r: jack::Port<jack::AudioOut>,
    meters: Vec<jack::Port<jack::AudioIn>>,
    ins_l: [jack::Port<jack::AudioIn>; INPUT_SLOTS],
    ins_r: [jack::Port<jack::AudioIn>; INPUT_SLOTS],
    zero_motion: jack::Port<jack::MidiOut>,
    zero_cc_seen: u32,
    outs: Vec<jack::Port<jack::MidiOut>>,
    eng_l: jack::Port<jack::AudioIn>,
    eng_r: jack::Port<jack::AudioIn>,
}

impl jack::ProcessHandler for Proc {
    fn process(&mut self, _: &jack::Client, ps: &jack::ProcessScope) -> jack::Control {
        // Router outputs: one writer per port for this cycle (no allocation).
        let mut it = self.outs.iter_mut();
        let mut writers: [Option<jack::MidiWriter>; ROUTER_OUTS] =
            std::array::from_fn(|_| it.next().map(|p| p.writer(ps)));
        let mut out = |d: u8, b: &[u8], time: u32| {
            if let Some(Some(w)) = writers.get_mut(d as usize - 1) {
                let _ = w.write(&jack::RawMidi { time, bytes: b });
            }
        };
        self.host.begin_with(&mut out);
        for (k, p) in self.midi.iter().enumerate() {
            for ev in p.iter(ps) {
                self.host.midi(k as u8, ev.bytes, ev.time, &mut out);
            }
        }
        // Live Zero motion as CC 16/17/18 on a patch-panel MIDI output (only when the value
        // changes), and into the router as the `zero-motion` source.
        {
            let gen = self.host.shared.zero_cc_gen.load(Ordering::Relaxed);
            if gen != self.zero_cc_seen {
                self.zero_cc_seen = gen;
                let mut w = self.zero_motion.writer(ps);
                let packed = self.host.shared.zero_cc.load(Ordering::Relaxed);
                let (p, r, t) = (
                    (packed & 0xff) as u8,
                    ((packed >> 8) & 0xff) as u8,
                    ((packed >> 16) & 0xff) as u8,
                );
                for m in [[0xB0, 16, p], [0xB0, 17, r], [0xB0, 18, t]] {
                    let _ = w.write(&jack::RawMidi { time: 0, bytes: &m });
                    self.host.motion(&m, &mut out);
                }
            }
        }
        let l = self.out_l.as_mut_slice(ps);
        let r = self.out_r.as_mut_slice(ps);
        let inputs = [
            (self.ins_l[0].as_slice(ps), self.ins_r[0].as_slice(ps)),
            (self.ins_l[1].as_slice(ps), self.ins_r[1].as_slice(ps)),
            (self.ins_l[2].as_slice(ps), self.ins_r[2].as_slice(ps)),
            (self.ins_l[3].as_slice(ps), self.ins_r[3].as_slice(ps)),
            (self.ins_l[4].as_slice(ps), self.ins_r[4].as_slice(ps)),
            (self.ins_l[5].as_slice(ps), self.ins_r[5].as_slice(ps)),
            (self.ins_l[6].as_slice(ps), self.ins_r[6].as_slice(ps)),
            (self.ins_l[7].as_slice(ps), self.ins_r[7].as_slice(ps)),
        ];
        let (el, er) = (self.eng_l.as_slice(ps), self.eng_r.as_slice(ps));
        self.host.render_ext(l, r, &inputs, Some((el, er)));
        // Meters: peak per block, max-held until tbased reads it. No allocation, no locks.
        for (k, p) in self.meters.iter().enumerate() {
            let pk = p.as_slice(ps).iter().fold(0.0f32, |a, &x| a.max(x.abs()));
            if pk > 0.0 {
                self.host.shared.meters[k].fetch_max(pk.to_bits(), Ordering::Relaxed);
            }
        }
        jack::Control::Continue
    }
}

struct Notes {
    shared: Arc<RtShared>,
}

impl jack::NotificationHandler for Notes {
    fn xrun(&mut self, _: &jack::Client) -> jack::Control {
        self.shared.xruns.fetch_add(1, Ordering::Relaxed);
        jack::Control::Continue
    }
}

pub struct JackBackend {
    client: Mutex<Option<jack::AsyncClient<Notes, Proc>>>,
    sr: f32,
    bufsize: u32,
}

impl JackBackend {
    /// Opens the client (never starts a JACK server) and builds the engine at the graph rate.
    pub fn start(
        shared: Arc<RtShared>,
        audio_cpu: usize,
    ) -> Result<(JackBackend, RtLinks, Arc<Stats>), String> {
        let (client, _st) = jack::Client::new(CLIENT_NAME, jack::ClientOptions::NO_START_SERVER)
            .map_err(|e| format!("JACK/PipeWire client: {e:?}"))?;
        let sr = client.sample_rate() as f32;
        let bufsize = client.buffer_size();
        let mut midi = Vec::new();
        for n in MIDI_PORTS {
            midi.push(
                client
                    .register_port(n, jack::MidiIn::default())
                    .map_err(|e| format!("{n}: {e:?}"))?,
            );
        }
        let out_l = client
            .register_port("out_l", jack::AudioOut::default())
            .map_err(|e| format!("{e:?}"))?;
        let out_r = client
            .register_port("out_r", jack::AudioOut::default())
            .map_err(|e| format!("{e:?}"))?;
        let mut meters = Vec::new();
        for k in 0..METER_PORTS {
            meters.push(
                client
                    .register_port(
                        &format!("{METER_PREFIX}{}", k + 1),
                        jack::AudioIn::default(),
                    )
                    .map_err(|e| format!("meter: {e:?}"))?,
            );
        }
        let mut ins_l_v = Vec::with_capacity(INPUT_SLOTS);
        let mut ins_r_v = Vec::with_capacity(INPUT_SLOTS);
        for k in 0..INPUT_SLOTS {
            let [ln, rn] = slot_port_names(k).expect("slot");
            ins_l_v.push(
                client
                    .register_port(ln, jack::AudioIn::default())
                    .map_err(|e| format!("{ln}: {e:?}"))?,
            );
            ins_r_v.push(
                client
                    .register_port(rn, jack::AudioIn::default())
                    .map_err(|e| format!("{rn}: {e:?}"))?,
            );
        }
        let ins_l: [jack::Port<jack::AudioIn>; INPUT_SLOTS] = ins_l_v.try_into().ok().unwrap();
        let ins_r: [jack::Port<jack::AudioIn>; INPUT_SLOTS] = ins_r_v.try_into().ok().unwrap();
        let zero_motion = client
            .register_port(ZERO_MOTION_PORT, jack::MidiOut::default())
            .map_err(|e| format!("{e:?}"))?;
        let mut outs = Vec::new();
        for k in 0..ROUTER_OUTS {
            outs.push(
                client
                    .register_port(
                        &format!("{ROUTER_OUT_PREFIX}{}", k + 1),
                        jack::MidiOut::default(),
                    )
                    .map_err(|e| format!("{e:?}"))?,
            );
        }
        let eng_l = client
            .register_port(ENGINE_PORTS[0], jack::AudioIn::default())
            .map_err(|e| format!("{e:?}"))?;
        let eng_r = client
            .register_port(ENGINE_PORTS[1], jack::AudioIn::default())
            .map_err(|e| format!("{e:?}"))?;
        let engine = Engine::new(sr);
        let (host, links) = rt_pair(engine, shared.clone(), audio_cpu, sr);
        let stats = host.stats();
        let active = client
            .activate_async(
                Notes { shared },
                Proc {
                    host,
                    midi,
                    out_l,
                    out_r,
                    meters,
                    ins_l,
                    ins_r,
                    zero_motion,
                    zero_cc_seen: 0,
                    outs,
                    eng_l,
                    eng_r,
                },
            )
            .map_err(|e| format!("activate: {e:?}"))?;
        Ok((
            JackBackend {
                client: Mutex::new(Some(active)),
                sr,
                bufsize,
            },
            links,
            stats,
        ))
    }

    fn with<T>(&self, f: impl FnOnce(&jack::Client) -> T) -> Option<T> {
        let g = self.client.lock().unwrap();
        g.as_ref().map(|a| f(a.as_client()))
    }

    /// Deactivates and closes the client (removes our node and its links).
    pub fn close(&self) {
        if let Some(a) = self.client.lock().unwrap().take() {
            let _ = a.deactivate();
        }
    }
}

fn kind_of(t: &str) -> String {
    if t.contains("audio") {
        "audio".into()
    } else if t.contains("midi") {
        "midi".into()
    } else {
        t.to_string()
    }
}

impl AudioBackend for JackBackend {
    fn name(&self) -> &'static str {
        "jack (pipewire-jack)"
    }
    fn sample_rate(&self) -> f32 {
        self.sr
    }
    fn buffer_size(&self) -> u32 {
        self.with(|c| c.buffer_size()).unwrap_or(self.bufsize)
    }
    fn cpu_load(&self) -> f32 {
        self.with(|c| c.cpu_load()).unwrap_or(0.0)
    }
    fn graph(&self) -> Vec<GraphPort> {
        self.with(|c| {
            let mut out = vec![];
            for name in c.ports(None, None, jack::PortFlags::empty()) {
                if is_meter_port(&name) {
                    continue;
                }
                if let Some(p) = c.port_by_name(&name) {
                    let fl = p.flags();
                    let (client, short) = name
                        .split_once(':')
                        .map(|(a, b)| (a.to_string(), b.to_string()))
                        .unwrap_or((String::new(), name.clone()));
                    out.push(GraphPort {
                        kind: kind_of(&p.port_type().unwrap_or_default()),
                        dir: if fl.contains(jack::PortFlags::IS_OUTPUT) {
                            "out"
                        } else {
                            "in"
                        },
                        physical: fl.contains(jack::PortFlags::IS_PHYSICAL),
                        connections: if fl.contains(jack::PortFlags::IS_OUTPUT) {
                            p.get_connections()
                                .into_iter()
                                .filter(|c| !is_meter_port(c))
                                .collect()
                        } else {
                            vec![]
                        },
                        name,
                        client,
                        short,
                    });
                }
            }
            out
        })
        .unwrap_or_default()
    }
    fn meter_port(&self, k: usize) -> Option<String> {
        (k < METER_PORTS).then(|| format!("{CLIENT_NAME}:{METER_PREFIX}{}", k + 1))
    }
    fn input_slot_ports(&self, k: usize) -> Option<[String; 2]> {
        slot_port_names(k)
            .map(|[a, b]| [format!("{CLIENT_NAME}:{a}"), format!("{CLIENT_NAME}:{b}")])
    }
    fn connect(&self, from: &str, to: &str) -> Result<(), String> {
        self.with(|c| {
            c.connect_ports_by_name(from, to)
                .map_err(|e| format!("{e:?}"))
        })
        .unwrap_or(Err("client closed".into()))
    }
    fn disconnect(&self, from: &str, to: &str) -> Result<(), String> {
        self.with(|c| {
            c.disconnect_ports_by_name(from, to)
                .map_err(|e| format!("{e:?}"))
        })
        .unwrap_or(Err("client closed".into()))
    }
    fn midi_sources(&self) -> Vec<String> {
        self.with(|c| {
            c.ports(None, Some("midi"), jack::PortFlags::IS_OUTPUT)
                .into_iter()
                .filter(|n| !n.starts_with(&format!("{CLIENT_NAME}:")))
                .collect()
        })
        .unwrap_or_default()
    }
    fn input_port(&self, k: usize) -> Option<String> {
        MIDI_PORTS.get(k).map(|n| format!("{CLIENT_NAME}:{n}"))
    }
    fn midi_sinks(&self) -> Vec<String> {
        self.with(|c| {
            c.ports(None, Some("midi"), jack::PortFlags::IS_INPUT)
                .into_iter()
                .filter(|n| !n.starts_with(&format!("{CLIENT_NAME}:")))
                .collect()
        })
        .unwrap_or_default()
    }
    fn output_ports(&self) -> [String; 2] {
        [
            format!("{CLIENT_NAME}:out_l"),
            format!("{CLIENT_NAME}:out_r"),
        ]
    }
}

// ---------------------------------------------------------------- Null

pub struct NullBackend {
    sr: f32,
    stop: Arc<AtomicBool>,
    /// Development only: a recorded graph (`TBASE_DEMO_GRAPH=file.json`, the body of
    /// GET /graph from a real unit) that connect/disconnect edit in memory.
    demo: Option<Mutex<Vec<GraphPort>>>,
}

#[derive(serde::Deserialize)]
struct DemoPort {
    name: String,
    kind: String,
    dir: String,
    #[serde(default)]
    physical: bool,
    #[serde(default)]
    connections: Vec<String>,
}

fn load_demo_graph() -> Option<Vec<GraphPort>> {
    let path = tbase_core::legacy::env_os("TBASE_DEMO_GRAPH")?;
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let ports: Vec<DemoPort> = serde_json::from_value(v.get("ports")?.clone()).ok()?;
    Some(
        ports
            .into_iter()
            .map(|p| {
                let name = canon_port(&p.name);
                let (client, short) = name
                    .split_once(':')
                    .map(|(a, b)| (a.to_string(), b.to_string()))
                    .unwrap_or_default();
                GraphPort {
                    name,
                    client,
                    short,
                    kind: p.kind,
                    dir: if p.dir == "out" { "out" } else { "in" },
                    physical: p.physical,
                    connections: p.connections.iter().map(|c| canon_port(c)).collect(),
                }
            })
            .collect(),
    )
}

impl NullBackend {
    pub fn start(shared: Arc<RtShared>, sr: f32) -> (NullBackend, RtLinks, Arc<Stats>) {
        let engine = Engine::new(sr);
        let (mut host, links) = rt_pair(engine, shared, usize::MAX, sr);
        host.pinned = true; // never pin in the null backend
        let stats = host.stats();
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        std::thread::Builder::new()
            .name("null-audio".into())
            .spawn(move || {
                let n = 256usize;
                let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
                let period = std::time::Duration::from_secs_f64(n as f64 / sr as f64);
                let mut next = std::time::Instant::now();
                while !st.load(Ordering::Relaxed) {
                    host.begin();
                    host.render(&mut l, &mut r, None);
                    next += period;
                    let now = std::time::Instant::now();
                    if next > now {
                        std::thread::sleep(next - now);
                    } else {
                        next = now;
                    }
                }
            })
            .expect("spawn null audio");
        (
            NullBackend {
                sr,
                stop,
                demo: load_demo_graph().map(Mutex::new),
            },
            links,
            stats,
        )
    }
}

impl Drop for NullBackend {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl AudioBackend for NullBackend {
    fn name(&self) -> &'static str {
        "null (no audio device)"
    }
    fn sample_rate(&self) -> f32 {
        self.sr
    }
    fn buffer_size(&self) -> u32 {
        256
    }
    fn cpu_load(&self) -> f32 {
        0.0
    }
    fn graph(&self) -> Vec<GraphPort> {
        if let Some(d) = &self.demo {
            return d.lock().unwrap().clone();
        }
        let mut v: Vec<GraphPort> = MIDI_PORTS
            .iter()
            .map(|n| GraphPort {
                name: format!("{CLIENT_NAME}:{n}"),
                client: CLIENT_NAME.into(),
                short: n.to_string(),
                kind: "midi".into(),
                dir: "in",
                physical: false,
                connections: vec![],
            })
            .collect();
        for n in ["out_l", "out_r"] {
            v.push(GraphPort {
                name: format!("{CLIENT_NAME}:{n}"),
                client: CLIENT_NAME.into(),
                short: n.into(),
                kind: "audio".into(),
                dir: "out",
                physical: false,
                connections: vec![],
            });
        }
        v.push(GraphPort {
            name: format!("{CLIENT_NAME}:{ZERO_MOTION_PORT}"),
            client: CLIENT_NAME.into(),
            short: ZERO_MOTION_PORT.into(),
            kind: "midi".into(),
            dir: "out",
            physical: false,
            connections: vec![],
        });
        v
    }
    fn connect(&self, from: &str, to: &str) -> Result<(), String> {
        let d = self
            .demo
            .as_ref()
            .ok_or("no audio graph in the null backend")?;
        let mut g = d.lock().unwrap();
        let kind_in = g
            .iter()
            .find(|p| p.name == to && p.dir == "in")
            .map(|p| p.kind.clone())
            .ok_or("no such input")?;
        let src = g
            .iter_mut()
            .find(|p| p.name == from && p.dir == "out")
            .ok_or("no such output")?;
        if src.kind != kind_in {
            return Err("port types differ".into());
        }
        if src.connections.iter().any(|c| c == to) {
            return Err("Exists".into());
        }
        src.connections.push(to.to_string());
        Ok(())
    }
    fn disconnect(&self, from: &str, to: &str) -> Result<(), String> {
        let d = self
            .demo
            .as_ref()
            .ok_or("no audio graph in the null backend")?;
        let mut g = d.lock().unwrap();
        let src = g
            .iter_mut()
            .find(|p| p.name == from)
            .ok_or("no such output")?;
        src.connections.retain(|c| c != to);
        Ok(())
    }
    fn midi_sources(&self) -> Vec<String> {
        vec![]
    }
    fn input_port(&self, k: usize) -> Option<String> {
        MIDI_PORTS.get(k).map(|n| format!("{CLIENT_NAME}:{n}"))
    }
    fn input_slot_ports(&self, k: usize) -> Option<[String; 2]> {
        slot_port_names(k)
            .map(|[a, b]| [format!("{CLIENT_NAME}:{a}"), format!("{CLIENT_NAME}:{b}")])
    }
    fn output_ports(&self) -> [String; 2] {
        [
            format!("{CLIENT_NAME}:out_l"),
            format!("{CLIENT_NAME}:out_r"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_synth_port_names_map_to_the_new_node() {
        assert_eq!(canon_port("tbase-synth:out_l"), "Trillium Synth:out_l");
        assert_eq!(canon_port("tbase-synth:midi_in"), "Trillium Synth:midi_in");
        assert_eq!(
            canon_port("Built-in Audio Stereo:playback_FL"),
            "Built-in Audio Stereo:playback_FL"
        );
        assert_eq!(canon_port("tbase-synthesizer:x"), "tbase-synthesizer:x");
        assert!(is_meter_port("Trillium Synth:meter_3"));
        assert!(!is_meter_port("Trillium Synth:midi_in"));
    }

    fn host(shared: &Arc<RtShared>) -> RtHost {
        let mut h = rt_pair(Engine::new(48_000.0), shared.clone(), usize::MAX, 48_000.0).0;
        h.pinned = true; // as in the null backend: never pin a test thread
        h
    }

    #[test]
    fn armed_input_is_metered_but_never_reaches_the_dac_with_monitor_off() {
        let n = 128;
        let (inl, inr) = (vec![0.5f32; n], vec![-0.25f32; n]);
        let quiet = Arc::new(RtShared::default());
        let mut h0 = host(&quiet);
        let (mut l0, mut r0) = (vec![0f32; n], vec![0f32; n]);
        h0.render_ext(&mut l0, &mut r0, &[], None);

        let shared = Arc::new(RtShared::default());
        shared.in_gain[0].store(1.0f32.to_bits(), Ordering::Relaxed);
        shared.in_record[0].store(true, Ordering::Relaxed);
        let mut h = host(&shared);
        let (mut l, mut r) = (vec![0f32; n], vec![0f32; n]);
        h.render_ext(&mut l, &mut r, &[(&inl, &inr)], None);
        // Linked for the pre-record meter: the output is exactly the synth alone.
        assert_eq!(l, l0);
        assert_eq!(r, r0);
        assert_eq!(shared.take_input_peaks()[0], [0.5, 0.25]);

        // Monitor on (asked for and confirmed by a person) is the only path to the DAC.
        let mon = Arc::new(RtShared::default());
        mon.in_gain[0].store(1.0f32.to_bits(), Ordering::Relaxed);
        mon.in_monitor[0].store(true, Ordering::Relaxed);
        let mut hm = host(&mon);
        let (mut lm, mut rm) = (vec![0f32; n], vec![0f32; n]);
        hm.render_ext(&mut lm, &mut rm, &[(&inl, &inr)], None);
        assert_ne!(lm, l0);
        assert_ne!(rm, r0);
    }
}
