//! NIP-05 verification: a profile's `nip05` field is only a claim
//! until `https://<domain>/.well-known/nostr.json?name=<local>` maps
//! the local part to the same key. indexd serves an address only once
//! that check has passed; until then, and after it fails, the address
//! is dropped and pages show the key instead.
//!
//! The fetch goes to a domain a profile names, so it follows the
//! hosted proxy's rules: https only, public addresses only (checked at
//! connect time), no redirects (NIP-05 forbids following them), a
//! small body cap and a short timeout. Verdicts are cached, good ones
//! for hours and failures for less, and the cache is bounded.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a passed check stands before it is repeated.
const PASS_TTL: Duration = Duration::from_secs(6 * 60 * 60);
/// How long a failed check stands: a fixed nostr.json shows up sooner.
const FAIL_TTL: Duration = Duration::from_secs(60 * 60);
/// The most verdicts kept; past it, expired ones go first, then the
/// oldest.
const VERDICT_CAP: usize = 10_000;
/// The largest nostr.json read. Real ones are a few hundred bytes.
const BODY_CAP: u64 = 64 * 1024;
/// How many addresses one round checks, so a flood of profiles can't
/// turn the worker into a crawler.
const PER_ROUND: usize = 32;
/// The pause between rounds.
const ROUND: Duration = Duration::from_secs(60);

/// A claim: the key and the address its profile names.
pub type Claim = (String, String);

#[derive(Debug, Clone, Copy)]
struct Verdict {
    ok: bool,
    at: Instant,
}

impl Verdict {
    fn fresh(&self, now: Instant) -> bool {
        let ttl = if self.ok { PASS_TTL } else { FAIL_TTL };
        now.duration_since(self.at) < ttl
    }
}

/// The verdict cache. Shared by the worker that fills it and the
/// documents that read it.
#[derive(Debug, Default)]
pub struct Verifier {
    verdicts: Mutex<HashMap<Claim, Verdict>>,
    /// Bumped when a verdict changes what [`Self::verified`] answers,
    /// so a cached document knows to rebuild.
    changes: std::sync::atomic::AtomicU64,
}

impl Verifier {
    /// Whether `nip05` currently verifies for `pubkey`.
    pub fn verified(&self, pubkey: &str, nip05: &str) -> bool {
        let verdicts = self.verdicts.lock().unwrap_or_else(|p| p.into_inner());
        verdicts
            .get(&(pubkey.to_string(), nip05.to_string()))
            .is_some_and(|verdict| verdict.ok && verdict.fresh(Instant::now()))
    }

    /// The claims among `claims` with no fresh verdict, at most
    /// `PER_ROUND` of them.
    fn due(&self, claims: impl IntoIterator<Item = Claim>) -> Vec<Claim> {
        let now = Instant::now();
        let verdicts = self.verdicts.lock().unwrap_or_else(|p| p.into_inner());
        let mut due: Vec<Claim> = claims
            .into_iter()
            .filter(|claim| !verdicts.get(claim).is_some_and(|v| v.fresh(now)))
            .collect();
        due.sort();
        due.dedup();
        due.truncate(PER_ROUND);
        due
    }

    pub(crate) fn record(&self, claim: Claim, ok: bool) {
        let now = Instant::now();
        let mut verdicts = self.verdicts.lock().unwrap_or_else(|p| p.into_inner());
        if verdicts.len() >= VERDICT_CAP {
            verdicts.retain(|_, verdict| verdict.fresh(now));
        }
        while verdicts.len() >= VERDICT_CAP {
            let Some(oldest) = verdicts
                .iter()
                .min_by_key(|(_, verdict)| verdict.at)
                .map(|(claim, _)| claim.clone())
            else {
                break;
            };
            verdicts.remove(&oldest);
        }
        let previous = verdicts.insert(claim, Verdict { ok, at: now });
        if previous.is_none_or(|before| before.ok != ok) {
            self.changes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// See the field. A verdict that only expires doesn't bump it; the
    /// document cache ages entries out on its own clock for that.
    pub fn changes(&self) -> u64 {
        self.changes.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Split an address into its local part and domain, refusing what
/// NIP-05 doesn't allow: the local part is `a-z0-9-_.` (case-folded),
/// a bare domain means `_@domain`, and the domain must be a plain
/// hostname (no port, path, userinfo or IP literal tricks).
pub fn parse(nip05: &str) -> Option<(String, String)> {
    let (local, domain) = match nip05.split_once('@') {
        Some((local, domain)) => (local, domain),
        None => ("_", nip05),
    };
    let local = local.to_ascii_lowercase();
    let domain = domain.to_ascii_lowercase();
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && local
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b));
    let domain_ok = domain.len() <= 253
        && domain.contains('.')
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    (local_ok && domain_ok).then_some((local, domain))
}

/// Whether a nostr.json body maps `local` to `pubkey`.
pub fn names_match(body: &[u8], local: &str, pubkey: &str) -> bool {
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    json.get("names")
        .and_then(|names| names.get(local))
        .and_then(|value| value.as_str())
        .is_some_and(|value| {
            value.len() == 64
                && value.bytes().all(|b| b.is_ascii_hexdigit())
                && value.eq_ignore_ascii_case(pubkey)
        })
}

fn agent() -> ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT
        .get_or_init(|| {
            ureq::AgentBuilder::new()
                .redirects(0)
                .timeout_connect(Duration::from_secs(5))
                .timeout(Duration::from_secs(10))
                .resolver(orchard_core::oci::PublicResolver {
                    allow_loopback: false,
                })
                .user_agent("orchard-indexd")
                .build()
        })
        .clone()
}

/// One check, blocking: does the address's nostr.json map it to the key?
fn check(pubkey: &str, nip05: &str) -> bool {
    use std::io::Read as _;
    let Some((local, domain)) = parse(nip05) else {
        return false;
    };
    let url = format!("https://{domain}/.well-known/nostr.json?name={local}");
    let Ok(response) = agent().get(&url).call() else {
        return false;
    };
    let mut body = Vec::new();
    if response
        .into_reader()
        .take(BODY_CAP + 1)
        .read_to_end(&mut body)
        .is_err()
        || body.len() as u64 > BODY_CAP
    {
        return false;
    }
    names_match(&body, &local, pubkey)
}

/// Run the worker: every round, ask `claims` for the current claims,
/// check the ones that are due, and record the verdicts. Never returns.
pub fn run(verifier: std::sync::Arc<Verifier>, claims: impl Fn() -> Vec<Claim>) {
    loop {
        for (pubkey, nip05) in verifier.due(claims()) {
            let ok = check(&pubkey, &nip05);
            verifier.record((pubkey, nip05), ok);
        }
        std::thread::sleep(ROUND);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

    #[test]
    fn addresses_parse_per_nip05() {
        assert_eq!(
            parse("Dev@Example.com"),
            Some(("dev".into(), "example.com".into()))
        );
        assert_eq!(
            parse("example.com"),
            Some(("_".into(), "example.com".into()))
        );
        for bad in [
            "dev@localhost",
            "dev@example.com:8443",
            "dev@example.com/path",
            "dev@user@example.com",
            "dev@-example.com",
            "d ev@example.com",
            "dev@",
            "@example.com",
            "dev@127.0.0.1.nip.io/",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_the_named_key_matches() {
        let body = format!(r#"{{"names":{{"dev":"{KEY}"}}}}"#);
        assert!(names_match(body.as_bytes(), "dev", KEY));
        assert!(names_match(body.as_bytes(), "dev", &KEY.to_uppercase()));
        assert!(!names_match(body.as_bytes(), "other", KEY));
        assert!(!names_match(body.as_bytes(), "dev", &KEY.replace('a', "b")));
        assert!(!names_match(b"not json", "dev", KEY));
        assert!(!names_match(
            br#"{"names":{"dev":"short"}}"#,
            "dev",
            "short"
        ));
    }

    #[test]
    fn verdicts_gate_and_bound() {
        let verifier = Verifier::default();
        let claim = (KEY.to_string(), "dev@example.com".to_string());
        assert!(!verifier.verified(&claim.0, &claim.1));
        assert_eq!(verifier.due([claim.clone()]), vec![claim.clone()]);
        verifier.record(claim.clone(), true);
        assert!(verifier.verified(&claim.0, &claim.1));
        assert!(verifier.due([claim.clone()]).is_empty());
        verifier.record(claim.clone(), false);
        assert!(!verifier.verified(&claim.0, &claim.1));

        let many: Vec<Claim> = (0..100)
            .map(|n| (format!("{n:064x}"), format!("n{n}@example.com")))
            .collect();
        assert_eq!(verifier.due(many).len(), PER_ROUND);
    }
}
