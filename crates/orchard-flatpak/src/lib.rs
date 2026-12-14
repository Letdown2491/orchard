//! The *only* place Orchard invokes the flatpak CLI. Keeping one seam means:
//!
//! - when Orchard itself runs inside a flatpak sandbox, every call is
//!   transparently wrapped in `flatpak-spawn --host` (the pattern Warehouse
//!   uses), because a sandboxed app cannot touch the host flatpak directly;
//! - commands are returned as [`Command`] builders so they are unit-testable
//!   without executing anything and the UI layer can add progress handling.
//!
//! Scope: the reviewed channel (Flathub, plus other enabled classic
//! remotes) installs to the installation that hosts its remote, the
//! **system** install in the common case (that is where flathub's
//! remotes and runtimes live). A remote added only to the **user**
//! installation is invisible to the system one, so its installs and
//! queries take `--user`; [`RemoteListing::system`] is the discriminator.
//! The publisher channel installs to the **user** installation: flatpak's
//! system-scope image install is broken as of 1.18.4 (see
//! [`install_image`]), and a user-scope install also needs no polkit
//! dialog, so no password on install.
//!
//! Install transport for Orchard-channel apps: `flatpak install` accepts
//! image locations directly (`oci:<dir>`, `oci-archive:<file>`,
//! `docker://<registry>/<repo>:<tag>`), auto-detected by prefix (verified
//! against flatpak 1.18.4, `app/flatpak-builtins-install.c`). The image's
//! config labels must carry `org.flatpak.ref` and `org.flatpak.metadata`;
//! flatpak reconstructs the ostree commit from the layers plus labels at
//! install time, so no ostree machinery is needed on the publish side.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

/// Name of the flatpak remote the local index shim backs (future native
/// remote flow; the MVP installs images directly instead).
pub const REMOTE_NAME: &str = "orchard";

/// How long a question about flatpak's own state may take before the
/// caller gives up on it: a wedged flatpak (a lock, a stuck system
/// helper) must not stall the app's background work forever.
pub const QUERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// The same for a question that reaches a remote over the network.
pub const REMOTE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// [`Command::output`] with a time limit: past it the child is killed
/// and the call returns a `TimedOut` error. For queries; installs and
/// removals run as jobs, which the user can cancel.
pub trait OutputWithin {
    fn output_within(
        &mut self,
        limit: std::time::Duration,
    ) -> std::io::Result<std::process::Output>;
}

impl OutputWithin for Command {
    fn output_within(
        &mut self,
        limit: std::time::Duration,
    ) -> std::io::Result<std::process::Output> {
        use std::io::Read;
        use std::process::Stdio;
        self.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = self.spawn()?;
        // drained on their own threads, so a chatty child never blocks
        // on a full pipe while this one waits for it to exit
        let drain = |pipe: Option<Box<dyn Read + Send>>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(mut pipe) = pipe {
                    let _ = pipe.read_to_end(&mut bytes);
                }
                bytes
            })
        };
        let stdout = drain(
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let stderr = drain(
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let deadline = std::time::Instant::now() + limit;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("flatpak did not answer within {}s", limit.as_secs()),
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        Ok(std::process::Output {
            status,
            stdout: stdout.join().unwrap_or_default(),
            stderr: stderr.join().unwrap_or_default(),
        })
    }
}

/// True when Orchard itself runs inside a flatpak sandbox.
pub fn running_in_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}

/// Base `flatpak` invocation, escaping the sandbox if necessary.
pub fn flatpak_command() -> Command {
    if running_in_flatpak() {
        let mut cmd = Command::new("flatpak-spawn");
        cmd.arg("--host").arg("flatpak");
        cmd
    } else {
        Command::new("flatpak")
    }
}

/// Register the local index shim (`orchard-indexd`) as an OCI remote.
///
/// `index_url` looks like `oci+http://127.0.0.1:7780`. The remote is
/// real: flatpak fetches `{base}/index/static` (an OCI index response)
/// and synthesizes the ostree summary client-side, whose ref entries map
/// to image manifest digests, with `xa.oci-registry-uri` in the summary
/// metadata naming the registry that serves blobs. Validated against
/// flatpak 1.18.4 (`common/flatpak-oci-registry.c`): per-image metadata
/// comes from the index's Labels member (the ref key is
/// `org.flatpak.ref`), and a manifest GET without an Accept header
/// naming manifest media types is 404ed by some registries, which is
/// why indexd's proxy sends one. There is no `remote-add --oci` flag:
/// the `oci+` scheme is what marks the remote (observed: flatpak 1.18.4
/// rejects `--oci` as unknown). `--if-not-exists` keeps this
/// idempotent: the client runs it at every startup.
pub fn ensure_oci_remote(index_url: &str) -> Command {
    let mut cmd = flatpak_command();
    cmd.args([
        "remote-add",
        "--if-not-exists",
        "--user",
        REMOTE_NAME,
        index_url,
    ]);
    cmd
}

/// Point the `orchard` remote at this session's indexd and enable it:
/// a remote of that name added by hand (for a hosted index) or left by
/// an older session is made the client's own again.
pub fn point_oci_remote(index_url: &str) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["remote-modify", "--user", "--enable"])
        .arg(format!("--url={index_url}"))
        .arg(REMOTE_NAME);
    cmd
}

/// Disable the `orchard` remote: while no Orchard session holds the
/// loopback port, nothing flatpak reads from it can be trusted, since
/// any local program could be answering there.
pub fn disable_oci_remote() -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["remote-modify", "--user", "--disable", REMOTE_NAME]);
    cmd
}

/// Make the user installation's `orchard` remote this session's (added,
/// pointed at `index_url` and enabled), then confirm it: true only when
/// flatpak lists it, enabled, at exactly that URL. An install from the
/// remote refuses to start on false, since the same name could
/// otherwise lead anywhere.
pub fn prepare_oci_remote(index_url: &str) -> bool {
    let _ = ensure_oci_remote(index_url).output_within(QUERY_TIMEOUT);
    let _ = point_oci_remote(index_url).output_within(QUERY_TIMEOUT);
    list_remotes()
        .output_within(QUERY_TIMEOUT)
        .map(|out| {
            parse_remotes(&String::from_utf8_lossy(&out.stdout))
                .iter()
                .any(|remote| {
                    remote.name == REMOTE_NAME
                        && remote.url == index_url
                        && remote.options.split(',').any(|option| option == "user")
                })
        })
        .unwrap_or(false)
}

/// Install a ref from a classic remote, e.g.
/// `flatpak install --system -y flathub org.gnome.Polari` or a
/// runtime branch (`runtime/org.freedesktop.Platform/x86_64/26.08`).
/// The scope must be one hosting the remote: a user-install-only
/// remote is unknown to the system installation and vice versa.
pub fn install_ref(ref_: &str, remote: &str, scope: Scope, no_deps: bool) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["install", scope.flag(), "-y"]);
    // --no-deps: the runtime is deployed system-scope only, and a user
    // install runs a system runtime fine; letting flatpak resolve deps
    // would pull a second (user-scope) copy of it
    if no_deps {
        cmd.arg("--no-deps");
    }
    cmd.args([remote, ref_]);
    cmd
}

/// [`install_ref`] for an app that's already deployed from some other
/// remote: flatpak refuses a plain install then. The old deploy stays
/// when the new one can't be fetched (seen on flatpak 1.16.6).
pub fn reinstall_ref(ref_: &str, remote: &str, scope: Scope, no_deps: bool) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["install", scope.flag(), "-y", "--reinstall"]);
    if no_deps {
        cmd.arg("--no-deps");
    }
    cmd.args([remote, ref_]);
    cmd
}

/// The remote a deployed ref came from, or None when it isn't deployed.
pub fn installed_origin(scope: Scope, ref_: &str) -> Option<String> {
    let mut cmd = flatpak_command();
    cmd.args(["info", scope.flag(), "--show-origin", ref_]);
    let out = cmd
        .output_within(QUERY_TIMEOUT)
        .ok()
        .filter(|out| out.status.success())?;
    let origin = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!origin.is_empty()).then_some(origin)
}

/// Whether a ref is deployed in a scope: the exit status of
/// `flatpak info <scope> <ref>`. Deployments do not cross scopes for
/// install-time dependency checks, so each scope asks for itself.
pub fn info_ref(scope: Scope, ref_: &str) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["info", scope.flag(), ref_]);
    cmd
}

/// The flatpak installation an op targets. `System` is the machine-wide
/// install (polkit-gated); `User` is per-user under `$HOME`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    System,
    User,
}

impl Scope {
    fn flag(self) -> &'static str {
        match self {
            Scope::System => "--system",
            Scope::User => "--user",
        }
    }
}

/// The first flatpak that installs from an image location. An older one
/// reads `oci:/path` as a ref name and reports no such ref.
pub const IMAGE_INSTALL_SINCE: (u32, u32) = (1, 17);

/// The host flatpak's version, or None when it can't be asked or read.
/// Asked once a session: it is a process spawn, and an upgrade under a
/// running app is rare enough to wait for the next launch.
pub fn host_version() -> Option<(u32, u32)> {
    static VERSION: std::sync::OnceLock<Option<(u32, u32)>> = std::sync::OnceLock::new();
    *VERSION.get_or_init(|| {
        let out = flatpak_command()
            .arg("--version")
            .output_within(QUERY_TIMEOUT)
            .ok()?;
        parse_version(&String::from_utf8_lossy(&out.stdout))
    })
}

/// Major and minor from `Flatpak 1.16.6`.
pub fn parse_version(output: &str) -> Option<(u32, u32)> {
    let mut parts = output.split_whitespace().nth(1)?.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Install an OCI image directly, no remote involved (flatpak >= 1.17,
/// see [`IMAGE_INSTALL_SINCE`]).
///
/// `location` is an image location as understood by `flatpak install`:
/// `oci:<dir>`, `oci-archive:<file>`, or `docker://<registry>/<repo>:<tag>`.
///
/// This is user scope, on purpose. Flatpak's image-install flow creates the
/// transient origin remote with an empty URL, and every system-helper trust
/// check keys on the URL (`flatpak_dir_get_remote_oci` wants an `oci+`
/// prefix), so `install --system` of any image location dies with "Can't
/// pull from untrusted non-gpg verified remote" on flatpak 1.18.4 through
/// current main. The user scope never consults the system helper: the pull
/// rides the image source directly, and that path works end to end
/// (verified against 1.18.4 with a local registry). A user-scope install
/// also needs no polkit dialog.
///
/// `no_deps` adds `--no-deps`: the image path checks the runtime
/// only against the installing scope's deployments, so when the
/// runtime deploys in the other scope (a user install running a
/// system runtime, the way Orchard itself is deployed), the check
/// must be skipped; flatpak resolves the runtime across
/// installations at run time.
pub fn install_image(location: &str, no_deps: bool) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["install", "--user", "-y"]);
    if no_deps {
        cmd.arg("--no-deps");
    }
    cmd.arg(location);
    cmd
}

/// Install a `.flatpak` bundle file, user scope. Unlike the `oci:`
/// image path, a bundle install updates in place when the ref is
/// already installed (verified: 0.64.13 bundle over 0.64.13), and
/// flatpak itself resolves missing runtimes from the enabled remotes.
pub fn install_bundle(path: &std::path::Path) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["install", "--user", "-y", "--bundle"]);
    cmd.arg(path);
    cmd
}

/// What a bundle file's header carries. The format is flatpak's
/// single-file artifact: a `flatpak\0` magic, a version and size
/// header, then the deploy ref and the app's full metadata ini
/// inline, before the ostree payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleInfo {
    /// The deploy ref, `app/<id>/<arch>/<branch>`.
    pub flatpak_ref: String,
    /// The metadata ini the deployed app would carry (the same
    /// source the permissions viewer and the runtime pre-flight read).
    pub metadata: String,
}

/// Read a bundle file's header by key. A flatpak bundle is one
/// GVariant, an ostree static-delta superblock `(a{sv}t...)`, whose
/// metadata dictionary comes first and holds `ref` and `metadata` as
/// strings (and, in a single-file bundle, the delta payload itself,
/// which is why the dictionary ends near the end of the file). The
/// dictionary's end offset is the file's last framing offset; its own
/// offset table names each entry's end, so only the table, each
/// entry's key and the two wanted values are read, never the payload.
///
/// Keys are matched by name, as flatpak does, and a key that appears
/// twice is refused: a scan for the first `app/` string or the first
/// `[Application]` text could be steered by a decoy entry placed
/// before the real one, disclosing one ini while flatpak deploys
/// another.
pub fn bundle_metadata(path: &std::path::Path) -> std::io::Result<BundleInfo> {
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let bad = |what: &str| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{} is not a readable flatpak bundle: {what}",
                path.display()
            ),
        )
    };
    let mut magic = [0u8; 8];
    read_at(&mut file, 0, &mut magic)?;
    if &magic != b"flatpak\0" {
        return Err(bad("no flatpak magic"));
    }
    let dict = bundle_dictionary(&mut file, len).map_err(|err| bad(&err))?;
    let flatpak_ref = dict.get("ref").ok_or_else(|| bad("no ref"))?.clone();
    let metadata = dict
        .get("metadata")
        .ok_or_else(|| bad("no metadata"))?
        .clone();
    Ok(BundleInfo {
        flatpak_ref,
        metadata,
    })
}

/// The largest value read out of a bundle header: refs and metadata
/// inis are a few KiB.
const BUNDLE_VALUE_CAP: u64 = 1024 * 1024;
/// The most dictionary entries a bundle header may carry: real ones
/// have a couple of dozen (keys plus delta parts).
const BUNDLE_ENTRY_CAP: u64 = 65_536;

/// The string entries `ref` and `metadata` of a bundle's metadata
/// dictionary. Errors name what was malformed.
fn bundle_dictionary(
    file: &mut std::fs::File,
    len: u64,
) -> Result<HashMap<String, String>, String> {
    // the superblock tuple's last framing offset ends its first
    // variable-sized member, the a{sv}
    let dict_end = read_offset(file, len, len)?;
    if dict_end == 0 || dict_end > len {
        return Err("dictionary end out of range".into());
    }
    // the array's offset table: its last entry ends the last element,
    // which is where the table starts
    let size = offset_size(dict_end);
    let table_start = read_offset(file, dict_end, dict_end)?;
    if table_start > dict_end - size || !(dict_end - table_start).is_multiple_of(size) {
        return Err("dictionary offset table out of range".into());
    }
    let count = (dict_end - table_start) / size;
    if count > BUNDLE_ENTRY_CAP {
        return Err("too many dictionary entries".into());
    }
    let mut table = vec![0u8; (dict_end - table_start) as usize];
    read_at(file, table_start, &mut table).map_err(|err| err.to_string())?;
    let mut found = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut start = 0u64;
    for chunk in table.chunks(size as usize) {
        let end = le_offset(chunk);
        if end < start || end > table_start {
            return Err("dictionary entry out of range".into());
        }
        let entry_len = end - start;
        let entry_size = offset_size(entry_len);
        if entry_len < entry_size {
            return Err("dictionary entry too short".into());
        }
        // a {sv} entry: the key, NUL-terminated, ends at the entry's
        // own framing offset; the variant starts 8-aligned after it
        let key_end = read_offset(file, end, entry_len)?;
        if key_end == 0 || key_end > entry_len - entry_size || key_end > 256 {
            return Err("dictionary key out of range".into());
        }
        let mut key = vec![0u8; key_end as usize];
        read_at(file, start, &mut key).map_err(|err| err.to_string())?;
        if key.pop() != Some(0) {
            return Err("dictionary key not terminated".into());
        }
        let key = String::from_utf8(key).map_err(|_| "dictionary key not utf-8".to_string())?;
        if !seen.insert(key.clone()) {
            return Err(format!("dictionary key {key:?} appears twice"));
        }
        if key == "ref" || key == "metadata" {
            let value_start = start + key_end.div_ceil(8) * 8;
            let value_end = end - entry_size;
            if value_start > value_end || value_end - value_start > BUNDLE_VALUE_CAP {
                return Err(format!("{key} value out of range"));
            }
            let mut variant = vec![0u8; (value_end - value_start) as usize];
            read_at(file, value_start, &mut variant).map_err(|err| err.to_string())?;
            // a variant: the value, a NUL, then its type string
            let sep = variant
                .iter()
                .rposition(|b| *b == 0)
                .ok_or_else(|| format!("{key} variant has no type"))?;
            if &variant[sep + 1..] != b"s" {
                return Err(format!("{key} is not a string"));
            }
            let value = variant[..sep]
                .strip_suffix(b"\0")
                .ok_or_else(|| format!("{key} string not terminated"))?;
            let value =
                String::from_utf8(value.to_vec()).map_err(|_| format!("{key} is not utf-8"))?;
            found.insert(key, value);
        }
        start = end.div_ceil(8) * 8;
    }
    Ok(found)
}

/// GVariant's framing offset width for a container of `size` bytes.
fn offset_size(size: u64) -> u64 {
    match size {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        0x1_0000..=0xffff_ffff => 4,
        _ => 8,
    }
}

/// The little-endian framing offset ending at `end`, for a container
/// of `container` bytes.
fn read_offset(file: &mut std::fs::File, end: u64, container: u64) -> Result<u64, String> {
    let size = offset_size(container);
    if end < size {
        return Err("offset before the start of the file".into());
    }
    let mut buf = vec![0u8; size as usize];
    read_at(file, end - size, &mut buf).map_err(|err| err.to_string())?;
    Ok(le_offset(&buf))
}

fn le_offset(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .rev()
        .fold(0u64, |acc, byte| (acc << 8) | u64::from(*byte))
}

fn read_at(file: &mut std::fs::File, at: u64, buf: &mut [u8]) -> std::io::Result<()> {
    use std::io::{Read as _, Seek as _};
    file.seek(std::io::SeekFrom::Start(at))?;
    file.read_exact(buf)
}

/// Update everything the `orchard` remote serves (plus whatever else is stale).
pub fn update() -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["update", "--system", "-y"]);
    cmd
}

/// Uninstall an app id from the given scope, at a branch when given:
/// a partial ref (`app.id//branch`) so parallel channel deployments
/// uninstall one at a time. User data is kept.
pub fn uninstall(scope: Scope, app_id: &str, branch: Option<&str>) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["uninstall", scope.flag(), "-y"]);
    cmd.arg(match branch {
        Some(branch) => format!("{app_id}//{branch}"),
        None => app_id.to_string(),
    });
    cmd
}

/// Launch an installed app, at a branch when given: parallel channel
/// deployments each get a launch of their own.
pub fn run(app_id: &str, branch: Option<&str>) -> Command {
    let mut cmd = flatpak_command();
    cmd.arg("run");
    cmd.arg(match branch {
        Some(branch) => format!("{app_id}//{branch}"),
        None => app_id.to_string(),
    });
    cmd
}

/// List installed apps across installations:
/// `flatpak list --app --columns=application,version,branch,origin,installation`.
/// Rows are tab-separated; `installation` is `user` or `system`.
pub fn list_installed() -> Command {
    let mut cmd = flatpak_command();
    cmd.args([
        "list",
        "--app",
        "--columns=application,version,branch,origin,installation",
    ]);
    cmd
}

/// A remote known to the host's flatpak, from `flatpak remotes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteListing {
    /// The remote's local name: the key `install` and `remote-info`
    /// route through.
    pub name: String,
    /// The remote's display title ("Flathub"). Empty when the remote
    /// ships none (flatpak prints `-` for an unset title).
    pub title: String,
    /// The remote's repository URL, empty when unknown. Subset
    /// remotes share their parent's URL.
    pub url: String,
    /// Raw options column, e.g. `system,filtered`, `user`,
    /// `no-enumerate`.
    pub options: String,
}

impl RemoteListing {
    fn has_option(&self, want: &str) -> bool {
        self.options.split(',').any(|opt| opt.trim() == want)
    }

    /// True when the remote was added with `--no-enumerate`: it asks
    /// stores not to list its contents. The origin remotes that
    /// `.flatpakref` installs create carry this flag.
    pub fn no_enumerate(&self) -> bool {
        self.has_option("no-enumerate")
    }

    /// True when the remote serves the system installation. A remote
    /// can exist in both installations; the system one is where the
    /// polkit-gated (passwordless-prompting) install flow already
    /// points, so it is preferred when present.
    pub fn system(&self) -> bool {
        self.has_option("system")
    }
}

/// The remotes known to the host:
/// `flatpak remotes --columns=name,title,url,options`. Disabled
/// remotes are omitted unless `--show-disabled` is passed, which this
/// deliberately does not.
pub fn list_remotes() -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["remotes", "--columns=name,title,url,options"]);
    cmd
}

/// The tab-separated rows `flatpak remotes` prints, one row per
/// remote per installation. An unset title or URL comes back empty.
pub fn parse_remotes(output: &str) -> Vec<RemoteListing> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let name = fields.next()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let field = |text: Option<&str>| -> String {
                text.map(str::trim)
                    .filter(|text| !text.is_empty() && *text != "-")
                    .unwrap_or_default()
                    .to_string()
            };
            Some(RemoteListing {
                title: field(fields.next()),
                url: field(fields.next()),
                options: field(fields.next()),
                name,
            })
        })
        .collect()
}

/// Info about one installed app in the given scope: `flatpak info
/// <scope> <app>`. Its text output carries the installed size among
/// other fields.
pub fn info(scope: Scope, app_id: &str) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["info", scope.flag(), app_id]);
    cmd
}

/// The sandbox metadata ini of an app on a remote, before install:
/// `flatpak remote-info --show-metadata <scope> <remote> <app>`. This is
/// the manifest of the commit that would be installed.
pub fn remote_metadata(scope: Scope, remote: &str, app_id: &str) -> Command {
    let mut cmd = flatpak_command();
    cmd.args([
        "remote-info",
        "--show-metadata",
        scope.flag(),
        remote,
        app_id,
    ]);
    cmd
}

/// Update an installed app to its remote's current commit:
/// `flatpak update <scope> -y <app>`, at a branch when given. The
/// app's own origin remote supplies the new commit.
pub fn update_ref(scope: Scope, app_id: &str, branch: Option<&str>) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["update", scope.flag(), "-y"]);
    cmd.arg(match branch {
        Some(branch) => format!("{app_id}//{branch}"),
        None => app_id.to_string(),
    });
    cmd
}

/// Refresh a remote's AppStream catalog metadata:
/// `flatpak update --appstream <scope> <remote>`. This is the fetch
/// flatpak itself runs on its next update or search, pulled earlier
/// for a remote the user just added and never searched. Only catalog
/// metadata lands in flatpak's cache; nothing installed changes.
pub fn update_appstream(scope: Scope, remote: &str) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["update", scope.flag(), "--appstream", remote]);
    cmd
}

/// Summary of the remote's current commit for an app, before install:
/// `flatpak remote-info <scope> <remote> <app>`: version and the
/// download / installed sizes of what would be installed.
pub fn remote_info(scope: Scope, remote: &str, app_id: &str) -> Command {
    let mut cmd = flatpak_command();
    cmd.args(["remote-info", scope.flag(), remote, app_id]);
    cmd
}

/// The download and installed sizes from `flatpak remote-info` output
/// (right-aligned keys, humanized values).
pub fn parse_remote_info(output: &str) -> (Option<String>, Option<String>) {
    let mut download = None;
    let mut installed = None;
    for line in output.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Download Size:") {
            download = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("Installed Size:") {
            installed = Some(rest.trim().to_string());
        }
    }
    (download, installed)
}

/// The sandbox metadata ini of one installed deployment: read straight
/// from the deploy when this process can see it, else asked of flatpak
/// (`flatpak info --show-metadata`). Inside Orchard's own sandbox the
/// user installation is hidden even with `filesystems=home`, so a user
/// install's metadata only comes the second way. This is what powers
/// the permissions view for an installed app whose offered build's
/// permissions aren't known.
pub fn installed_metadata(scope: Scope, app_id: &str, branch: Option<&str>) -> Option<String> {
    let root = match scope {
        Scope::System => Some(std::path::PathBuf::from("/var/lib/flatpak/app")),
        Scope::User => std::env::var_os("HOME")
            .map(|home| std::path::PathBuf::from(home).join(".local/share/flatpak/app")),
    };
    // <root>/<id>/current/active/metadata, or for one branch
    // <root>/<id>/<arch>/<branch>/active/metadata
    let on_disk = root.and_then(|root| {
        let app = root.join(app_id);
        let path = match branch {
            Some(branch) => std::fs::read_dir(&app)
                .ok()?
                .flatten()
                .map(|arch| arch.path().join(branch).join("active/metadata"))
                .find(|path| path.is_file())?,
            None => app.join("current/active/metadata"),
        };
        std::fs::read_to_string(path).ok()
    });
    on_disk.or_else(|| {
        let target = match branch {
            Some(branch) => format!("{app_id}//{branch}"),
            None => app_id.to_string(),
        };
        let mut cmd = flatpak_command();
        cmd.args(["info", "--show-metadata", scope.flag(), &target]);
        cmd.output_within(QUERY_TIMEOUT)
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .filter(|text| !text.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_past_its_limit_is_killed() {
        let started = std::time::Instant::now();
        let err = Command::new("sh")
            .args(["-c", "sleep 10"])
            .output_within(std::time::Duration::from_millis(200))
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        let out = Command::new("sh")
            .args(["-c", "echo out; echo err >&2"])
            .output_within(std::time::Duration::from_secs(10))
            .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(out.stderr, b"err\n");
    }

    fn arg_strings(cmd: &Command) -> Vec<String> {
        cmd.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// GVariant serialization, just enough for a bundle superblock:
    /// `{sv}` entries, an `a{sv}` array, and a `(a{sv}ay)` tuple.
    mod gvariant {
        pub fn offset_size(size: usize) -> usize {
            super::super::offset_size(size as u64) as usize
        }

        fn pad(buf: &mut Vec<u8>) {
            while !buf.len().is_multiple_of(8) {
                buf.push(0);
            }
        }

        fn frame(mut body: Vec<u8>, offsets: &[usize]) -> Vec<u8> {
            let size = [1, 2, 4, 8]
                .into_iter()
                .find(|s| offset_size(body.len() + offsets.len() * s) == *s)
                .unwrap();
            for offset in offsets {
                body.extend_from_slice(&offset.to_le_bytes()[..size]);
            }
            body
        }

        pub fn entry(key: &str, value: &[u8], ty: &str) -> Vec<u8> {
            let mut buf = key.as_bytes().to_vec();
            buf.push(0);
            let key_end = buf.len();
            pad(&mut buf);
            buf.extend_from_slice(value);
            buf.push(0);
            buf.extend_from_slice(ty.as_bytes());
            frame(buf, &[key_end])
        }

        pub fn string(key: &str, value: &str) -> Vec<u8> {
            let mut bytes = value.as_bytes().to_vec();
            bytes.push(0);
            entry(key, &bytes, "s")
        }

        pub fn bundle(entries: &[Vec<u8>]) -> Vec<u8> {
            let mut array = Vec::new();
            let mut ends = Vec::new();
            for entry in entries {
                pad(&mut array);
                array.extend_from_slice(entry);
                ends.push(array.len());
            }
            let array = frame(array, &ends);
            let dict_end = array.len();
            let mut tuple = array;
            tuple.extend_from_slice(b"payload-bytes-past-the-dictionary");
            frame(tuple, &[dict_end])
        }
    }

    const INI: &str =
        "[Application]\nname=com.example.Zap\nruntime=org.freedesktop.Platform/x86_64/25.08\n";

    fn write_bundle(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "orchard-bundle-{name}-{}.flatpak",
            std::process::id()
        ));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn bundle_metadata_reads_ref_and_ini() {
        let bytes = gvariant::bundle(&[
            gvariant::entry("flatpak", &1u32.to_le_bytes(), "u"),
            gvariant::string("ref", "app/com.example.Zap/x86_64/stable"),
            gvariant::string("metadata", INI),
            gvariant::entry("appdata", &[0x1f, 0x8b, 0, 0], "ay"),
        ]);
        let path = write_bundle("plain", &bytes);
        let info = bundle_metadata(&path).unwrap();
        assert_eq!(info.flatpak_ref, "app/com.example.Zap/x86_64/stable");
        assert_eq!(info.metadata, INI);
        std::fs::remove_file(&path).unwrap();
    }

    /// The disclosure attack: a decoy ref and a harmless ini under
    /// unknown keys ahead of the real ones. flatpak reads the real
    /// keys by name; so must the disclosure.
    #[test]
    fn decoy_entries_before_the_real_keys_are_ignored() {
        let real_ini = "[Application]\nname=com.example.Zap\n\n[Context]\nfilesystems=home;\n";
        let bytes = gvariant::bundle(&[
            gvariant::entry("flatpak", &1u32.to_le_bytes(), "u"),
            gvariant::string("a-decoy-ref", "app/../../../Documents/x86_64/stable"),
            gvariant::string("a-decoy-ini", INI),
            gvariant::string("ref", "app/com.example.Zap/x86_64/stable"),
            gvariant::string("metadata", real_ini),
        ]);
        let path = write_bundle("decoy", &bytes);
        let info = bundle_metadata(&path).unwrap();
        assert_eq!(info.flatpak_ref, "app/com.example.Zap/x86_64/stable");
        assert_eq!(info.metadata, real_ini);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_key_given_twice_is_refused() {
        let bytes = gvariant::bundle(&[
            gvariant::entry("flatpak", &1u32.to_le_bytes(), "u"),
            gvariant::string("ref", "app/com.example.Zap/x86_64/stable"),
            gvariant::string("metadata", INI),
            gvariant::string("metadata", "[Application]\nname=com.example.Zap\n"),
        ]);
        let path = write_bundle("twice", &bytes);
        assert!(bundle_metadata(&path).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    /// Every truncation of a valid bundle is an error, never a panic
    /// or a wrong answer.
    #[test]
    fn truncated_bundles_fail_cleanly() {
        let bytes = gvariant::bundle(&[
            gvariant::entry("flatpak", &1u32.to_le_bytes(), "u"),
            gvariant::string("ref", "app/com.example.Zap/x86_64/stable"),
            gvariant::string("metadata", INI),
        ]);
        let path =
            std::env::temp_dir().join(format!("orchard-bundle-cut-{}.flatpak", std::process::id()));
        for cut in 0..bytes.len() {
            std::fs::write(&path, &bytes[..cut]).unwrap();
            if let Ok(info) = bundle_metadata(&path) {
                panic!("a {cut}-byte prefix parsed as {info:?}");
            }
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn bundle_metadata_rejects_non_bundles() {
        let path = std::env::temp_dir().join("orchard-bundle-header-test.txt");
        std::fs::write(&path, b"not a bundle").unwrap();
        assert!(bundle_metadata(&path).is_err());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn install_bundle_builds_expected_invocation() {
        let cmd = install_bundle(std::path::Path::new("/tmp/x.flatpak"));
        assert_eq!(
            arg_strings(&cmd),
            ["install", "--user", "-y", "--bundle", "/tmp/x.flatpak"]
        );
    }

    #[test]
    fn install_ref_builds_expected_invocation() {
        for (scope, flag) in [(Scope::System, "--system"), (Scope::User, "--user")] {
            let cmd = install_ref("org.gnome.Polari", "flathub", scope, false);
            let args = arg_strings(&cmd);
            let tail: Vec<String> = args.iter().skip(args.len() - 5).cloned().collect();
            assert_eq!(tail, ["install", flag, "-y", "flathub", "org.gnome.Polari"]);
        }
    }

    #[test]
    fn install_ref_no_deps_flag() {
        let cmd = install_ref("app/x/x86_64/stable", "orchard", Scope::User, true);
        let args = arg_strings(&cmd);
        assert!(args.contains(&"--no-deps".to_string()));
        let cmd = install_ref("app/x/x86_64/stable", "orchard", Scope::User, false);
        assert!(!arg_strings(&cmd).contains(&"--no-deps".to_string()));
    }

    #[test]
    fn install_image_passes_location_through() {
        for location in [
            "oci:/abs/path/to/layout",
            "oci-archive:/tmp/x.oci.tgz",
            "docker://localhost:5000/hello:stable",
        ] {
            let cmd = install_image(location, false);
            let args = arg_strings(&cmd);
            // user scope: flatpak's system-scope image install is broken
            // (empty-URL origin remote), see install_image's doc
            assert!(args.contains(&"--user".to_string()));
            assert!(!args.contains(&"--no-deps".to_string()));
            assert!(args.last().is_some_and(|last| last == location));
        }
    }

    #[test]
    fn install_image_skips_the_dependency_check_on_demand() {
        let cmd = install_image("oci:/abs/path/to/layout", true);
        let args = arg_strings(&cmd);
        assert!(args.contains(&"--no-deps".to_string()));
        assert!(
            args.last()
                .is_some_and(|last| last == "oci:/abs/path/to/layout")
        );
    }

    #[test]
    fn uninstall_targets_the_given_scope() {
        let cmd = uninstall(Scope::User, "rocks.orchard.Hello", None);
        assert_eq!(
            arg_strings(&cmd),
            ["uninstall", "--user", "-y", "rocks.orchard.Hello"]
        );
        let cmd = uninstall(Scope::System, "org.gnome.Polari", None);
        assert_eq!(
            arg_strings(&cmd),
            ["uninstall", "--system", "-y", "org.gnome.Polari"]
        );
        // a branch narrows the uninstall to that deployment alone
        let cmd = uninstall(Scope::User, "rocks.orchard.Hello", Some("beta"));
        assert_eq!(
            arg_strings(&cmd),
            ["uninstall", "--user", "-y", "rocks.orchard.Hello//beta"]
        );
    }

    #[test]
    fn remote_add_is_oci() {
        let cmd = ensure_oci_remote("oci+http://127.0.0.1:7780");
        let args = arg_strings(&cmd);
        // no --oci flag: flatpak 1.18.4 rejects it as unknown, the
        // oci+ scheme is what marks the remote
        assert!(!args.contains(&"--oci".to_string()));
        assert!(args.contains(&"--if-not-exists".to_string()));
        assert!(args.contains(&"oci+http://127.0.0.1:7780".to_string()));
        assert!(args.contains(&REMOTE_NAME.to_string()));
    }

    #[test]
    fn update_ref_builds_expected_invocation() {
        for (scope, flag) in [(Scope::System, "--system"), (Scope::User, "--user")] {
            let cmd = update_ref(scope, "org.gnome.Polari", None);
            let args = arg_strings(&cmd);
            let tail: Vec<String> = args.iter().skip(args.len() - 4).cloned().collect();
            assert_eq!(tail, ["update", flag, "-y", "org.gnome.Polari"]);
        }
        let cmd = update_ref(Scope::User, "org.gnome.Polari", Some("beta"));
        assert!(arg_strings(&cmd).contains(&"org.gnome.Polari//beta".to_string()));
    }

    #[test]
    fn list_remotes_requests_the_four_columns() {
        let args = arg_strings(&list_remotes());
        assert!(args.contains(&"remotes".to_string()));
        assert!(args.contains(&"--columns=name,title,url,options".to_string()));
    }

    #[test]
    fn update_appstream_targets_the_scope_and_remote() {
        let cmd = update_appstream(Scope::User, "flatpark");
        let args = arg_strings(&cmd);
        let tail: Vec<String> = args.iter().skip(args.len() - 4).cloned().collect();
        assert_eq!(tail, ["update", "--user", "--appstream", "flatpark"]);
    }

    #[test]
    fn reinstall_ref_replaces_a_deploy_from_another_remote() {
        let args = arg_strings(&reinstall_ref(
            "app/x/x86_64/stable",
            "orchard",
            Scope::User,
            true,
        ));
        let tail: Vec<String> = args.iter().skip(args.len() - 7).cloned().collect();
        assert_eq!(
            tail,
            [
                "install",
                "--user",
                "-y",
                "--reinstall",
                "--no-deps",
                "orchard",
                "app/x/x86_64/stable"
            ]
        );
    }

    #[test]
    fn versions_compare_against_the_image_install_floor() {
        for (output, supported) in [
            ("Flatpak 1.16.6\n", false),
            ("Flatpak 1.17.0\n", true),
            ("Flatpak 1.18.6\n", true),
            ("Flatpak 2.0\n", true),
        ] {
            let version = parse_version(output).unwrap();
            assert_eq!(version >= IMAGE_INSTALL_SINCE, supported, "{output}");
        }
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("flatpak: command not found"), None);
    }

    #[test]
    fn parse_remotes_reads_rows_and_unset_fields() {
        // The live shape: one row per remote per installation, tab
        // separated, `-` for an unset title.
        let listings = parse_remotes(
            "flathub\tFlathub\thttps://dl.flathub.org/repo/\tsystem,filtered\n\
             flathub\tFlathub\thttps://dl.flathub.org/repo/\tuser\n\
             onepassword-origin\t-\thttps://onepass.example/repo\tsystem,no-enumerate\n\
             viola\t-\thttps://violabrowser.com/downloads/flatpak/repo\tsystem\n",
        );
        assert_eq!(listings.len(), 4);
        assert_eq!(listings[0].name, "flathub");
        assert_eq!(listings[0].title, "Flathub");
        assert_eq!(listings[0].url, "https://dl.flathub.org/repo/");
        assert!(listings[0].system());
        assert!(!listings[0].no_enumerate());
        assert!(listings[2].no_enumerate());
        assert_eq!(listings[2].title, "", "a `-` title is unset");
        assert!(listings[3].system());
        assert_eq!(listings[3].title, "", "a `-` title is unset");
    }

    #[test]
    fn parse_remotes_skips_blank_rows() {
        assert!(parse_remotes("").is_empty());
        assert!(parse_remotes("\n").is_empty());
        // a name-less row is not a remote
        assert!(parse_remotes("\tTitle\thttps://x\tuser\n").is_empty());
    }

    #[test]
    fn parse_remote_info_reads_size_lines() {
        let (download, installed) = parse_remote_info(
            "\n        ID: com.spotify.Client\n        Ref: \
             app/com.spotify.Client/x86_64/stable\n    Download Size: 9.8 MB\n   \
             Installed Size: 14.1 MB\n     Runtime: \
             org.freedesktop.Platform/x86_64/25.08\n",
        );
        assert_eq!(download.as_deref(), Some("9.8 MB"));
        assert_eq!(installed.as_deref(), Some("14.1 MB"));

        let (download, installed) = parse_remote_info("no sizes here\n");
        assert_eq!(download, None);
        assert_eq!(installed, None);
    }
}
