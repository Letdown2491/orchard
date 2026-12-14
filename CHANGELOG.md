# Changelog

## v0.6.0 (2026-12-14)

A new interface toolkit, installs on older flatpak, and a round of safety fixes across the app, the catalog service and the publisher.

**Publishers: what to do.**

- **Calling the reusable workflow:** move both `uses: ...orchard-publish.yml` and `orchard-ref` to `v0.6.0`.
- **`key-file` is read against the manifest's folder only (issue #39).** 0.5.x still used a path that only worked from where you ran the publisher, with a warning. That fallback is gone, as announced: make the path relative to the manifest, or set `ORCHARD_NSEC`.
- **The publisher now refuses a manifest readers would drop.** `app.id` must be a valid flatpak app id, and `homepage`, `icon` and `screenshots` must be http(s) addresses (`repository` may also be `nostr://`). Before, such a listing published and then showed up nowhere or lost its links.
- **`--prove` needs exactly `https://github.com/<owner>/<repo>`.** A longer link never earned the check mark in the app, and now fails up front.
- **`oci:` asset locations are ignored.** They name a path on the reader's machine. Publish to a registry or an https URL.
- **The reusable workflow's `version` input is deprecated.** It was never used; the manifest or the tag sets the version. Passing it still works.

- **Orchard runs on GPUI 0.3.0 (issue #41).** The interface toolkit moves forward a year, with a new renderer that draws on your graphics card. The flatpak now asks for GPU access (`devices=dri`), so the update lists one new permission.
- **Apps install on flatpak older than 1.17 (issue #43).** Those versions, such as Ubuntu 26.04's 1.16, can't install from an image file, so Orchard now installs through its own built-in remote there. Right before installing, it checks that the remote is its own and offers exactly the version the publisher signed, and changes nothing if not.
- **The built-in `orchard` remote is on only while Orchard runs.** Orchard turns it on at start, pointed at its own service, and off when it quits, so `flatpak update` and GNOME Software only use it while Orchard is open. If you added a remote called `orchard` yourself for a hosted index, Orchard takes the name back; add yours under another name, such as `orchard-rocks`.
- **Update only replaces a build from the same source.** An app installed from Flathub or another remote is no longer offered as an update by a publisher's listing. Switching an app to a publisher's build is its own action, Replace, whose confirmation says which source it replaces.
- **Fixed: `flatpak update` could miss a new release for a while.** The remote didn't tell flatpak to check for changes, so it kept using an old copy of the app list and said "Nothing to do". This affects the built-in remote and apps.orchard.rocks.
- **Fixed: apps.orchard.rocks offered ARM computers the Intel version of every app (issue #47).** Each architecture is now listed with its own builds, so `flatpak install` from the hosted remote can work on aarch64. Builds from before architecture tags are offered to x86_64 only.
- **Publishing: registry sign-in follows the same rules as the app (issue #27).** The publisher had its own copy of that code, with fewer checks. Your registry password now only goes to an https address, to your own machine, or to a registry you chose to reach over plain http.
- **Fixed: a failed update could hide a change of publisher (issue #40).** Orchard noted the new publisher before the update ran, so if it failed or was cancelled, the "New publisher key" notice didn't show again. The note is now made only once the update is in place.
- **Fixed: the relay field in Settings ignored its selection (issue #28).** After Ctrl+A, Backspace deleted one character instead of the whole address. The search box, the review draft and the relay field now share one editor, which can no longer crash on accented or emoji text, and the review draft gained copy, cut and paste. A draft stays with the app it was written for.
- **Safer handling of what publishers send.** Links in listings must now be ordinary web addresses, and images and registry checks only reach public addresses; images are capped at 16 MiB, and one too large isn't fetched again each launch. The repository check mark only appears for a plain owner and repository address, and the web pages tell browsers not to run scripts. A git repository on Nostr links to its gitworkshop.dev page.
- **Fixed: permissions could come from the wrong build.** The app page and the update confirmation now both show the permissions of the build about to be installed. When those aren't known yet, the page shows the installed version's under a heading that says so. Inside the flatpak, an installed app's page (Orchard's own included) used to show no permissions at all; it now reads them.
- **Fixed: "Publisher migrated" is shown only for a real handover.** A key's statement now counts only for the app it names, and only from a key you had already seen for that app.
- **Fixed: review contact lists are checked.** Follow lists and profiles that fail their signature check are ignored.
- **Fixed: one wrongly dated event could stop the catalog updating.** Events dated well into the future are now ignored.
- **Fixed: Orchard's own listing showed only under All.** Its category was spelled the AppStream way, which publisher listings don't translate, so the System chip never included it.
- **Orchard's listing has screenshots.** The catalog, an app page and Settings now show on Orchard's own page, in the README and in software centers that read the native packages.
- **Faster catalog service (issue #30).** The catalog is built once per change instead of once or twice per request.
- **Clearer messages.** A cancel that arrives after the job finished says so, a failed step after an uninstall says the app was removed, and a flatpak that stops answering is given up on instead of stalling the app.
- **Release builds are pinned.** CI pulls its build images by digest and installs a checksum-pinned rustup, the reusable workflow builds the publisher with the pinned compiler, tests run on ARM too, and the licence notices name the patched forks that ship.

## v0.5.6 (2026-12-13)

A small fix release for publishers making their first release, and for anyone on an older flatpak.

**Publishers: what to do.**

- **Calling the reusable workflow:** move both `uses: ...orchard-publish.yml` and `orchard-ref` to `v0.5.6`. In earlier versions its jobs were skipped when another repository called it, so the run ended as "skipped" and published nothing. Your workflow also needs `permissions: contents: write` and `packages: write`, or GitHub refuses the run at startup; the template now has them.
- **First release on ghcr.io:** the upload now succeeds with a warning while the package is private. Make the package public, then re-run the signing job.

- **Fixed: installs failed with a misleading error on flatpak older than 1.17 (issue #43).** Those versions can't install from an image, and reported "No remote refs found". Orchard now checks first and says which version it needs, before it downloads anything or an update removes the installed app. The README states the requirement. Ubuntu 26.04 ships 1.16; the Flatpak team's `ppa:flatpak/stable` has a newer one.
- **Fixed: `--upload-only` failed on a new, private ghcr.io package (issue #45).** The push had worked, but the check that anyone can pull it failed the run before CI saved the metadata. It's now a warning when only uploading. Signing still refuses until the package is public, and says so.
- **Fixed: the reusable workflow skipped its jobs for every caller (issue #46).** They were guarded on an event name a called workflow never sees. The template caller also lacked the permissions the workflow needs.
- **Fixed: images carried two AppStream snippets (issue #42).** Trees from `flatpak-builder` already hold one, and the publisher added its own at the same path, so which version `flatpak list` showed was down to chance. Only the generated one ships now. Layers no longer repeat any path, so the same tree builds to a different digest than under 0.5.5; releases already published are unaffected.

## v0.5.5 (2026-12-07)

A hardening release: updates that can't strand an app, a publisher that ships what's on disk, and the security fixes from the 0.5.5 audit.

**Publishers: what to do.** PUBLISHING.md's "Upgrading to 0.5.5" has the details.

- **Using the reusable workflow:** when you bump `uses: ...orchard-publish.yml@v0.5.5`, also set `orchard-ref: v0.5.5`. The input is now required (it used to default to `main`), and without it GitHub refuses the run with "Input required and not supplied: orchard-ref".
- **Your app tree contains symlinks:** republish with a new version. Earlier publishers shipped every symlink dangling, so those installs are broken until users update. Check with `find <tree> -type l`.
- **You patched the symlink bug in your own copy of the publisher:** drop the patch when you move to 0.5.5. The fix is upstream now, and the old patch no longer applies.
- **Your `key-file` path is relative to where you run the publisher, not to the manifest:** it still works in 0.5.x with a warning, and stops in 0.6.0. Make the path relative to the manifest's folder, or use `ORCHARD_NSEC`.
- **Your scripts pass `--prove` with `--skip-relays`:** drop one. The combination was silently ignored and is now an error.

- **Fixed: symlinks in an app tree shipped broken (issue #18).** The publisher wrote each symlink pointing at its own path on the build machine instead of its target, so every link dangled once installed, and the size walk followed links, so a directory link could leave the tree or loop. Links now ship with their real targets and sizing never follows them. Trees without symlinks build to the same bytes as before.
- **Fixed: aarch64 images named an x86_64 runtime (issue #20).** The publisher copied the tree's `runtime=` and `sdk=` lines as written, so an aarch64 build asked flatpak for the x86_64 runtime. The refs now name the arch being built.
- **Fixed: an update could leave an app uninstalled (issue #19).** An update that needed a new runtime removed the app before deploying the runtime, and checked the runtime before it existed, so every system-scope runtime update failed with the app already gone. The runtime now deploys first, and if an update does leave the app removed, the message says so and how to put it back.
- **Fixed: Orchard's logs landed under the launching shell's name (issue #17).** Started from a desktop session, Orchard inherited the shell's journal stream; it now logs as `orchard`.
- **Security: tighter checks on untrusted input.** App ids outside flatpak's grammar are refused before they reach cache paths; a bundle's ref and metadata are read from its header the way flatpak reads them; the hosted proxy fetches public addresses only, caps concurrent requests and bounds its token reads; clearing the event cache is local-only; and a hosted indexer shows a NIP-05 address only after verifying it. Details are in the repository's security advisories.
- **Hosted indexers keep their event cache (issue #24).** The shipped systemd unit protected the home directory the cache lived in, so every write failed and retried each second. The cache now lives in the unit's state directory, and a failed write backs off up to five minutes.
- **Publisher papercuts (issue #26).** `key-file` resolves beside the manifest (with a 0.5.x fallback, above) and a missing one names its path; `--prove` with `--skip-relays` is refused instead of ignored.
- **Licence notices ship with every package (issue #23).** Each package carries `THIRD-PARTY-LICENSES.txt`, the notices of every crate the binary links.
- **CI gates every release (issue #21).** Format, clippy and the full test suite run on every push, and both release workflows wait for them; every action is pinned by commit.
- **Docs caught up (issues #22, #25).** Caller pins, the tree hand-off rule, the Arch package's arches and DESIGN.md's milestone status now match what ships.

## v0.5.4 (2026-11-20)

- **Fixed: proxied fetch failures carry the upstream's real status
  and a reason.** Every failure path in the indexd `/v2` proxy
  answered a bare empty 502, which told a client nothing: an upstream
  404 (missing ref), a 429 rate limit, and a dead relay thread were
  indistinguishable from outside. The upstream registry's own status
  now reaches the client as itself, with its Retry-After forwarded
  and a one-line reason in the body; transport and token-dance
  failures stay 502, but say which. This matters more as machine
  consumers arrive (root-driven `--assumeyes` pulls from long-lived
  machines need the 429 to back off), and it is the fix for the
  hosted remote's opaque breakage: the empty 502 was indexd's own
  shape, not the reverse proxy swallowing a body. The hosted remote
  at apps.orchard.rocks was redeployed onto this release, which
  closed the outage: its stale binary predated the v0.5.3 Accept fix
  and every manifest fetch through the remote failed.
- **The store page says what the remote serves.** The app list states
  up front that the catalog covers OCI-image artifacts only: a
  bundle-only `.flatpak` app never appears through a remote.

## v0.5.3 (2026-11-20)

- **Fixed: proxied manifest fetches 404 after the token dance.** The
  v2 proxy's retry after the bearer-token exchange dropped the Accept
  header, and ghcr answers a manifest GET that names no manifest media
  type with 404. The initial request carried the types; the retry
  carries them too now. This is the last piece the 0.5.2 hosted-install
  fix needed: 403 (bare credential) fixed there, 404 (missing Accept)
  fixed here, verified end to end against ghcr.

## v0.5.2 (2026-11-20)

- **The catalog is browsable on the web (issue #13).** A hosted indexer
  now serves one read-only, server-rendered page set beside its API:
  the app list at `/apps` and a detail view per app. No framework, no
  client-side JavaScript, no write path. The detail page carries the
  description, category chips, screenshots (a CSS-only horizontal
  strip), reviews with count and average, the digest pin, and the
  `remote-add` and `flatpak install` commands, so a shareable link is
  all it takes to point someone at an app. The palette follows the
  visitor's system theme with the app's dark greens, every
  publisher-controlled field is HTML-escaped, and pages carry an ETag
  with `no-cache`, so a stale copy can never render and an unchanged
  page costs a 304.
- **Fixed: installs through a hosted remote failed with 403.** The
  indexd `/v2` proxy sent the registry token as a bare credential
  without the `Bearer` scheme after the token dance, which ghcr
  answers 403. Installs through the GUI's in-process path worked; every
  install through a hosted indexer did not.
- **Fixed: a hosted daemon could not start on a fresh box.** The
  standalone runner exited when no catalog file existed, but a hosted
  deployment legitimately starts empty: the relays are the source of
  truth and verified events merge over the base within seconds. An
  explicitly named missing file is still an error.
- **Proxy failures log their error chains.** The two silent paths in
  the registry dance now print what failed, so a hosted operator sees
  a reason in the journal instead of a bare 502.

## v0.5.1 (2026-11-20)

- **Corrected release notes.** The v0.5.0 tag froze the self manifest
  before its notes were updated, so the 0.5.0 events on the relays
  described 0.4.1's changes. 0.5.1 carries no code changes: the same
  0.5.0 release republished under the notes it should have worn.

## v0.5.0 (2026-11-20)

- **Native Linux packages (issue #1).** The release CI builds deb
  (cargo-deb), rpm (cargo-generate-rpm), Alpine apk (abuild in an
  alpine container), and Arch pkg artifacts for x86_64 and aarch64 on
  every `v*` tag, and attaches them to the GitHub release beside the
  oci-archive, each artifact wearing a minisign signature.
- **The catalog serves as a real flatpak remote (issue #7).** indexd
  answers `flatpak remote-add --oci`: a static `/index/static` (the
  OCI index response flatpak synthesizes the ostree summary from) and
  a `/v2` proxy that serves blobs by digest against the verified
  catalog only. The client registers its own remote at startup and
  installs publisher apps the classic way, so updates run through
  `flatpak update` and the uninstall-then-install seam is retired for
  these installs (it survives only for direct-path installs). Hosted
  indexers take `--listen`/`--relays`/`--public-url`, with a systemd
  unit in `packaging/systemd/`.
- **The first copy is verifiable (issue #8).** Release artifacts wear
  minisign signatures (`.minisig`) and the public key ships at
  `packaging/minisign.pub`, so the bootstrap curl + install can be
  checked through a second channel instead of download-and-pray. In
  CI the signing key lives in `$RUNNER_TEMP` under `umask 077` with a
  trap-verified removal.
- **Publishing is a reusable workflow (issue #9).** The proven
  self-publish path is extracted to
  `.github/workflows/orchard-publish.yml`: an app repo consumes it
  with `uses:`, passing its publish manifest and a build matrix;
  PUBLISHING.md documents the caller shape.
- **Relay health is visible (issue #12).** orchard-nostr tracks
  per-relay health (connected, last frame, last error, failures) and
  indexd serves computed frame ages at `GET /v1/relays`; the GUI polls
  it on the 30s cadence: Settings' relay rows wear live / quiet Nm /
  down, retrying badges, and the footer reads "relays unreachable"
  when every tracked relay is disconnected.
- **The /v2 proxy is hardened (self-audit).** Proxy fetches moved off
  the current-thread runtime (oneshot head, mpsc body) onto a shared
  pooled upstream client with a tight connect timeout and a 30-minute
  overall cap, and the proxy answers only digest-pinned rows over
  https (http allowed for loopback hosts), the same fetch gate the
  client-side token path applies.

## v0.4.1 (2026-11-07)

- **Per-stream reconnect anchors.** The structural catalog kinds
  (listings, releases, assets, migrations) and reviews now subscribe as
  separate streams, each anchoring its reconnect `since` on the newest
  event of its own kinds. One shared anchor meant a single fresh review
  could push it past catalog events the feed had never seen, and a
  reconnect then skipped them forever until a cache-clear refill.
- **Same-day push order in the Updated sort.** The list's recency sort
  ranks on the newest *arrived* release's signed time, not the
  installable pick's: a release that builds nothing for this machine no
  longer drags the row's date back, and two apps pushed the same day
  list in push order (newest first) instead of alphabetically. Reviewed
  (Flathub) rows rank at their date's midnight, so they still interleave
  by day.
- **`run.sh` warns on an unreachable relay at launch** and no longer
  points dev runs at the local demo relay by default: the shipped
  public rendezvous set is the default, and the local relay is opt-in
  (`ORCHARD_RELAYS=ws://127.0.0.1:8008 ./scripts/run.sh`). A dead
  relay used to fail silently, and a dev run against the local relay
  alone showed a month-stale catalog that looked like a sorting bug.

## v0.4.0 (2026-11-03)

- **Multi-channel releases.** A publisher is no longer required to build
  the stable branch only: a release's channel names its flatpak branch
  (`stable` and `main` mean stable, anything else deploys at its own
  branch), `orchard-publish` takes `release.branch` (or
  `ORCHARD_PUBLISH_BRANCH`) and fails when branch and channel disagree,
  and the client shows a channel flag on non-stable rows, a channel
  dropdown beside the page's install button, and deploys channels in
  parallel (update matching is same-branch only).
- **Copyable install errors.** The status bar's install error line opens
  a modal carrying the full text with a Copy button, for pasting into a
  bug report.
- **The `orchard://` scheme handler (M4 complete).** The desktop entry
  registers `x-scheme-handler/orchard`; a link like
  `orchard://app/<id>?publisher=<key>` opens that app's page (flatpak
  exports the mime type at install). Malformed links open nothing.
- **Handover re-anchoring.** An installed app whose publisher handed
  over updates against the successor's row, and the update names the
  handover ("completes the publisher handover") instead of warning
  about a new key: the installed key's signed migration is the
  authorization, and it rides the row as `successor_to`.

## v0.3.0 (2026-10-21)

- **Releases publish as NIP-82 component assets.** A self-publication now
  signs a component graph: a config asset, a layer asset per architecture,
  and a manifest referencing them, each digest-pinned in its own kind 3063
  event, with the release pointing at the parts. The `T` tag names the
  installable target (`flatpak-oci` beside the other OCI kinds), so a
  release can carry several OCI flavors without them competing for one
  install button. The wire contract is pinned by a golden fixture test.
- **0.2.0 clients still update in place.** Each manifest asset also carries
  a legacy registry location pinned to the same digest as the asset's own
  `x` tag (the publisher enforces the match, the golden test pins the tag
  set), so the unmodified 0.2.0 reader resolves the new release through its
  existing OCI install path: coming from 0.2.0, update in place, nothing to
  do by hand. The recorded trade-off: a third-party publisher adopting the
  component shape without a legacy location is invisible to 0.2.0 clients,
  which is accepted for releases that do not need the old chain.
- **One release per version, not per architecture.** The tag-driven
  publish previously let per-arch jobs overwrite one release; each runner
  now uploads its artifact and exports unsigned asset metadata, and one
  final job verifies the hosted manifests and signs a single release
  referencing both architectures.
- **Runtime and permissions move into the verified image config.** They
  rode unsigned event tags; they now come from the image config bytes,
  which are hash-pinned in the signed events, so what the pre-flight and
  the permissions viewer show is the same bytes the runtime will run.
- **Install gating keys off the signed shape.** Bundle versus image
  installs are chosen from the release's component assets, a mismatched
  `flatpak_ref` hard-fails the install, and the remaining unreachable
  states in the fetch and install paths return errors instead of panics.
- **From 0.2.0 this update also brings the screenshots feature** (the
  listing `screenshot` tags of v0.2.1, which was never published), so app
  pages gain the screenshot strip beside this release's changes.

## v0.2.1 (2026-10-16)

- **Listings carry screenshots.** The publisher manifest's `[app]`
  gains `screenshots` (absolute URLs, best first), which ride the
  listing event as `screenshot` tag rows; the store parses them into
  the catalog and publisher apps now render the same screenshot strip
  (with the same disk cache) that reviewed AppStream apps always had.
  Older publishers and older stores ignore the tags on both sides:
  a pre-screenshots publish is silent about them, a pre-screenshots
  store just shows no strip.

## v0.2.0 (2026-10-15)

- **Zapstore releases install and update.** Apps published in Zapstore's
  shape now flow through the whole store: the artifact location is a
  plain https URL (a blossom, the bytes named by their own sha256), the
  pin rides the event's digest tag, and the kind rides content-type and
  file-name tags. The catalog picks the flatpak artifact out of a
  release that also ships apk, exe, and AppImage builds (they share the
  platform tags, so the kind, not just the platform, decides what is
  installable); the client downloads the bundle over https and verifies
  it against the pinned sha256 before anything installs; the bundle
  header carries the metadata ini, so the runtime pre-flight and the
  permissions viewer read the same bytes they get from an image label;
  the install is `flatpak install --user --bundle`. A content-addressed
  URL whose path names a different digest than the event's pin is
  rejected outright, and an unpinned bundle refuses to install: the pin
  is the whole contract when the artifact is one opaque file. The
  Orchard channel accepts Zapstore's `main` channel name beside
  `stable`, and a listing built only for other platforms still shows
  (with no install offer), as before.
- **Updates uninstall first, then install.** Flatpak 1.18.4 refuses
  `flatpak install` over an installed ref at any version (`--or-update`
  included), and `flatpak update` is blind here: the oci: install
  flow's origin remote is transient, so the deployment's Origin names a
  remote that does not exist and there is nothing to serve the update
  from. That is what failed the 0.1.2 to 0.1.4 self-update: verify and
  download succeeded, the flatpak step did not. Image updates now run
  as one chained job, uninstall then install: the running instance
  survives the uninstall (deleted deploys stay mapped), user data is
  kept, and a failed install leaves the cached layout one press away.
  The 0.1.2 and 0.1.4 clients updating to 0.2.0 still run the old
  code, which performs the update and hits the old failure: uninstall
  and reinstall by hand once. That is the last manual hop; 0.2.0 and
  later self-update through the new chain.
- **Bundle updates skip the chain.** A bundle install over an installed
  ref updates in place (proven bundle-over-bundle), so a bundle
  artifact's update is a plain install job: no uninstall step.
- **Update jobs say Update.** The publisher update path ran under
  Install labels end to end (Verifying, then Installing, then
  "Install"): an update keeps Update labels and verbs throughout.
- **The Sources section is now Catalog.** Both channels are required
  (Flathub feeds reviewed runtimes, the Orchard channel feeds publisher
  installs and the app's own updates), so neither belongs behind a
  toggle: the section holds only "Opens on". A settings file saved
  before the change (with a source turned off) is re-clamped to on at
  load.
- **The artifact cache prunes itself.** A finished deploy keeps only
  the newest cached artifact per app (each is roughly a hundred
  megabytes and every older one was there for a retry that never
  comes); a finished remove drops all of them.
- **The relay sync splits profiles from the catalog.** One combined
  subscription made first contact with the public relays a treadmill:
  kind 0 is the whole of Nostr, so the profile firehose streamed
  forever, drowned the catalog kinds behind it, and its EOSE never
  came (the 2026-10-15 Armada miss: the events were on the relay, the
  sync never reached them). The catalog kinds now ride their own
  subscription, whose corpus is small enough to finish, and profiles
  ride a capped one (the newest few hundred, plenty for publisher
  names and icons). The backfill anchor waits for both streams'
  EOSE.
- **Reconnects back off and ping.** Relays and the proxies in front
  of them drop long-lived connections without a closing handshake, so
  the session now pings at each read checkpoint to keep the path
  warm, and repeated failures stretch the retry (doubled each miss,
  five seconds to five minutes) until a session that completes a
  backfill or lives a minute resets the stretch: a relay that resets
  once an hour retries in seconds; one that is down is retried every
  few minutes, not hammered and not spamming the log.
- **Bundle pages stop failing their digest check.** The app page's
  digest check ran the registry verifier on every artifact, and a
  https bundle is not a registry artifact (its pin rides the bytes
  themselves), so a Zapstore app's page claimed the artifact did not
  pass its digest check when nothing had failed. Bundles verify
  against their cached file when one exists; before an install, the
  page shows its neutral sandbox note and the install's verify does
  the checking.
- **The sync path stops paying for nothing.** Re-delivered events
  (every reconnect re-pulls the overlap window) are recognized by
  their id and skip re-verification and re-storage; the event cache
  serializes once per burst instead of once per three seconds while
  a backfill streams; a cached bundle hashes through a stream reader
  instead of landing in RAM; and the client's loopback reads share
  one connection pool.

## v0.1.4 (2026-10-15)

- **Flathub is a required source.** Reviewed installs resolve their
  runtimes and dependencies from Flathub, so the settings row no longer
  offers a switch: it wears the same "required" badge as the pinned
  relay, and a settings file saved before the lock (with the source
  turned off) is re-clamped to on at load.
- **Update checks: launch always, daily by default.** The startup
  comparison is not a cadence anymore: it always runs once per launch,
  whatever the setting says, so a user who never closes the app still
  gets a check every session. The cadence picks the repeats (Off,
  Hourly, Daily) and defaults to Daily; the "On launch" option is
  retired, and a file saved with it maps to Daily at load. Users who
  deliberately picked Off or Hourly keep their choice.
- **The Update button carries the signal.** The amber "Update
  available" badge is gone from the catalog rows and the app page: the
  Update button itself now wears the badge's amber everywhere, so the
  row reads one fact shorter. A publisher-key change is still named:
  as the banner on the app page, and now in the confirm modal when the
  update is launched from a row.
- **The settings page scrolls to its end.** The scroll container's
  content child was a flex item in a column flex container, so when the
  page ran longer than the body the child was compressed to fit instead
  of overflowing: gpui measured zero scrollable range, nothing scrolled,
  and the tail ("Clear cached events") painted under the status bar.
  The container now nests the way the app page does: a flex column
  wrapper reserves the body, the scroll div lays its content out at
  natural height, and a bottom cushion keeps the last row clear of the
  footer.
- **Switching channels leaves the app page.** The channel dropdown set
  the filter behind whatever covered the list: the detail page (or a
  collection page, or settings) stayed on screen until "All apps" was
  pressed. A channel click now closes those, handing the list back
  clean the way the back button does.

- **Publisher installs make way for the runtime they need.** Flatpak's
  `oci:` install path does not resolve runtimes from remotes the way a
  classic install does: it accepts only what the installing scope already
  has deployed, so a publisher artifact targeting a runtime branch the
  machine never deployed died with "requires the runtime
  org.freedesktop.Platform/x86_64/26.08 which was not found" (Amethyst,
  issue-free repro on a machine whose runtimes are all system-scope
  installs). The client now reads the `runtime=` the artifact's own
  metadata declares and plans around it: deployed user-scope, the plain
  install proceeds; deployed only system-scope, the app installs
  `--no-deps` and runs against it (a user install runs a system runtime:
  how Orchard itself is deployed); deployed nowhere, the runtime installs
  first, from a user remote when one serves it (no polkit), from the
  system scope under polkit when only a system remote does, and the app
  install chains behind it. A runtime no enabled remote serves fails the
  install up front with that fact, before any download.

## v0.1.3 (2026-10-14)

- **Other enabled flatpak remotes ingest as channels, not just Flathub** (issue #3).
  The catalog rendered exactly two sources, Flathub's local AppStream and the Orchard
  channel, so a second classic remote stayed invisible however deliberately it was
  added. `flatpak remotes` now enumerates at catalog load: disabled remotes stay out
  (the listing never passes `--show-disabled`), `no-enumerate` remotes stay out (the
  flag exists so stores will not list those contents; the origin remotes that
  `.flatpakref` installs create carry it), a flathub subset remote dedupes against its
  parent's URL, and user and system rows of one remote name collapse to a single
  channel. Each remote's AppStream parses through the same reader that serves flathub.
  Rows carry their origin remote: the badge wears the remote's display title, and
  install, remote-info, and update route to the installation that hosts it (a
  user-scope remote takes `--user`; the hardwired flathub install could never have
  served one). The channel dropdown lists what was found. The same app id on two
  remotes renders once, the built-in remote's row winning; per-channel twins with a
  provenance group are the follow-up.

- **A remote whose catalog never synced arrives without a restart.** `remote-add`
  does not download the AppStream branch; flatpak's next `update` or `search` does,
  and only when its cache is a day stale. The loader treated the missing file as a
  logged skip, so a remote added that day (measured live with a user-scope flatpark
  remote: 166 apps in the catalog, none in the store) never appeared at all. The store
  now renders what is already synced first, then fetches the missing catalogs with
  flatpak's own metadata refresh (`update --appstream`; only catalog metadata lands in
  flatpak's cache, nothing installed changes) and merges each channel as it lands. A
  dead remote (the issue's Launcher.moe, DNS gone since 2024) times out inside flatpak
  and simply stays absent; the rest of the store is already up.

- **Installs from the flatpak-distributed app work again.** The self tree's sandbox
  carried the host-flatpak permission as a `talk` key under `[Context]`, a section
  flatpak does not read it from, so the installed app's sandbox never held the
  `org.freedesktop.Flatpak` bus policy and every install, on every channel, died with
  "Portal call failed: ServiceUnknown" the moment it spawned the host flatpak.
  Verified by A/B on the installed app, same binary: the spawn that fails as published
  prints the host's `flatpak --version` once `--talk-name=org.freedesktop.Flatpak` is
  granted. The policy now lives in `[Session Bus Policy]`, the section the client's
  own permissions parser reads, so the viewer shows the grant too. PUBLISHING.md names
  the section correctly and records the failure mode for the next hand-written tree.

## v0.1.2 (2026-10-12)

- **indexd is the read path, not a demo convenience.** indexd started only when a
  catalog file parsed, and the only candidates were dev-side demo files, so a real
  user had no server at all: the Orchard channel, the reviews, the profiles, and the
  two-hop graph all strand on it, since the relay supervisor and crawlers live inside
  its serve. The server now starts unconditionally with an empty base outside a
  checkout, and the wait-for-bind moved inside start so the first fetches cannot
  outrun it. The bind itself rides out a five-second retry: a restart raced the
  previous instance's dying listener for port 7780 and the new session ran indexless,
  its fallback file serving a stale seed.

- **Consequential actions confirm in a modal, and the action lives in the header.**
  The two-press Sure? died on its own detail: a Danger button's hover state flipped
  the fill to the solid risk color exactly under the cursor, so the armed label could
  vanish when confirmation mattered. One modal now fronts every consequential action
  (install, update, remove, job cancel, settings clears), carrying the version, the
  publisher and repository facts, and the medium-and-high sandbox grants, so a
  row-level install reviews the same facts the page shows.

- **The mark goes home; About moves to the footer.** The chrome's most prominent
  click was its least common action. The mark now exits every overlay back to the All
  apps list with search and channel reset; About keeps its modal as a footer info
  icon, ahead of the apps count, where fine print lives.

- **The view's count rides the mark, and the category chip wears it.** The
  composition strip above the rows duplicated the footer's "N apps" and went away; the
  row count sits next to the mark as its home label, live under search, chips, and
  lenses. The chosen category chip carries its count in one ink, All included.

- **Reviewing your reviewed app is an edit, not a blind rewrite.** A replaceable
  review edits by republishing, but the composer met that with an empty draft and the
  old text gone. The draft now pre-fills stars and text, from the page or from the
  sign-in pairing flow, and the invitation reads "Edit your review" once yours is on
  the app.

- **The flatpak-shaped client sees the store, and says what it is.** The sandbox
  granted home but not `/var/lib/flatpak`, where the flathub appstream lives: the
  installed app showed only Orchard apps while the host build loaded thousands from
  the same file. The read-only grant joined the metadata, the account menu's version
  line reads the workspace version so artifact and self-report move together, and the
  repository-proof check speaks on hover like the other badges always did.

## v0.1.1 (2026-10-12)

- **The client owns the registry fetch, and installs from a downloaded layout.** Two
  failures in one real install. Verify fetched registries with plain GETs, but ghcr
  always challenges anonymous pulls (401 plus WWW-Authenticate Bearer), so the digest
  check died before it started: the fetch path now runs the token challenge (realm,
  service, scope, an anonymous token scoped to the repository, retried once and reused
  across manifest, index, and config fetches), proven live against ghcr. And
  flatpak's `docker://` image path cannot authenticate at all, so installs stopped
  handing flatpak a registry reference and instead download the OCI layout locally,
  verify the manifest against the pinned digest, and hand flatpak `oci:<dir>`: the
  bytes the client checked are the bytes that install.

- **Locations carry digests, and the CI legs stop stepping on each other.** Asset
  events publish locations in digest form (`docker://repo@sha256:...`), so any client
  verifies and installs the exact bytes the publish run built; the tag stops deciding
  what a client installs. The push pins a per-arch tag (`latest-<arch>`) so the build
  matrix stops overwriting one handle, the artifact attaches to the GitHub release as
  an oci-archive (the bootstrap path, since flatpak's `docker://` fetch cannot
  authenticate), and the proof-file write accepts 201 beside 200, because the first
  arch to finish creates the file and the second updates it.

- **The published app launches: the container pin moves back to the runtime's
  glibc.** The v0.1.0 artifact died at launch demanding GLIBC_2.43 while the
  freedesktop 25.08 runtime it runs against carries 2.42; the containerfile's comment
  said Fedora at the version the release targets, and the pin had drifted. Now 43.
  The pin bumps with the runtime the publish manifest targets.

## v0.1.0 (2026-10-11)

- **A permissionless Flatpak store, first public release.** The client is a GPUI
  desktop app over one unified catalog: Flathub ingested client-side as a read-only
  reviewed channel (a hand-rolled streaming AppStream parser; no mirroring, no
  network for the catalog), publisher apps from Nostr events verified and merged into
  the Orchard channel. Search, categories, keyboard-first list, full-page details
  with screenshots and releases, update detection.

- **The artifact path is the protocol.** OCI images on developer-owned registries;
  the client verifies the manifest against the signed digest before any install, and
  the sandbox permissions are read from the artifact itself (flatpak bakes
  `finish-args` into the image, so the permissions viewer shows exactly what install
  will grant; no declared-versus-actual gap).

- **The Nostr read path runs end to end.** NIP-82-style events (profile, listing,
  release) fetched from relays, verified against the publisher key, merged into the
  channel live: indexd, the in-process server, is where relay events become catalog
  rows and where the social reads (profiles, follows, the two-hop reviewer graph)
  crawl.

- **Publishing is one command.** `orchard-publish` takes the app tree, builds a
  deterministic OCI artifact, pushes it to the publisher's registry, and signs the
  events that tell clients where it lives; PUBLISHING.md documents the flatpak-builder
  path it rides.

- **Trust is the reader's, not the curator's.** Reviews are real Nostr events (one
  per identity per app), the digest shield marks client-verified pins, and the
  developer claim stays navigation, not identity.

- **Orchard distributes itself through the ordinary path.** The rendezvous relay
  (`wss://relay.orchard.rocks`) is pinned into every publish, a kind-restricted relay
  operator kit ships in `relay/`, tags ship through CI to ghcr, and the install and
  update loop runs through the GUI; the bootstrap is a flatpak one-liner by digest.
  Publisher-channel installs run user scope: flatpak's system-scope image install is
  broken upstream, and user scope needs no polkit dialog.
