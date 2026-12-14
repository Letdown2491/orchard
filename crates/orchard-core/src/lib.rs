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
pub use ids::is_valid_app_id;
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
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let clean = url
        .chars()
        .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '<' | '>' | '`'));
    (clean && !host.is_empty() && !host.starts_with('@')).then_some(url)
}

/// Whether an address is on the public internet: not this machine, the
/// local network, link-local (where cloud metadata services answer), or
/// any other reserved range. Images a publisher names are fetched only
/// from public addresses.
pub fn is_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || a == 0
                || a >= 240
                // shared address space (carrier NAT)
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80)
        }
    }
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
            " https://a.example",
        ] {
            assert_eq!(web_link(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn private_and_reserved_addresses_are_not_public() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(!is_public_ip(private.parse().unwrap()), "{private}");
        }
        for public in ["1.1.1.1", "140.82.112.3", "2606:4700::1111"] {
            assert!(is_public_ip(public.parse().unwrap()), "{public}");
        }
    }
}
