//! Registry push, Docker v2 API: blob upload (single PUT, monolithic),
//! then the manifest, then a read-back check. Plain http for localhost
//! registries, https otherwise, matching the client's verify path.
//! Bearer-token challenge/response for the public registries (ghcr.io):
//! on a 401 with a Bearer challenge, fetch a token and ride it on every
//! request. Credentials come from ORCHARD_REGISTRY_USER and
//! ORCHARD_REGISTRY_PASSWORD when set; without them the token request
//! is anonymous.

use std::path::Path;

use anyhow::{Context as _, Result, bail};

use orchard_core::oci::{push_token_from_challenge, sha256_digest, split_registry};

/// Push every blob the layout's index references, then the manifest
/// itself. Returns the digest the registry will serve, which must equal
/// the locally computed one or something is lying.
///
/// `<registry>/<repo>` with an optional scheme on the registry part
/// (`https://localhost:5000/hello`): otherwise localhost registries use
/// http and everything else https.
pub fn push_layout(registry_repo: &str, tag: &str, layout: &Path) -> Result<String> {
    let (base, repository) = split_registry(registry_repo)?;
    let registry = base.split_once("://").map_or(&*base, |(_, host)| host);
    let agent = ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(120))
        .build();
    let token = bearer_token(&agent, &base, repository)?;

    // which blobs the index references: config, layers, and the manifest
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(layout.join("index.json"))?)
            .context("reading layout index.json")?;
    let manifest_digest = index["manifests"][0]["digest"]
        .as_str()
        .context("layout index without manifest digest")?
        .to_string();
    let manifest_bytes = read_blob(layout, &manifest_digest)?;
    let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes)?;
    let mut referenced = Vec::new();
    if let Some(config) = manifest["config"]["digest"].as_str() {
        referenced.push(config.to_string());
    }
    if let Some(layers) = manifest["layers"].as_array() {
        for layer in layers {
            if let Some(digest) = layer["digest"].as_str() {
                referenced.push(digest.to_string());
            }
        }
    }

    for digest in &referenced {
        if blob_present(&agent, &base, repository, digest, token.as_deref())? {
            println!(
                "  {registry}: blob {} already present",
                &digest[..19.min(digest.len())]
            );
            continue;
        }
        upload_blob(
            &agent,
            &base,
            repository,
            &read_blob(layout, digest)?,
            token.as_deref(),
        )?;
        println!(
            "  {registry}: pushed blob {}",
            &digest[..19.min(digest.len())]
        );
    }

    // 201 with an empty body on success; ureq already turned 4xx/5xx
    // into errors
    agent
        .put(&format!("{base}/v2/{repository}/manifests/{tag}"))
        .set("Content-Type", orchard_core::oci_asset::MIME)
        .set_bearer(token.as_deref())
        .send_bytes(&manifest_bytes)
        .map_err(|err| anyhow::anyhow!("pushing manifest: {err}"))?;
    println!("  {registry}: pushed manifest {tag}");

    // read back by digest: the pin must be what the registry serves
    let served = agent
        .get(&format!(
            "{base}/v2/{repository}/manifests/{manifest_digest}"
        ))
        .set("Accept", orchard_core::oci_asset::MIME)
        .set_bearer(token.as_deref())
        .call()
        .context("reading back the pushed manifest")?;
    let mut served_bytes = Vec::new();
    std::io::Read::read_to_end(&mut served.into_reader(), &mut served_bytes)?;
    let served_digest = sha256_digest(&served_bytes);
    if served_digest != manifest_digest {
        bail!(
            "registry serves {served_digest} where we pushed {manifest_digest}: refusing to sign"
        );
    }
    Ok(manifest_digest)
}

fn read_blob(layout: &Path, digest: &str) -> Result<Vec<u8>> {
    let path = layout
        .join("blobs/sha256")
        .join(digest.trim_start_matches("sha256:"));
    std::fs::read(&path).with_context(|| format!("reading {}", path.display()))
}

fn blob_present(
    agent: &ureq::Agent,
    base: &str,
    repository: &str,
    digest: &str,
    token: Option<&str>,
) -> Result<bool> {
    match agent
        .head(&format!("{base}/v2/{repository}/blobs/{digest}"))
        .set_bearer(token)
        .call()
    {
        Ok(_) => Ok(true),
        Err(ureq::Error::Status(404, _)) => Ok(false),
        Err(err) => Err(err).context("checking blob"),
    }
}

fn upload_blob(
    agent: &ureq::Agent,
    base: &str,
    repository: &str,
    blob: &[u8],
    token: Option<&str>,
) -> Result<()> {
    let digest = sha256_digest(blob);
    let upload = agent
        .post(&format!("{base}/v2/{repository}/blobs/uploads/"))
        .set_bearer(token)
        .call()
        .context("starting blob upload")?;
    let location = upload
        .header("Location")
        .context("upload response without Location")?
        .to_string();
    // the registry may hand back a relative URL
    let url = if location.starts_with('/') {
        format!("{base}{location}")
    } else {
        location
    };
    let separator = if url.contains('?') { '&' } else { '?' };
    agent
        .put(&format!("{url}{separator}digest={digest}"))
        .set_bearer(token)
        .send_bytes(blob)
        .map_err(|err| anyhow::anyhow!("uploading blob {digest}: {err}"))?;
    Ok(())
}

/// The token to ride on every registry request, when the registry
/// demands one. Probing `/v2/` is the Docker v2 handshake: 200 means
/// no auth (the local demo registry), a 401 with a Bearer challenge
/// means fetch a token from the named realm, anything else is an
/// error worth surfacing.
fn bearer_token(agent: &ureq::Agent, base: &str, repository: &str) -> Result<Option<String>> {
    match agent.get(&format!("{base}/v2/")).call() {
        Ok(_) => Ok(None),
        Err(ureq::Error::Status(401, response)) => {
            let header = response
                .header("WWW-Authenticate")
                .context("401 without WWW-Authenticate")?;
            let set = |name| std::env::var(name).ok().filter(|value| !value.is_empty());
            let user = set("ORCHARD_REGISTRY_USER");
            let auth = user
                .as_deref()
                .zip(set("ORCHARD_REGISTRY_PASSWORD"))
                .map(|(user, password)| (user, basic_auth(user, &password)));
            push_token_from_challenge(
                agent,
                base,
                header,
                repository,
                concat!("orchard-publish/", env!("CARGO_PKG_VERSION")),
                auth.as_ref().map(|(user, auth)| (*user, auth.as_str())),
            )
            .map(Some)
        }
        Err(err) => Err(err).context("probing the registry"),
    }
}

/// `Authorization: Basic …` for the token endpoint.
fn basic_auth(user: &str, pass: &str) -> String {
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
    format!("Basic {encoded}")
}

/// Attach the Authorization header when a token exists.
trait SetBearer {
    fn set_bearer(self, token: Option<&str>) -> Self;
}

impl SetBearer for ureq::Request {
    fn set_bearer(self, token: Option<&str>) -> Self {
        match token {
            Some(token) => self.set("Authorization", &format!("Bearer {token}")),
            None => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_auth_encodes_user_colon_pass() {
        // the classic RFC 4648 test vectors through this path
        assert_eq!(basic_auth("user", "pass"), "Basic dXNlcjpwYXNz");
        // padding when the input length hits 4k+1 and 4k+2 byte counts
        assert_eq!(basic_auth("a", "b"), "Basic YTpi");
        assert_eq!(basic_auth("a", ""), "Basic YTo=");
    }
}

/// The NIP-82 asset URL identifies the immutable manifest bytes in the registry.
pub fn manifest_url(registry_repo: &str, digest: &str) -> Result<String> {
    orchard_core::oci_asset::hash_hex(digest)?;
    let (base, repository) = split_registry(registry_repo)?;
    Ok(format!("{base}/v2/{repository}/manifests/{digest}"))
}

/// Config and layer endpoints share the registry repository and blob digest.
pub fn blob_url(registry_repo: &str, digest: &str) -> Result<String> {
    let url = manifest_url(registry_repo, digest)?;
    let (base, hash) = url
        .rsplit_once("/manifests/")
        .context("missing manifest endpoint")?;
    Ok(format!("{base}/blobs/{hash}"))
}

/// Convert an immutable registry manifest URL into the location v0.2.0 reads.
/// Direct blob hosts cannot provide this registry compatibility path.
pub fn legacy_location(url: &str, hash: &str) -> Result<String> {
    let (scheme, rest) = url
        .split_once("://")
        .context("manifest URL needs a scheme")?;
    if !matches!(scheme, "http" | "https") {
        bail!("manifest URL must use HTTP or HTTPS");
    }
    let (host, path) = rest
        .split_once("/v2/")
        .context("--legacy-oci requires registry manifest URLs")?;
    let (repository, digest) = path
        .rsplit_once("/manifests/")
        .context("--legacy-oci requires registry manifest URLs")?;
    if host.is_empty()
        || repository.is_empty()
        || orchard_core::oci_asset::hash_hex(digest)? != hash
    {
        bail!("legacy registry location differs from manifest asset");
    }
    Ok(format!(
        "docker://{scheme}://{host}/{repository}@sha256:{hash}"
    ))
}

#[cfg(test)]
mod transition_tests {
    use super::*;
    #[test]
    fn legacy_location_requires_a_matching_registry_manifest() {
        let hash = "a".repeat(64);
        assert_eq!(
            legacy_location(
                &format!("https://ghcr.io/v2/owner/app/manifests/sha256:{hash}"),
                &hash
            )
            .unwrap(),
            format!("docker://https://ghcr.io/owner/app@sha256:{hash}")
        );
        assert!(legacy_location(&format!("https://blossom.example/{hash}"), &hash).is_err());
        assert!(
            legacy_location(
                &format!("https://ghcr.io/v2/owner/app/manifests/sha256:{hash}"),
                &"b".repeat(64)
            )
            .is_err()
        );
    }
}
