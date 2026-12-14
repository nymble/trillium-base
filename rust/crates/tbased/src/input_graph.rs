// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Group PipeWire/JACK audio outputs into named input sources for the patch panel.

use tbase_core::input::{classify, FormatHint, SourceInfo};

use crate::audio::GraphPort;
use crate::brand::SYNTH_NAME;

/// One live capture, engine tap or receiver, grouped by JACK client.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveSource {
    pub client: String,
    pub ports: Vec<String>,
    pub info: SourceInfo,
}

/// Audio output ports that can be an input to the Base, grouped by client.
pub fn group_sources(ports: &[GraphPort]) -> Vec<LiveSource> {
    let mut order: Vec<String> = Vec::new();
    let mut map: Vec<(String, Vec<String>)> = Vec::new();
    for p in ports {
        if p.kind != "audio" || p.dir != "out" {
            continue;
        }
        if p.client == SYNTH_NAME {
            continue;
        }
        if p.short.starts_with("monitor_") {
            continue;
        }
        if let Some((_, v)) = map.iter_mut().find(|(c, _)| c == &p.client) {
            if !v.contains(&p.name) {
                v.push(p.name.clone());
            }
        } else {
            order.push(p.client.clone());
            map.push((p.client.clone(), vec![p.name.clone()]));
        }
    }
    map.into_iter()
        .map(|(client, ports)| {
            let refs: Vec<&str> = ports.iter().map(|s| s.as_str()).collect();
            let info = classify(&client, &refs, None);
            LiveSource {
                client,
                ports,
                info,
            }
        })
        .collect()
}

/// Attach a sample-format hint from pactl when the source name or description matches the client.
pub fn with_formats(
    mut srcs: Vec<LiveSource>,
    formats: &[(String, String, FormatHint)],
) -> Vec<LiveSource> {
    for s in &mut srcs {
        if let Some(fmt) = hint_for(&s.client, &s.ports, formats) {
            s.info = classify(
                &s.client,
                &s.ports.iter().map(|x| x.as_str()).collect::<Vec<_>>(),
                Some(fmt),
            );
        }
    }
    srcs
}

fn hint_for(
    client: &str,
    ports: &[String],
    formats: &[(String, String, FormatHint)],
) -> Option<FormatHint> {
    let blob = format!("{client} {}", ports.join(" ")).to_ascii_lowercase();
    let mut best: Option<(usize, FormatHint)> = None;
    for (name, desc, fmt) in formats {
        let n = name.to_ascii_lowercase();
        let d = desc.to_ascii_lowercase();
        let c = client.to_ascii_lowercase();
        let score = if !d.is_empty() && (c == d || d.starts_with(&c) || c.starts_with(&d)) {
            30
        } else if !n.is_empty() && (c == n || n.contains(&c) || c.contains(&n)) {
            20
        } else if !d.is_empty() && (blob.contains(&d) || d.contains(&c)) {
            10
        } else {
            0
        };
        if score > 0 && best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, *fmt));
        }
    }
    best.map(|(_, f)| f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(name: &str, dir: &'static str) -> GraphPort {
        let (client, short) = name.split_once(':').unwrap();
        GraphPort {
            name: name.into(),
            client: client.into(),
            short: short.into(),
            kind: "audio".into(),
            dir,
            physical: true,
            connections: vec![],
        }
    }

    #[test]
    fn groups_captures_and_skips_monitors_and_the_synth() {
        let ports = vec![
            port("Yeti Nano Analog Stereo:capture_FL", "out"),
            port("Yeti Nano Analog Stereo:capture_FR", "out"),
            port("Yeti Nano Analog Stereo:monitor_FL", "out"),
            port("USB Composite Device Mono:capture_MONO", "out"),
            port("AirPlay (pilab)/airplay-receiver:output_FL", "out"),
            port("AirPlay (pilab)/airplay-receiver:output_FR", "out"),
            port("fluidsynth-midi:left", "out"),
            port("Trillium Synth:out_l", "out"),
            port("Trillium Synth:input_l", "in"),
        ];
        let g = group_sources(&ports);
        let labels: Vec<_> = g.iter().map(|s| s.info.label.as_str()).collect();
        assert!(labels.contains(&"Yeti Nano"));
        assert!(labels.contains(&"USB capture (Nordic, 8 kHz mono)"));
        assert!(labels.contains(&"AirPlay receiver (pilab)"));
        assert!(labels.contains(&"FluidSynth"));
        assert!(!g.iter().any(|s| s.client == "Trillium Synth"));
        let yeti = g.iter().find(|s| s.info.id == "yeti-nano").unwrap();
        assert_eq!(yeti.ports.len(), 2);
    }

    #[test]
    fn attaches_pactl_format() {
        let ports = vec![port("Yeti Nano Analog Stereo:capture_FL", "out")];
        let g = with_formats(
            group_sources(&ports),
            &[(
                "alsa_input.usb-Blue.analog-stereo".into(),
                "Yeti Nano Analog Stereo".into(),
                FormatHint {
                    rate: 48000,
                    channels: 2,
                    bits: 24,
                },
            )],
        );
        assert_eq!(g[0].info.detail, "24-bit stereo 48 kHz");
    }
}
