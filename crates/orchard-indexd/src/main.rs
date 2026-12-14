//! Standalone runner: serve a catalog file over HTTP without the GPUI client.
//!
//!   orchard-indexd [path/to/catalog.json]
//!
//! Defaults to `./demo/catalog.json` when it exists, then
//! `$XDG_DATA_HOME/orchard/catalog.json`. The client embeds this library and
//! runs the same service in-process; the standalone binary exists for
//! debugging and for driving `flatpak` from scripts.
//!
//! Relays come from `ORCHARD_RELAYS` (comma-separated NIP-01 URLs); when
//! set, verified NIP-82 events merge over the catalog file and persist to
//! `$XDG_DATA_HOME/orchard/nostr-events.json`.

use std::sync::Arc;

use anyhow::Context as _;
use orchard_core::CatalogFile;

fn load_catalog(path_arg: Option<String>) -> anyhow::Result<CatalogFile> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(arg) = path_arg.as_deref() {
        candidates.push(arg.into());
    }
    candidates.push("demo/catalog.json".into());
    if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
        candidates.push(std::path::PathBuf::from(data).join("orchard/catalog.json"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(std::path::PathBuf::from(home).join(".local/share/orchard/catalog.json"));
    }

    for path in &candidates {
        match std::fs::read(path) {
            Ok(bytes) => {
                let catalog: CatalogFile = serde_json::from_slice(bytes.as_slice())
                    .with_context(|| format!("parsing {}", path.display()))?;
                eprintln!("loaded catalog from {}", path.display());
                return Ok(catalog);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err).with_context(|| path.display().to_string()),
        }
    }
    if let Some(arg) = path_arg.as_deref() {
        anyhow::bail!("catalog not found: {arg}")
    }
    // A hosted daemon starts legitimately empty: the catalog is not the
    // source of truth, the relays are, and verified events merge over
    // this base and persist beside it. Only an explicitly named missing
    // file is an error.
    eprintln!("no catalog file; starting empty (relays merge over this base)");
    Ok(CatalogFile {
        version: 1,
        apps: Vec::new(),
    })
}

/// The settings: the same file the client uses, so the standalone
/// runner and the embedded instance agree. Environment overrides
/// still win, per resolve_set.
fn settings_handle() -> orchard_core::SettingsHandle {
    orchard_core::SettingsHandle::load_default()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // flags beat environment beats defaults (the same precedence the
    // client uses). --listen and --relays restate the env vars for
    // operators whose supervisors only pass flags; --public-url is
    // hosted-only: the externally-visible base URL (the reverse
    // proxy's https:// host) that /index/static names as Registry.
    let mut listen: Option<String> = None;
    let mut relays: Option<String> = None;
    let mut public_url: Option<String> = None;
    let mut catalog_path: Option<String> = None;
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            // the catalog path may sit before or after the flags
            catalog_path = Some(arg);
            continue;
        }
        let Some(value) = args.next() else {
            anyhow::bail!(
                "flag {arg} wants a value; usage: orchard-indexd [--listen HOST:PORT] [--relays URLS] [--public-url URL] [catalog.json]"
            )
        };
        match arg.as_str() {
            "--listen" => listen = Some(value),
            "--relays" => relays = Some(value),
            "--public-url" => public_url = Some(value),
            other => anyhow::bail!(
                "unknown flag {other}; usage: orchard-indexd [--listen HOST:PORT] [--relays URLS] [--public-url URL] [catalog.json]"
            ),
        }
    }

    let addr: std::net::SocketAddr = listen
        .or_else(|| std::env::var("ORCHARD_INDEXD_ADDR").ok())
        .unwrap_or_else(|| format!("127.0.0.1:{}", orchard_core::INDEXD_PORT))
        .parse()?;
    if let Some(relays) = &relays {
        // resolve_set reads ORCHARD_RELAYS ahead of the settings file,
        // so the flag lands in the environment. Rust marks set_var
        // unsafe because a concurrent reader is UB; none is possible
        // here: the relay supervisor and the crawlers that could read
        // it all start inside serve(), below, which runs after this.
        unsafe { std::env::set_var("ORCHARD_RELAYS", relays) };
    }
    if public_url.is_none() {
        public_url = std::env::var("ORCHARD_PUBLIC_URL").ok();
    }

    let catalog = load_catalog(catalog_path)?;
    let settings = settings_handle();
    let sets = orchard_indexd::relay_sets(&settings);
    if !sets.events.is_empty() {
        println!("subscribing to relays: {}", sets.events.join(", "));
    }

    let cache = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".local/share"))
        })
        .map(|data| data.join("orchard/nostr-events.json"));

    println!("orchard-indexd serving on http://{addr}");
    orchard_indexd::serve(addr, Arc::new(catalog), public_url, settings, cache).await
}
