//! Minimal OCI artifact access for verification and install.
//!
//! HTTP manifest assets use the same manifest pin as registry references.
//! OCI layouts and registry references are pinned by manifest digest. The client
//! fetches the manifest from the artifact's location, hashes it, and refuses
//! to proceed when the hash differs from the catalog pin. This module speaks
//! just enough of the container ecosystem to do that:
//!
//! - `docker://<registry>/<repo>:<tag>`: the Docker Registry v2 HTTP API
//!   (`/v2/<repo>/manifests/<ref>`, `/v2/<repo>/blobs/<digest>`), which is
//!   what flatpak's own OCI support uses under the hood. Anonymous pulls
//!   work everywhere we ship to: no-auth registries directly, and
//!   token-authenticated ones (ghcr, Docker Hub, quay) through the
//!   standard challenge flow (a 401 with `WWW-Authenticate: Bearer`
//!   names a token endpoint; an anonymous token fetch and retry).
//! - `oci:<dir>`: a local OCI image layout (what `skopeo copy ... oci:` and
//!   podman push produce), which is also flatpak's zero-setup install path.
//!
//! Format notes, validated against flatpak 1.18 sources and a live Fedora
//! registry image: image config labels (capital-L `Labels`) carry
//! `org.flatpak.ref` (required by flatpak), `org.flatpak.metadata` (the app
//! ini), and optional sizes; a manifest may be a per-arch manifest or an
//! image index with a `platform` per entry.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow, bail};
use sha2::{Digest as _, Sha256};

/// Accept header for manifest fetches: OCI and Docker manifest/index types.
pub const MANIFEST_ACCEPT: &str = "application/vnd.oci.image.manifest.v1+json, \
     application/vnd.docker.distribution.manifest.v2+json, \
     application/vnd.oci.image.index.v1+json, \
     application/vnd.docker.distribution.manifest.list.v2+json";

/// What a successful verification learned about an artifact.
#[derive(Debug, Clone)]
pub struct VerifyReport {
    /// Manifest digest actually seen, `sha256:<hex>`.
    pub digest: String,
    /// Bytes of the (possibly per-arch selected) manifest.
    pub manifest_size: u64,
    /// `org.flatpak.ref` from the image config labels, if present.
    pub flatpak_ref: Option<String>,
    /// `org.flatpak.metadata` from the image config labels, if present.
    pub metadata: Option<String>,
    /// `org.flatpak.installed-size` label, bytes, if present.
    pub installed_size: Option<u64>,
    /// Sum of layer descriptor sizes, bytes.
    pub download_size: u64,
    /// Digest of the image config blob (which carries the labels).
    pub config_digest: Option<String>,
}

/// Hex sha256 of bytes, `sha256:`-prefixed like OCI digests.
pub fn sha256_digest(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// Where an installable artifact lives, parsed from a location string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// A NIP-82 OCI manifest on Blossom; child blobs are sibling hash URLs.
    ManifestUrl(String),
    /// A local OCI image layout directory, e.g. `oci:/path/to/layout`.
    OciDir(PathBuf),
    /// A registry exposed via the Docker v2 API, e.g.
    /// `docker://ghcr.io/owner/repo:tag` or the digest form
    /// `docker://ghcr.io/owner/repo@sha256:<hex>` (tag optional; the
    /// digest pin also rides alongside in the catalog). The registry
    /// part may carry an explicit scheme (`docker://https://…`):
    /// otherwise localhost registries use http and everything else
    /// https.
    Registry {
        registry: String,
        repository: String,
        tag: Option<String>,
        digest: Option<String>,
        scheme: Option<String>,
    },
    /// A plain HTTPS URL serving one flatpak bundle file (the
    /// Zapstore-shaped asset location: blossom and friends host the
    /// bytes content-addressed by the sha256 the event pins).
    Https { url: String },
}

impl Location {
    pub fn parse(s: &str) -> Result<Self> {
        if let Some(rest) = s.strip_prefix("oci:") {
            if rest.is_empty() {
                bail!("oci: location needs a path");
            }
            return Ok(Location::OciDir(PathBuf::from(rest)));
        }
        if let Some(rest) = s.strip_prefix("docker://") {
            // An @digest ref is the artifact's identity, immutable: split
            // it off first so the tag logic below cannot eat it.
            let (rest, digest) = match rest.rfind('@') {
                Some(at) => (&rest[..at], Some(rest[at + 1..].to_string())),
                None => (rest, None),
            };
            // an explicit scheme wins over the localhost default; it
            // must be stripped before the slash split
            let (scheme, rest) = match rest {
                r if let Some(host) = r.strip_prefix("http://") => (Some("http"), host),
                r if let Some(host) = r.strip_prefix("https://") => (Some("https"), host),
                r => (None, r),
            };
            // Registry = up to the first slash; the tag is a trailing colon
            // in the repository part (a registry port lives before it).
            let (registry, repository) = rest
                .split_once('/')
                .ok_or_else(|| anyhow!("docker:// location needs <registry>/<repo>: {s}"))?;
            let (repository, tag) = match repository.rfind(':') {
                Some(i) => (&repository[..i], Some(repository[i + 1..].to_string())),
                None => (repository, None),
            };
            if registry.is_empty() || repository.is_empty() {
                bail!("malformed docker:// location: {s}");
            }
            return Ok(Location::Registry {
                registry: registry.to_string(),
                repository: repository.to_string(),
                tag,
                digest,
                scheme: scheme.map(str::to_string),
            });
        }
        // A bare https/http URL: a bundle file served by the
        // publisher's own host (or a blob mirror). Anything the
        // docker:// branch above can claim is already gone.
        if s.starts_with("https://") || s.starts_with("http://") {
            return Ok(Location::Https { url: s.to_string() });
        }
        bail!("unsupported artifact location {s:?} (want oci:, docker:// or https://)")
    }

    /// What to hand to `flatpak install` as the image location. The
    /// digest form when we have it: flatpak then pulls the exact bytes
    /// that were verified, not whatever the tag points at now.
    /// (Registry artifacts the client installs go through
    /// [download_layout] instead: flatpak's docker:// path cannot
    /// authenticate, so the client fetches the layout and installs
    /// from `oci:`.)
    pub fn install_arg(&self) -> String {
        match self {
            Location::ManifestUrl(url) => url.clone(),
            Location::OciDir(path) => format!("oci:{}", path.display()),
            Location::Registry {
                registry,
                repository,
                tag,
                digest,
                scheme: _,
            } => {
                let repo = if registry.contains('/') {
                    repository.to_string()
                } else {
                    format!("{registry}/{repository}")
                };
                if let Some(digest) = digest {
                    format!("docker://{repo}@{digest}")
                } else {
                    match tag {
                        Some(tag) => format!("docker://{repo}:{tag}"),
                        None => format!("docker://{repo}"),
                    }
                }
            }
            Location::Https { url } => url.clone(),
        }
    }
}

/// Fetch and verify an artifact. `pinned_digest`, when set, must match the
/// manifest digest actually served.
pub fn verify(location: &Location, pinned_digest: Option<&str>) -> Result<VerifyReport> {
    match location {
        Location::ManifestUrl(url) => {
            let pin = pinned_digest.context("manifest asset requires a SHA-256 pin")?;
            let bytes = read_body(agent_for(url)?.get(url).call()?.into_reader(), url)?;
            let digest = sha256_digest(&bytes);
            check_pin(Some(pin), &digest)?;
            let mut report = report_from_manifest(&bytes, &digest)?;
            report.manifest_size = bytes.len() as u64;
            if let Some(config) = &report.config_digest {
                let config_url = blossom_blob_url(url, config)?;
                let bytes = read_body(
                    agent_for(&config_url)?
                        .get(&config_url)
                        .call()?
                        .into_reader(),
                    &config_url,
                )?;
                check_pin(Some(config), &sha256_digest(&bytes))?;
                apply_config_labels(&bytes, &mut report);
            }
            Ok(report)
        }
        Location::OciDir(dir) => verify_local(dir, pinned_digest),
        Location::Https { url: _ } => {
            bail!("a bundle location verifies against its destination file; use verify_bundle")
        }
        Location::Registry {
            registry,
            repository,
            tag,
            digest,
            scheme,
        } => {
            // the location's own digest, when present, is the strongest
            // pin and must agree with the catalog's
            if let (Some(located), Some(pinned)) = (digest.as_deref(), pinned_digest)
                && !located.eq_ignore_ascii_case(pinned)
            {
                bail!("artifact location pins {located}, catalog pins {pinned}");
            }
            verify_registry(
                registry,
                repository,
                scheme.as_deref(),
                digest.as_deref().or(tag.as_deref()),
                pinned_digest,
            )
        }
    }
}

/// Verify a bundle-served artifact (the Zapstore-shaped https
/// location) into `dest`. The bundle is one opaque file, so the pin
/// is the whole contract: the bytes hash to `pinned_digest` or they
/// are refused; an unpinned bundle verifies nothing and is refused.
/// A cached `dest` is re-hashed rather than re-downloaded. Returns
/// the report with digest and sizes; the bundle header (ref, metadata
/// ini) is the flatpak crate's parse and the caller merges it in.
pub fn verify_bundle(url: &str, pinned_digest: Option<&str>, dest: &Path) -> Result<VerifyReport> {
    let pinned = pinned_digest.ok_or_else(|| {
        anyhow!("https artifact has no pinned digest: the event must carry the sha256")
    })?;
    if dest.is_file() {
        // a completed twin: stream-hash what is on disk (the bundle
        // is a hundred megabytes; it does not belong in RAM)
        let file =
            std::fs::File::open(dest).with_context(|| format!("reading {}", dest.display()))?;
        let mut reader = std::io::BufReader::with_capacity(64 * 1024, file);
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = std::io::Read::read(&mut reader, &mut buffer)
                .with_context(|| format!("reading {}", dest.display()))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            size += read as u64;
        }
        let digest = format!(
            "sha256:{}",
            hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        check_pin(Some(pinned), &digest)?;
        return Ok(bundle_report(&digest, size));
    }
    let response = agent_for(url)?
        .get(url)
        .call()
        .with_context(|| format!("fetching {url}"))?;
    let mut reader = response.into_reader();
    let tmp = dest.with_extension("part");
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let mut file =
        std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut reader, &mut buffer)
            .with_context(|| format!("reading body of {url}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
        file.write_all(&buffer[..read])
            .with_context(|| format!("writing {}", tmp.display()))?;
    }
    let digest = format!(
        "sha256:{}",
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    if let Err(err) = check_pin(Some(pinned), &digest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    std::fs::rename(&tmp, dest).with_context(|| format!("moving {} into place", tmp.display()))?;
    Ok(bundle_report(&digest, size))
}

fn bundle_report(digest: &str, size: u64) -> VerifyReport {
    VerifyReport {
        digest: digest.to_string(),
        manifest_size: size,
        flatpak_ref: None,
        metadata: None,
        installed_size: Some(size),
        download_size: size,
        config_digest: None,
    }
}

fn verify_local(dir: &Path, pinned: Option<&str>) -> Result<VerifyReport> {
    let index_path = dir.join("index.json");
    let index_bytes =
        std::fs::read(&index_path).with_context(|| format!("reading {}", index_path.display()))?;
    let index: serde_json::Value = serde_json::from_slice(&index_bytes)
        .with_context(|| format!("parsing {}", index_path.display()))?;
    let manifests = index
        .get("manifests")
        .and_then(|m| m.as_array())
        .ok_or_else(|| anyhow!("no manifests array in {}", index_path.display()))?;

    let entry = match manifests.len() {
        1 => &manifests[0],
        0 => bail!("empty index in {}", dir.display()),
        _ => bail!(
            "multiple manifests in {}; pass a reference (not supported yet)",
            dir.display()
        ),
    };
    let claimed = entry
        .get("digest")
        .and_then(|d| d.as_str())
        .ok_or_else(|| anyhow!("index entry without digest"))?;
    let bytes = read_local_blob(dir, claimed)?;
    let digest = sha256_digest(&bytes);
    check_pin(pinned, &digest)?;
    let mut report = report_from_manifest(&bytes, &digest)?;
    report.manifest_size = bytes.len() as u64;
    // The config blob carries the flatpak labels; read it locally with the
    // same integrity check the registry path gets from the digest URL.
    if let Some(config_digest) = report.config_digest.clone() {
        let config_bytes = read_local_blob(dir, &config_digest)?;
        apply_config_labels(&config_bytes, &mut report);
    }
    Ok(report)
}

fn verify_registry(
    registry: &str,
    repository: &str,
    scheme: Option<&str>,
    reference: Option<&str>,
    pinned: Option<&str>,
) -> Result<VerifyReport> {
    let base = registry_base(registry, scheme);
    let agent = agent_for(&base)?;
    let mut fetch = RegistryFetch::new(&agent, repository);
    let (manifest_bytes, digest) =
        resolve_manifest(&mut fetch, &base, repository, reference, pinned)?;
    let mut report = report_from_manifest(&manifest_bytes, &digest)?;
    report.manifest_size = manifest_bytes.len() as u64;
    // Config and layers come through the same registry.
    finish_registry_report(&mut fetch, &base, repository, &mut report)?;
    Ok(report)
}

/// The manifest bytes a registry reference resolves to. An explicit
/// reference rides as given; otherwise the pin (immutable, so what we
/// verify is exactly what the pin names); otherwise `latest`. A
/// reference that resolves to an index selects this machine's arch
/// entry. The pin check runs against the final manifest's digest.
fn resolve_manifest(
    fetch: &mut RegistryFetch<'_>,
    base: &str,
    repository: &str,
    reference: Option<&str>,
    pinned: Option<&str>,
) -> Result<(Vec<u8>, String)> {
    let reference = reference
        .map(str::to_string)
        .or_else(|| pinned.map(str::to_string))
        .unwrap_or_else(|| "latest".to_string());
    let url = format!("{base}/v2/{repository}/manifests/{reference}");
    let bytes = fetch.get(&url)?;

    // A tag may resolve to an index; select this machine's arch entry.
    let parsed: serde_json::Value =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing manifest from {url}"))?;
    if parsed.get("manifests").is_some() {
        let wanted = arch_names();
        let entry = parsed["manifests"]
            .as_array()
            .and_then(|list| {
                list.iter()
                    .find(|e| entry_arch(e).is_some_and(|a| wanted.contains(&a)))
            })
            .ok_or_else(|| anyhow!("no manifest for {:?} in index at {url}", wanted))?;
        let entry_digest = entry
            .get("digest")
            .and_then(|d| d.as_str())
            .ok_or_else(|| anyhow!("index entry without digest at {url}"))?;
        let manifest_url = format!("{base}/v2/{repository}/manifests/{entry_digest}");
        let manifest_bytes = fetch.get(&manifest_url)?;
        let digest = sha256_digest(&manifest_bytes);
        check_pin(pinned, &digest)?;
        return Ok((manifest_bytes, digest));
    }

    let digest = sha256_digest(&bytes);
    check_pin(pinned, &digest)?;
    Ok((bytes, digest))
}

/// Download a registry or Blossom artifact into a local OCI image layout under
/// `dest`: the manifest (checked against `pinned` before anything
/// large moves), then the config and layer blobs, each streamed and
/// hashed against its own digest. Ends with `index.json` and
/// `oci-layout`, the exact shape `flatpak install oci:<dir>` reads.
/// Returns the manifest digest. An `oci:` location is already local bytes.
pub fn download_layout(location: &Location, pinned: Option<&str>, dest: &Path) -> Result<String> {
    let (base, repository) = match location {
        Location::Registry {
            registry,
            repository,
            scheme,
            ..
        } => (
            registry_base(registry, scheme.as_deref()),
            repository.as_str(),
        ),
        Location::ManifestUrl(url) => (
            url.rsplit_once('/')
                .context("manifest URL has no parent")?
                .0
                .to_owned(),
            "",
        ),
        Location::OciDir(_) => bail!("location is already a local layout"),
        Location::Https { .. } => bail!("a bundle downloads through verify_bundle"),
    };
    let agent = agent_for(&base)?;
    let mut fetch = RegistryFetch::new(&agent, repository);
    let (manifest_bytes, digest) = match location {
        Location::Registry { digest, tag, .. } => resolve_manifest(
            &mut fetch,
            &base,
            repository,
            digest.as_deref().or(tag.as_deref()),
            pinned,
        )?,
        Location::ManifestUrl(url) => {
            let pin = pinned.context("manifest asset requires a SHA-256 pin")?;
            let bytes = read_body(agent.get(url).call()?.into_reader(), url)?;
            let digest = sha256_digest(&bytes);
            check_pin(Some(pin), &digest)?;
            (bytes, digest)
        }
        Location::OciDir(_) | Location::Https { .. } => {
            bail!("location does not support OCI manifest fetching")
        }
    };

    let parsed: serde_json::Value = serde_json::from_slice(&manifest_bytes)
        .with_context(|| format!("parsing manifest {digest}"))?;
    let config_digest = parsed["config"]["digest"]
        .as_str()
        .ok_or_else(|| anyhow!("manifest {digest} carries no config digest"))?;
    let layers: Vec<(String, u64)> = parsed["layers"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .filter_map(|layer| {
            let digest = layer.get("digest")?.as_str()?.to_string();
            let size = layer.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
            Some((digest, size))
        })
        .collect();

    // The layout is content-addressed by manifest digest: a completed
    // twin means a previous run got it all, and rename-in makes the
    // last step atomic.
    let staging = dest.with_extension("part");
    let _ = std::fs::remove_dir_all(&staging);
    let blobs = staging.join("blobs/sha256");
    std::fs::create_dir_all(&blobs).with_context(|| format!("creating {}", staging.display()))?;
    let result = (|| -> Result<()> {
        std::fs::write(
            blobs.join(digest.trim_start_matches("sha256:")),
            &manifest_bytes,
        )?;
        fetch_blob_to(&mut fetch, &base, repository, config_digest, &blobs)?;
        for (layer_digest, _size) in &layers {
            fetch_blob_to(&mut fetch, &base, repository, layer_digest, &blobs)?;
        }
        let index = serde_json::json!({
            "schemaVersion": 2,
            "manifests": [{
                "mediaType": parsed["mediaType"].as_str().unwrap_or(crate::oci_asset::MIME),
                "digest": digest,
                "size": manifest_bytes.len(),
            }],
        });
        std::fs::write(
            staging.join("index.json"),
            serde_json::to_vec_pretty(&index)?,
        )?;
        std::fs::write(
            staging.join("oci-layout"),
            "{\"imageLayoutVersion\":\"1.0.0\"}\n",
        )?;
        Ok(())
    })();
    match result {
        Ok(()) => {
            std::fs::rename(&staging, dest)
                .with_context(|| format!("moving {} into place", staging.display()))?;
            Ok(digest)
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(err)
        }
    }
}

/// Fetch one blob (config or layer) by digest into a layout's blob
/// directory, hashing the stream on the way: a byte that does not
/// match the digest it was named by never lands.
fn fetch_blob_to(
    fetch: &mut RegistryFetch<'_>,
    base: &str,
    repository: &str,
    digest: &str,
    blobs: &Path,
) -> Result<()> {
    let hex = crate::oci_asset::hash_hex(digest)?;
    let url = if repository.is_empty() {
        format!("{base}/{hex}")
    } else {
        format!("{base}/v2/{repository}/blobs/{digest}")
    };
    let response = fetch.get_response(&url)?;
    save_blob(response, &url, digest, blobs)
}

fn save_blob(response: ureq::Response, url: &str, digest: &str, blobs: &Path) -> Result<()> {
    let mut reader = response.into_reader();
    let final_path = blobs.join(digest.trim_start_matches("sha256:"));
    let tmp = final_path.with_extension("part");
    let mut file =
        std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut reader, &mut buffer)
            .with_context(|| format!("reading body of {url}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        file.write_all(&buffer[..read])
            .with_context(|| format!("writing {}", tmp.display()))?;
    }
    let hashed: String = format!(
        "sha256:{}",
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    if hashed != digest {
        let _ = std::fs::remove_file(&tmp);
        bail!("{url} served {hashed}, named {digest}");
    }
    std::fs::rename(&tmp, &final_path)
        .with_context(|| format!("moving {} into place", tmp.display()))?;
    Ok(())
}

fn finish_registry_report(
    fetch: &mut RegistryFetch<'_>,
    base: &str,
    repository: &str,
    report: &mut VerifyReport,
) -> Result<()> {
    // Layers are only reachable as blobs; we do not download them here
    // (flatpak does at install), but the config blob carries the labels.
    if let Some(config_digest) = report.config_digest.clone() {
        let url = format!("{base}/v2/{repository}/blobs/{config_digest}");
        let config_bytes = fetch.get(&url)?;
        check_pin(Some(&config_digest), &sha256_digest(&config_bytes))?;
        apply_config_labels(&config_bytes, report);
    }
    Ok(())
}

/// Split `<registry>/<repo>`, with an optional scheme in front, into the
/// registry's base URL and the repository. The URL a publisher pushes
/// to and the one it signs both come from here.
pub fn split_registry(registry_repo: &str) -> Result<(String, &str)> {
    let (scheme, rest) = match registry_repo.split_once("://") {
        Some((scheme @ ("http" | "https"), rest)) => (Some(scheme), rest),
        Some((scheme, _)) => bail!("registry scheme {scheme} is not http or https"),
        None => (None, registry_repo),
    };
    match rest.split_once('/') {
        Some((registry, repository)) if !registry.is_empty() && !repository.is_empty() => {
            Ok((registry_base(registry, scheme), repository))
        }
        _ => bail!("registry must be <registry>/<repo>, e.g. ghcr.io/owner/app"),
    }
}

/// Local registries speak plain http; everything else is https.
pub fn registry_base(registry: &str, scheme: Option<&str>) -> String {
    let scheme = scheme.map(str::to_string).unwrap_or_else(|| {
        let local = registry.starts_with("localhost:")
            || registry.starts_with("127.0.0.1:")
            || registry.starts_with("[::1]:");
        if local { "http" } else { "https" }.to_string()
    });
    format!("{scheme}://{registry}")
}

/// An HTTP status a fetch ended on, kept as a value so a caller can
/// tell a refusal from a digest mismatch without reading the message.
#[derive(Debug)]
struct FetchStatus {
    url: String,
    code: u16,
}

impl std::fmt::Display for FetchStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GET {}: status code {}", self.url, self.code)
    }
}

impl std::error::Error for FetchStatus {}

/// The status when a fetch failed because the server wouldn't serve it
/// to us: 401, 403 or 404 (registries answer any of them for a private
/// repository), from the content itself or the token endpoint. None
/// for everything else: a mismatch, a timeout, a server error.
pub fn refused_status(err: &anyhow::Error) -> Option<u16> {
    err.chain()
        .find_map(|cause| {
            cause
                .downcast_ref::<FetchStatus>()
                .map(|status| status.code)
                .or_else(|| match cause.downcast_ref::<ureq::Error>() {
                    Some(ureq::Error::Status(code, _)) => Some(*code),
                    _ => None,
                })
        })
        .filter(|code| matches!(code, 401 | 403 | 404))
}

/// A registry fetcher that speaks the standard token challenge. A 401
/// whose `WWW-Authenticate` advertises `Bearer realm="..."` is an
/// invitation to fetch a (possibly anonymous) token and retry; ghcr,
/// Docker Hub, and quay all run this flow even for public repos. The
/// token is fetched lazily once and reused across the manifest, index
/// entry, and config fetches of one verify.
struct RegistryFetch<'a> {
    agent: &'a ureq::Agent,
    repository: &'a str,
    token: Option<String>,
}

impl<'a> RegistryFetch<'a> {
    fn new(agent: &'a ureq::Agent, repository: &'a str) -> Self {
        RegistryFetch {
            agent,
            repository,
            token: None,
        }
    }

    fn get(&mut self, url: &str) -> Result<Vec<u8>> {
        let response = self.get_response(url)?;
        read_body(response.into_reader(), url)
    }

    /// The raw response, through the challenge round: callers that
    /// stream (artifact blobs) read the body themselves.
    fn get_response(&mut self, url: &str) -> Result<ureq::Response> {
        match self.send(url, self.token.as_deref()) {
            // not a status error at all: connection, timeout, ...
            Err(ureq::Error::Transport(t)) => Err(anyhow!("GET {url}: {t}")),
            Err(ureq::Error::Status(401, response)) => {
                // one challenge round: fetch a token from the challenge
                // and retry once, so a real denial costs one round trip
                if self.token.is_none()
                    && let Some(challenge) = response.header("www-authenticate")
                {
                    let client = format!("orchard/{}", env!("CARGO_PKG_VERSION"));
                    self.token = Some(token_from_challenge(
                        self.agent,
                        challenge,
                        self.repository,
                        &client,
                    )?);
                    return self
                        .send(url, self.token.as_deref())
                        .map_err(|err| match err {
                            ureq::Error::Status(code, _) => {
                                status_error(url, code).context(format!("GET {url} after token"))
                            }
                            ureq::Error::Transport(t) => anyhow!("GET {url} after token: {t}"),
                        });
                }
                Err(status_error(url, 401))
            }
            Err(ureq::Error::Status(code, _)) => Err(status_error(url, code)),
            Ok(response) => Ok(response),
        }
    }

    // ureq's own error type: its size is not ours to shrink, and the
    // caller matches on its variants
    #[allow(clippy::result_large_err)]
    fn send(
        &self,
        url: &str,
        token: Option<&str>,
    ) -> std::result::Result<ureq::Response, ureq::Error> {
        let mut request = self.agent.get(url).set("Accept", MANIFEST_ACCEPT);
        if let Some(token) = token {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        request.call()
    }
}

fn status_error(url: &str, code: u16) -> anyhow::Error {
    anyhow::Error::new(FetchStatus {
        url: url.to_string(),
        code,
    })
}

fn read_body(reader: impl std::io::Read, url: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(reader, 16 * 1024 * 1024 + 1),
        &mut bytes,
    )
    .with_context(|| format!("reading body of {url}"))?;
    if bytes.len() > 16 * 1024 * 1024 {
        bail!("OCI metadata exceeds size limit");
    }
    Ok(bytes)
}

/// Turn a `WWW-Authenticate: Bearer realm="…",service="…",scope="…"`
/// challenge into a token. The scope pins the pull to this one
/// repository; the challenge's own scope is fine when present, since
/// it names the same repo. Anonymous (no credentials) is the norm for
/// public repos: the endpoint hands out an unprivileged token. The
/// token endpoint takes query params and answers JSON with `token` or
/// `access_token`; values are percent-encoded so hosts and repo names
/// with unusual characters survive.
///
/// The request goes through the caller's agent, so a proxy's address
/// policy covers the realm too, and the response is read through a
/// cap: the realm is named by a registry a publisher chose, and a
/// token is a few KiB.
pub fn token_from_challenge(
    agent: &ureq::Agent,
    challenge: &str,
    repository: &str,
    client_id: &str,
) -> Result<String> {
    let (realm, token_url) = token_endpoint(challenge, repository, client_id)?;
    fetch_token(agent, &realm, &token_url, None)
}

/// [`token_from_challenge`] for a publisher, who needs to write. The
/// scope is always the repository's `pull,push`: a challenge's own names
/// reading at most, and ghcr's names a placeholder repository.
///
/// `credentials` (a user and an `Authorization` header) go to the realm
/// the registry names, so it has the same gate as every other realm:
/// https, or http on loopback. The one exception is a registry the
/// publisher chose to reach over plain http, on that registry's own host.
pub fn push_token_from_challenge(
    agent: &ureq::Agent,
    base: &str,
    challenge: &str,
    repository: &str,
    client_id: &str,
    credentials: Option<(&str, &str)>,
) -> Result<String> {
    let user = credentials.map(|(user, _)| user);
    let (realm, token_url) = push_token_endpoint(base, challenge, repository, client_id, user)?;
    fetch_token(agent, &realm, &token_url, credentials.map(|(_, auth)| auth))
}

/// The pure half of [`push_token_from_challenge`].
fn push_token_endpoint(
    base: &str,
    challenge: &str,
    repository: &str,
    client_id: &str,
    user: Option<&str>,
) -> Result<(String, String)> {
    let Challenge { realm, service, .. } = parse_challenge(challenge)?;
    // host and port, as ureq would connect
    let plain = |url: &str| {
        web_url(url)
            .filter(|url| url.scheme() == "http")
            .map(|url| {
                (
                    url.host_str().map(str::to_string),
                    url.port_or_known_default(),
                )
            })
    };
    let same_plain_host = plain(base).is_some() && plain(base) == plain(&realm);
    if !fetchable_url(&realm) && !same_plain_host {
        bail!("token realm {realm} is not an endpoint this process may fetch");
    }
    let scope = format!("repository:{repository}:pull,push");
    let mut query = vec![
        ("service", service.as_deref().unwrap_or("")),
        ("scope", &scope),
        ("client_id", client_id),
    ];
    if let Some(user) = user {
        query.push(("account", user));
    }
    let token_url = token_url(&realm, &query);
    Ok((realm, token_url))
}

fn fetch_token(
    agent: &ureq::Agent,
    realm: &str,
    token_url: &str,
    authorization: Option<&str>,
) -> Result<String> {
    use std::io::Read as _;
    const TOKEN_RESPONSE_CAP: u64 = 64 * 1024;
    let mut request = agent
        .get(token_url)
        .set("Accept", "application/json")
        .timeout(std::time::Duration::from_secs(30));
    if let Some(authorization) = authorization {
        request = request.set("Authorization", authorization);
    }
    let response = request
        .call()
        .with_context(|| format!("GET token endpoint {realm}"))?;
    let mut body = Vec::new();
    response
        .into_reader()
        .take(TOKEN_RESPONSE_CAP + 1)
        .read_to_end(&mut body)
        .with_context(|| format!("reading token response from {realm}"))?;
    if body.len() as u64 > TOKEN_RESPONSE_CAP {
        bail!("token response from {realm} is larger than {TOKEN_RESPONSE_CAP} bytes");
    }
    let record: serde_json::Value = serde_json::from_slice(&body)
        .with_context(|| format!("parsing token response from {realm}"))?;
    let token = record
        .get("token")
        .or_else(|| record.get("access_token"))
        .and_then(|token| token.as_str())
        .ok_or_else(|| anyhow!("token response from {realm} carries no token"))?;
    if token.is_empty() {
        bail!("token response from {realm} carries an empty token");
    }
    Ok(token.to_string())
}

/// An http or https URL as ureq will read it (the WHATWG parser, the
/// one ureq connects with), or None for anything else. Every question
/// about a URL's host goes through here, so no check can see one host
/// while the connection goes to another.
pub fn web_url(url: &str) -> Option<url::Url> {
    let parsed = url::Url::parse(url).ok()?;
    (matches!(parsed.scheme(), "http" | "https") && parsed.host().is_some()).then_some(parsed)
}

fn host_is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Whether this process may be made to fetch `url` on another party's
/// behalf: https always, plain http only on loopback (the dev
/// registry). This is the gate for every URL a third party nominates
/// (a catalog location, a token realm): a hosted indexd that listens
/// on 0.0.0.0 must not become an intranet pivot, and metadata
/// services answer plain http on link-local addresses, which the
/// http-only-on-loopback rule refuses. The addresses a name resolves
/// to are [`PublicResolver`]'s to check.
pub fn fetchable_url(url: &str) -> bool {
    web_url(url).is_some_and(|url| url.scheme() == "https" || host_is_loopback(&url))
}

/// Whether `url`'s host is loopback (`localhost` or a loopback
/// address): a local indexd, whose proxy may reach the dev registry.
pub fn is_loopback_url(url: &str) -> bool {
    web_url(url).is_some_and(|url| host_is_loopback(&url))
}

/// An agent for fetching what a publisher named at `url`: refused unless
/// [`fetchable_url`] allows it, and connecting only to public addresses
/// (loopback too when the URL itself is loopback, for the dev registry),
/// on every redirect hop.
fn agent_for(url: &str) -> Result<ureq::Agent> {
    if !fetchable_url(url) {
        bail!("{url} is not an address Orchard fetches from: use https");
    }
    Ok(ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(30))
        .resolver(PublicResolver {
            allow_loopback: is_loopback_url(url),
        })
        .build())
}

/// Whether an address is reachable on the public internet: not
/// loopback, private, link-local (cloud metadata lives there), shared
/// (CGNAT), unspecified, broadcast, multicast or documentation space.
pub fn is_public_ip(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && v4.octets()[2] == 0)
                // benchmarking
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(v4));
            }
            let segments = v6.segments();
            let first = segments[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // IPv4-compatible (::a.b.c.d), deprecated but routable
                || segments[..6].iter().all(|s| *s == 0)
                // NAT64 (64:ff9b::/96 and the local-use /48): a local
                // translator turns these into IPv4 addresses, LAN included
                || (first == 0x64 && segments[1] == 0xff9b)
                // 6to4 and Teredo embed an IPv4 address as well
                || first == 0x2002
                || (first == 0x2001 && segments[1] == 0)
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                // site-local, deprecated
                || (first & 0xffc0) == 0xfec0
                || (first == 0x2001 && segments[1] == 0x0db8))
        }
    }
}

/// A resolver that hands ureq only addresses this process may reach
/// on another party's behalf. It runs at connect time, so it covers
/// every hop of a redirect chain and every DNS answer, which a check
/// on the first URL's text cannot: a publisher's registry can answer
/// 302 to a metadata service, and any name can resolve to 10.0.0.1.
#[derive(Debug, Clone, Copy)]
pub struct PublicResolver {
    /// Loopback stays reachable for a local indexd (the dev registry).
    pub allow_loopback: bool,
}

impl ureq::Resolver for PublicResolver {
    fn resolve(&self, netloc: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
        use std::net::ToSocketAddrs as _;
        let addrs: Vec<std::net::SocketAddr> = netloc
            .to_socket_addrs()?
            .filter(|addr| {
                is_public_ip(addr.ip()) || (self.allow_loopback && addr.ip().is_loopback())
            })
            .collect();
        if addrs.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{netloc} resolves only to addresses this service will not reach"),
            ));
        }
        Ok(addrs)
    }
}

/// The pure half of [`token_from_challenge`]: the realm and the fully
/// formed token URL for a challenge.
pub fn token_endpoint(
    challenge: &str,
    repository: &str,
    client_id: &str,
) -> Result<(String, String)> {
    let Challenge {
        realm,
        service,
        scope,
    } = parse_challenge(challenge)?;
    // the realm is a URL a challenge (ultimately a third party)
    // nominated: apply the same fetch gate as every other
    // publisher-chosen URL before the process dials it
    if !fetchable_url(&realm) {
        bail!("token realm {realm} is not an endpoint this process may fetch");
    }
    let scope = scope.unwrap_or_else(|| format!("repository:{repository}:pull"));
    let token_url = token_url(
        &realm,
        &[
            ("service", service.as_deref().unwrap_or("")),
            ("scope", &scope),
            ("client_id", client_id),
        ],
    );
    Ok((realm, token_url))
}

struct Challenge {
    realm: String,
    service: Option<String>,
    scope: Option<String>,
}

/// `Bearer realm="…",service="…",scope="…"`. A quoted value may hold
/// commas (`scope="repository:a/b:pull,push"`).
fn parse_challenge(challenge: &str) -> Result<Challenge> {
    let (mut realm, mut service, mut scope) = (None, None, None);
    let (scheme, rest) = challenge
        .trim()
        .split_once(char::is_whitespace)
        .ok_or_else(|| anyhow!("WWW-Authenticate without realm: {challenge:?}"))?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        bail!("the registry asks for {scheme} authentication, and only Bearer is supported");
    }
    let mut quoted = false;
    for part in rest.split(|c: char| {
        quoted ^= c == '"';
        c == ',' && !quoted
    }) {
        let (key, value) = part
            .split_once('=')
            .ok_or_else(|| anyhow!("malformed WWW-Authenticate entry {part:?}"))?;
        let value = value.trim().trim_matches('"').to_string();
        match key.trim() {
            "realm" => realm = Some(value),
            "service" => service = Some(value),
            "scope" => scope = Some(value),
            _ => {}
        }
    }
    Ok(Challenge {
        realm: realm.ok_or_else(|| anyhow!("WWW-Authenticate without realm: {challenge:?}"))?,
        service,
        scope,
    })
}

fn token_url(realm: &str, query: &[(&str, &str)]) -> String {
    let encoded: Vec<String> = query
        .iter()
        .map(|(key, value)| {
            format!(
                "{}={}",
                form_encode_component(key),
                form_encode_component(value)
            )
        })
        .collect();
    let separator = if realm.contains('?') { '&' } else { '?' };
    format!("{realm}{separator}{}", encoded.join("&"))
}

/// One `application/x-www-form-urlencoded` component: everything
/// outside RFC 3986's unreserved set gets %XX.
fn form_encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Flatpak's and OCI's names for the machines this catalog serves.
const ARCHES: [(&str, &str); 2] = [("x86_64", "amd64"), ("aarch64", "arm64")];

/// The OCI name of a flatpak arch; one without a pair keeps its name.
pub fn oci_arch(flatpak: &str) -> &str {
    ARCHES
        .iter()
        .find(|(name, _)| *name == flatpak)
        .map_or(flatpak, |(_, oci)| oci)
}

/// The flatpak name of an arch, given either name.
pub fn flatpak_arch(name: &str) -> Option<&'static str> {
    ARCHES
        .iter()
        .find(|(flatpak, oci)| *flatpak == name || *oci == name)
        .map(|(flatpak, _)| *flatpak)
}

/// Both names of the machine we run on.
fn arch_names() -> [&'static str; 2] {
    let host = std::env::consts::ARCH;
    [oci_arch(host), host]
}

fn entry_arch(entry: &serde_json::Value) -> Option<&str> {
    entry
        .get("platform")
        .and_then(|p| p.get("architecture"))
        .and_then(|a| a.as_str())
}

/// Build the report from manifest bytes: config digest, layer sizes.
fn report_from_manifest(manifest_bytes: &[u8], digest: &str) -> Result<VerifyReport> {
    let manifest: serde_json::Value = serde_json::from_slice(manifest_bytes)
        .with_context(|| format!("parsing manifest {digest}"))?;
    let config_digest = manifest
        .get("config")
        .and_then(|c| c.get("digest"))
        .and_then(|d| d.as_str())
        .map(str::to_string);
    let download_size = manifest
        .get("layers")
        .and_then(|l| l.as_array())
        .map(|layers| {
            layers
                .iter()
                .filter_map(|l| l.get("size").and_then(|s| s.as_u64()))
                .sum()
        })
        .unwrap_or(0);
    Ok(VerifyReport {
        digest: digest.to_string(),
        manifest_size: 0,
        flatpak_ref: None,
        metadata: None,
        installed_size: None,
        download_size,
        config_digest,
    })
}

/// Fill label-derived fields from the image config blob.
fn apply_config_labels(config_bytes: &[u8], report: &mut VerifyReport) {
    let Ok(config) = serde_json::from_slice::<serde_json::Value>(config_bytes) else {
        return;
    };
    // Docker-style capital Labels; accept lowercase too.
    let labels = config
        .get("config")
        .and_then(|c| c.get("Labels").or_else(|| c.get("labels")))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let get = |key: &str| -> Option<String> {
        labels.get(key).and_then(|v| v.as_str()).map(str::to_string)
    };
    report.flatpak_ref = get("org.flatpak.ref");
    report.metadata = get("org.flatpak.metadata");
    report.installed_size = get("org.flatpak.installed-size").and_then(|s| s.parse().ok());
}

/// Read a blob from an OCI layout, verifying its content matches the digest
/// in its path name.
fn read_local_blob(dir: &Path, digest: &str) -> Result<Vec<u8>> {
    let hex = digest
        .strip_prefix("sha256:")
        .ok_or_else(|| anyhow!("only sha256 digests are supported: {digest}"))?;
    crate::oci_asset::hash_hex(hex)?;
    let path = dir.join("blobs/sha256").join(hex);
    if std::fs::metadata(&path)?.len() > 16 * 1024 * 1024 {
        bail!("OCI metadata blob exceeds size limit");
    }
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let actual = sha256_digest(&bytes);
    if actual != digest {
        bail!(
            "blob integrity failure: {} hashes to {actual}",
            path.display()
        );
    }
    Ok(bytes)
}

fn check_pin(pinned: Option<&str>, actual: &str) -> Result<()> {
    match pinned {
        Some(pinned) if pinned != actual => Err(anyhow!(
            "digest mismatch: catalog pins {pinned}, registry served {actual}"
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST_PIN: &str =
        "sha256:00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    /// Unique per test: tests run in parallel and must not share a layout.
    fn unique_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("orchard-oci-test-{}-{name}", std::process::id()))
    }

    /// Build a minimal but valid OCI layout in a temp dir: one config, one
    /// gzip layer, one manifest, index.json.
    fn make_layout(name: &str) -> (PathBuf, String) {
        let dir = unique_dir(name);
        let _ = std::fs::remove_dir_all(&dir);
        let blobs = dir.join("blobs/sha256");
        std::fs::create_dir_all(&blobs).unwrap();

        let config = serde_json::json!({
            "architecture": "amd64",
            "os": "linux",
            "config": {
                "Labels": {
                    "org.flatpak.ref": "app/com.example.Hello/x86_64/stable",
                    "org.flatpak.metadata": "[Application]\nname=com.example.Hello\n"
                }
            },
            "rootfs": {"type": "layers", "diff_ids": ["sha256:aa"]}
        });
        let config_bytes = serde_json::to_vec(&config).unwrap();
        let config_digest = sha256_digest(&config_bytes);

        let layer_bytes = b"layer-bytes".to_vec();
        let layer_digest = sha256_digest(&layer_bytes);

        let manifest = serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": {
                "mediaType": "application/vnd.oci.image.config.v1+json",
                "digest": config_digest,
                "size": config_bytes.len()
            },
            "layers": [{
                "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
                "digest": layer_digest,
                "size": layer_bytes.len()
            }]
        });
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let manifest_digest = sha256_digest(&manifest_bytes);

        for (digest, bytes) in [
            (&config_digest, &config_bytes),
            (&layer_digest, &layer_bytes),
            (&manifest_digest, &manifest_bytes),
        ] {
            let hex = digest.strip_prefix("sha256:").unwrap();
            std::fs::write(blobs.join(hex), bytes).unwrap();
        }

        let index = serde_json::json!({
            "schemaVersion": 2,
            "manifests": [{
                "mediaType": "application/vnd.oci.image.manifest.v1+json",
                "digest": manifest_digest,
                "size": manifest_bytes.len()
            }]
        });
        std::fs::write(dir.join("index.json"), serde_json::to_vec(&index).unwrap()).unwrap();
        std::fs::write(dir.join("oci-layout"), br#"{"imageLayoutVersion":"1.0.0"}"#).unwrap();

        (dir, manifest_digest)
    }

    /// Live probe of the token-challenge flow against ghcr: anonymous
    /// pull of the v0.1.0 x86_64 artifact, verified against its signed
    /// pin, then downloaded into a layout and verified again as local
    /// bytes (the client's real install path: flatpak's docker://
    /// fetch cannot authenticate, so it installs from this layout).
    /// Ignored by default (network, and the digest is release
    /// specific); run with `--ignored` when touching registry code.
    #[test]
    #[ignore]
    fn verifies_ghcr_through_the_token_challenge() {
        let location = Location::parse("docker://ghcr.io/letdown2491/orchard").unwrap();
        let pin = "sha256:151fce148d463871c07a28342dc9064c6e52ce0cc5a20ecca99311811888753f";
        let report = verify(&location, Some(pin)).unwrap();
        assert_eq!(
            report.flatpak_ref.as_deref(),
            Some("app/rocks.orchard.Orchard/x86_64/stable")
        );

        // the download path: a fresh layout, verified as local bytes
        let dest = unique_dir("ghcr-download");
        let digest = download_layout(&location, Some(pin), &dest).unwrap();
        assert_eq!(digest, pin);
        assert!(dest.join("index.json").is_file(), "index.json written");
        assert!(dest.join("oci-layout").is_file(), "oci-layout written");
        let report = verify(&Location::OciDir(dest.clone()), Some(pin)).unwrap();
        assert_eq!(
            report.flatpak_ref.as_deref(),
            Some("app/rocks.orchard.Orchard/x86_64/stable")
        );
        std::fs::remove_dir_all(&dest).unwrap();
    }

    #[test]
    fn refuses_to_download_a_local_layout() {
        let (dir, _digest) = make_layout("no-download");
        let dest = unique_dir("no-download-dest");
        let err = download_layout(&Location::OciDir(dir.clone()), None, &dest)
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("already a local layout"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn fetch_gate_rules() {
        // https anywhere
        assert!(fetchable_url("https://ghcr.io/v2/name/manifests/sha256:00"));
        // plain http only on loopback: the dev registry, not an
        // intranet pivot or a link-local metadata service
        assert!(fetchable_url(
            "http://127.0.0.1:5000/v2/name/manifests/sha256:00"
        ));
        assert!(fetchable_url("http://localhost:9999/v2/name"));
        assert!(!fetchable_url("http://127.evil.example/v2/name"));
        assert!(fetchable_url("http://[::1]:5000/v2/name"));
        assert!(!fetchable_url("http://169.254.169.254/latest/meta-data"));
        assert!(!fetchable_url(
            "http://10.0.0.4/v2/name/manifests/sha256:00"
        ));
        assert!(!fetchable_url("http://registry.internal/v2/name"));
        // no scheme, no fetch
        assert!(!fetchable_url("file:///etc/passwd"));
        assert!(!fetchable_url("ghcr.io/v2/name"));
    }

    #[test]
    fn public_addresses_only() {
        use std::net::IpAddr;
        for ip in ["140.82.112.33", "2606:4700::6810:84e5"] {
            assert!(is_public_ip(ip.parse::<IpAddr>().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "fc00::1",
            "fd12::1",
            "fe80::1",
            "::ffff:169.254.169.254",
            "::ffff:10.0.0.1",
            "198.18.0.1",
            "::c0a8:101",
            "64:ff9b::c0a8:101",
            "64:ff9b:1::1",
            "2002:c0a8:101::1",
            "2001:0:4136:e378::1",
            "fec0::1",
            "2001:db8::1",
            "192.0.0.8",
        ] {
            assert!(!is_public_ip(ip.parse::<IpAddr>().unwrap()), "{ip}");
        }
    }

    #[test]
    fn the_resolver_refuses_private_targets() {
        use ureq::Resolver as _;
        let public_only = PublicResolver {
            allow_loopback: false,
        };
        assert!(public_only.resolve("127.0.0.1:80").is_err());
        assert!(public_only.resolve("169.254.169.254:80").is_err());
        assert!(public_only.resolve("localhost:80").is_err());
        let local = PublicResolver {
            allow_loopback: true,
        };
        assert!(local.resolve("127.0.0.1:5000").is_ok());
        assert!(local.resolve("10.0.0.1:5000").is_err());
    }

    #[test]
    fn loopback_urls() {
        assert!(is_loopback_url("http://127.0.0.1:7780"));
        assert!(is_loopback_url("http://localhost:7780/"));
        assert!(is_loopback_url("http://[::1]:7780"));
        assert!(!is_loopback_url("https://apps.orchard.rocks"));
        assert!(!is_loopback_url("http://0.0.0.0:7780"));
        assert!(!is_loopback_url("http://127.evil.example"));
        // the host ureq would dial, not the text after the last `@`
        assert!(!is_loopback_url("http://evil.example\\@127.0.0.1/"));
        assert!(!fetchable_url("http://evil.example\\@127.0.0.1/"));
        assert!(!fetchable_url("http://192.168.1.1/v2/"));
        assert!(agent_for("http://192.168.1.1/v2/").is_err());
        assert!(agent_for("https://ghcr.io/v2/").is_ok());
    }

    #[test]
    fn verifies_local_layout_and_reads_labels() {
        let (dir, digest) = make_layout("verify");
        let report = verify(&Location::OciDir(dir.clone()), Some(&digest)).unwrap();
        assert_eq!(report.digest, digest);
        assert_eq!(
            report.flatpak_ref.as_deref(),
            Some("app/com.example.Hello/x86_64/stable")
        );
        assert!(
            report
                .metadata
                .as_deref()
                .unwrap_or("")
                .starts_with("[Application]")
        );
        assert_eq!(report.download_size, 11);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_pin_mismatch() {
        let (dir, _digest) = make_layout("pin");
        let err = verify(&Location::OciDir(dir.clone()), Some("sha256:bad"))
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains("digest mismatch"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn detects_tampered_blob() {
        let (dir, digest) = make_layout("tamper");
        // Flip a byte in the config blob.
        let hex = {
            let manifest: serde_json::Value = serde_json::from_slice(
                &std::fs::read(
                    dir.join("blobs/sha256")
                        .join(digest.strip_prefix("sha256:").unwrap()),
                )
                .unwrap(),
            )
            .unwrap();
            manifest["config"]["digest"]
                .as_str()
                .unwrap()
                .strip_prefix("sha256:")
                .unwrap()
                .to_string()
        };
        let path = dir.join("blobs/sha256").join(&hex);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[0] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        assert!(verify(&Location::OciDir(dir.clone()), None).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_ghcr_style_challenge() {
        let challenge = "Bearer realm=\"https://ghcr.io/token\",service=\"ghcr.io\",scope=\"repository:letdown2491/orchard:pull\"";
        let (realm, url) =
            token_endpoint(challenge, "letdown2491/orchard", "orchard/test").unwrap();
        assert_eq!(realm, "https://ghcr.io/token");
        // the challenge's own scope wins; client id rides along
        assert!(url.contains("service=ghcr.io"), "{url}");
        assert!(
            url.contains("scope=repository%3Aletdown2491%2Forchard%3Apull"),
            "{url}"
        );
        assert!(url.contains("client_id=orchard%2Ftest"), "{url}");

        // no scope in the challenge: the repository-derived fallback
        let (realm, url) = token_endpoint(
            "Bearer realm=\"https://auth.docker.io/token\",service=\"registry.docker.io\"",
            "owner/repo",
            "orchard/test",
        )
        .unwrap();
        assert_eq!(realm, "https://auth.docker.io/token");
        assert!(
            url.contains("scope=repository%3Aowner%2Frepo%3Apull"),
            "{url}"
        );

        // a comma inside a quoted value belongs to the value
        let (_, url) = token_endpoint(
            "Bearer realm=\"https://r.example/token\",scope=\"repository:a/b:pull,push\",service=\"r\"",
            "a/b",
            "c",
        )
        .unwrap();
        assert!(
            url.contains("scope=repository%3Aa%2Fb%3Apull%2Cpush"),
            "{url}"
        );
        assert!(url.contains("service=r"), "{url}");

        // a challenge without a realm is a hard error
        assert!(token_endpoint("Bearer service=\"x\"", "owner/repo", "c").is_err());
    }

    #[test]
    fn only_bearer_challenges_are_answered() {
        assert!(parse_challenge("Basic realm=\"https://r.example\"").is_err());
        assert!(parse_challenge("Bearer").is_err());
        assert!(parse_challenge("bearer realm=\"https://r.example\"").is_ok());
    }

    /// The registry's own scope would only let a publisher read.
    #[test]
    fn a_push_asks_to_write_to_its_own_repository() {
        let (realm, url) = push_token_endpoint(
            "https://ghcr.io",
            "Bearer realm=\"https://ghcr.io/token\",service=\"ghcr.io\",scope=\"repository:user/image:pull\"",
            "owner/app",
            "c",
            Some("a b"),
        )
        .unwrap();
        assert_eq!(realm, "https://ghcr.io/token");
        assert!(
            url.contains("scope=repository%3Aowner%2Fapp%3Apull%2Cpush&"),
            "{url}"
        );
        assert!(!url.contains("user%2Fimage"), "{url}");
        assert!(url.ends_with("account=a%20b"), "{url}");
    }

    /// The realm receives the publisher's password.
    #[test]
    fn push_credentials_go_nowhere_unencrypted_but_the_chosen_registry() {
        let realm_allowed = |base: &str, realm: &str| {
            let challenge = format!("Bearer realm=\"{realm}\"");
            push_token_endpoint(base, &challenge, "a/b", "c", None).is_ok()
        };
        assert!(realm_allowed(
            "https://docker.io",
            "https://auth.docker.io/token"
        ));
        assert!(realm_allowed(
            "http://127.0.0.1:5000",
            "http://127.0.0.1:5001/token"
        ));
        // a home registry its owner reaches over plain http
        assert!(realm_allowed(
            "http://nas.lan:5000",
            "http://nas.lan:5000/token"
        ));
        assert!(!realm_allowed(
            "http://nas.lan:5000",
            "http://other.lan/token"
        ));
        assert!(!realm_allowed("https://ghcr.io", "http://ghcr.io/token"));
        assert!(!realm_allowed("https://ghcr.io", "file:///etc/passwd"));
    }

    #[test]
    fn split_registry_takes_every_form_a_publisher_may_write() {
        for (given, base, repository) in [
            ("ghcr.io/owner/app", "https://ghcr.io", "owner/app"),
            ("localhost:5000/app", "http://localhost:5000", "app"),
            (
                "https://localhost:5000/app",
                "https://localhost:5000",
                "app",
            ),
            ("http://nas.lan:5000/a/b", "http://nas.lan:5000", "a/b"),
        ] {
            assert_eq!(
                split_registry(given).unwrap(),
                (base.to_string(), repository)
            );
        }
        for bad in ["ghcr.io", "ghcr.io/", "/app", "ftp://host/app"] {
            assert!(split_registry(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn arch_names_pair_up_both_ways() {
        assert_eq!(
            (oci_arch("x86_64"), oci_arch("aarch64")),
            ("amd64", "arm64")
        );
        assert_eq!(oci_arch("riscv64"), "riscv64");
        for name in ["amd64", "x86_64"] {
            assert_eq!(flatpak_arch(name), Some("x86_64"));
        }
        assert_eq!(flatpak_arch("arm64"), Some("aarch64"));
        assert_eq!(flatpak_arch("riscv64"), None);
    }

    #[test]
    fn parses_locations() {
        let loc = Location::parse("docker://ghcr.io/owner/repo:1.2").unwrap();
        assert_eq!(
            loc,
            Location::Registry {
                registry: "ghcr.io".into(),
                repository: "owner/repo".into(),
                tag: Some("1.2".into()),
                digest: None,
                scheme: None
            }
        );
        assert_eq!(loc.install_arg(), "docker://ghcr.io/owner/repo:1.2");

        // Host with port keeps the port in the registry part.
        let loc = Location::parse("docker://localhost:5000/hello:stable").unwrap();
        assert_eq!(
            loc,
            Location::Registry {
                registry: "localhost:5000".into(),
                repository: "hello".into(),
                tag: Some("stable".into()),
                digest: None,
                scheme: None
            }
        );

        // an explicit scheme overrides the localhost default
        let loc = Location::parse("docker://https://localhost:5000/hello").unwrap();
        assert_eq!(
            loc,
            Location::Registry {
                registry: "localhost:5000".into(),
                repository: "hello".into(),
                tag: None,
                digest: None,
                scheme: Some("https".into())
            }
        );
        assert_eq!(loc.install_arg(), "docker://localhost:5000/hello");

        // digest refs split off before the tag logic sees them
        let digest_ref = format!("docker://localhost:5000/hello@{}", DIGEST_PIN);
        let loc = Location::parse(&digest_ref).unwrap();
        assert_eq!(
            loc,
            Location::Registry {
                registry: "localhost:5000".into(),
                repository: "hello".into(),
                tag: None,
                digest: Some(DIGEST_PIN.into()),
                scheme: None
            }
        );
        assert_eq!(loc.install_arg(), digest_ref);

        let loc = Location::parse("oci:/some/dir").unwrap();
        assert_eq!(loc.install_arg(), "oci:/some/dir");

        // a bare https URL is a bundle location, not an error
        let loc = Location::parse("https://blossom.example/abc123").unwrap();
        assert_eq!(
            loc,
            Location::Https {
                url: "https://blossom.example/abc123".into()
            }
        );
        assert_eq!(loc.install_arg(), "https://blossom.example/abc123");

        // other schemes stay refused
        assert!(Location::parse("ftp://nope").is_err());
    }

    #[test]
    fn local_registries_use_http() {
        assert_eq!(
            registry_base("localhost:5000", None),
            "http://localhost:5000"
        );
        assert_eq!(registry_base("ghcr.io", None), "https://ghcr.io");
        assert_eq!(
            registry_base("localhost:5000", Some("https")),
            "https://localhost:5000"
        );
    }
}

/// Blossom stores each child blob beside the manifest, addressed by bare hash.
fn blossom_blob_url(manifest_url: &str, digest: &str) -> Result<String> {
    let hex = crate::oci_asset::hash_hex(digest)?;
    let (base, _) = manifest_url
        .rsplit_once('/')
        .context("manifest URL needs a parent")?;
    Ok(format!("{base}/{hex}"))
}

#[cfg(test)]
mod manifest_asset_tests {
    use super::*;
    use std::io::{Read, Write};

    fn fixture() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let config = serde_json::to_vec(&serde_json::json!({"config":{"Labels":{
            "org.flatpak.ref":"app/com.example.App/x86_64/stable",
            "org.flatpak.metadata":"[Application]\nname=com.example.App\n[Context]\nshared=network;\n"
        }}})).unwrap();
        let layer = b"test layer".to_vec();
        let manifest = serde_json::to_vec(&serde_json::json!({"schemaVersion":2,
            "mediaType": crate::oci_asset::MIME,
            "config":{"mediaType":"application/vnd.oci.image.config.v1+json","digest":sha256_digest(&config),"size":config.len()},
            "layers":[{"mediaType":"application/vnd.oci.image.layer.v1.tar+gzip","digest":sha256_digest(&layer),"size":layer.len()}]
        })).unwrap();
        (manifest, config, layer)
    }

    fn serve(responses: Vec<(String, Vec<u8>)>) -> (String, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            for (path, bytes) in responses {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < deadline =>
                        {
                            std::thread::yield_now()
                        }
                        Err(e) => panic!("fixture accept: {e}"),
                    }
                };
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(std::time::Duration::from_secs(10)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                    assert!(request.len() < 16384);
                }
                assert!(
                    String::from_utf8_lossy(&request).starts_with(&format!("GET {path} HTTP/1.1"))
                );
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    bytes.len()
                )
                .unwrap();
                stream.write_all(&bytes).unwrap();
            }
        });
        (base, server)
    }

    #[test]
    fn inspection_fetches_only_manifest_and_config_then_install_verifies_layers() {
        let (manifest, config, layer) = fixture();
        let pin = sha256_digest(&manifest);
        let config_path = format!(
            "/{}",
            crate::oci_asset::hash_hex(&sha256_digest(&config)).unwrap()
        );
        let layer_path = format!(
            "/{}",
            crate::oci_asset::hash_hex(&sha256_digest(&layer)).unwrap()
        );
        let (base, server) = serve(vec![
            ("/manifest".into(), manifest.clone()),
            (config_path.clone(), config.clone()),
        ]);
        let report = verify(
            &Location::ManifestUrl(format!("{base}/manifest")),
            Some(&pin),
        )
        .unwrap();
        assert!(report.metadata.unwrap().contains("shared=network"));
        assert_eq!(report.digest, pin);
        server.join().unwrap(); // fixture never serves a layer during inspection
        let root =
            std::env::temp_dir().join(format!("orchard-manifest-install-{}", std::process::id()));
        let (base, server) = serve(vec![
            ("/manifest".into(), manifest.clone()),
            (config_path.clone(), config.clone()),
            (layer_path.clone(), layer),
        ]);
        download_layout(
            &Location::ManifestUrl(format!("{base}/manifest")),
            Some(&pin),
            &root,
        )
        .unwrap();
        server.join().unwrap();
        crate::oci_asset::validate_layout(&root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let (base, server) = serve(vec![
            ("/manifest".into(), manifest),
            (config_path, config),
            (layer_path, b"tampered".to_vec()),
        ]);
        assert!(
            download_layout(
                &Location::ManifestUrl(format!("{base}/manifest")),
                Some(&pin),
                &root
            )
            .is_err()
        );
        server.join().unwrap();
        assert!(!root.exists());
    }

    #[test]
    fn inspection_rejects_wrong_manifest_and_config() {
        let (manifest, config, _) = fixture();
        let (base, server) = serve(vec![("/manifest".into(), manifest.clone())]);
        assert!(
            verify(
                &Location::ManifestUrl(format!("{base}/manifest")),
                Some(&format!("sha256:{}", "0".repeat(64)))
            )
            .is_err()
        );
        server.join().unwrap();
        let pin = sha256_digest(&manifest);
        let config_path = format!(
            "/{}",
            crate::oci_asset::hash_hex(&sha256_digest(&config)).unwrap()
        );
        let (base, server) = serve(vec![
            ("/manifest".into(), manifest),
            (config_path, b"tampered".to_vec()),
        ]);
        assert!(
            verify(
                &Location::ManifestUrl(format!("{base}/manifest")),
                Some(&pin)
            )
            .is_err()
        );
        server.join().unwrap();
    }

    #[test]
    fn explicit_assets_resolve_across_hosts_and_bind_descriptors() {
        use crate::oci_asset::BlobAsset;
        let (manifest, config, layer) = fixture();
        let pin = sha256_digest(&manifest);
        let (manifest_base, manifests) = serve(vec![
            ("/image".into(), manifest.clone()),
            ("/image".into(), manifest.clone()),
        ]);
        let (blob_base, blobs) = serve(vec![
            ("/config.json".into(), config.clone()),
            ("/config.json".into(), config.clone()),
            ("/payload".into(), layer.clone()),
        ]);
        let mut assets = vec![
            BlobAsset {
                sha256: crate::oci_asset::hash_hex(&sha256_digest(&config))
                    .unwrap()
                    .into(),
                url: format!("{blob_base}/config.json"),
                mime: "application/vnd.oci.image.config.v1+json".into(),
                size: config.len() as u64,
            },
            BlobAsset {
                sha256: crate::oci_asset::hash_hex(&sha256_digest(&layer))
                    .unwrap()
                    .into(),
                url: format!("{blob_base}/payload"),
                mime: "application/vnd.oci.image.layer.v1.tar+gzip".into(),
                size: layer.len() as u64,
            },
        ];
        let location = Location::parse(&format!("{manifest_base}/image")).unwrap();
        let report = verify_with_assets(&location, Some(&pin), Some(&assets)).unwrap();
        assert!(report.metadata.unwrap().contains("shared=network"));
        let root =
            std::env::temp_dir().join(format!("orchard-explicit-assets-{}", std::process::id()));
        download_layout_with_assets(&location, Some(&pin), &root, Some(&assets)).unwrap();
        crate::oci_asset::validate_layout(&root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        manifests.join().unwrap();
        blobs.join().unwrap();
        // Matching platform/target is insufficient: each descriptor must match.
        assert!(asset_descriptors(&manifest, &assets[..1]).is_err());
        assets[1].size += 1;
        assert!(asset_descriptors(&manifest, &assets).is_err());
        assets[1].size -= 1;
        assets[1].mime = "application/octet-stream".into();
        assert!(asset_descriptors(&manifest, &assets).is_err());
        assets[1].mime = "application/vnd.oci.image.layer.v1.tar+gzip".into();
        let (base, server) = serve(vec![
            ("/image".into(), manifest),
            ("/config".into(), config),
            ("/layer".into(), b"tampered".to_vec()),
        ]);
        assets[0].url = format!("{base}/config");
        assets[1].url = format!("{base}/layer");
        assert!(
            download_layout_with_assets(
                &Location::parse(&format!("{base}/image")).unwrap(),
                Some(&pin),
                &root,
                Some(&assets)
            )
            .is_err()
        );
        assert!(!root.exists());
        server.join().unwrap();
    }

    #[test]
    fn registry_manifest_urls_keep_registry_transport() {
        let digest = format!("sha256:{}", "a".repeat(64));
        let url = format!("https://ghcr.io/v2/owner/app/manifests/{digest}");
        // A URL alone cannot distinguish an OCI manifest from a bundle.
        // Component-aware callers use the signed asset graph to select OCI.
        assert_eq!(Location::parse(&url).unwrap(), Location::Https { url });
    }
}

// Each URL gets its own authentication state, so tokens cannot cross origins.
fn asset_response(url: &str) -> Result<ureq::Response> {
    let agent = agent_for(url)?;
    let path = url
        .split_once("://")
        .and_then(|(_, rest)| rest.split_once('/'))
        .map(|(_, path)| path);
    let repository = path
        .and_then(|path| path.strip_prefix("v2/"))
        .and_then(|path| {
            path.rsplit_once("/blobs/")
                .or_else(|| path.rsplit_once("/manifests/"))
        })
        .map(|(repo, _)| repo)
        .unwrap_or("");
    RegistryFetch::new(&agent, repository).get_response(url)
}

fn asset_manifest(location: &Location, pin: Option<&str>) -> Result<(Vec<u8>, String)> {
    let pin = pin.context("manifest asset requires a SHA-256 pin")?;
    let url = match location {
        Location::ManifestUrl(url) | Location::Https { url } => url.clone(),
        Location::Registry {
            registry,
            repository,
            scheme,
            digest,
            ..
        } => {
            if let Some(digest) = digest {
                check_pin(Some(pin), digest)?;
            }
            format!(
                "{}/v2/{repository}/manifests/{pin}",
                registry_base(registry, scheme.as_deref())
            )
        }
        Location::OciDir(_) => bail!("software assets require a hosted manifest"),
    };
    let bytes = read_body(asset_response(&url)?.into_reader(), &url)?;
    let digest = sha256_digest(&bytes);
    check_pin(Some(pin), &digest)?;
    Ok((bytes, digest))
}

fn asset_descriptors<'a>(
    bytes: &[u8],
    assets: &'a [crate::oci_asset::BlobAsset],
) -> Result<Vec<&'a crate::oci_asset::BlobAsset>> {
    let manifest: serde_json::Value = serde_json::from_slice(bytes)?;
    let layers = manifest["layers"]
        .as_array()
        .context("manifest has no layers")?;
    std::iter::once(&manifest["config"])
        .chain(layers)
        .map(|descriptor| {
            let hash = crate::oci_asset::hash_hex(
                descriptor["digest"]
                    .as_str()
                    .context("missing descriptor digest")?,
            )?;
            let size = descriptor["size"]
                .as_u64()
                .context("missing descriptor size")?;
            let mime = descriptor["mediaType"]
                .as_str()
                .context("missing descriptor MIME")?;
            let matches: Vec<_> = assets.iter().filter(|a| a.sha256 == hash).collect();
            let asset = *matches
                .first()
                .context("release has no asset for OCI descriptor")?;
            if matches.iter().any(|a| a.size != size || a.mime != mime) {
                bail!("software asset differs from OCI descriptor");
            }
            Ok(asset)
        })
        .collect()
}

/// Inspect the signed manifest and its explicitly located config, without layers.
/// None retains the legacy registry/local-layout transport.
pub fn verify_with_assets(
    location: &Location,
    pin: Option<&str>,
    assets: Option<&[crate::oci_asset::BlobAsset]>,
) -> Result<VerifyReport> {
    let Some(assets) = assets else {
        return verify(location, pin);
    };
    let (bytes, digest) = asset_manifest(location, pin)?;
    let descriptors = asset_descriptors(&bytes, assets)?;
    let config = descriptors[0];
    let config_bytes = read_body(asset_response(&config.url)?.into_reader(), &config.url)?;
    check_pin(
        Some(&format!("sha256:{}", config.sha256)),
        &sha256_digest(&config_bytes),
    )?;
    if config_bytes.len() as u64 != config.size {
        bail!("config size differs from asset");
    }
    let mut report = report_from_manifest(&bytes, &digest)?;
    report.manifest_size = bytes.len() as u64;
    apply_config_labels(&config_bytes, &mut report);
    Ok(report)
}

/// Materialize only the blobs referenced by the verified manifest.
pub fn download_layout_with_assets(
    location: &Location,
    pin: Option<&str>,
    dest: &Path,
    assets: Option<&[crate::oci_asset::BlobAsset]>,
) -> Result<String> {
    let Some(assets) = assets else {
        return download_layout(location, pin, dest);
    };
    let (bytes, digest) = asset_manifest(location, pin)?;
    let descriptors = asset_descriptors(&bytes, assets)?;
    let staging = dest.with_extension("part");
    let _ = std::fs::remove_dir_all(&staging);
    let blobs = staging.join("blobs/sha256");
    std::fs::create_dir_all(&blobs)?;
    let result = (|| {
        std::fs::write(blobs.join(crate::oci_asset::hash_hex(&digest)?), &bytes)?;
        for asset in descriptors {
            let blob_digest = format!("sha256:{}", asset.sha256);
            save_blob(
                asset_response(&asset.url)?,
                &asset.url,
                &blob_digest,
                &blobs,
            )?;
            if std::fs::metadata(blobs.join(&asset.sha256))?.len() != asset.size {
                bail!("downloaded blob size differs from descriptor");
            }
        }
        let parsed: serde_json::Value = serde_json::from_slice(&bytes)?;
        let index = serde_json::json!({"schemaVersion":2,"manifests":[{
            "mediaType":parsed["mediaType"],"digest":digest,"size":bytes.len()}]});
        std::fs::write(staging.join("index.json"), serde_json::to_vec(&index)?)?;
        std::fs::write(
            staging.join("oci-layout"),
            br#"{"imageLayoutVersion":"1.0.0"}"#,
        )?;
        std::fs::rename(&staging, dest)?;
        Ok(digest)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}
