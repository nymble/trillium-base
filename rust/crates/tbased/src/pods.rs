// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! The Pods console app (lean pod schema v0.4, and v0.3.1): a read-only API under `/api/v1/pods`.
//!
//! - `GET /api/v1/pods`       every pod under the pods root, active and cold-only
//! - `GET /api/v1/pods/{id}`  one pod: components, holdings, narrative, sections, fill plans
//! - `GET /api/v1/pods/{id}/image/{path}`  a v0.4 cover, poster or thumb the pod names
//!
//! Nothing here writes: pods, component records, `_pod` tables and the copy ledger are only
//! read (`tbase_music::pods::view`). A missing pods root or an offline share is a normal
//! answer (`status: "missing"`, no pods), never an error. While the Pods app is off, every
//! route answers 404, as for Spoken.
//!
//! Where the pods are (unit-local, read only; nothing is written):
//! - `~/.config/trillium-base/pods.toml`: `root` (the archive base `<Media>`, `Movies/`, or
//!   `<Media>/Pods`), optional `catalog`
//! - otherwise the Spoken library roots (`spoken/libraries.toml`): `<root>` when it holds
//!   `Movies/` or a `pod.yaml`, else `<root>/Pods`; catalog `<root>/_meta/catalog`
//! - otherwise `/mnt/net/<share>` (same rule) and `/srv/library`

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use axum::extract::{Path as UrlPath, Query};
use axum::http::header;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tbase_music::pods::view::{self, Roots};

use crate::state::App;

static CONFIG: OnceLock<PathBuf> = OnceLock::new();

pub fn init(app: &App) {
    let _ = CONFIG.set(app.paths.config.clone());
}

fn offline() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "the Pods app is turned off (Settings > Apps)" })),
    )
}

fn enabled() -> Result<(), (StatusCode, Json<Value>)> {
    if crate::console_apps::enabled("pods") {
        Ok(())
    } else {
        Err(offline())
    }
}

#[derive(Debug, Default, Deserialize)]
struct PodsConfig {
    root: Option<String>,
    catalog: Option<String>,
}

/// The archive base of a library root in the v0.4 layout: the root itself when it holds
/// `Movies/` or a `pod.yaml`, otherwise its `Pods/` folder (v0.3.1).
fn archive_base(root: &Path) -> PathBuf {
    if root.join("Movies").is_dir() || root.join("pod.yaml").is_file() {
        root.to_path_buf()
    } else {
        root.join("Pods")
    }
}

/// Candidate roots in priority order: `(pods, catalog, source)`.
fn candidates(config: &Path) -> Vec<(PathBuf, Option<PathBuf>, &'static str)> {
    let mut out = Vec::new();
    if let Ok(text) = std::fs::read_to_string(config.join("pods.toml")) {
        match toml::from_str::<PodsConfig>(&text) {
            Ok(c) => {
                if let Some(root) = c.root.filter(|r| !r.trim().is_empty()) {
                    let pods = crate::paths::expand(root.trim());
                    let catalog = match c.catalog.filter(|c| !c.trim().is_empty()) {
                        Some(c) => Some(crate::paths::expand(c.trim())),
                        // `<Media>/Pods` or `<Media>/Movies`: the catalog is beside it.
                        None if matches!(
                            pods.file_name().and_then(|n| n.to_str()),
                            Some("Pods") | Some("Movies")
                        ) =>
                        {
                            pods.parent().map(|m| m.join("_meta/catalog"))
                        }
                        None => Some(pods.join("_meta/catalog")),
                    };
                    out.push((pods, catalog, "pods.toml"));
                }
            }
            Err(e) => eprintln!("[warn] pods: {}: {e}", config.join("pods.toml").display()),
        }
    }
    if let Ok(text) = std::fs::read_to_string(config.join("spoken/libraries.toml")) {
        if let Ok(cfg) = tbase_music::spoken::config::parse(&text) {
            for l in cfg.libraries() {
                let root = tbase_music::spoken::scan::expand(&l.root);
                out.push((
                    archive_base(&root),
                    Some(root.join("_meta/catalog")),
                    "spoken libraries",
                ));
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir("/mnt/net") {
        let mut shares: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        shares.sort();
        for s in shares {
            out.push((
                archive_base(&s),
                Some(s.join("_meta/catalog")),
                "network shares",
            ));
        }
    }
    let drive = PathBuf::from("/srv/library");
    out.push((
        archive_base(&drive),
        Some(drive.join("_meta/catalog")),
        "library drive",
    ));
    out
}

/// The first candidate whose pods root is a folder; otherwise the first candidate, which
/// then answers as missing.
fn pick(cands: Vec<(PathBuf, Option<PathBuf>, &'static str)>) -> (Roots, &'static str) {
    let found = cands
        .iter()
        .find(|(p, _, _)| p.is_dir())
        .or(cands.first())
        .cloned();
    match found {
        Some((pods, catalog, src)) => (Roots { pods, catalog }, src),
        None => (
            Roots {
                pods: PathBuf::from("Pods"),
                catalog: None,
            },
            "none",
        ),
    }
}

fn roots() -> (Roots, &'static str) {
    match CONFIG.get() {
        Some(c) => pick(candidates(c)),
        None => pick(candidates(Path::new("/nonexistent"))),
    }
}

#[derive(Debug, Default, Deserialize)]
struct ListQuery {
    /// Evaluate re-check windows on this date (YYYY-MM-DD); default today (UTC).
    today: Option<String>,
}

fn day(q: &ListQuery) -> Result<String, (StatusCode, Json<Value>)> {
    match q.today.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(view::today_utc()),
        Some(t) if tbase_music::pods::time::utc_day(t).is_some() && t.len() == 10 => {
            Ok(t.to_string())
        }
        Some(t) => Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("today must be YYYY-MM-DD, not {t:?}") })),
        )),
    }
}

/// Reads the list; runs on a blocking thread because a share can be slow to answer.
async fn list_json(roots: Roots, source: &'static str, today: String) -> Value {
    tokio::task::spawn_blocking(move || {
        let mut v = serde_json::to_value(view::list(&roots, &today)).unwrap_or_else(|_| json!({}));
        v["root_source"] = json!(source);
        v["read_only"] = json!(true);
        v
    })
    .await
    .unwrap_or_else(|e| json!({ "status": "error", "problems": [e.to_string()], "pods": [] }))
}

async fn detail_json(roots: Roots, id: String, today: String) -> Option<Value> {
    tokio::task::spawn_blocking(move || {
        view::detail(&roots, &id, &today).and_then(|d| serde_json::to_value(d).ok())
    })
    .await
    .ok()
    .flatten()
}

async fn get_list(Query(q): Query<ListQuery>) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    enabled()?;
    let today = day(&q)?;
    let (r, src) = roots();
    Ok(Json(list_json(r, src, today).await))
}

async fn get_pod(
    UrlPath(id): UrlPath<String>,
    Query(q): Query<ListQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    enabled()?;
    let today = day(&q)?;
    if id.contains('/') || id.contains("..") {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no such pod" })),
        ));
    }
    let (r, _) = roots();
    let present = r.pods.is_dir();
    match detail_json(r, id.clone(), today).await {
        Some(d) => Ok(Json(d)),
        None => Err((
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": if present { format!("no pod {id}") } else { "the pods root is not available".to_string() },
                "root_present": present,
            })),
        )),
    }
}

/// Serves one display image a pod names (cover, poster or thumb). Read-only: the path must
/// be listed by the pod, stay inside the pod folder (symlinks included) and be a JPEG, PNG
/// or WebP file. Anything else is 404.
async fn get_image(
    UrlPath((id, rel)): UrlPath<(String, String)>,
) -> Result<axum::response::Response, (StatusCode, Json<Value>)> {
    enabled()?;
    if id.contains('/') || id.contains("..") {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no such pod" })),
        ));
    }
    let (r, _) = roots();
    let found = tokio::task::spawn_blocking(move || {
        let img = view::image(&r, &id, &rel)?;
        let bytes = std::fs::read(&img.path).ok()?;
        Some((img.mime, bytes))
    })
    .await
    .ok()
    .flatten();
    match found {
        Some((mime, bytes)) => Ok(axum::response::Response::builder()
            .header(header::CONTENT_TYPE, mime)
            .header(header::CACHE_CONTROL, "private, max-age=300")
            .header("X-Content-Type-Options", "nosniff")
            .body(axum::body::Body::from(bytes))
            .unwrap_or_else(|_| axum::response::Response::new(axum::body::Body::empty()))),
        None => Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no such image" })),
        )),
    }
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/pods", get(get_list))
        .route("/pods/{id}", get(get_pod))
        .route("/pods/{id}/image/{*path}", get(get_image))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tbase-music/testdata/pods")
    }

    /// `<tmp>/Media/Pods` laid out as on the share, with `<tmp>/Media/_meta/catalog`.
    fn build(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("tbased-pods-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let pods = base.join("Media/Pods");
        let cat = base.join("Media/_meta/catalog");
        std::fs::create_dir_all(cat.join("libraries")).unwrap();
        std::fs::create_dir_all(cat.join("copies")).unwrap();
        let d = data();
        let cp = |from: &str, to: PathBuf| {
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(d.join(from), to).unwrap();
        };
        for (folder, name) in [
            ("Samurai", "samurai"),
            ("Classics of Strategy", "strategy-classics"),
            ("Public-domain Noir", "public-domain-noir"),
            ("Three Colours trilogy", "three-colours-trilogy"),
        ] {
            let p = pods.join(folder);
            cp(&format!("{name}.pod.yaml"), p.join("pod.yaml"));
            for t in ["components", "manifest", "remote"] {
                let f = format!("{name}.{t}.tsv");
                if d.join(&f).exists() {
                    cp(&f, p.join("_pod").join(format!("{t}.tsv")));
                }
            }
        }
        let sam = pods.join("Samurai");
        cp(
            "records/seven-samurai.item.yaml",
            sam.join("films/Seven Samurai (1954) [imdbid-tt0047478]/item.yaml"),
        );
        cp(
            "samurai-book-of-five-rings.item.yaml",
            sam.join("books/The Book of Five Rings (1642)/item.yaml"),
        );
        cp(
            "samurai-book-of-five-rings-audiobook.item.yaml",
            sam.join("spoken/The Book of Five Rings (audiobook)/item.yaml"),
        );
        let noir = pods.join("Public-domain Noir");
        cp(
            "noir-detour-1945.item.yaml",
            noir.join("films/Detour (1945) [imdbid-tt0037638]/item.yaml"),
        );
        cp(
            "noir-scarlet-street-1945.item.yaml",
            noir.join("films/Scarlet Street (1945) [imdbid-tt0038057]/item.yaml"),
        );
        cp(
            "noir-the-stranger-1946.item.yaml",
            noir.join("films/The Stranger (1946) [imdbid-tt0038991]/item.yaml"),
        );
        let sc = pods.join("Classics of Strategy");
        cp(
            "strategy-classics-art-of-war.item.yaml",
            sc.join("books/The Art of War (1910)/item.yaml"),
        );
        cp(
            "strategy-classics-bushido.item.yaml",
            sc.join("books/Bushido, the Soul of Japan (1905)/item.yaml"),
        );
        cp(
            "records/three-colours-red.item.yaml",
            pods.join(
                "Three Colours trilogy/films/Three Colours Red (1994) [imdbid-tt0111495]/item.yaml",
            ),
        );
        let mifune = tbase_music::pods::pod::Pod::parse(
            &std::fs::read_to_string(d.join("toshiro-mifune.pod.yaml")).unwrap(),
        )
        .unwrap();
        cp(
            "toshiro-mifune.pod.yaml",
            pods.join("_meta").join(&mifune.pod_id).join("pod.yaml"),
        );
        for l in [
            "archive-org",
            "cold-vid-01",
            "cold-vid-02",
            "nas-media-pods",
            "nas-media-video",
            "pilab-ssd-pods",
        ] {
            cp(
                &format!("{l}.library.yaml"),
                cat.join("libraries").join(format!("{l}.yaml")),
            );
        }
        let mut ledger = String::new();
        for f in [
            "public-domain-noir.fill.copies.jsonl",
            "public-domain-noir.evict.copies.jsonl",
            "three-colours.copies.jsonl",
        ] {
            ledger.push_str(&std::fs::read_to_string(d.join(f)).unwrap());
        }
        std::fs::write(cat.join("copies/copies.jsonl"), ledger).unwrap();
        base
    }

    fn raw(addr: std::net::SocketAddr, method: &str, path: &str) -> String {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    /// Like `raw`, but keeps the bytes, for image responses.
    fn raw_bytes(addr: std::net::SocketAddr, path: &str) -> Vec<u8> {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(addr).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        )
        .unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        out
    }

    fn head_of(resp: &[u8]) -> (bool, bool) {
        let text = String::from_utf8_lossy(resp).to_lowercase();
        let head = text.split("\r\n\r\n").next().unwrap_or("").to_string();
        (
            head.starts_with("http/1.1 200"),
            head.contains("content-type: image/jpeg"),
        )
    }

    fn code_of(resp: &[u8]) -> u16 {
        String::from_utf8_lossy(resp)
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or(0)
    }

    fn body(resp: &str) -> (u16, Value) {
        let code: u16 = resp.split_whitespace().nth(1).unwrap().parse().unwrap();
        let b = resp.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
        (code, serde_json::from_str(b).unwrap_or(Value::Null))
    }

    /// Serves the pods routes without the console state, on roots chosen by the test.
    async fn serve(roots: Roots) -> std::net::SocketAddr {
        let roots_list = roots.clone();
        let app = Router::new()
            .route(
                "/api/v1/pods",
                get(move |Query(q): Query<ListQuery>| {
                    let roots = roots_list.clone();
                    async move {
                        let today = day(&q)?;
                        Ok::<_, (StatusCode, Json<Value>)>(Json(
                            list_json(roots, "test", today).await,
                        ))
                    }
                }),
            )
            .route(
                "/api/v1/pods/{id}",
                get({
                    let roots = roots.clone();
                    move |UrlPath(id): UrlPath<String>, Query(q): Query<ListQuery>| {
                        let roots = roots.clone();
                        async move {
                            let today = day(&q)?;
                            detail_json(roots, id, today).await.map(Json).ok_or((
                                StatusCode::NOT_FOUND,
                                Json(json!({ "error": "no such pod" })),
                            ))
                        }
                    }
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        addr
    }

    fn ask(addr: std::net::SocketAddr, method: &str, path: &str) -> (u16, Value) {
        body(&raw(addr, method, path))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn api_lists_example_pods_and_shows_detail() {
        let base = build("api");
        let media = base.join("Media");
        let addr = serve(Roots {
            pods: media.join("Pods"),
            catalog: Some(media.join("_meta/catalog")),
        })
        .await;
        let (list, detail, missing, bad_day, post) = tokio::task::spawn_blocking(move || {
            (
                ask(addr, "GET", "/api/v1/pods?today=2026-12-19"),
                ask(
                    addr,
                    "GET",
                    "/api/v1/pods/public-domain-noir?today=2026-12-19",
                ),
                ask(addr, "GET", "/api/v1/pods/no-such-pod"),
                ask(addr, "GET", "/api/v1/pods?today=yesterday"),
                ask(addr, "POST", "/api/v1/pods"),
            )
        })
        .await
        .unwrap();
        assert_eq!(list.0, 200);
        assert_eq!(list.1["status"], "ok");
        assert_eq!(list.1["read_only"], true);
        let pods = list.1["pods"].as_array().unwrap();
        assert_eq!(pods.len(), 5, "{}", list.1);
        assert!(pods
            .iter()
            .any(|p| p["id"] == "toshiro-mifune" && p["cold_only"] == true));

        assert_eq!(detail.0, 200);
        let d = &detail.1;
        assert_eq!(d["read_only"], true);
        assert_eq!(d["presentation"]["view"], "poster-wall");
        assert_eq!(d["narrative"][0]["is_fact"], false);
        let detour = d["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == "detour-1945")
            .unwrap();
        assert_eq!(detour["state"], "linked");
        assert_eq!(detour["availability"], "available from archive.org");
        assert_eq!(detour["archive"]["status"], "backed_up");
        assert!(detour["fill_plan"]["files"].as_array().unwrap().len() > 1);
        assert_eq!(missing.0, 404);
        assert_eq!(bad_day.0, 400);
        assert_eq!(post.0, 405, "the pods API is read-only");
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn api_missing_root_and_offline_share_are_empty_lists() {
        let addr = serve(Roots {
            pods: PathBuf::from("/nonexistent/Media/Pods"),
            catalog: Some(PathBuf::from("/nonexistent/Media/_meta/catalog")),
        })
        .await;
        let (list, detail) = tokio::task::spawn_blocking(move || {
            (
                ask(addr, "GET", "/api/v1/pods"),
                ask(addr, "GET", "/api/v1/pods/samurai"),
            )
        })
        .await
        .unwrap();
        assert_eq!(list.0, 200);
        assert_eq!(list.1["status"], "missing");
        assert_eq!(list.1["root_present"], false);
        assert_eq!(list.1["pods"].as_array().unwrap().len(), 0);
        assert_eq!(detail.0, 404);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn api_cold_drives_and_archive_states() {
        let base = build("cold");
        let media = base.join("Media");
        let addr = serve(Roots {
            pods: media.join("Pods"),
            catalog: Some(media.join("_meta/catalog")),
        })
        .await;
        let (cold, old, sam, due) = tokio::task::spawn_blocking(move || {
            (
                ask(
                    addr,
                    "GET",
                    "/api/v1/pods/three-colours-trilogy?today=2026-12-19",
                ),
                ask(
                    addr,
                    "GET",
                    "/api/v1/pods/three-colours-trilogy?today=2028-01-01",
                ),
                ask(addr, "GET", "/api/v1/pods/samurai?today=2026-12-19"),
                ask(
                    addr,
                    "GET",
                    "/api/v1/pods/public-domain-noir?today=2027-04-01",
                ),
            )
        })
        .await
        .unwrap();
        let h = cold.1["holdings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["cold"] == true)
            .unwrap()
            .clone();
        assert_eq!(h["offline"], true);
        assert_eq!(h["drive_label"], "COLD-VID-01");
        assert!(h["shelf_location"].is_string());
        assert!(h["verify_cue"].is_null());
        let h = old.1["holdings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|h| h["cold"] == true)
            .unwrap()
            .clone();
        assert_eq!(h["verify_cue"], "verify drive COLD-VID-01");

        let book = sam.1["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == "book-of-five-rings")
            .unwrap()
            .clone();
        assert_eq!(book["archive"]["status"], "not_yet_rechecked");
        let film = sam.1["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == "seven-samurai-1954")
            .unwrap()
            .clone();
        assert_eq!(film["archive"]["status"], "not_linked");
        assert!(due.1["components"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["archive"]["status"] == "recheck_due"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn roots_come_from_config_then_spoken_libraries() {
        let base = build("roots");
        let media = base.join("Media");
        let cfg = base.join("config");
        std::fs::create_dir_all(cfg.join("spoken")).unwrap();
        // Nothing configured: falls back to the later candidates (or none present).
        let (r, src) = pick(candidates(&cfg));
        assert_ne!(src, "pods.toml");
        let _ = r;
        std::fs::write(
            cfg.join("spoken/libraries.toml"),
            format!("[[library]]\nid = \"nas\"\nname = \"Spoken\"\nroot = \"{}\"\nscan = [\"Spoken\"]\n", media.display()),
        )
        .unwrap();
        let (r, src) = pick(candidates(&cfg));
        assert_eq!(src, "spoken libraries");
        assert_eq!(r.pods, media.join("Pods"));
        assert_eq!(r.catalog, Some(media.join("_meta/catalog")));
        std::fs::write(cfg.join("pods.toml"), "root = \"/somewhere/else/Pods\"\n").unwrap();
        let c = candidates(&cfg);
        assert_eq!(c[0].2, "pods.toml");
        assert_eq!(c[0].1, Some(PathBuf::from("/somewhere/else/_meta/catalog")));
        let _ = std::fs::remove_dir_all(base);
    }

    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            let dst = to.join(e.file_name());
            if e.path().is_dir() {
                copy_tree(&e.path(), &dst);
            } else {
                std::fs::copy(e.path(), dst).unwrap();
            }
        }
    }

    /// Serves the pods routes plus the v0.4 image route, on roots chosen by the test.
    async fn serve_images(roots: Roots) -> std::net::SocketAddr {
        let app = Router::new()
            .route(
                "/api/v1/pods",
                get({
                    let roots = roots.clone();
                    move || {
                        let roots = roots.clone();
                        async move { Json(list_json(roots, "test", "2026-12-21".into()).await) }
                    }
                }),
            )
            .route(
                "/api/v1/pods/{id}",
                get({
                    let roots = roots.clone();
                    move |UrlPath(id): UrlPath<String>| {
                        let roots = roots.clone();
                        async move {
                            detail_json(roots, id, "2026-12-21".into())
                                .await
                                .map(Json)
                                .ok_or((
                                    StatusCode::NOT_FOUND,
                                    Json(json!({ "error": "no such pod" })),
                                ))
                        }
                    }
                }),
            )
            .route(
                "/api/v1/pods/{id}/image/{*path}",
                get({
                    let roots = roots.clone();
                    move |UrlPath((id, rel)): UrlPath<(String, String)>| {
                        let roots = roots.clone();
                        async move {
                            let found = tokio::task::spawn_blocking(move || {
                                let img = view::image(&roots, &id, &rel)?;
                                Some((img.mime, std::fs::read(&img.path).ok()?))
                            })
                            .await
                            .ok()
                            .flatten();
                            match found {
                                Some((mime, bytes)) => Ok(axum::response::Response::builder()
                                    .header(header::CONTENT_TYPE, mime)
                                    .body(axum::body::Body::from(bytes))
                                    .unwrap()),
                                None => Err((
                                    StatusCode::NOT_FOUND,
                                    Json(json!({ "error": "no such image" })),
                                )),
                            }
                        }
                    }
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        addr
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn api_v04_archive_list_detail_and_images() {
        let base = std::env::temp_dir().join(format!("tbased-pods-v04-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let media = base.join("Media");
        copy_tree(&data().join("v04/Media"), &media);
        let addr = serve_images(Roots {
            pods: media.clone(),
            catalog: Some(media.join("_meta/catalog")),
        })
        .await;
        let b = base.clone();
        let (list, tri, movies, cover, thumb, other, escape, post) =
            tokio::task::spawn_blocking(move || {
                let tri = "/api/v1/pods/harbour-watch-trilogy";
                let out = (
                    ask(addr, "GET", "/api/v1/pods"),
                    ask(addr, "GET", tri),
                    ask(addr, "GET", "/api/v1/pods/movies"),
                    raw_bytes(addr, &format!("{tri}/image/cover.jpg")),
                    raw_bytes(
                        addr,
                        &format!("{tri}/image/Harbour%20Watch%20(1985)%20%5Bimdbid-tt0000001%5D/thumb.jpg"),
                    ),
                    raw_bytes(
                        addr,
                        &format!("{tri}/image/Harbour%20Watch%20(1985)%20%5Bimdbid-tt0000001%5D/item.yaml"),
                    ),
                    raw_bytes(addr, &format!("{tri}/image/..%2FMovies%2Fcover.jpg")),
                    ask(addr, "POST", &format!("{tri}/image/cover.jpg")),
                );
                let _ = std::fs::remove_dir_all(b);
                out
            })
            .await
            .unwrap();
        assert_eq!(list.0, 200);
        let pods = list.1["pods"].as_array().unwrap();
        let ids: Vec<&str> = pods.iter().map(|p| p["id"].as_str().unwrap()).collect();
        for want in ["movies", "harbour-watch-trilogy", "harbour-stories"] {
            assert!(ids.contains(&want), "{ids:?}");
        }
        let t = pods
            .iter()
            .find(|p| p["id"] == "harbour-watch-trilogy")
            .unwrap();
        assert_eq!(t["schema_version"], "v0.4");
        assert_eq!(t["parent"]["id"], "movies");

        assert_eq!(tri.0, 200);
        assert_eq!(tri.1["folder"]["nfo_sidecars"].as_array().unwrap().len(), 1);
        let first = tri.1["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == "harbour-watch-1985")
            .unwrap();
        assert_eq!(first["display"]["runtime_min"], 100);
        let nested = movies.1["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == "harbour-watch-trilogy")
            .unwrap();
        assert_eq!(nested["display"]["nested_pod_id"], "harbour-watch-trilogy");

        for img in [&cover, &thumb] {
            assert_eq!(head_of(img), (true, true));
        }
        for bad in [&other, &escape] {
            assert_eq!(code_of(bad), 404);
        }
        assert_eq!(post.0, 405, "images are read-only");
    }

    #[test]
    fn roots_prefer_the_v04_archive_base() {
        let base =
            std::env::temp_dir().join(format!("tbased-pods-v04roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let media = base.join("Media");
        copy_tree(&data().join("v04/Media"), &media);
        let cfg = base.join("config");
        std::fs::create_dir_all(cfg.join("spoken")).unwrap();
        std::fs::write(
            cfg.join("spoken/libraries.toml"),
            format!("[[library]]\nid = \"nas\"\nname = \"Spoken\"\nroot = \"{}\"\nscan = [\"Spoken\"]\n", media.display()),
        )
        .unwrap();
        let (r, src) = pick(candidates(&cfg));
        assert_eq!(src, "spoken libraries");
        assert_eq!(r.pods, media);
        assert_eq!(r.catalog, Some(media.join("_meta/catalog")));
        std::fs::write(
            cfg.join("pods.toml"),
            format!("root = \"{}\"\n", media.display()),
        )
        .unwrap();
        let c = candidates(&cfg);
        assert_eq!(c[0].0, media);
        assert_eq!(c[0].1, Some(media.join("_meta/catalog")));
        let _ = std::fs::remove_dir_all(base);
    }
}
