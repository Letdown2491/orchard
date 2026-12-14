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
