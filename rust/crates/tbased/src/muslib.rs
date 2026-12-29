// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Console library management: add (with a one-shot password over the
//! authenticated session), test connection, edit, disconnect, remove,
//! rescan, compare, and file jobs. Passwords are written only by the
//! privileged helper and are never logged or returned.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path as AxPath, Query};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use tbase_music::{cache, compare, discover, librarian, outbox, smb, Index, SourceCfg, Sources};

use super::{blk, cache_dir, outbox_dir, start_scan, Music, R};

pub fn slug_id(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    while out.contains("--") {
        out = out.replace("--", "-");
    }
    let out: String = out.trim_matches('-').chars().take(40).collect();
    if smb::valid_source_id(&out) {
        out
    } else {
        "lib".into()
    }
}

pub fn unique_id(srcs: &Sources, preferred: &str) -> String {
    let base = if !preferred.is_empty() && smb::valid_source_id(preferred) {
        preferred.to_string()
    } else {
        "lib".into()
    };
    if srcs.get(&base).is_none() {
        return base;
    }
    for i in 2..99 {
        let c = format!("{base}-{i}");
        if srcs.get(&c).is_none() {
            return c;
        }
    }
    format!("{base}-{}", tbase_music::now_unix())
}

pub fn write_sources(m: &Music, srcs: &Sources) -> Result<(), String> {
    crate::paths::write_atomic(&m.sources_path, srcs.to_toml().as_bytes())
        .map_err(|e| e.to_string())
}

/// After a scan, copy friendly names / library.yaml id and role back into sources.toml
/// when the configured name is empty or still equals the source id.
pub fn sync_sources_from_index(m: &Music) -> Result<(), String> {
    let ix = Index::open(&m.db_path)?;
    let mut st = ix
        .db
        .prepare(
            "SELECT id, COALESCE(name,''), COALESCE(library_id,''), COALESCE(role,'') FROM source",
        )
        .map_err(|e| e.to_string())?;
    let rows: Vec<(String, String, String, String)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    let mut srcs = m.sources()?;
    let mut dirty = false;
    for c in &mut srcs.source {
        let Some((_, name, lid, role)) = rows.iter().find(|r| r.0 == c.id) else {
            continue;
        };
        if (c.name.is_empty() || c.name == c.id) && !name.is_empty() && name != &c.id {
            c.name = name.clone();
            dirty = true;
        }
        if c.library_id.is_empty() && !lid.is_empty() {
            c.library_id = lid.clone();
            dirty = true;
        }
        if c.role.is_empty() && !role.is_empty() {
            c.role = role.clone();
            dirty = true;
        }
    }
    if dirty {
        write_sources(m, &srcs)?;
    }
    Ok(())
}

/// Remount enabled SMB sources that have credentials but are not mounted.
/// Used by the music-watch loop so a NAS outage is followed by an automatic reconnect.
pub fn auto_reconnect(m: &Music) {
    let Ok(srcs) = m.sources() else { return };
    for c in &srcs.source {
        if c.kind != "smb" || !c.enabled {
            continue;
        }
        if c.host.is_empty() || c.share.is_empty() {
            continue;
        }
        if !smb::credentials_exist(&c.id) {
            continue;
        }
        if smb::is_mounted(&c.abs_path()) {
            continue;
        }
        let _ = smb::try_mount_ex(&c.id, &c.host, &c.share, &c.subpath);
    }
}

fn fmt_scan(ts: i64) -> Value {
    if ts <= 0 {
        return Value::Null;
    }
    json!(ts)
}

fn free_space(path: &Path) -> (Value, Value) {
    match cache::disk_space(path) {
        Ok((avail, total)) => (json!(avail), json!(total)),
        Err(_) => (Value::Null, Value::Null),
    }
}

pub fn libraries_payload(m: &Music) -> Result<Value, String> {
    let s = m.sources()?;
    let ix = m.ix.lock().unwrap();
    let st = ix.sources_state()?;
    let mut libraries = vec![];
    for c in &s.source {
        if !matches!(c.kind.as_str(), "library" | "smb" | "folder" | "usb") {
            continue;
        }
        let state = st
            .iter()
            .find(|x| x["id"] == c.id.as_str())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let db_name = state["name"].as_str().unwrap_or("");
        // sources_state has no name; fall back to toml / yaml title later
        let lib_id = if !c.library_id.is_empty() {
            c.library_id.clone()
        } else {
            state["library_id"].as_str().unwrap_or("").to_string()
        };
        let role = if !c.role.is_empty() {
            c.role.clone()
        } else {
            state["role"].as_str().unwrap_or("").to_string()
        };
        let mut cfg = c.clone();
        if cfg.library_id.is_empty() {
            cfg.library_id = lib_id.clone();
        }
        if cfg.role.is_empty() {
            cfg.role = role.clone();
        }
        let yaml_title = {
            let p = cfg.abs_path().join("library.yaml");
            librarian::load_library_yaml(&p)
                .map(|l| l.title)
                .unwrap_or_default()
        };
        let display = cfg.display_name(db_name, &yaml_title);
        let st_raw = state["state"].as_str().unwrap_or("");
        let present = cfg.abs_path().exists();
        let mounted = cfg.kind == "smb" && smb::is_mounted(&cfg.abs_path());
        let online = present && (cfg.kind != "smb" || mounted);
        let state_label = if !cfg.enabled {
            "Disconnected".into()
        } else if online && (st_raw == "ok" || st_raw.is_empty()) {
            "Online".into()
        } else {
            SourceCfg::state_label(st_raw, present, cfg.optional)
        };
        let albums = ix.album_count_for_source(&c.id).unwrap_or(0);
        let tracks = ix.track_count_for_source(&c.id).unwrap_or(0);
        let (free_bytes, total_bytes) = if present {
            free_space(&cfg.abs_path())
        } else {
            (Value::Null, Value::Null)
        };
        let last_scan = state["last_scan"].as_i64().unwrap_or(0);
        let description = if !yaml_title.is_empty() && yaml_title != display {
            format!("{yaml_title} · {}", cfg.description(albums))
        } else {
            cfg.description(albums)
        };
        libraries.push(json!({
            "id": c.id,
            "kind": c.kind,
            "kind_label": cfg.kind_label(),
            "collection": c.collection,
            "enabled": c.enabled,
            "name": c.name,
            "display_name": display,
            "description": description,
            "path": cfg.abs_path().display().to_string(),
            "library_id": lib_id,
            "role": role,
            "role_label": cfg.role_label(),
            "host": c.host,
            "share": c.share,
            "subpath": c.subpath,
            "address_hint": c.address_hint,
            "format": c.format,
            "state": if !c.enabled { json!("disabled") } else { state["state"].clone() },
            "state_label": state_label,
            "online": online && c.enabled,
            "mounted": mounted,
            "enabled": c.enabled,
            "read_only": c.read_only,
            "files": state["files"],
            "albums": albums,
            "tracks": tracks,
            "error": state["error"],
            "present": present,
            "last_scan": fmt_scan(last_scan),
            "free_bytes": free_bytes,
            "total_bytes": total_bytes,
            "credentials": if c.kind == "smb" { json!(smb::credentials_exist(&c.id)) } else { Value::Null },
            "helper": smb::helper_available(),
        }));
    }
    let hints = discover::HintCache::load(&super::discovered_path(m));
    let cache_st = cache::status(&ix, &cache_dir(), &cache_dir())?;
    let bundles = outbox::list_bundles(&outbox_dir()).unwrap_or_default();
    drop(ix);
    Ok(json!({
        "libraries": libraries,
        "discovered": hints.found,
        "usb": discover::usb_mounts(),
        "cache": cache_st,
        "outbox": bundles,
        "outbox_dir": outbox_dir().display().to_string(),
        "credentials_dir": smb::CREDENTIALS_DIR,
        "mount_root": smb::MNT_ROOT,
        "helper": smb::helper_available(),
        "jobs": jobs_list(),
    }))
}

#[derive(Deserialize, Default)]
pub struct LibraryForm {
    pub kind: Option<String>,
    pub path: Option<String>,
    pub host: Option<String>,
    pub share: Option<String>,
    pub subpath: Option<String>,
    pub id: Option<String>,
    pub name: Option<String>,
    pub format: Option<String>,
    pub username: Option<String>,
    /// One-shot. Written by the helper; never stored in sources.toml or returned.
    pub password: Option<String>,
    pub enabled: Option<bool>,
    pub read_only: Option<bool>,
}

fn creds_stdin(user: &str, pass: &str) -> String {
    format!("{user}\n{pass}\n")
}

fn test_folder(path: &str) -> Result<Value, String> {
    let p = PathBuf::from(path);
    if !p.is_dir() {
        return Err("other:Folder not found or not readable.".into());
    }
    let rd = std::fs::read_dir(&p).map_err(|_| "other:Folder not found or not readable.")?;
    let mut sample = vec![];
    let mut entries = 0u64;
    for e in rd.flatten() {
        entries += 1;
        if sample.len() < 8 {
            sample.push(e.file_name().to_string_lossy().into_owned());
        }
    }
    let yaml = p.join("library.yaml");
    let (has, lib_id, title) = if yaml.is_file() {
        match librarian::load_library_yaml(&yaml) {
            Ok(l) => (true, l.id, l.title),
            Err(_) => (true, String::new(), String::new()),
        }
    } else {
        (false, String::new(), String::new())
    };
    Ok(json!({
        "ok": true,
        "class": "ok",
        "entries": entries,
        "has_library_yaml": has,
        "library_id": lib_id,
        "title": title,
        "path": p.display().to_string(),
        "sample": sample,
    }))
}

pub async fn libraries_get() -> R {
    blk(|m| libraries_payload(m)).await
}

pub async fn libraries_add(Json(b): Json<LibraryForm>) -> R {
    blk(move |m| add_library(m, b)).await
}

fn add_library(m: &Arc<Music>, mut b: LibraryForm) -> Result<Value, String> {
    let kind = b.kind.clone().unwrap_or_else(|| "library".into());
    if !matches!(kind.as_str(), "library" | "folder" | "smb" | "usb") {
        return Err("kind must be library, folder, smb or usb".into());
    }
    let host = b.host.clone().unwrap_or_default();
    let share = b.share.clone().unwrap_or_default();
    let subpath = b.subpath.clone().unwrap_or_default();
    let path_in = b.path.clone().unwrap_or_default();
    let name_in = b.name.clone().unwrap_or_default();
    if kind == "smb" {
        if !smb::valid_host(&host) {
            return Err(
                "host:Host unreachable. Check that the server is on and visible on the network."
                    .into(),
            );
        }
        if !smb::valid_share(&share) {
            return Err(
                "share:Share not found. Check the share name and path on the server.".into(),
            );
        }
        if !smb::valid_subpath(&subpath) {
            return Err(
                "share:Share not found. Check the share name and path on the server.".into(),
            );
        }
    } else if path_in.is_empty() {
        return Err("A path is needed".into());
    }
    let mut srcs = m.sources()?;
    let preferred = if let Some(id) = b.id.clone().filter(|s| !s.is_empty()) {
        if !smb::valid_source_id(&id) {
            return Err("invalid source id".into());
        }
        id
    } else if !name_in.is_empty() {
        slug_id(&name_in)
    } else if kind == "smb" {
        slug_id(&share)
    } else if let Ok(lib) =
        librarian::load_library_yaml(&PathBuf::from(&path_in).join("library.yaml"))
    {
        if !lib.title.is_empty() {
            slug_id(&lib.title)
        } else if !lib.id.is_empty() {
            slug_id(&lib.id)
        } else {
            "lib".into()
        }
    } else {
        "lib".into()
    };
    let id = unique_id(&srcs, &preferred);

    // Friendly name: user name, else library.yaml title, else share — never a bare id when we have better.
    let yaml_title = if kind != "smb" {
        librarian::load_library_yaml(&PathBuf::from(&path_in).join("library.yaml"))
            .map(|l| l.title)
            .unwrap_or_default()
    } else {
        String::new()
    };
    let name = if !name_in.is_empty() {
        name_in
    } else if !yaml_title.is_empty() {
        yaml_title
    } else if kind == "smb" && !share.is_empty() {
        share.clone()
    } else {
        String::new()
    };

    let path = if kind == "smb" {
        smb::mount_point(&id).display().to_string()
    } else {
        path_in
    };

    let password = b.password.take().unwrap_or_default();
    let username = b.username.take().unwrap_or_default();

    if kind == "smb" {
        if password.is_empty() || username.is_empty() {
            // Allow add without password only if credentials already exist (retry).
            if !smb::credentials_exist(&id) {
                return Err("auth:Authentication failed. Check the username and password.".into());
            }
        } else {
            if !smb::helper_available() {
                return Err("other:The library helper is not installed on this unit. Re-run the console install.".into());
            }
            smb::run_helper(
                &["write-cred", &id],
                Some(&creds_stdin(&username, &password)),
            )?;
        }
    }
    // Password has been handed to the helper (or was empty). Drop our copy.
    drop(password);
    drop(username);

    let cfg = SourceCfg {
        id: id.clone(),
        kind: kind.clone(),
        path,
        collection: "music".into(),
        name,
        read_only: b.read_only.unwrap_or(true),
        enabled: true,
        optional: true,
        format: b.format.unwrap_or_else(|| "all".into()),
        host: host.clone(),
        share: share.clone(),
        subpath: subpath.clone(),
        ..Default::default()
    };
    cfg.validate()?;
    srcs.source.push(cfg);
    write_sources(m, &srcs)?;

    let mut mounted = false;
    if kind == "smb" {
        match smb::run_helper(&["install-mount", &id, &host, &share, &subpath], None) {
            Ok(v) => {
                mounted = v["mounted"].as_bool().unwrap_or(false);
            }
            Err(e) => {
                // Source is saved; leave it offline so the owner can test again.
                return Ok(json!({
                    "ok": false,
                    "id": id,
                    "saved": true,
                    "mounted": false,
                    "class": smb::error_json(&e)["class"],
                    "error": smb::error_json(&e)["error"],
                }));
            }
        }
    }
    let started = start_scan(m);
    Ok(json!({ "ok": true, "id": id, "scan": started, "mounted": mounted }))
}

#[derive(Deserialize, Default)]
pub struct TestBody {
    pub kind: Option<String>,
    pub path: Option<String>,
    pub host: Option<String>,
    pub share: Option<String>,
    pub subpath: Option<String>,
    pub id: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
}

pub async fn libraries_test(Json(b): Json<TestBody>) -> R {
    blk(move |_m| test_connection(b)).await
}

fn test_connection(mut b: TestBody) -> Result<Value, String> {
    let kind = b.kind.unwrap_or_else(|| "smb".into());
    if matches!(kind.as_str(), "folder" | "library" | "usb") {
        let path = b.path.unwrap_or_default();
        return test_folder(&path);
    }
    let host = b.host.unwrap_or_default();
    let share = b.share.unwrap_or_default();
    let sub = b.subpath.unwrap_or_default();
    let id =
        b.id.filter(|s| smb::valid_source_id(s))
            .unwrap_or_else(|| "test".into());
    if !smb::valid_host(&host) {
        return Err(
            "host:Host unreachable. Check that the server is on and visible on the network.".into(),
        );
    }
    if !smb::valid_share(&share) {
        return Err("share:Share not found. Check the share name and path on the server.".into());
    }
    if !smb::helper_available() {
        return Err(
            "other:The library helper is not installed on this unit. Re-run the console install."
                .into(),
        );
    }
    let user = b.username.take().unwrap_or_default();
    let pass = b.password.take().unwrap_or_default();
    let stdin = if !user.is_empty() || !pass.is_empty() {
        Some(creds_stdin(&user, &pass))
    } else {
        None
    };
    drop(pass);
    drop(user);
    match smb::run_helper(&["test-mount", &id, &host, &share, &sub], stdin.as_deref()) {
        Ok(v) => Ok(v),
        Err(e) => {
            let j = smb::error_json(&e);
            Err(format!(
                "{}:{}",
                j["class"].as_str().unwrap_or("other"),
                j["error"].as_str().unwrap_or("Connection failed.")
            ))
        }
    }
}

pub async fn library_get(AxPath(id): AxPath<String>) -> R {
    blk(move |m| {
        let v = libraries_payload(m)?;
        let found = v["libraries"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["id"] == id).cloned())
            .ok_or_else(|| format!("not found: no such library {id}"))?;
        Ok(found)
    })
    .await
}

pub async fn library_albums(AxPath(id): AxPath<String>, Query(q): Query<super::ListQ>) -> R {
    blk(move |m| {
        let ix = m.ix.lock().unwrap();
        let albums = ix.albums_for_source(q.sort.as_deref().unwrap_or("artist"), Some(&id))?;
        let mut list = vec![];
        for a in albums {
            list.push(ix.with_availability(a.clone(), a.id)?);
        }
        Ok(json!({ "id": id, "albums": list }))
    })
    .await
}

pub async fn library_patch(AxPath(id): AxPath<String>, Json(mut b): Json<LibraryForm>) -> R {
    blk(move |m| {
        let mut srcs = m.sources()?;
        let Some(cfg) = srcs.source.iter_mut().find(|s| s.id == id) else {
            return Err(format!("not found: no such library {id}"));
        };
        if let Some(n) = b.name {
            cfg.name = n;
        }
        if let Some(h) = b.host {
            if !h.is_empty() && !smb::valid_host(&h) {
                return Err("host:Host unreachable. Check that the server is on and visible on the network.".into());
            }
            cfg.host = h;
        }
        if let Some(s) = b.share {
            if !s.is_empty() && !smb::valid_share(&s) {
                return Err("share:Share not found. Check the share name and path on the server.".into());
            }
            cfg.share = s;
        }
        if let Some(s) = b.subpath {
            if !smb::valid_subpath(&s) {
                return Err("share:Share not found. Check the share name and path on the server.".into());
            }
            cfg.subpath = s;
        }
        if let Some(p) = b.path {
            if cfg.kind != "smb" && !p.is_empty() {
                cfg.path = p;
            }
        }
        if let Some(f) = b.format {
            cfg.format = f;
        }
        if let Some(e) = b.enabled {
            cfg.enabled = e;
        }
        let user = b.username.take().unwrap_or_default();
        let pass = b.password.take().unwrap_or_default();
        if cfg.kind == "smb" && !pass.is_empty() {
            if user.is_empty() {
                return Err("auth:Authentication failed. Check the username and password.".into());
            }
            smb::run_helper(&["write-cred", &id], Some(&creds_stdin(&user, &pass)))?;
        }
        drop(pass);
        drop(user);
        let host = cfg.host.clone();
        let share = cfg.share.clone();
        let sub = cfg.subpath.clone();
        let kind = cfg.kind.clone();
        write_sources(m, &srcs)?;
        if kind == "smb" && !host.is_empty() && !share.is_empty() && smb::credentials_exist(&id) {
            let _ = smb::run_helper(&["install-mount", &id, &host, &share, &sub], None);
        }
        Ok(json!({ "ok": true, "id": id }))
    })
    .await
}

pub async fn library_disconnect(AxPath(id): AxPath<String>) -> R {
    blk(move |m| {
        let mut srcs = m.sources()?;
        let Some(cfg) = srcs.source.iter_mut().find(|s| s.id == id) else {
            return Err(format!("not found: no such library {id}"));
        };
        cfg.enabled = false;
        let kind = cfg.kind.clone();
        write_sources(m, &srcs)?;
        if kind == "smb" {
            let _ = smb::run_helper(&["unmount", &id], None);
        }
        Ok(json!({ "ok": true, "id": id, "enabled": false }))
    })
    .await
}

pub async fn library_reconnect(AxPath(id): AxPath<String>) -> R {
    blk(move |m| {
        let mut srcs = m.sources()?;
        let Some(cfg) = srcs.source.iter_mut().find(|s| s.id == id) else {
            return Err(format!("not found: no such library {id}"));
        };
        cfg.enabled = true;
        let host = cfg.host.clone();
        let share = cfg.share.clone();
        let sub = cfg.subpath.clone();
        let kind = cfg.kind.clone();
        write_sources(m, &srcs)?;
        let mut mounted = false;
        if kind == "smb" {
            match smb::try_mount_ex(&id, &host, &share, &sub) {
                Ok(_) => mounted = true,
                Err(e) => {
                    return Ok(json!({
                        "ok": false, "id": id, "enabled": true, "mounted": false,
                        "class": smb::error_json(&e)["class"],
                        "error": smb::error_json(&e)["error"],
                    }));
                }
            }
        }
        let started = start_scan(m);
        Ok(json!({ "ok": true, "id": id, "enabled": true, "mounted": mounted, "scan": started }))
    })
    .await
}

pub async fn library_rescan(AxPath(_id): AxPath<String>) -> R {
    blk(|m| Ok(json!({ "ok": true, "started": start_scan(m) }))).await
}

#[derive(Deserialize, Default)]
pub struct RemoveBody {
    pub confirm: Option<String>,
    pub delete_local: Option<bool>,
}

pub async fn library_remove(AxPath(id): AxPath<String>, body: Option<Json<RemoveBody>>) -> R {
    let b = body.map(|j| j.0).unwrap_or_default();
    blk(move |m| {
        if b.confirm.as_deref() != Some("remove") {
            return Err("confirm must be 'remove'".into());
        }
        let mut srcs = m.sources()?;
        let Some(pos) = srcs.source.iter().position(|s| s.id == id) else {
            return Err(format!("not found: no such library {id}"));
        };
        let kind = srcs.source[pos].kind.clone();
        srcs.source.remove(pos);
        write_sources(m, &srcs)?;
        if kind == "smb" {
            let _ = smb::run_helper(&["remove-mount", &id], None);
            let _ = smb::run_helper(&["remove-cred", &id], None);
        }
        let mut deleted = 0usize;
        if b.delete_local.unwrap_or(false) {
            // Only ever delete cache copies, never a folder tree or a master library.
            let ix = m.ix.lock().unwrap();
            let albums = ix.albums_for_source("title", Some(&id)).unwrap_or_default();
            for a in albums {
                if let Ok((n, _)) = cache::uncache_release(&ix, a.id) {
                    deleted += n;
                }
            }
        }
        let started = start_scan(m);
        Ok(json!({ "ok": true, "id": id, "delete_local": b.delete_local.unwrap_or(false), "cache_files_removed": deleted, "scan": started }))
    })
    .await
}

#[derive(Deserialize, Default)]
pub struct CompareQ {
    pub a: Option<String>,
    pub b: Option<String>,
}

pub async fn compare_get(Query(q): Query<CompareQ>) -> R {
    blk(move |m| {
        let a = q.a.unwrap_or_default();
        let b = q.b.unwrap_or_default();
        if a.is_empty() || b.is_empty() {
            return Err("pick two libraries (a and b)".into());
        }
        let ix = m.ix.lock().unwrap();
        let r = compare::compare(&ix, &a, &b)?;
        Ok(json!(r))
    })
    .await
}

#[derive(Deserialize, Default)]
pub struct MergeBody {
    pub a: Option<String>,
    pub b: Option<String>,
    pub notes: Option<String>,
    pub items: Option<Vec<MergeItem>>,
}

#[derive(Deserialize, Default, Clone)]
pub struct MergeItem {
    pub side: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_id: Option<String>,
    pub mbid: Option<String>,
}

pub async fn compare_merge(Json(b): Json<MergeBody>) -> R {
    blk(move |_m| {
        let a = b.a.unwrap_or_default();
        let bb = b.b.unwrap_or_default();
        // Never write to a master library: this only creates an outbox proposal.
        let dir = outbox::next_bundle_dir(&outbox_dir(), tbase_music::now_unix())?;
        let items = b.items.unwrap_or_default();
        let mut notes = b.notes.unwrap_or_default();
        if notes.is_empty() {
            notes = format!("merge proposal {a} vs {bb}");
        }
        let mut annotations = vec![];
        for (i, it) in items.iter().enumerate() {
            let aid = {
                let a = it.album_id.clone().unwrap_or_default();
                if a.is_empty() {
                    format!("merge-{i}")
                } else {
                    a
                }
            };
            let body = outbox::annotation_yaml(
                &aid,
                it.mbid.as_deref().unwrap_or(""),
                it.title.as_deref().unwrap_or(""),
                it.artist.as_deref().unwrap_or(""),
                &outbox::now_rfc3339(),
                &format!(
                    "merge proposal {a} vs {bb}; side {}",
                    it.side.as_deref().unwrap_or("")
                ),
            );
            annotations.push((aid, body));
        }
        let info = outbox::write_bundle(
            &dir,
            &outbox::Proposal {
                source: "tbased".into(),
                device: "trillium-base".into(),
                created: outbox::now_rfc3339(),
                base_commit: String::new(),
                notes,
            },
            &annotations,
            &[],
            &[],
            &[],
            &[],
        )?;
        Ok(json!(info))
    })
    .await
}

#[derive(Deserialize, Default)]
pub struct ExtractBody {
    pub dest: Option<String>,
    pub album_ids: Option<Vec<i64>>,
}

pub async fn compare_extract(Json(b): Json<ExtractBody>) -> R {
    blk(move |m| {
        let dest = b.dest.unwrap_or_else(|| "local-cache".into());
        let albums = b.album_ids.unwrap_or_default();
        if dest != "local-cache" {
            let srcs = m.sources()?;
            let Some(cfg) = srcs.get(&dest) else {
                return Err(format!("not found: no such library {dest}"));
            };
            if cfg.read_only {
                return Err("destination library is read-only".into());
            }
            if cfg.role == "master" {
                return Err("never write to the master library directly; use a merge proposal in the outbox".into());
            }
            return Err("copying into a writable folder is not enabled yet; extract to the local cache, or create a merge proposal".into());
        }
        let mut jobs = vec![];
        for id in albums {
            jobs.push(enqueue("copy", &format!("Copy album {id} to this unit"), Some(id), None));
        }
        Ok(json!({ "ok": true, "jobs": jobs }))
    })
    .await
}

// ---- jobs -----------------------------------------------------------------

#[derive(Clone, serde::Serialize)]
struct Job {
    id: u64,
    kind: String,
    label: String,
    state: String,
    done: u64,
    total: u64,
    message: String,
    album_id: Option<i64>,
    dest: Option<String>,
}

struct Jobs {
    next: AtomicU64,
    items: Mutex<Vec<(Job, Arc<AtomicBool>)>>,
}

fn jobs() -> &'static Jobs {
    static J: OnceLock<Jobs> = OnceLock::new();
    J.get_or_init(|| Jobs {
        next: AtomicU64::new(1),
        items: Mutex::new(vec![]),
    })
}

/// Whether a library job (copy, verify, uncache, pin, unpin) is queued or running.
pub(crate) fn copy_jobs_running() -> bool {
    jobs()
        .items
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|(j, _)| j.state == "queued" || j.state == "running")
}

fn jobs_list() -> Value {
    let g = jobs().items.lock().unwrap();
    json!(g.iter().map(|(j, _)| j).cloned().collect::<Vec<_>>())
}

fn enqueue(kind: &str, label: &str, album_id: Option<i64>, dest: Option<String>) -> Value {
    let id = jobs().next.fetch_add(1, Ordering::Relaxed);
    let job = Job {
        id,
        kind: kind.into(),
        label: label.into(),
        state: "queued".into(),
        done: 0,
        total: 1,
        message: String::new(),
        album_id,
        dest: dest.clone(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    jobs()
        .items
        .lock()
        .unwrap()
        .push((job.clone(), cancel.clone()));
    spawn_job(id, kind.to_string(), album_id, dest, cancel);
    json!(job)
}

fn update_job(id: u64, f: impl FnOnce(&mut Job)) {
    let mut g = jobs().items.lock().unwrap();
    if let Some((j, _)) = g.iter_mut().find(|(j, _)| j.id == id) {
        f(j);
    }
}

fn spawn_job(
    id: u64,
    kind: String,
    album_id: Option<i64>,
    dest: Option<String>,
    cancel: Arc<AtomicBool>,
) {
    let _ = dest;
    std::thread::Builder::new()
        .name(format!("lib-job-{id}"))
        .spawn(move || {
            update_job(id, |j| j.state = "running".into());
            if cancel.load(Ordering::Relaxed) {
                update_job(id, |j| j.state = "cancelled".into());
                return;
            }
            let m = match super::svc() {
                Ok(m) => m,
                Err(e) => {
                    update_job(id, |j| {
                        j.state = "error".into();
                        j.message = e;
                    });
                    return;
                }
            };
            let res = run_job(&m, &kind, album_id, &cancel);
            update_job(id, |j| match res {
                Ok(msg) if cancel.load(Ordering::Relaxed) => {
                    j.state = "cancelled".into();
                    j.message = msg;
                }
                Ok(msg) => {
                    j.state = "done".into();
                    j.done = j.total.max(1);
                    j.message = msg;
                }
                Err(e) => {
                    j.state = "error".into();
                    j.message = e;
                }
            });
        })
        .ok();
}

fn run_job(
    m: &Music,
    kind: &str,
    album_id: Option<i64>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let id = album_id.ok_or_else(|| "album_id required".to_string())?;
    if cancel.load(Ordering::Relaxed) {
        return Ok("cancelled".into());
    }
    let ix = m.ix.lock().unwrap();
    match kind {
        "copy" => {
            let Some((_, tracks)) = ix.album(id)? else {
                return Err("not found: no such album".into());
            };
            let mut copied = 0usize;
            let mut skipped = 0usize;
            for t in tracks {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(format!("cancelled after {copied}"));
                }
                let Some((hid, path)) = ix.preferred_path_of_holding(t.id)? else {
                    skipped += 1;
                    continue;
                };
                let p = Path::new(&path);
                if !p.is_file() {
                    continue;
                }
                let cached: i64 = ix
                    .db
                    .query_row(
                        "SELECT COALESCE(cached,0) FROM holding WHERE id = ?1",
                        [hid],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                if cached != 0 {
                    skipped += 1;
                    continue;
                }
                let sha: String = ix
                    .db
                    .query_row(
                        "SELECT COALESCE(sha256,'') FROM holding WHERE id = ?1",
                        [hid],
                        |r| r.get(0),
                    )
                    .unwrap_or_default();
                let album_key: String = ix
                    .db
                    .query_row(
                        "SELECT COALESCE(album_id,'') FROM holding WHERE id = ?1",
                        [hid],
                        |r| r.get(0),
                    )
                    .unwrap_or_default();
                {
                    let dest = cache::copy_verified(p, &cache_dir(), &sha)?;
                    let size = std::fs::metadata(&dest)
                        .map(|md| md.len() as i64)
                        .unwrap_or(0);
                    cache::record_cached_holding(&ix, &dest, size, &sha, &album_key, hid)?;
                    copied += 1;
                }
            }
            Ok(format!("copied {copied}, skipped {skipped}"))
        }
        "verify" => {
            let plan = cache::verify_plan(&ix, id)?;
            drop(ix);
            let r = cache::verify_run(&plan);
            if r.mismatch > 0 {
                Err(format!(
                    "{} of {} files did not match",
                    r.mismatch, r.checked
                ))
            } else {
                Ok(format!(
                    "verified {} files; {} without a checksum; {} missing",
                    r.ok, r.no_checksum, r.missing
                ))
            }
        }
        "uncache" => {
            let (n, _) = cache::uncache_release(&ix, id)?;
            Ok(format!(
                "removed {n} local cop{}",
                if n == 1 { "y" } else { "ies" }
            ))
        }
        "pin" => {
            let n = cache::pin_release(&ix, id, true)?;
            Ok(format!("pinned {n}"))
        }
        "unpin" => {
            let n = cache::pin_release(&ix, id, false)?;
            Ok(format!("unpinned {n}"))
        }
        _ => Err(format!("unknown job {kind}")),
    }
}

#[derive(Deserialize, Default)]
pub struct JobBody {
    pub kind: Option<String>,
    pub album_id: Option<i64>,
    pub dest: Option<String>,
}

pub async fn jobs_get() -> R {
    blk(|_| Ok(json!({ "jobs": jobs_list() }))).await
}

pub async fn jobs_post(Json(b): Json<JobBody>) -> R {
    blk(move |_| {
        let kind = b.kind.unwrap_or_default();
        if !matches!(
            kind.as_str(),
            "copy" | "verify" | "uncache" | "pin" | "unpin"
        ) {
            return Err("kind must be copy, verify, uncache, pin or unpin".into());
        }
        let album_id = b.album_id;
        let label = format!("{kind} {}", album_id.unwrap_or(0));
        Ok(json!({ "ok": true, "job": enqueue(&kind, &label, album_id, b.dest) }))
    })
    .await
}

pub async fn job_cancel(AxPath(id): AxPath<String>) -> R {
    blk(move |_| {
        let id: u64 = id
            .parse()
            .map_err(|_| format!("not found: bad job id {id}"))?;
        let mut g = jobs().items.lock().unwrap();
        let Some((j, c)) = g.iter_mut().find(|(j, _)| j.id == id) else {
            return Err(format!("not found: no such job {id}"));
        };
        c.store(true, Ordering::Relaxed);
        if j.state == "queued" || j.state == "running" {
            j.state = "cancelled".into();
        }
        Ok(json!({ "ok": true, "id": id, "state": j.state }))
    })
    .await
}

pub async fn album_verify(AxPath(id): AxPath<String>) -> R {
    blk(move |m| {
        let id = super::pid(&id)?;
        // Read what to check under the catalog lock, then hash the files without it, so a
        // slow disk or share does not hold up the rest of the Music page.
        let plan = {
            let ix = m.ix.lock().unwrap();
            let ids = ix.release_ids_for(id)?;
            if ids.is_empty() {
                return Err("not found: no such album".into());
            }
            let mut v = vec![];
            for rid in ids {
                v.extend(cache::verify_plan(&ix, rid)?);
            }
            v
        };
        let r = cache::verify_run(&plan);
        Ok(json!({
            "ok": r.ok, "mismatch": r.mismatch, "missing": r.missing, "no_checksum": r.no_checksum,
            "checked": r.checked, "files": plan.len(), "errors": r.errors.iter().take(20).collect::<Vec<_>>(),
        }))
    })
    .await
}

pub async fn album_uncache(AxPath(id): AxPath<String>) -> R {
    blk(move |m| {
        let id = super::pid(&id)?;
        let ix = m.ix.lock().unwrap();
        let mut n = 0usize;
        let mut bytes = 0u64;
        for rid in ix.release_ids_for(id)? {
            let (a, b) = cache::uncache_release(&ix, rid)?;
            n += a;
            bytes += b;
        }
        Ok(json!({ "ok": true, "removed": n, "bytes": bytes }))
    })
    .await
}

#[allow(dead_code)]
fn _now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
