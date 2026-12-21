// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Finding pods under a pods root (`Media/Pods`): `<pod>/pod.yaml` for pods on
//! this copy, and `_meta/<pod_id>/pod.yaml` for display data of pods whose only
//! copies are cold. A missing root is an empty result, not an error. Scanners skip
//! names starting with `_` or `@`; `_meta` is read by name.

use std::path::{Path, PathBuf};

use super::pod::{Pod, PodError};

#[derive(Clone, Debug)]
pub struct FoundPod {
    pub pod: Pod,
    /// Folder the pod was read from.
    pub dir: PathBuf,
    /// Read from `_meta/<pod_id>/`: the pod's copies are cold.
    pub cold_only: bool,
}

#[derive(Clone, Debug)]
pub struct PodProblem {
    pub path: PathBuf,
    pub error: String,
}

#[derive(Clone, Debug, Default)]
pub struct PodScan {
    pub pods: Vec<FoundPod>,
    pub problems: Vec<PodProblem>,
    /// The pods root exists and could be listed.
    pub root_present: bool,
}

fn skipped(name: &str) -> bool {
    name.starts_with('_') || name.starts_with('@') || name.starts_with('.')
}

fn read_pod(dir: &Path, cold_only: bool, out: &mut PodScan) {
    let p = dir.join("pod.yaml");
    if !p.is_file() {
        return;
    }
    match std::fs::read_to_string(&p) {
        Ok(text) => match Pod::parse(&text) {
            Ok(pod) => out.pods.push(FoundPod {
                pod,
                dir: dir.to_path_buf(),
                cold_only,
            }),
            Err(e) => out.problems.push(PodProblem {
                path: p,
                error: match e {
                    PodError::Yaml(_)
                    | PodError::UnsupportedSchema(_)
                    | PodError::MissingField(_) => e.to_string(),
                },
            }),
        },
        Err(e) => out.problems.push(PodProblem {
            path: p,
            error: e.to_string(),
        }),
    }
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Reads every pod under `root`. A pod present both as a folder and under
/// `_meta/<pod_id>/` is reported once, from the folder.
pub fn scan_pods(root: &Path) -> PodScan {
    let mut out = PodScan::default();
    if !root.is_dir() {
        return out;
    }
    out.root_present = true;
    for d in subdirs(root) {
        let name = d.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if skipped(name) {
            continue;
        }
        read_pod(&d, false, &mut out);
    }
    let meta = root.join("_meta");
    if meta.is_dir() {
        for d in subdirs(&meta) {
            read_pod(&d, true, &mut out);
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    out.pods.retain(|f| seen.insert(f.pod.pod_id.clone()));
    out
}
