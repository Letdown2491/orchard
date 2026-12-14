# Orchard design

**Status:** draft v0.6 · 2026-12-13

**Pitch:** Orchard is a permissionless Flatpak store. Developers publish apps directly to
their own OCI registries; Nostr carries discovery, identity, releases, and reviews; the
desktop client (Rust + GPUI) renders one unified catalog, including Flathub's, and makes
every app installable as a *native* Flatpak through a local index shim. **The store is a
client, not a gatekeeper.**

## Decisions (locked)

| Area | Decision |
|---|---|
| Artifacts | OCI images on developer-owned registries (ghcr, quay, self-hosted); `.flatpak` bundles as fallback |
| Metadata protocol | Nostr events (Zapstore-style, NIP-82 draft); Orchard is a client/indexer, never the source of truth |
| Product surface | Desktop client only (no server-side store), plus the headless indexer as a second artifact: `orchard-indexd` runs in the GUI's process, on a laptop, or on any operator's VPS. Compatible with "no central server" because it is optional, plural, and cannot forge signatures, only relay or withhold them |
| Flathub | Ingested client-side as a read-only "reviewed" channel, locked on: reviewed installs resolve their runtimes and dependencies from it, so the source cannot be hidden (load re-clamps a pre-lock off) |
| Binaries | Developer-owned registries only; Orchard never stores bytes. The indexd proxy is a relay, not a store: it forwards a digest-pinned URL tail from the verified catalog and keeps nothing |
| Media | Publisher-hosted URLs; no Orchard-run media service |
| Sandbox permissions | Never published in events: flatpak bakes `finish-args` into the artifact, the client reads the real sandbox from it; no declared-vs-actual gap |
| Artifact fetch | Two paths, one trust story. Direct (the client's own): verify the manifest by digest, download a local OCI layout, hand flatpak `oci:<dir>` (flatpak's own `docker://` fetch never authenticates; ghcr always challenges). Remote (issue #7, the bulk seam): the catalog is a real flatpak remote (`flatpak remote-add orchard oci+http://127.0.0.1:7780`), indexd serves `/index/static` (the OCI index flatpak synthesizes the ostree summary from) and proxies `/v2` by digest; flatpak checks every digest against the publisher's pin, so the relay cannot lie |
| Flatpak remote rules | Runtimes come from Flathub ("orchard serves apps, flathub serves runtimes"; operators may mirror runtimes, the default needs Flathub enabled). Bundles stay client-only: the summary covers OCI-image artifacts, Zapstore-shaped `.flatpak` bundles never appear through a remote, so other-store visibility is the publisher's pressure toward OCI. Uninstall leaves a corpse, honestly: the interesting uninstall removes the remover, flatpak has no post-uninstall hook, so the dead `orchard` remote stays; documented fix `flatpak remote-delete orchard`, and a dead loopback remote fails fast rather than hanging |
| Read-only over flatpak state | Amended (issue #7): v1's "no `remote-add`" becomes "adds exactly one remote, its own." The client registers `orchard` (`--if-not-exists`, best-effort, off the startup path) once it has bound the indexd port itself, points it at that port and enables it, and disables it at exit or when the bind fails, so the remote is live only while the client holds the port. Nothing else about flatpak state is touched. (0.6.0: before, the client trusted whatever answered on the port.) |
| Install scope | User scope for Orchard apps (flatpak's system-scope image install is broken upstream); Flathub installs stay system scope. Carried scope mismatch: GNOME Software may show remote apps as available-but-not-installed until it queries the user installation too |
| Runtime pre-flight | A publisher install deploys the artifact's own `runtime=` first: already user-deployed, plain install; system-deployed, `--no-deps` (flatpak's `oci:` path never resolves runtimes from remotes, but run time resolves them across installations); deployed nowhere, the runtime installs from the serving remote, user scope first, system scope under polkit |
| Rendezvous relays | A small, public, versioned relay set; every publisher's manifest must include the Orchard-run relay (`wss://relay.orchard.rocks`), enforced by orchard-publish |
| Identity for publishing | NIP-46 remote signer; the client never sees a secret key, the signer's pubkey is the identity. The GUI's sign-in (reviews) works this way today; `orchard-publish` still signs with a key file or `ORCHARD_NSEC` until #44 (0.7.0) brings NIP-46 to the publisher |
| Reviews | One per identity per app (kind 30065, parameterized replaceable); editing is republishing, the composer pre-fills an existing review |
| App id ownership | Decided 2026-12-07 (issue #10), ships in 0.7.0. One owner per app id, proven from the id itself (repository proof for `io.github.<account>.*`, an app-id file on the domain for other ids), with first received as the fallback; non-owners are hidden. Rules in "App id ownership" under Trust without review |
| Confirmations | One confirm modal for every consequential action (install, update, replace, remove, job cancel, settings clears); no two-press arming, nothing configurable |
| Update source | An update comes only from the source the installed build came from (its flatpak origin: Flathub or another remote for a reviewed row, `orchard` or the app's own `-origin` remote for a publisher row). Moving an app to another source is a separate Replace action with its own confirm, user scope only (0.6.0) |
| Update checks | The launch check is unconditional (every session, whatever the setting says); the cadence only picks the repeats: Off, Hourly, Daily (default) |
| Update affordance | No "Update available" badge: the Update button wears the amber itself, on rows and the app page; a publisher-key change is a banner on the page and a line in the confirm modal |
| Update seam | Image updates are uninstall-then-install: flatpak 1.18.4 refuses `flatpak install` over an installed ref at any version (`--or-update` included) and the `oci:` flow's origin remote is transient, so `flatpak update` is blind. The running instance survives the uninstall (deleted deploys stay mapped) and user data is kept. Bundle artifacts (`.flatpak` over https) install with `--bundle` and update in place, no chain. Remote-installed apps (issue #7) retire the seam: `flatpak update` sees the registered remote and the summary carries the digests; the seam remains only for direct-path installs |
| Screenshots | The listing carries them as `screenshot` tag rows: absolute URLs, best first, the store renders the first six from the same disk cache the icons use. No media service and no blobs: the publisher hosts the bytes like the icon |
| Language / UI | Rust end-to-end; GPUI `0.3` from crates.io |
| Build | Podman container on the atomic host (see "Build environment") |
| Trust grouping | Flathub listings group by the developer claim (navigation); Orchard listings group by publisher key only |
| Trust scoring | No reputation scores, no WoT-as-a-service: trust renders as facts qualified by the personal graph, never as computed judgments |
| Provenance | Cosign dropped: the Nostr signature binds publisher identity to the pinned digest; a second signature chain adds a trust source without adding trust |
| CLI surface | Planned (M8, issue #37; not built yet). One multiplexed `orchard` binary: bare invocation opens the GUI, subcommands run headless (`search`, `info`, `install`, `update`, `remove`, `list`, `relays`); parsed with clap (new dependency, the `orchard` binary only) |
| CLI confirmations | Planned (M8). The CLI prints the same disclosure as the modal and prompts y/N on a TTY; a piped run refuses to proceed without an explicit `--yes` |
| CLI catalog | Planned (M8). The CLI reuses a running client's indexd on `127.0.0.1:7780` when it answers, otherwise boots an ephemeral in-process instance for the invocation |
| Release channels | A release channel names its flatpak branch: `stable` and `main` (and no channel) mean the stable branch, any other name deploys at its own branch. The publisher bakes the branch into the ref label and hard-fails when branch and channel disagree; the client projects one pick per channel, flags non-stable rows, and installs parallel per-branch deployments (update matching is same-branch only) |

## What each project contributes

**From Flathub:** AppStream-quality metadata, polished catalog UX, one-click native
Flatpak installs, the "verified" badge idea, the shared runtime ecosystem.

**From Zapstore:** publisher-owned release channels, Nostr identity and events,
verify-before-install, community curation via web of trust, lightning/zaps (later).

## Architecture

```
┌─────────────────────────────────────────────────────────┐
│ Orchard client (GPUI, Rust)                             │
│  catalog · search · detail · permissions · install UX   │
└──────┬──────────────────┬──────────────────┬────────────┘
       │ flatpak CLI      │ Nostr relays     │ OCI registry
       │ (orchard-flatpak │ (nostr-sdk)      │ API (OCI
       │  seam, via       │                  │ dist-spec)
       │  flatpak-spawn   │                  │
       │  --host if       │                  │
       │  sandboxed)      │                  │
       ▼                  ▼                  ▼
┌────────────────┐ ┌────────────────┐ ┌────────────────────┐
│ orchard-indexd │ │ publisher      │ │ ghcr / quay / any  │
│ 127.0.0.1:7780 │ │ profiles,      │ │ registry           │
│ Flatpak OCI    │ │ listings,      │ │ (developer-owned   │
│ registry index │ │ releases,      │ │  namespaces)       │
└───────▲────────┘ │ reviews        │ └────────────────────┘
        │          └────────────────┘              ▲
        │ registered as flatpak remote "orchard"   │ publish
        │ oci+http://127.0.0.1:7780                │
        ▼                                          │
   flatpak / GNOME Software / Discover ───────────┘
```

**Key idea: the client is the remote.** `orchard-indexd` runs in-process on `127.0.0.1`
and speaks Flatpak's OCI registry-index protocol, backed by whatever the client learned
from Nostr. Every Orchard app is a normal Flatpak-remote app, `flatpak update` works, and
distribution infrastructure stays at zero central servers.

## Distribution

- Apps are OCI images. Flatpak metadata (ref, permissions, AppStream) rides in OCI
  **config labels** (`config.Labels`); the client reads manifest and config cheaply to
  render the permissions viewer before pulling layers.
- **Image format:** the layer tar is the app tree rooted at `files/`, `metadata`,
  `export/`; flatpak reconstructs the ostree commit at install time from the labels
  (`org.flatpak.ref`, `org.flatpak.metadata`, optional timestamp/subject/body/parent/
  size labels, `org.flatpak.commit-metadata.<key>` carrying base64 GVariant "v" values).
  The commit's `xa.metadata` must match the metadata ini byte-for-byte; the publisher
  supplies it as a commit-metadata label (a string variant serializes as
  `value + "\0\0" + "s"`). The manifest digest is the pinned identity, the same value
  flatpak records as the commit's `Alt-id`.
- **Install path:** verify the manifest by digest against the release event's pin, then
  stream config and layer blobs into a local OCI image layout
  (`~/.cache/orchard/artifacts/<app-id>/<digest>`, content-addressed, staged by rename)
  and hand flatpak `oci:<dir>`. Registry asset URLs identify manifests by digest
  (`https://host/v2/repo/manifests/sha256:...`), so verify and install resolve immutable bytes.
  A finished deploy prunes the app's older layouts; a finished remove drops them all.
- **Bundle assets (Zapstore-shaped):** an asset may instead carry a plain https
  location (`url` tag: blossom and friends), the sha256 pinned on `x`, and the kind
  on `m`/`filename`. The catalog picks only flatpak artifacts (a release's apk and
  AppImage ride the same platform tags, so the kind decides, not just the platform);
  a content-addressed URL path must agree with the digest pin at absorb time. The
  client downloads the bundle and verifies it against the pin: a bundle is one opaque
  file, so the pin is the whole contract and an unpinned bundle refuses to install.
  The bundle header carries the deploy ref and the metadata ini, so the runtime
  pre-flight and the permissions viewer read the same bytes they get from an image
  label. Install is `flatpak install --user --bundle`; flatpak resolves missing
  runtimes from the remotes itself, and bundle installs update in place. The app
  page's digest check never fetches an artifact to decorate the page: a bundle
  verifies against its cached file when one exists, and otherwise the install's
  verify is the first and only download.
- **Bootstrap:** `curl` the release's per-arch oci-archive and
  `flatpak install --user oci-archive:` ; every later update flows through the catalog.
  The bootstrap is the one step with no digest chain under it, so the first copy is
  checkable through a second channel: every release artifact wears a minisign signature,
  the public key committed at `packaging/minisign.pub` (key id `6C74D7A0EC178629`), the
  secret half a GitHub secret.
  Signature and key travel different channels (release vs repo); the catalog events pin
  the same digests from the publisher identity, so the two channels do not share a
  failure mode.
- **Runtime convention:** apps default to runtimes hosted on the flathub remote, so
  runtimes are shared; self-contained images are an explicit opt-in.
- **Publish CLI (`orchard-publish`):** manifest → build → OCI push → sign → Nostr
  events. The layer and gzip are deterministic, so the same tree builds to the same
  digest. Registry pushes speak the Docker v2 bearer-token dance (anonymous or basic
  auth); the proof-file write accepts 201 and 200. CI (`self-publish.yml`) runs on a `v*` tag, builds in the dev image, and
  takes the release version from the tag. The same publish path is a reusable
  workflow any app repo consumes with one `uses:` job (issue #9); `release.yml`
  builds the native packages (deb, rpm, apk, Arch pkg, both arches) beside the
  oci-archive, and every release artifact wears a minisign signature (issue #8).

## Nostr protocol (NIP-82 draft, Zapstore-compatible)

Kinds follow the NIP-82 draft ("software applications") plus NIP-01 profiles, keeping
Zapstore publishers readable on Orchard day one:

| Event | Kind | `d` tag | Tags | Content |
|---|---|---|---|---|
| Publisher profile | 0 | (none) | standard NIP-01 | name, nip05, about |
| App listing | 32267 | `<app-id>` | `name`, `summary`, `icon`, `image`, `t` (categories), `f` (platform), `license`, `repository`, `url` | full description |
| Release | 30063 | `<app-id>@<version>` | `a` (application coordinate), `i`, `version`, `f`, `c` (channel), `e` (all asset refs) | changelog |
| Asset | 3063 | (none) | `i`, `x` (component sha256), `version`, `url`, `m`, `size`, `filename`, `f`, `T` (software target) | (none) |
| Review | 30065 | `<app-id>` | `rating` (0.0 to 5.0, one decimal) | review text |
| Publisher migration | 30066 | `<app-id>` | `p` (successor key, hex; omit to revoke) | note |

- `f` values describe OS and architecture (`linux-x86_64`, `linux-aarch64`).
  On kind 3063 assets, `T` identifies the intended packaging or execution
  environment when platform and MIME type are insufficient to select a compatible
  consumer. The optional software-target field is proposed for adoption by
  other NIP-82 implementers. OCI component resolution is client-specific.
  Manifest, config and layer assets all carry `T=flatpak-oci` and their applicable
  `f` platforms. MIME type distinguishes the component roles; only a manifest is
  an installation entry point. Each `url`, bare SHA-256 `x`, and `size` describes
  that component's bytes. Match the verified manifest's config/layer descriptors
  to assets in the same signed release by hash, checking MIME and size as well.
  Registry URLs use `/v2/<repository>/manifests/sha256:<hash>` for manifests and
  `/v2/<repository>/blobs/sha256:<hash>` for config/layers. Blossom URLs may use
  any host; no sibling-URL convention or ncontainer event is required. Runtime
  and permissions come from the verified config, without downloading layers.
  Public registry URLs can require a bearer-token exchange; generic HTTP
  consumers need directly downloadable copies, such as Blossom URLs.
- One release references all architecture assets. `--upload-only` pushes each
  architecture without signing; `--asset` publishes them together without
  the build tree. Self-publication enables `--legacy-oci`, adding the same
  manifest's registry location for v0.2.0 clients. One release serves both
  readers; config and layer assets do not carry legacy install locations.
  Third-party publishers may omit the legacy location, deliberately requiring
  a component-aware client (0.3.0 or later) for OCI installation. v0.2.0 cannot
  install those component-only releases; native Flatpak bundles are unaffected.
  `T` is a shared convention now: ngit ships it as of its 2026-11
  release, so the exact spelling `flatpak-oci`
  (`orchard-core/src/oci_asset.rs`) is the interop contract; a spelling
  drift would silently un-install every Flatpak target ngit publishes.
  The cross-implementation rule: an unrecognized or absent `T` means the
  asset is not a Flatpak target (skipped for install, kept for display),
  and absence of any installable target still lists the row with no
  install. Older asset shapes keep their own disambiguation and need no
  `T` (registry `docker://` locations, Flatpak MIME or bundle filename).
  Since 0.6.0 readers drop `oci:` locations from relay events: they name a
  path on the reader's own machine, never a publisher's artifact.
  Unknown tags need not prevent other clients from reading compatible assets,
  but MIME and platform alone cannot distinguish Flatpak OCI from other OCI
  targets. Orchard does not infer a Flatpak target for untagged component graphs.
  `--prepare` exports unsigned layouts and component files for other publishers.
- **Migration:** a 30066 signed by the OLD key hands the app id to a successor; once the
  successor's listing exists, the old row stops projecting. Replaceable per (app id,
  old key); revocation is a newer statement with no `p`. Only the listed key can
  authorize its own replacement.
- **Reviews are replaceable per (pubkey, app id):** one identity holds one review per
  app, editing is republishing, a malformed rating is a protocol-level error.
- Media are plain URLs the publisher hosts; Orchard runs no media service.
- Reading: a reader subscribes the structural catalog kinds (32267, 30063, 3063,
  30066) and the reviews (30065) as separate unbounded REQs, and profiles (kind 0)
  in a third capped REQ (the newest few hundred). On the public relays kind 0 is the
  whole of Nostr; combined, the profile firehose never reaches EOSE and drowns the
  catalog kinds behind it, so no row ever projects (the 2026-10-15 Armada miss).
  Each catalog-side stream anchors its reconnect `since` on the newest event of its
  own kinds: one shared anchor meant a single fresh review could push it past
  releases the feed had never seen, and a reconnect then skipped them forever (the
  2026-11-07 stale-catalog lesson).
- Rules: relays are dumb mirrors, the client reads several and merges. Curation is
  published as event lists users opt into. The relay list is itself a published event
  plus a hardcoded fallback. Orchard operates a kind-restricted nostr-rs-relay
  (`relay/` is the operator kit, verified against 0.10.0; admission accepts exactly the
  six kinds above); test and probe events self-expire via NIP-40, and the operator
  purge recipe is in `relay/README.md`.

## Trust without review

1. **Verify before install:** the fetched manifest's digest must match the release
   event's pin, otherwise refuse. The page and rows show the check; verdicts cache on
   disk keyed by location plus pin.
2. **Key continuity:** the client privately pins first-seen publisher keys per app id
   (`continuity.json`, never published). A new key for a known app id wears an amber
   "New publisher key" badge; a migration statement naming the key turns it into a
   green "Publisher migrated". An update from a different key than the deployed one
   confirms in amber with the same disclosure.
3. **Repository proof:** `orchard-publish --prove` writes the publisher's npub to the
   repo's default branch (contents API); the client derives the forge raw URL from the
   repository tag itself. Verified listings wear the check beside the repository link
   and a quiet check on rows. github.com today; other forges are a recorded miss.
4. **NIP-05 verification:** a `name@domain` claim is checked against the domain's
   `/.well-known/nostr.json`, one fetch per claim per session; failure is unverified,
   never a guess.
5. **Review hygiene:** publisher self-reviews are flagged and excluded from aggregates;
   keys first seen under a week ago carry a "new key" marker but are never excluded;
   everything else counts once per identity.
6. **Personal graph:** the signed-in identity's kind 3 (read-only, anonymous, social
   relays) defines the circle; indexd crawls reviewers' contact lists for the two-hop
   set (`/v1/graph`). Glyphs and a circle-only aggregate qualify facts; nothing ranks.
7. **Honest permissions:** read from the artifact itself, human-readable grants with
   risk levels. The sandbox is the mitigation for permissionlessness.

### App id ownership (decided 2026-12-07, issue #10; ships in 0.7.0)

Any key can list any app id, so every app id needs exactly one owner, decided the same way by the client and the hosted indexer. The rule lives once, in `orchard-nostr`.

- **Proof from the app id.** For `io.github.<account>.*`, a repository proof (`orchard.txt` naming the key) in a repository owned by `<account>`; a proof in any other repository proves that repository, not the id. For any other reverse-DNS id, an app-id file at a `/.well-known/` path on the id's domain, listing app ids and the keys allowed to publish them, fetched without redirects (Flathub verifies domain ids the same way). NIP-05 is not proof: shared providers hand out addresses on their domain to anyone, so a NIP-05 address shows the domain vouches for a person, not that the person controls the domain.
- **First received is the fallback.** With no proof, the owner is the key whose listing was received first: the time the indexer or client received it, never the event's `created_at`, which the signer chooses. indexd keeps receive times with its event cache, seeded once from the cached events' timestamps on the first start that has them.
- **Proof beats first received,** and an unproven owner is displaced only by proof. Ownership otherwise moves only by a migration signed by the current owner naming this app id (a chain is followed link by link). A proof that stops checking out keeps its last good result for 7 days.
- **Non-owners are hidden** from browse, search, the hosted remote and the web page. When the owner is unverified, the owner's detail page carries a collapsed line listing the other publishers, so a developer who can't prove the id stays reachable. An app installed from a non-owner keeps its row for that user, marked as such. Uncontested apps carry no "unverified" label: proof shows only as a positive check.
- **The hosted remote serves one ref per app id,** the owner's, and the web page and `/v2` routing follow the owner. Plain flatpak users of a remote have no pin, so after a change of owner `flatpak update` follows the new owner: the hosted indexer is trusted with the ownership call, as Flathub is.
- **Re-anchoring.** The client's pin for an installed app is `installed_from` (the key its installed build came from), written only when an install or update succeeds. After a migration, the pin moves on the successor's first update, confirmed with the green "Publisher migrated" disclosure; a revocation before that moves nothing. After a change by proof, nothing moves on its own: the row offers a switch, an ordinary update with the amber disclosure, and the pin moves on confirm (this is also the lost-key recovery path). An app with no pin adopts the owner's key on its first update through Orchard.

## Flathub ingestion

Read AppStream locally from the user's existing flathub remote: zero mirroring, zero
network for the catalog. Rendered as the "Flathub" channel; Orchard-native apps as the
"Orchard" channel. One unified catalog.

Other enabled classic remotes (FlatPark and the like) ingest as extra channels through
the same reader: `flatpak remotes` enumerates (disabled and `no-enumerate` remotes
skipped, same-URL subset remotes deduped), each remote's AppStream parses with the same
code, and the row carries its origin remote so install, metadata, and updates route to
the installation that hosts it. A remote whose AppStream never synced (just added,
never searched) is refreshed client-side with flatpak's own catalog fetch and merged
late; a dead remote times out and stays absent. The same app id on two remotes renders
once, the built-in remote's row winning; per-channel twins are a follow-up. Orchard
itself stays read-only over flatpak state, with the one issue #7 exception (above): it
adds exactly one remote, its own, and no other `remote-add`, no key handling.

### The flatpak remote surface (issue #7)

The catalog is a real flatpak remote. `oci+` remotes fetch `{base}/index/static` (an
OCI index response) and synthesize the ostree summary client-side; per-image metadata
comes from the response's `Labels` member (`org.flatpak.ref` names the ref,
`org.flatpak.metadata` carries the flatpak metadata ini; ground truth: flatpak 1.18.4
`common/flatpak-oci-registry.c`, `get_image_metadata` reads Labels, not Annotations).
`xa.oci-registry-uri` in the summary names indexd itself, and indexd proxies `/v2`
against the URLs the verified catalog already carries (manifest GETs send the Accept
header some registries 404 without; 401s do the anonymous bearer dance flatpak never
attempts). The proxy is a relay, not a store: digest-addressed URL tails, nothing
cached, flatpak verifies every digest against the publisher's pin. One artifact, two
configurations: loopback for the local client (registered automatically, `--if-not-exists`,
best-effort), hosted behind a reverse proxy for anyone (`--listen`, `--relays`,
`--public-url`; the systemd unit in `packaging/systemd/`). Spike answers: flatpak OCI
remotes carry no AppStream branch, so GNOME Software/Discover show the metadata the
summary's flatpak metadata ini provides, thin by web-store standards; `.flatpakrepo`
one-click for `oci+` URLs is parked, the copy-paste command is the documented path.
Trust posture: an indexer is a Nostr relay with a flatpak face; convenience, not
verification. No operator-side verification service, ever: it converts "publisher
signed" into "operator attests", a model change dressed as a feature.

## Client

- **Top bar:** the mark (home: exits every overlay back to the All apps list with search
  and channel reset), the search box centered, the channel dropdown, the account
  control (profile picture when signed in, sign-in plus Settings when not).
- **Categories:** a chip row (All + categories). The chosen chip wears its size
  ("Games · 214") in the same ink; unselected chips stay bare; All wears the catalog
  total. The footer carries the world's line ("N apps · M installed") and the About
  info icon; the About modal keeps version, license, and source link.
- **Detail page:** identity header with Open / Update / Verify-and-install at top right
  (a running job's progress pill takes the slot), a bottom cushion under the last
  section, and Remove as a quiet danger button at the foot. Key changes surface as an
  amber banner. Risk buttons brighten their tint on hover; nothing inverts.
- **Confirm modals:** one shape for install, update, replace, remove, job cancel, and settings clears. Enter confirms; Escape or the backdrop dismisses; the card repeats version,
  publisher/proof state, and medium-and-high grants.
- **Jobs:** the status bar's right side carries stage, percent, elapsed; the pill grows
  a thin progress edge; cancel on the pill opens the confirm modal, and confirming sends SIGINT, so flatpak unwinds. An exit code is not the outcome: a job is believed only when a fresh
  installation list agrees. Notes and errors hold ten seconds, then the bar goes quiet.
- **Reviews:** section collapsed by default (header shows count and average); compose
  is a mode (`r` or the invitation): digits 1 to 5 rate, Enter posts, Escape leaves
  compose before it closes the page. An existing review pre-fills (caret at the end)
  and the invitation reads "Edit your review".
- **Settings:** Catalog (the channel the store opens on), Relays (event and social sets, editable, reset to the
  rendezvous set; live health badges, live / quiet Nm / down retrying, fed by
  indexd's `GET /v1/relays` on the 30s cadence, with a "relays unreachable"
  footer warning when every tracked relay is disconnected), Updates cadence,
  Privacy (remote images), Cached data (image and event cache clears). Settings
  live in `$XDG_CONFIG_HOME/orchard/settings.json` (inside the flatpak, `~/.var/app/rocks.orchard.Orchard/config/`) behind a handle shared with indexd, so
  edits persist atomically and apply live (relay edits within a second). Precedence:
  environment beats file beats defaults. Trust-relevant behavior is never configurable.

## CLI

Headless access to the same store: for users without the GUI, and for scripts. The
binary is multiplexed, so `flatpak run <app-id> search foo` works inside the flatpak
with no second exported binary.

- **Shared job engine:** the install, update, and remove paths (digest verification
  against the release pin, runtime pre-flight, the update seam (uninstall-then-
  install for direct-path installs, retired for the client's remote-addressed
  installs, see Decisions), the believe-it-only-when-a-fresh-installation-list-agrees
  verdict, and the confirm disclosure data) are extracted from the GPUI store into a
  headless crate the GUI and the CLI both call. The CLI never re-implements the seam;
  this extraction is the bulk of the work and lands first.
- **Commands:** `search`, `info`, `install`, `update`, `remove`, `list`,
  `relays list|add|remove|reset`.
- **Catalog:** reuse a running client's indexd on `127.0.0.1:7780` when it answers
  (shared event cache, fast repeat queries); otherwise embed an ephemeral instance,
  the way the GUI does, and tear it down at exit.
- **Confirmations:** print the disclosure (version, publisher/proof state,
  medium-and-high grants) and prompt y/N on a TTY. Piped runs need an explicit
  `--yes`. The prompt is the CLI's one confirm modal.
- **Relays:** `orchard relays` edits the same `settings.json` through the shared
  `SettingsHandle`, so a running GUI applies the change live.
- **Out of scope (v1):** classic flatpak remote management (read-only over flatpak
  state stands; `flatpak remote-add` already exists and stays the tool for it), and
  identity: NIP-46 sign-in, reviews, and publishing stay GUI-only for now, a
  headless signer is its own project.

## Crates

| Crate | Role |
|---|---|
| `orchard-core` | domain types, event model, digest + permission logic |
| `orchard-flatpak` | the *only* place the flatpak CLI is invoked (auto `flatpak-spawn --host` when sandboxed) |
| `orchard-indexd` | local shim: Flatpak OCI registry-index on `127.0.0.1` (+ standalone bin); hosts the Nostr read path (relay threads, verified feed, event cache) and serves the merged catalog |
| `orchard-nostr` | NIP-82 events both ways: the verified read feed, the sync relay client, shared event builders |
| `orchard` | GPUI app |
| `orchard-publish` | manifest → build → OCI push → sign → Nostr event |

## Build environment

The host is an atomic Fedora image: no host toolchain, no host cargo. All builds run in
podman (rustup and the registry in named volumes, toolchain pinned by
`rust-toolchain.toml`); run the binary on the host, which owns the Wayland session.

```
./scripts/build.sh check                 # whole-workspace typecheck
./scripts/build.sh test --workspace
./scripts/build.sh build --release
```

The container's Fedora is a hard pin (Fedora 43, glibc 2.42) because the published
flatpak runs against its runtime's glibc and a newer build toolchain dies inside the
sandbox; bump the pin with the runtime the publish manifest targets, and wipe
`target/release` after bumping.

## Status

| Milestone | Scope | State |
|---|---|---|
| M0 | OCI format spike: image format proven against flatpak 1.18.4 and a live registry; client-side digest verification | done 2026-10-10 |
| M1 | Client shell: GPUI window, Flathub catalog from local AppStream, search, detail, install with progress | done |
| M2 | Flatpak seam in one crate; sandbox networking (sandbox-bound port reachable from host) verified | done |
| M3 | Nostr read path: relay connect, kinds fetched and verified, merge into the publisher channel, proven end to end with a hand-rolled test publisher | done |
| M4 | Permissions viewer (built, reads the real sandbox from the artifact); `orchard://` scheme handler | done |
| M5 | Publish CLI: manifest → build → push → sign → events, proven live against a TLS registry | done |
| M6 | Reviews, review trust, circle + two-hop graph, self-distribution (Orchard publishes itself through the ordinary path), rendezvous topology | code complete 2026-10-11 |
| M7 | The public loop: tags ship through CI to ghcr, install and update through the GUI | v0.1.0 through v0.5.6 shipped, 0.6.0 in preparation; the 0.3.0 to 0.4.0 self-update proven live 2026-11-04 |
| M8 | Headless CLI on the multiplexed binary: job engine extraction, search/info/install/update/remove/list, relays | design agreed 2026-10-21 |

**M7 open items:**

- [x] The update handoff test: attempted live with 0.1.2 (installing 0.1.4): verify
      and download succeeded, the flatpak step failed ("is already installed"). Root
      cause and redesign 2026-10-15: the update seam is now uninstall-then-install
      (see Decisions), proven against hello artifacts and a bundle app. The 0.1.x
      to 0.2.0 hop itself stays manual: the old client performs the update and
      fails, so release notes ask for one uninstall + reinstall, the last manual
      hop. 0.2.0 and later self-update through the new chain (bundle artifacts in
      place, image artifacts through the chain).
- [ ] Purge the six inert probe rows from the production relay's database (operator
      action; recipe in `relay/README.md`).

## Risks / open questions

- App id ownership (decided 2026-12-07, see Trust without review; ships in 0.7.0). Residual risks: an unproven id belongs to whoever is received first until someone proves it, and the hosted remote's plain flatpak users follow whatever owner the indexer resolves.
- GPUI on Linux is its youngest backend; API churns. Pin the exact version (`=0.3.0`); watch signatures.
- Review spam / sybil resistance: executed defenses are in Trust without review; the
  residual is accepted: a fresh client with no circle can still be flooded with noise,
  which nothing prevents (intent is unreadable; only permissions are enforceable).
  Relay-side friction (per-key limits, the nauthz admission hook) is operator policy,
  parked until dogfooding shows a need.

**Resolved 2026-10-11:** event kinds reconciled with Zapstore's `zsp` reference
implementation; license settled to MIT-only; OCI index endpoints and annotation keys
confirmed in M0 (ground truth: `common/flatpak-oci-registry.c` in the flatpak repo).

## References

- Zapstore: https://github.com/zapstore/zapstore
- Flathub website monorepo: https://github.com/flathub-infra/website
- Flathub docs: https://github.com/flathub-infra/documentation
- `flatpak-remote(5)`, `oci+https://` extension: https://www.mankier.com/5/flatpak-remote
- Harbor: request for native Flatpak index support: https://github.com/goharbor/harbor/issues/22997
- Pulp: hosting Flatpak OCI images (`/index/dynamic`): https://pulpproject.org/pulp_container/docs/user/guides/manage-flatpak/
- Flatpak 1.17: direct OCI install / sideloading: https://ostechnix.com/flatpak-1-17-0-oci-direct-install-sideloading/
- flatpak-container-tools (flatpak → OCI): https://gitlab.com/flatpak-container/flatpak-container-tools
- gpui: https://crates.io/crates/gpui · https://gpui.rs
