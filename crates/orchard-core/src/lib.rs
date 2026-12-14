//! # orchard-core
//!
//! Domain types and verification logic shared by every Orchard component:
//! the catalog model ([`model`]), the AppStream ingest ([`appstream`]), the
//! OCI artifact verifier ([`oci`]), and the permission translator
//! ([`permissions`]).

pub mod appstream;
pub mod ids;
pub mod model;
pub mod oci;
pub mod oci_asset;
pub mod permissions;
pub mod proof;
pub mod settings;

pub use appstream::*;
pub use ids::{is_hex64, is_valid_app_id};
pub use model::*;
pub use oci::*;
pub use permissions::*;
pub use settings::{Settings, SettingsHandle};

/// The platform tag of the machine we run on, e.g. `linux-x86_64`.
/// This is the resolution key for releases and assets: a listing may
/// declare coverage for many platforms, and the device picks the
/// artifact built for its own.
pub fn host_platform() -> String {
    format!("linux-{}", std::env::consts::ARCH)
}

/// Where indexd listens: the client's own, and a hosted one behind its
/// reverse proxy.
pub const INDEXD_PORT: u16 = 7780;

/// A publisher's link (homepage, repository, icon, screenshot) when it is
/// a plain web address: http or https, a host, and nothing a page or a
/// command line could read as more than one URL. Anything else, such as
/// `javascript:` or `file:`, is no link at all.
pub fn web_link(url: &str) -> Option<&str> {
    // lowercase scheme and the host right after it: what readers see
    // is what gets opened (a parser would read `https:///path` as host
    // `path`)
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    // no user part either: `https://github.com@evil.example/` reads as
    // one host and opens another
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let clean = url
        .chars()
        .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '<' | '>' | '`'));
    (clean && oci::web_url(url).is_some()).then_some(url)
}

/// A listing's repository as a web link. A git repository on Nostr
/// (`nostr://<npub>/<relay>/<name>`, as ngit writes it) opens in
/// gitworkshop.dev's web view, as other ngit listings already link it,
/// rather than in whatever handles `nostr:` on the reader's machine.
pub fn repository_link(url: &str) -> Option<String> {
    let link = match url.strip_prefix("nostr://") {
        Some(path) => format!("https://gitworkshop.dev/{path}"),
        None => url.to_string(),
    };
    web_link(&link).is_some().then_some(link)
}

/// A flatpak application ref: `app/<id>/<arch>/<branch>`. An empty
/// branch gives the prefix every branch of that app and arch shares.
pub fn app_ref(app_id: &str, arch: &str, branch: &str) -> String {
    format!("app/{app_id}/{arch}/{branch}")
}

/// Seconds since the Unix epoch, 0 if the clock reads before it.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The deploy branch of a channel or branch name: `stable`, `main` and
/// no name mean the stable branch; anything else names its own. The
/// publisher signs by this rule and the client resolves by it.
pub fn canonical_branch(name: Option<&str>) -> String {
    match name {
        None | Some("stable") | Some("main") => "stable".into(),
        Some(other) => other.to_string(),
    }
}

/// The host architecture alone (`x86_64`, `aarch64`), as it appears
/// inside a flatpak ref.
pub fn host_ref_arch() -> String {
    std::env::consts::ARCH.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_addresses_are_links() {
        for good in [
            "https://example.com",
            "http://example.com/a?b=c#d",
            "https://github.com/owner/repo",
        ] {
            assert_eq!(web_link(good), Some(good));
        }
        for bad in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "smb://host/share",
            "JAVASCRIPT:alert(1)",
            "https://",
            "https:///path",
            "https://@evil",
            "https://a.example/\"onmouseover=x",
            "https://a.example/ --flag",
            "https://a.example/\n",
            "https://github.com@evil.example/",
            "https://user:pass@a.example/",
            " https://a.example",
        ] {
            assert_eq!(web_link(bad), None, "{bad:?}");
        }
    }
}
