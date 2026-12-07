//! Give the client its own journal identity (issue #17).
//!
//! Launched from a desktop shell that runs under systemd, the client
//! inherits the shell's stdout and stderr, which are journald streams
//! opened under the shell's identifier. Every `eprintln!` and every
//! flatpak child's output then reads as the shell's in the journal. At
//! startup the client opens a stream of its own, the way `systemd-cat`
//! does, and moves the inherited descriptors onto it; children spawned
//! later inherit the new stream and attribute to `orchard` too.
//!
//! Only descriptors that are the stream named by `JOURNAL_STREAM` move.
//! A terminal, a pipe or a file stays where it is, and any failure
//! leaves the inherited stream untouched.

use std::io::Write as _;
use std::os::fd::AsRawFd as _;
use std::os::unix::net::UnixStream;

/// The identifier the client's journal lines carry.
const IDENTIFIER: &str = "orchard";

/// journald's stream socket; flatpak binds it into the sandbox.
const STREAM_SOCKET: &str = "/run/systemd/journal/stdout";

/// The stream protocol's header: identifier, unit id (empty), priority
/// (6, info), level prefix (off, so a line starting with `<` is kept
/// as written), then no forwarding to syslog, kmsg or the console.
fn stream_header(identifier: &str) -> Vec<u8> {
    format!("{identifier}\n\n6\n0\n0\n0\n0\n").into_bytes()
}

/// Whether a descriptor with this device and inode is the stream
/// `JOURNAL_STREAM` names (`<dev>:<ino>`, both decimal).
fn is_journal_stream(journal_stream: &str, dev: u64, ino: u64) -> bool {
    journal_stream == format!("{dev}:{ino}")
}

fn dev_ino(fd: i32) -> Option<(u64, u64)> {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: fstat writes into a stat we own; a bad fd returns -1.
    if unsafe { libc::fstat(fd, &mut st) } != 0 {
        return None;
    }
    Some((st.st_dev as u64, st.st_ino as u64))
}

/// Move stdout and stderr off an inherited journal stream onto the
/// client's own. Call first thing in `main`, before any thread starts:
/// it rewrites `JOURNAL_STREAM` for the children.
pub fn reattach() {
    let Some(inherited) = std::env::var("JOURNAL_STREAM").ok() else {
        return;
    };
    let targets: Vec<i32> = [1, 2]
        .into_iter()
        .filter(|&fd| {
            dev_ino(fd).is_some_and(|(dev, ino)| is_journal_stream(&inherited, dev, ino))
        })
        .collect();
    if targets.is_empty() {
        return;
    }
    let Ok(mut socket) = UnixStream::connect(STREAM_SOCKET) else {
        return;
    };
    let _ = socket.shutdown(std::net::Shutdown::Read);
    if socket.write_all(&stream_header(IDENTIFIER)).is_err() {
        return;
    }
    let fd = socket.as_raw_fd();
    for target in targets {
        // SAFETY: dup2 onto 1 or 2 replaces the inherited stream; the
        // socket's own fd closes when `socket` drops below.
        unsafe { libc::dup2(fd, target) };
    }
    if let Some((dev, ino)) = dev_ino(fd) {
        // SAFETY: called from main before any thread is spawned.
        unsafe { std::env::set_var("JOURNAL_STREAM", format!("{dev}:{ino}")) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_matches_the_stream_protocol() {
        assert_eq!(stream_header("orchard"), b"orchard\n\n6\n0\n0\n0\n0\n");
    }

    #[test]
    fn only_the_named_stream_matches() {
        assert!(is_journal_stream("8:12345", 8, 12345));
        assert!(!is_journal_stream("8:12345", 8, 12346));
        assert!(!is_journal_stream("8:12345", 9, 12345));
        assert!(!is_journal_stream("", 0, 0));
    }
}
