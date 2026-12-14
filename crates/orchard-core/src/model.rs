//! Catalog domain model.
//!
//! These types are the shared vocabulary between the Nostr event layer (M3),
//! the local index shim ([`orchard_indexd`]), and the GPUI client. They are
//! intentionally transport-agnostic: a `Listing` can be built from a Nostr
//! event, from Flathub AppStream, or from a test fixture.

use serde::{Deserialize, Serialize};

/// Flatpak application id, e.g. `org.gnome.Polari`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AppId(pub String);

impl AppId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A publisher, identified by their Nostr public key.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Publisher {
    /// Nostr pubkey (hex or npub; normalize later, M3 decision).
    pub pubkey: String,
    /// nip05 address (e.g. `name@example.com`), the analog of Flathub's
    /// "verified" badge. `Some` only after the client validated it.
    pub nip05: Option<String>,
}

/// Which channel an app belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Ingested read-only from the user's flathub remote.
    Reviewed,
    /// Published through Orchard's permissionless Nostr protocol.
    PublisherVerified,
}

/// A pointer to an OCI artifact holding the app. The digest is the thing the
/// client verifies before install; the tag is just a convenience.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    /// e.g. `ghcr.io`
    pub registry: String,
    /// e.g. `owner/repo`
    pub repository: String,
    pub tag: Option<String>,
    /// `sha256:…`. MUST match the registry manifest, else refuse to install.
    pub digest: Option<String>,
}

/// A published release of an app.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    pub artifact: ArtifactRef,
    pub notes: Option<String>,
    pub published_at: i64,
}

/// One channel's installable pick for this machine: what the detail
/// page's dropdown installs when the row's default is not the one
/// wanted. The channel name doubles as the flatpak branch (`stable`,
/// `main`, and no channel all mean the stable branch, so the pick's
/// channel is always the deploy branch).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelPick {
    /// The channel (and deploy branch): `stable`, `beta`, ...
    pub channel: String,
    pub version: String,
    /// Pinned manifest digest, `sha256:…`.
    #[serde(default)]
    pub digest: Option<String>,
    /// Artifact location: an HTTP(S) manifest URL, local OCI layout,
    /// or registry reference.
    pub location: String,
    /// Config/layer assets referenced by this release; None is a
    /// legacy artifact.
    #[serde(default)]
    pub oci_assets: Option<Vec<crate::oci_asset::BlobAsset>>,
    #[serde(default)]
    pub published_at: i64,
    #[serde(default)]
    pub notes: Option<String>,
}

fn default_branch() -> String {
    "stable".into()
}

/// A complete app listing as shown in the catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listing {
    pub app_id: AppId,
    pub name: String,
    pub summary: String,
    pub description: Option<String>,
    pub icon_url: Option<String>,
    pub publisher: Publisher,
    pub channel: Channel,
    /// Latest first, empty until the first release event is seen.
    pub releases: Vec<Release>,
}

/// The MVP catalog transport: a JSON document with the same information the
/// Nostr events will carry, one entry per published app. When the Nostr read
/// path lands (M3) this becomes a projection of kind 30063/30064 events and
/// the schema below is the event payload contract, so the client code does
/// not change shape.
///
/// Served by `orchard-indexd` at `/v1/catalog` and read by the client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogFile {
    pub version: u32,
    pub apps: Vec<CatalogApp>,
}

/// One user review (kind 30065). Replaceable per (pubkey, app id): a
/// reviewer edits by republishing, so one identity holds at most one
/// review per app. Author name fields resolve from the author's kind 0
/// profile when the feed has seen one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Review {
    pub app_id: String,
    pub pubkey: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub nip05: Option<String>,
    /// 0.0 to 5.0, one decimal. Absent: text-only review.
    #[serde(default)]
    pub rating: Option<f32>,
    pub content: String,
    pub created_at: i64,
}

/// The reviews transport: served by `orchard-indexd` at `/v1/reviews` and
/// read by the client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewsFile {
    pub version: u32,
    pub reviews: Vec<Review>,
    /// The earliest event indexd has on record per reviewer pubkey,
    /// unix seconds. Reviews from keys first seen under a week ago are
    /// marked in the client; absence means unknown age, never new.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub first_seen: std::collections::BTreeMap<String, u64>,
}

/// The reviewer contact-list graph: served by `orchard-indexd` at
/// `/v1/graph`, read by the client. Public data on purpose: the
/// client computes personal distance (who is two steps away) from it
/// locally, so the server never learns who is asking.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphFile {
    pub version: u32,
    /// Reviewer pubkey -> the pubkeys their newest kind 3 follows.
    pub graph: std::collections::BTreeMap<String, Vec<String>>,
}

/// The profiles transport: the raw kind 0 metadata each author last
/// signed, served by `orchard-indexd` at `/v1/profiles`. Raw on
/// purpose: kind 0 is replaceable, so a client that republishes a
/// subset of the fields would drop the rest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfilesFile {
    pub version: u32,
    /// pubkey -> the metadata JSON as signed.
    pub profiles: std::collections::BTreeMap<String, String>,
}

/// The client's private memory of which publisher keys it has seen
/// per app id: the continuity record behind the new-key disclosure.
/// Rotation is legitimate; the disclosure is a fact, not a verdict.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContinuityFile {
    pub version: u32,
    /// app id -> the publisher keys seen for it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub apps: std::collections::BTreeMap<String, ContinuityKeys>,
    /// app id -> the publisher key whose artifact is deployed, recorded
    /// once a job has finished deploying it (an install, update or
    /// replace that did its work): the update path compares the row's
    /// key against it to warn about updates from a new key.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub installed_from: std::collections::BTreeMap<String, String>,
}

/// The keys seen for one app id, and the ones already disclosed as a
/// change (the fact sticks: a disclosure is not un-seen).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ContinuityKeys {
    /// Every publisher key ever seen for the app id, discovery order.
    pub keys: Vec<String>,
    /// Keys this client flagged as a change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flagged: Vec<String>,
}

/// One published app in the MVP catalog: a [Listing] plus its latest [Release].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogApp {
    pub app_id: String,
    pub name: String,
    pub summary: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub categories: Vec<String>,
    /// Screenshot image URLs, best first, from the listing's
    /// `screenshot` tags.
    #[serde(default)]
    pub screenshots: Vec<String>,
    pub publisher: Publisher,
    pub version: String,
    /// Platform tags the listing claims coverage for, e.g.
    /// `linux-x86_64`. A version of `""` means the chain exists but
    /// nothing installable for this machine; the platforms say what
    /// was built.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// Full flatpak ref, e.g. `app/com.example.Hello/x86_64/stable`.
    /// The branch segment is the default pick's channel.
    pub flatpak_ref: String,
    /// The default pick's deploy branch: `stable` (also for the
    /// `main` channel name), or another channel's name.
    #[serde(default = "default_branch")]
    pub branch: String,
    /// Every channel's pick for this machine except the default (the
    /// top-level fields carry the default): stable first, then the
    /// others by newest release. Empty for a stable-only publisher.
    #[serde(default)]
    pub channels: Vec<ChannelPick>,
    /// Artifact location: an HTTP(S) manifest URL, local OCI layout, or registry reference.
    pub location: String,
    /// Pinned manifest digest, `sha256:…`.
    #[serde(default)]
    pub digest: Option<String>,
    /// Config/layer assets referenced by this release; None is a legacy artifact.
    #[serde(default)]
    pub oci_assets: Option<Vec<crate::oci_asset::BlobAsset>>,
    /// The project's source repository, the listing's `repository` tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// The project's homepage, the listing's `h` tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    /// Flatpak metadata ini, for the permissions viewer.
    #[serde(default)]
    pub metadata: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub published_at: i64,
    /// Every earlier publisher of this app id that signed a migration
    /// statement naming this row's publisher, longest-known first: the
    /// difference between an authorized handover and an unexplained new
    /// key. All of them, so a stranger's statement cannot push out the
    /// real one; a reader trusts only a key it already knew.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handed_over_from: Vec<String>,
    /// The chosen build carries no platform tag (an asset from before
    /// tags existed). It installs where it can, but a per-architecture
    /// index offers it only as x86_64, the one architecture published
    /// then. Not part of the document.
    #[serde(skip)]
    pub untagged_build: bool,
}

/// Which half of the store an app came from, for badges and install routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A classic flatpak remote: GPG-signed AppStream metadata the
    /// client reads locally. Flathub is the built-in; other enabled
    /// remotes ingest as channels alongside it, and the row's remote
    /// name ([`StoreApp::remote`]) routes its install and queries.
    Reviewed,
    /// An Orchard catalog: permissionless, publisher-owned, digest-pinned.
    Publisher,
}

/// The merged, UI-facing app record. One of these per row in the client,
/// whether it came from AppStream (reviewed) or the Orchard catalog.
#[derive(Debug, Clone)]
pub struct StoreApp {
    pub app_id: String,
    pub name: String,
    pub summary: String,
    pub description: Option<String>,
    pub version: Option<String>,
    /// Latest release date, `YYYY-MM-DD` (reviewed channel).
    pub release_date: Option<String>,
    /// Project homepage URL (reviewed channel or the listing's `h` tag).
    pub homepage: Option<String>,
    /// The developer's display string from AppStream (reviewed
    /// channel). A claim, not an identity: navigation only.
    pub developer: Option<String>,
    /// Project source repository URL (publisher channel, `repository` tag).
    pub repository: Option<String>,
    pub license: Option<String>,
    pub source: Source,
    /// The flatpak remote a reviewed row's AppStream came from:
    /// installs, metadata, and updates route through it. None on
    /// publisher rows.
    pub remote: Option<String>,
    pub icon_path: Option<std::path::PathBuf>,
    pub icon_url: Option<String>,
    pub categories: Vec<String>,
    /// Screenshot image URLs, best first (reviewed channel).
    pub screenshots: Vec<String>,
    /// Publisher pubkey (publisher channel only).
    pub publisher: Option<String>,
    /// Flatpak metadata ini (publisher channel only).
    pub metadata: Option<String>,
    /// Artifact location string (publisher channel only).
    pub location: Option<String>,
    /// Pinned digest (publisher channel only).
    pub pinned_digest: Option<String>,
    pub oci_assets: Option<Vec<crate::oci_asset::BlobAsset>>,
    /// Earlier publishers of this app id that handed it to this row's
    /// publisher, longest-known first (publisher channel only).
    pub handed_over_from: Vec<String>,
    /// Platform tags the listing claims (publisher channel only).
    /// Empty: unknown or reviewed channel.
    pub platforms: Vec<String>,
    /// The newest arrived release's signed event time, seconds since
    /// the epoch (publisher channel only). Zero: no release, or the
    /// reviewed channel (which carries a date, not a time).
    pub published_at: i64,
    /// The default pick's deploy branch (publisher channel only):
    /// `stable`, or another channel's name. None: reviewed channel.
    pub branch: Option<String>,
    /// Other channels' picks besides the default (publisher channel
    /// only): the detail page's dropdown.
    pub channels: Vec<ChannelPick>,
}

impl StoreApp {
    pub fn from_appstream(app: &crate::appstream::AppstreamApp, remote: &str) -> Self {
        StoreApp {
            app_id: app.id.clone(),
            name: app.name.clone(),
            summary: app.summary.clone(),
            description: app.description.clone(),
            version: app.version.clone(),
            release_date: app.release_date.clone(),
            homepage: app.homepage.clone(),
            developer: app.developer.clone(),
            repository: None,
            license: app.license.clone(),
            source: Source::Reviewed,
            remote: Some(remote.to_string()),
            icon_path: app.icon_path.clone(),
            icon_url: app.icon_url.clone(),
            categories: app.categories.clone(),
            screenshots: app.screenshots.clone(),
            publisher: None,
            metadata: None,
            location: None,
            pinned_digest: None,
            oci_assets: None,
            handed_over_from: Vec::new(),
            platforms: Vec::new(),
            published_at: 0,
            branch: None,
            channels: Vec::new(),
        }
    }

    pub fn from_catalog(app: &CatalogApp) -> Self {
        StoreApp {
            app_id: app.app_id.clone(),
            name: app.name.clone(),
            summary: app.summary.clone(),
            description: app.description.clone(),
            version: (!app.version.is_empty()).then(|| app.version.clone()),
            // the newest release's signed event time ranks the row
            // like any other channel's; the list's arrived-only rule
            // governs a pre-listed future stamp the same way it
            // governs AppStream's. Zero (no release) stays undated.
            release_date: (app.published_at > 0)
                .then(|| crate::appstream::iso_date(app.published_at)),
            homepage: app.homepage.clone(),
            developer: None,
            repository: app.repository.clone(),
            license: None,
            source: Source::Publisher,
            remote: None,
            icon_path: None,
            icon_url: app.icon_url.clone(),
            categories: app.categories.clone(),
            screenshots: app.screenshots.clone(),
            publisher: Some(app.publisher.pubkey.clone()),
            metadata: app.metadata.clone(),
            location: Some(app.location.clone()),
            pinned_digest: app.digest.clone(),
            oci_assets: app.oci_assets.clone(),
            handed_over_from: app.handed_over_from.clone(),
            platforms: app.platforms.clone(),
            published_at: app.published_at,
            branch: Some(app.branch.clone()),
            channels: app.channels.clone(),
        }
    }
}

/// A classic-remote channel the store renders: the built-in Flathub,
/// plus every other enabled remote whose AppStream the client could
/// read. Enumeration lives in the client; the type here is what the
/// UI and the routing helpers share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteChannel {
    /// The flatpak remote name: the key installs, metadata queries,
    /// and updates route through.
    pub remote: String,
    /// The remote's display title ("Flathub"), from `flatpak
    /// remotes`; the remote name when it ships none.
    pub title: String,
    /// True when the remote exists only in the user installation:
    /// its queries target `--user`, not the polkit-gated system
    /// install.
    pub user_scope: bool,
}
