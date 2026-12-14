//! Orchard: the permissionless Flatpak store client.
//!
//! MVP: browse and search the Flathub catalog (from the local AppStream),
//! plus the Orchard channel (publisher apps from the catalog served by the
//! in-process indexd), with digest-verified direct OCI installs and a
//! finish-args permissions viewer. Other enabled flatpak remotes ingest
//! as channels alongside Flathub through the same local AppStream reader.

mod assets;
mod cache;
mod journal;
mod line_edit;
mod qr;
mod store;
mod ui;

use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

use crate::store::{INDEXD_PORT, StoreRoot};
use orchard_flatpak::OutputWithin as _;

/// Where indexd listens inside the client process. The client is the remote.
pub fn indexd_addr() -> std::net::SocketAddr {
    std::net::SocketAddr::from(([127, 0, 0, 1], INDEXD_PORT))
}

/// Set once this process holds the indexd port. Until then (or ever,
/// when another program holds it) nothing on that port is ours, so the
/// client reads none of it.
static INDEXD_BOUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The URL of `path` on this session's own indexd, or None when this
/// process doesn't hold the port: whatever answers there then is some
/// other program, and its catalog, pins and index must not be trusted.
pub fn indexd_url(path: &str) -> Option<String> {
    INDEXD_BOUND
        .load(std::sync::atomic::Ordering::Acquire)
        .then(|| format!("http://{}{path}", indexd_addr()))
}

/// The secret a cache clear presents to this session's indexd.
pub fn clear_secret() -> &'static str {
    static SECRET: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SECRET.get_or_init(|| {
        nostr::prelude::Keys::generate()
            .secret_key()
            .to_secret_hex()
    })
}

/// Bind the indexd port, retrying briefly while a previous session's
/// socket drains.
fn bind_indexd() -> std::io::Result<std::net::TcpListener> {
    let mut attempt = 0;
    loop {
        match std::net::TcpListener::bind(indexd_addr()) {
            Ok(listener) => return Ok(listener),
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse && attempt < 20 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            Err(err) => return Err(err),
        }
    }
}

/// Start indexd on a port this process has bound itself, with its own
/// tokio runtime, and point the `orchard` flatpak remote at it. When the
/// port is taken, indexd doesn't start, the client reads nothing from
/// the port, and the remote is disabled: another program answering
/// there could otherwise serve the catalog and every update.
fn start_indexd(catalog: orchard_core::CatalogFile, settings: orchard_core::SettingsHandle) {
    let listener = match bind_indexd().and_then(|listener| {
        listener.set_nonblocking(true)?;
        Ok(listener)
    }) {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!(
                "indexd could not take {}: {err}; the Orchard channel and remote stay off",
                indexd_addr()
            );
            std::thread::spawn(|| {
                let _ = orchard_flatpak::disable_oci_remote()
                    .output_within(orchard_flatpak::QUERY_TIMEOUT);
            });
            return;
        }
    };
    INDEXD_BOUND.store(true, std::sync::atomic::Ordering::Release);
    std::thread::Builder::new()
        .name("orchard-indexd".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    eprintln!("indexd runtime failed to start: {err}");
                    return;
                }
            };
            let cache = crate::cache::events_cache_path();
            // the settings handle stays live: relay edits in the
            // client's settings page reach the relay session and the
            // crawlers within a second, no restart
            let served = runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener)?;
                orchard_indexd::serve_on(
                    listener,
                    std::sync::Arc::new(catalog),
                    format!("http://{}", indexd_addr()),
                    settings,
                    cache,
                    Some(clear_secret().to_string()),
                )
                .await
            });
            if let Err(err) = served {
                eprintln!("indexd failed: {err:#}");
            }
        })
        .expect("failed to spawn indexd thread");

    // Issue #7, the bulk seam: the shim is a real flatpak remote, so
    // `flatpak install orchard/...` and GNOME Software see Orchard's
    // apps. Added if missing, then pointed at this session's port and
    // enabled (a same-named remote added by hand is taken back), and
    // disabled again when the app quits. Off the startup path: a
    // failure leaves the client working through its own plumbing.
    std::thread::Builder::new()
        .name("flatpak-remote".into())
        .spawn(|| {
            let url = format!("oci+http://{}", indexd_addr());
            for mut cmd in [
                orchard_flatpak::ensure_oci_remote(&url),
                orchard_flatpak::point_oci_remote(&url),
            ] {
                match cmd.output_within(orchard_flatpak::QUERY_TIMEOUT) {
                    Ok(output) if output.status.success() => {}
                    Ok(output) => eprintln!(
                        "flatpak remote setup failed ({}): {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                    Err(err) => eprintln!("flatpak remote setup failed: {err}"),
                }
            }
            println!("flatpak remote ready: {url}");
        })
        .expect("failed to spawn flatpak-remote thread");
}

/// Catalog file candidates, mirroring indexd's standalone runner.
pub fn catalog_file_paths() -> Vec<std::path::PathBuf> {
    let mut paths = Vec::new();
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.ancestors().nth(2).map(|a| a.to_path_buf()))
    {
        paths.push(exe_dir.join("demo/catalog.json"));
    }
    paths.push("demo/catalog.json".into());
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(std::path::PathBuf::from(home).join("Documents/orchard/demo/catalog.json"));
    }
    if let Some(data) = std::env::var_os("XDG_DATA_HOME") {
        paths.push(std::path::PathBuf::from(data).join("orchard/catalog.json"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(std::path::PathBuf::from(home).join(".local/share/orchard/catalog.json"));
    }
    paths
}

fn main() {
    // first, before any thread: the client's lines and its children's
    // carry its own journal identifier, not the launching shell's
    journal::reattach();
    // The catalog file seeds indexd's base document (dev checkout:
    // the demo app rides along under the relay feed). The server
    // itself starts unconditionally: its relay threads are what turn
    // relay events into catalog rows, and profiles and the graph
    // live there too. A real install has no seed file and an empty
    // base; gating the server on one would strand the whole Orchard
    // channel on a demo artifact.
    let seed_catalog = catalog_file_paths().iter().find_map(|path| {
        let bytes = std::fs::read(path).ok()?;
        serde_json::from_slice::<orchard_core::CatalogFile>(&bytes).ok()
    });
    let settings = orchard_core::SettingsHandle::load_default();
    start_indexd(
        seed_catalog.unwrap_or(orchard_core::CatalogFile {
            version: 1,
            apps: Vec::new(),
        }),
        settings.clone(),
    );
    let settings_for_root = settings.clone();
    // a scheme-handler launch: the desktop environment hands an
    // `orchard://` URL over as argv when a link is opened
    let deep_link = std::env::args()
        .skip(1)
        .find(|arg| arg.starts_with("orchard://"));

    gpui_platform::application()
        .with_assets(assets::Assets)
        .run(move |cx: &mut App| {
            // Establish the palette seam: defaults today, wallpaper-derived
            // palettes later swap this wholesale.
            crate::ui::apply_palette(&crate::ui::Palette::default());
            let bounds = Bounds::centered(None, size(px(1100.), px(720.)), cx);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("Orchard".into()),
                        ..Default::default()
                    }),
                    app_id: Some("rocks.orchard.Orchard".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    let settings = settings_for_root.clone();
                    let root = cx.new(|cx| StoreRoot::new(cx, settings));
                    // a link launch opens the linked app's page
                    // directly; an ordinary launch lands on the list
                    if let Some(url) = &deep_link {
                        root.update(cx, |root, cx| root.open_deep_link(url, cx));
                    }
                    // Keyboard lives on the root from the start (type to search).
                    let focus = root.read(cx).focus_handle.clone();
                    window.focus(&focus, cx);
                    root
                },
            );
            // the last window closing ends the app, and the remote goes
            // off with it: no session, nothing trustworthy on the port
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.on_app_quit(|_| async {
                if crate::indexd_url("").is_some() {
                    let _ = orchard_flatpak::disable_oci_remote().spawn();
                }
            })
            .detach();
            // dropping the task would cancel the window
            cx.spawn(async move |cx| match window.await {
                Ok(_) => cx.update(|cx| cx.activate(true)),
                Err(err) => {
                    eprintln!("failed to open the Orchard window: {err:#}");
                    std::process::exit(1);
                }
            })
            .detach();
        });
}
