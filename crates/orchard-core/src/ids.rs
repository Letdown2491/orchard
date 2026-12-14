//! Identifier grammar shared by every component that takes an app id
//! from outside: relay events, catalog files, bundle headers.
//!
//! An app id becomes a flatpak ref, a command argument and a cache
//! path, so a malformed one is not a cosmetic problem: `../..` or an
//! absolute path joined under the cache root leaves it. Anything that
//! fails [`is_valid_app_id`] is refused where it enters.

/// Exactly 64 hex digits: a SHA-256 digest's hex, or a Nostr key's.
pub fn is_hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// flatpak's own rule for application ids (`flatpak_is_valid_name`):
/// at most 255 bytes, at least three dot-separated elements, every
/// element non-empty and not starting with a digit, characters from
/// `[A-Za-z0-9_]`, and `-` allowed only in the last element.
pub fn is_valid_app_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 255 {
        return false;
    }
    let elements: Vec<&str> = id.split('.').collect();
    if elements.len() < 3 {
        return false;
    }
    let last = elements.len() - 1;
    elements.iter().enumerate().all(|(ix, element)| {
        let Some(first) = element.chars().next() else {
            return false;
        };
        !first.is_ascii_digit()
            && element
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || (c == '-' && ix == last))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_ids_pass() {
        for id in [
            "rocks.orchard.Orchard",
            "io.github.Letdown2491.michi",
            "com.vitorpamplona.amethyst.Amethyst",
            "org.example.My-App",
            "org.example.App_2",
        ] {
            assert!(is_valid_app_id(id), "{id}");
        }
    }

    #[test]
    fn paths_and_malformed_ids_fail() {
        for id in [
            "",
            "../../../Documents",
            "/home/user/.config",
            "com.example/../../x",
            "com..App",
            "com.example.",
            ".com.example.App",
            "com.example",
            "com.1example.App",
            "com.my-org.App",
            "com.example.App ",
            "com.example.Äpp",
            "-com.example.App",
        ] {
            assert!(!is_valid_app_id(id), "{id:?}");
        }
        assert!(!is_valid_app_id(&format!(
            "com.example.{}",
            "a".repeat(250)
        )));
    }
}
