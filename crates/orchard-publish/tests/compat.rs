//! The publisher contract: setups that work today must keep working.
//!
//! These tests drive the real binary the way a publisher's shell or CI
//! does, offline (`--skip-push --skip-relays`), and read the signed
//! events it prints. A failure here means a change asks existing
//! publishers to change something. Extend these tests freely; loosen
//! one only as a deliberate, documented decision.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use nostr::prelude::*;

const KEY_A: &str = "0000000000000000000000000000000000000000000000000000000000000001";
const KEY_B: &str = "0000000000000000000000000000000000000000000000000000000000000002";
const KEY_C: &str = "0000000000000000000000000000000000000000000000000000000000000003";
const REGISTRY: &str = "registry.example/owner/app";
const OFFLINE: [&str; 4] = ["--registry", REGISTRY, "--skip-push", "--skip-relays"];

/// A publisher's checkout: a manifest beside an app tree.
struct Project {
    dir: PathBuf,
}

impl Project {
    fn new(name: &str, release: &str, publish: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("orchard-compat-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("tree/files/bin")).unwrap();
        std::fs::create_dir_all(dir.join("tree/export")).unwrap();
        std::fs::write(dir.join("tree/files/bin/app"), "#!/bin/sh\necho hi\n").unwrap();
        std::fs::write(
            dir.join("tree/metadata"),
            "[Application]\nname=com.example.App\n\
             runtime=org.freedesktop.Platform/x86_64/25.08\ncommand=app\n",
        )
        .unwrap();
        std::fs::write(dir.join("description.md"), "Long description.").unwrap();
        std::fs::write(
            dir.join("app.publish.toml"),
            format!(
                r#"
[app]
id = "com.example.App"
name = "App"
summary = "Does a thing"
description-file = "description.md"
icon = "https://example.com/icon.png"
screenshots = ["https://example.com/one.png", "https://example.com/two.png"]
categories = ["Utilities", "Network"]
license = "MIT"
repository = "https://github.com/example/app"
homepage = "https://example.com"

[release]
version = "1.0.0"
notes = "What changed."
{release}

[artifact]
tree = "tree"

[publish]
{publish}
"#
            ),
        )
        .unwrap();
        Project { dir }
    }

    /// A command in the project directory, with none of the caller's
    /// publishing environment leaking in.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_orchard-publish"));
        command
            .current_dir(&self.dir)
            .arg("app.publish.toml")
            .args(args);
        for name in [
            "ORCHARD_NSEC",
            "ORCHARD_PUBLISH_VERSION",
            "ORCHARD_PUBLISH_BRANCH",
            "ORCHARD_REGISTRY_USER",
            "ORCHARD_REGISTRY_PASSWORD",
            "GITHUB_TOKEN",
            "CI",
            "GITHUB_ACTIONS",
        ] {
            command.env_remove(name);
        }
        command
    }

    fn asset_json(&self, platform: &str) -> PathBuf {
        self.dir
            .join(format!("out/com.example.App-{platform}.asset.json"))
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn run(command: &mut Command) -> Output {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "orchard-publish failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Every stdout line is one signed event: scripts parse this output.
fn events(output: &Output) -> Vec<Event> {
    String::from_utf8(output.stdout.clone())
        .unwrap()
        .lines()
        .map(|line| {
            let event = Event::from_json(line).unwrap();
            event.verify().unwrap();
            event
        })
        .collect()
}

fn kinds(events: &[Event]) -> Vec<u16> {
    events.iter().map(|event| event.kind.as_u16()).collect()
}

fn of_kind(events: &[Event], kind: u16) -> Vec<&Event> {
    events
        .iter()
        .filter(|event| event.kind.as_u16() == kind)
        .collect()
}

fn tags(event: &Event) -> Vec<Vec<String>> {
    event
        .tags
        .iter()
        .map(|tag| tag.as_slice().to_vec())
        .collect()
}

fn values(event: &Event, name: &str) -> Vec<String> {
    tags(event)
        .into_iter()
        .filter(|tag| tag[0] == name)
        .map(|tag| tag[1].clone())
        .collect()
}

fn pubkey(secret: &str) -> String {
    Keys::parse(secret)
        .unwrap()
        .get_public_key()
        .unwrap()
        .to_string()
}

#[test]
fn one_command_publish_prints_the_documented_events() {
    let project = Project::new("single", "", "");
    let output = run(project.command(&OFFLINE).env("ORCHARD_NSEC", KEY_A));
    let events = events(&output);

    // manifest, config and layer assets, then the release and listing;
    // no profile unless the manifest asks for one
    assert_eq!(kinds(&events), [3063, 3063, 3063, 30063, 32267]);
    assert!(
        events
            .iter()
            .all(|event| event.pubkey.to_string() == pubkey(KEY_A))
    );

    for (index, event) in events[..3].iter().enumerate() {
        let names: Vec<_> = tags(event).into_iter().map(|tag| tag[0].clone()).collect();
        assert_eq!(
            names,
            [
                "i", "x", "version", "f", "m", "T", "url", "size", "filename"
            ]
        );
        let endpoint = if index == 0 { "manifests" } else { "blobs" };
        assert_eq!(
            values(event, "url"),
            [format!(
                "https://registry.example/v2/owner/app/{endpoint}/sha256:{}",
                values(event, "x")[0]
            )]
        );
        assert_eq!(values(event, "T"), ["flatpak-oci"]);
    }

    let mut release = vec![
        vec!["d".to_string(), "com.example.App@1.0.0".into()],
        vec![
            "a".into(),
            format!("32267:{}:com.example.App", pubkey(KEY_A)),
        ],
        vec!["i".into(), "com.example.App".into()],
        vec!["version".into(), "1.0.0".into()],
        vec!["c".into(), "stable".into()],
        vec!["f".into(), "linux-x86_64".into()],
    ];
    release.extend(
        events[..3]
            .iter()
            .map(|e| vec!["e".into(), e.id.to_string()]),
    );
    assert_eq!(tags(&events[3]), release);
    assert_eq!(events[3].content, "What changed.");

    let listing: Vec<Vec<String>> = [
        ["d", "com.example.App"],
        ["name", "App"],
        ["summary", "Does a thing"],
        ["icon", "https://example.com/icon.png"],
        ["license", "MIT"],
        ["repository", "https://github.com/example/app"],
        ["url", "https://example.com"],
        ["t", "Utilities"],
        ["t", "Network"],
        ["f", "linux-x86_64"],
        ["screenshot", "https://example.com/one.png"],
        ["screenshot", "https://example.com/two.png"],
    ]
    .iter()
    .map(|tag| tag.iter().map(|part| part.to_string()).collect())
    .collect();
    assert_eq!(tags(&events[4]), listing);
    assert_eq!(events[4].content, "Long description.");
}

/// `--nsec` beats `ORCHARD_NSEC`, which beats `key-file`.
#[test]
fn every_key_source_works_in_the_documented_order() {
    let project = Project::new("keys", "", "key-file = \"publisher.key\"");
    std::fs::write(project.dir.join("publisher.key"), format!("{KEY_C}\n")).unwrap();
    let signer = |output: Output| events(&output)[0].pubkey.to_string();

    assert_eq!(signer(run(&mut project.command(&OFFLINE))), pubkey(KEY_C));
    assert_eq!(
        signer(run(project.command(&OFFLINE).env("ORCHARD_NSEC", KEY_B))),
        pubkey(KEY_B)
    );
    let mut args = OFFLINE.to_vec();
    args.extend(["--nsec", KEY_A]);
    assert_eq!(
        signer(run(project.command(&args).env("ORCHARD_NSEC", KEY_B))),
        pubkey(KEY_A)
    );
}

/// A key-file resolves against the manifest's directory, like the
/// tree: running from elsewhere finds the same key.
#[test]
fn key_file_resolves_beside_the_manifest() {
    let project = Project::new("keydir", "", "key-file = \"publisher.key\"");
    std::fs::write(project.dir.join("publisher.key"), format!("{KEY_C}\n")).unwrap();
    let elsewhere = std::env::temp_dir();
    let command = project.command(&OFFLINE);
    // the manifest argument becomes absolute so the run starts elsewhere
    let mut absolute = Command::new(command.get_program());
    absolute
        .current_dir(&elsewhere)
        .arg(project.dir.join("app.publish.toml"))
        .args(command.get_args().skip(1))
        .env_clear()
        .envs(command.get_envs().filter_map(|(k, v)| Some((k, v?))))
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", std::env::var_os("HOME").unwrap_or_default());
    let output = run(&mut absolute);
    assert_eq!(events(&output)[0].pubkey.to_string(), pubkey(KEY_C));
}

/// The 0.5.x grace period: a key-file that exists only relative to the
/// working directory (the pre-0.5.5 rule) still works, with a warning.
#[test]
fn a_working_directory_key_file_still_works_with_a_warning() {
    let project = Project::new("keycwd", "", "key-file = \"keys/publisher.key\"");
    // the manifest moves into a subdirectory; the key stays at the root
    std::fs::create_dir_all(project.dir.join("packaging")).unwrap();
    let manifest = std::fs::read_to_string(project.dir.join("app.publish.toml"))
        .unwrap()
        .replace("tree = \"tree\"", "tree = \"../tree\"")
        .replace(
            "description-file = \"description.md\"",
            "description-file = \"../description.md\"",
        );
    std::fs::write(project.dir.join("packaging/app.publish.toml"), manifest).unwrap();
    std::fs::create_dir_all(project.dir.join("keys")).unwrap();
    std::fs::write(project.dir.join("keys/publisher.key"), format!("{KEY_C}\n")).unwrap();
    let command = project.command(&OFFLINE);
    let mut moved = Command::new(command.get_program());
    moved
        .current_dir(&project.dir)
        .arg("packaging/app.publish.toml")
        .args(command.get_args().skip(1))
        .env_clear()
        .envs(command.get_envs().filter_map(|(k, v)| Some((k, v?))))
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", std::env::var_os("HOME").unwrap_or_default());
    let output = run(&mut moved);
    assert_eq!(events(&output)[0].pubkey.to_string(), pubkey(KEY_C));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("from 0.6.0"), "{stderr}");
}

/// A missing key-file is an error that names the path.
#[test]
fn a_missing_key_file_names_its_path() {
    let project = Project::new("nokey", "", "key-file = \"missing.key\"");
    let output = project.command(&OFFLINE).output().unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("missing.key"), "{stderr}");
}

/// Outside CI, a first publish needs no key: one is generated, and
/// stderr hands it over.
#[test]
fn a_local_publish_works_without_a_key() {
    let project = Project::new("keyless", "", "");
    let output = run(&mut project.command(&OFFLINE));
    assert_eq!(kinds(&events(&output)), [3063, 3063, 3063, 30063, 32267]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("nsec"));
}

#[test]
/// The environment overrides reach the events and the prepared file.
/// `--tag` and `--relays` only act when pushing and publishing; here
/// they are checked to still parse beside the offline flags.
fn environment_overrides_apply_and_push_flags_still_parse() {
    let project = Project::new("env", "channel = \"beta\"", "tag = \"nightly\"");
    let mut args = OFFLINE.to_vec();
    args.extend([
        "--tag",
        "other",
        "--out",
        "out",
        "--relays",
        "ws://127.0.0.1:1",
    ]);
    let output = run(project
        .command(&args)
        .env("ORCHARD_NSEC", KEY_A)
        .env("ORCHARD_PUBLISH_VERSION", " 2.0.0 ")
        .env("ORCHARD_PUBLISH_BRANCH", "beta"));
    let events = events(&output);
    let release = of_kind(&events, 30063)[0];
    assert_eq!(values(release, "d"), ["com.example.App@2.0.0"]);
    assert_eq!(values(release, "c"), ["beta"]);
    let prepared: serde_json::Value =
        serde_json::from_slice(&std::fs::read(project.asset_json("linux-x86_64")).unwrap())
            .unwrap();
    assert_eq!(prepared["branch"], "beta");
    assert_eq!(prepared["version"], "2.0.0");
}

/// The CI shape: build each architecture, then sign them as one
/// release from the prepared files alone.
#[test]
fn prepared_architectures_publish_as_one_release() {
    let project = Project::new(
        "multi",
        "platforms = [\"linux-x86_64\", \"linux-aarch64\"]",
        "",
    );
    let platforms = ["linux-x86_64", "linux-aarch64"];
    for platform in platforms {
        // preparing needs no key and prints no events
        let output = run(&mut project.command(&["--prepare", "--arch", platform, "--out", "out"]));
        assert!(output.stdout.is_empty());
        let name = format!("com.example.App-{platform}");
        for suffix in ["asset.json", "manifest.json", "oci.tgz"] {
            assert!(
                project.dir.join(format!("out/{name}.{suffix}")).is_file(),
                "{suffix}"
            );
        }
        assert!(
            project
                .dir
                .join(format!("out/{name}.layout/index.json"))
                .is_file()
        );
    }
    // the signing job has the metadata files, not the tree or layouts
    std::fs::remove_dir_all(project.dir.join("tree")).unwrap();
    for platform in platforms {
        std::fs::remove_dir_all(
            project
                .dir
                .join(format!("out/com.example.App-{platform}.layout")),
        )
        .unwrap();
    }

    let paths = platforms.map(|p| project.asset_json(p).display().to_string());
    let mut args = OFFLINE.to_vec();
    args.extend(["--asset", &paths[0], "--asset", &paths[1], "--legacy-oci"]);
    let output = run(project.command(&args).env("ORCHARD_NSEC", KEY_A));
    let events = events(&output);
    assert_eq!(
        kinds(&events),
        [3063, 3063, 3063, 3063, 3063, 3063, 30063, 32267]
    );

    let release = of_kind(&events, 30063)[0];
    assert_eq!(values(release, "f"), platforms);
    assert_eq!(values(release, "e").len(), 6);

    // v0.2.0 clients read the extra location, on the manifests only
    for asset in of_kind(&events, 3063) {
        let hash = &values(asset, "x")[0];
        let expected: Vec<String> = if values(asset, "m")[0] == orchard_core::oci_asset::MIME {
            vec![format!(
                "docker://https://registry.example/owner/app@sha256:{hash}"
            )]
        } else {
            vec![]
        };
        assert_eq!(values(asset, "oci"), expected);
    }
}

/// Prepared files are passed between CI jobs, possibly across tool
/// versions: schema 2 keeps its fields, and files from before
/// branches existed still load.
#[test]
fn schema_2_prepared_files_still_load() {
    let project = Project::new("schema", "", "");
    run(&mut project.command(&["--prepare", "--out", "out"]));
    let path = project.asset_json("linux-x86_64");
    let mut prepared: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        prepared.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "app_id",
            "branch",
            "components",
            "filename",
            "layout",
            "mime",
            "package",
            "platform",
            "schema",
            "sha256",
            "size",
            "url",
            "version",
        ]
    );
    assert_eq!(prepared["schema"], 2);
    prepared.remove("branch");
    std::fs::write(&path, serde_json::to_vec(&prepared).unwrap()).unwrap();

    let path = path.display().to_string();
    let mut args = OFFLINE.to_vec();
    args.extend(["--asset", &path]);
    let output = run(project.command(&args).env("ORCHARD_NSEC", KEY_A));
    assert_eq!(kinds(&events(&output)), [3063, 3063, 3063, 30063, 32267]);
}

/// Offline output keeps the profile event it has always printed.
#[test]
fn profile_settings_still_print_a_profile_offline() {
    let project = Project::new(
        "profile",
        "",
        "author-name = \"Dev\"\nnip05 = \"first.last@example.com\"",
    );
    let output = run(project.command(&OFFLINE).env("ORCHARD_NSEC", KEY_A));
    let events = events(&output);
    assert_eq!(kinds(&events), [3063, 3063, 3063, 30063, 32267, 0]);
    let profile: serde_json::Value = serde_json::from_str(&events[5].content).unwrap();
    assert_eq!(profile["name"], "Dev");
    assert_eq!(profile["nip05"], "first.last@example.com");
}

/// LAN and loopback registries keep plain HTTP when asked for it.
#[test]
fn explicit_http_registries_keep_working() {
    let project = Project::new("http", "", "");
    for (registry, base) in [
        (
            "http://192.168.1.10:5000/app",
            "http://192.168.1.10:5000/v2/app/",
        ),
        ("localhost:5000/app", "http://localhost:5000/v2/app/"),
    ] {
        let args = ["--registry", registry, "--skip-push", "--skip-relays"];
        let output = run(project.command(&args).env("ORCHARD_NSEC", KEY_A));
        let events = events(&output);
        let assets = of_kind(&events, 3063);
        // an empty set would pass the loop below without checking a thing
        assert!(!assets.is_empty(), "no asset events for {registry}");
        for asset in assets {
            assert!(values(asset, "url")[0].starts_with(base));
        }
    }
}

/// How the fake registry treats a pull without credentials.
#[derive(Clone, Copy, PartialEq)]
enum Anonymous {
    /// ghcr.io's first push: no token for anyone but the owner.
    Refused,
    Allowed,
    /// Serves anonymous pulls a different manifest.
    Tampered,
    /// The registry is having a bad day.
    Broken,
}

/// A registry that takes a push with credentials, in a thread that
/// lives as long as the test process.
fn registry(anonymous: Anonymous) -> String {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let host = address.clone();
    std::thread::spawn(move || {
        let mut store: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut words = line.split_whitespace();
            let method = words.next().unwrap_or_default().to_string();
            let target = words.next().unwrap_or_default().to_string();
            let (mut length, mut auth) = (0usize, String::new());
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let Some((name, value)) = header.trim().split_once(':') else {
                    break;
                };
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.trim().parse().unwrap(),
                    "authorization" => auth = value.trim().to_string(),
                    _ => {}
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();

            let challenge = format!(
                "WWW-Authenticate: Bearer realm=\"http://{host}/token\",service=\"test\"\r\n"
            );
            let name = target.rsplit('/').next().unwrap_or_default().to_string();
            let (status, extra, reply) = if target.starts_with("/token") {
                if auth.starts_with("Basic ") {
                    (200, String::new(), br#"{"token":"owner"}"#.to_vec())
                } else if anonymous == Anonymous::Refused {
                    (403, String::new(), Vec::new())
                } else {
                    (200, String::new(), br#"{"token":"anyone"}"#.to_vec())
                }
            } else if !auth.starts_with("Bearer ") {
                (401, challenge, Vec::new())
            } else if method == "POST" {
                (202, "Location: /upload/1\r\n".to_string(), Vec::new())
            } else if method == "PUT" {
                store.insert(format!("sha256:{}", orchard_hash(&body)), body);
                (201, String::new(), Vec::new())
            } else if auth == "Bearer anyone" && anonymous == Anonymous::Broken {
                (500, String::new(), Vec::new())
            } else {
                match store.get(&name) {
                    Some(bytes) => {
                        let mut bytes = bytes.clone();
                        if auth == "Bearer anyone" && anonymous == Anonymous::Tampered {
                            bytes.push(b' ');
                        }
                        (200, String::new(), bytes)
                    }
                    None => (404, String::new(), Vec::new()),
                }
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
                reply.len()
            );
            if method != "HEAD" {
                let _ = stream.write_all(&reply);
            }
        }
    });
    format!("{address}/owner/app")
}

fn orchard_hash(bytes: &[u8]) -> String {
    orchard_core::oci_asset::hash_hex(&orchard_core::oci::sha256_digest(bytes))
        .unwrap()
        .to_string()
}

fn upload(project: &Project, registry: &str) -> Output {
    project
        .command(&["--registry", registry, "--upload-only", "--out", "out"])
        .env("ORCHARD_REGISTRY_USER", "owner")
        .env("ORCHARD_REGISTRY_PASSWORD", "secret")
        .output()
        .unwrap()
}

/// A first push to ghcr.io lands in a private package: the upload
/// stands and records its URLs, and signing waits until it's public.
#[test]
fn a_private_first_push_uploads_but_never_signs() {
    let project = Project::new("private", "", "");
    let output = upload(&project, &registry(Anonymous::Refused));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("not publicly readable yet"), "{stderr}");

    let path = project.asset_json("linux-x86_64");
    let asset: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(
        asset["url"]
            .as_str()
            .unwrap()
            .contains("/manifests/sha256:")
    );
    for component in asset["components"].as_array().unwrap() {
        assert!(
            component["url"]
                .as_str()
                .unwrap()
                .contains("/blobs/sha256:")
        );
    }

    let output = project
        .command(&[
            "--asset",
            path.to_str().unwrap(),
            "--relays",
            "ws://127.0.0.1:1",
        ])
        .env("ORCHARD_NSEC", KEY_A)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("make the package public"), "{stderr}");
    assert!(output.stdout.is_empty(), "nothing may be signed");
}

/// Only a refusal is forgiven: a public upload passes quietly, and
/// changed bytes or a failing registry still stop it.
#[test]
fn an_upload_still_fails_on_anything_but_a_refusal() {
    for (anonymous, passes) in [
        (Anonymous::Allowed, true),
        (Anonymous::Tampered, false),
        (Anonymous::Broken, false),
    ] {
        let project = Project::new(&format!("upload-{}", anonymous as u8), "", "");
        let output = upload(&project, &registry(anonymous));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.success(), passes, "{stderr}");
        assert!(!stderr.contains("not publicly readable"), "{stderr}");
    }
}

/// Names declared directly under `section:` in the reusable workflow,
/// each with whether it is required.
fn workflow_names(workflow: &str, section: &str) -> BTreeMap<String, bool> {
    let mut names = BTreeMap::new();
    let mut current: Option<String> = None;
    let heading = format!("    {section}:");
    for line in workflow
        .lines()
        .skip_while(|line| *line != heading)
        .skip(1)
        .take_while(|line| line.is_empty() || line.starts_with("      "))
    {
        let body = line.trim();
        if line.starts_with("      ") && !line.starts_with("       ") && body.ends_with(':') {
            let name = body.trim_end_matches(':').to_string();
            names.insert(name.clone(), false);
            current = Some(name);
        } else if body == "required: true" {
            *names.get_mut(current.as_ref().unwrap()).unwrap() = true;
        }
    }
    names
}

/// A called workflow gets its caller's `github` context, so a guard on
/// the event name skips every job for every caller, and looks green.
#[test]
fn the_reusable_workflow_runs_for_its_callers() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/orchard-publish.yml");
    let workflow = std::fs::read_to_string(path).unwrap();
    assert!(!workflow.contains("github.event_name"));
    let guards = workflow
        .lines()
        .filter(|line| *line == "    if: inputs.manifest-path != ''")
        .count();
    assert_eq!(guards, 2, "both jobs need the guard");
}

/// Callers name these in their own repositories, where we cannot
/// update them: none may disappear, and nothing new may be required.
#[test]
fn the_reusable_workflow_keeps_its_inputs_and_secrets() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/orchard-publish.yml");
    let workflow = std::fs::read_to_string(path).unwrap();
    for (section, required, optional) in [
        (
            "inputs",
            // orchard-ref became required in 0.5.5, deliberately: a
            // default of `main` built an unreviewed publisher with the
            // caller's signing key in its environment. A caller only
            // meets this when it bumps its `uses:` pin, and every
            // documented caller already sets it.
            &["manifest-path", "matrix", "orchard-ref"][..],
            &[
                "version",
                "registry",
                "relays",
                "orchard-repository",
                "create-release",
            ][..],
        ),
        (
            "secrets",
            &["ORCHARD_NSEC"][..],
            &["MINISIGN_SECRET_KEY", "REGISTRY_USER", "REGISTRY_PASSWORD"][..],
        ),
    ] {
        let names = workflow_names(&workflow, section);
        for name in required.iter().chain(optional) {
            assert!(names.contains_key(*name), "{section} lost {name}");
        }
        for (name, is_required) in &names {
            assert!(
                !is_required || required.contains(&name.as_str()),
                "{section} now requires {name}"
            );
        }
        assert!(names.len() >= required.len() + optional.len());
    }
}
