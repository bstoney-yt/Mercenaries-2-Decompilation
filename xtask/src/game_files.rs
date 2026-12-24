//! `cargo xtask check-files`: refuses original game data and oversized
//! binaries among the files git tracks or has staged.
//!
//! Each file is read twice over: as the index holds it (what a commit would
//! take) and as it is in the working tree. A file is refused when its name
//! has a game file's extension, when it starts like one of the game's archive
//! or executable formats, or when it is a binary over [`MAX_BINARY_LEN`].
//! The rules are written up in `docs/CONTRIBUTING-RE.md`.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, bail, ensure};

/// The largest binary file allowed, in bytes (256 KiB).
pub const MAX_BINARY_LEN: u64 = 256 * 1024;

/// Extensions of the game's files, of its programs and of the reverse
/// engineering databases built from them.
const REFUSED_EXTENSIONS: &[(&str, &str)] = &[
    ("wad", "game archive"),
    ("block", "game archive block"),
    ("pws", "game sound stream"),
    ("bik", "game movie"),
    ("gfx", "game Flash movie"),
    ("iso", "disc image"),
    ("xex", "Xbox 360 executable"),
    ("exe", "program file"),
    ("dll", "program file"),
    ("pdb", "program debug database"),
    ("idb", "disassembler database"),
    ("i64", "disassembler database"),
    ("gzf", "disassembler database"),
];

/// Signatures at the start of a file.
const MAGICS: &[(&[u8], &str)] = &[
    (b"FFCS", "PC `FFCS` game archive"),
    (b"SCFF", "Xbox 360 `SCFF` game archive"),
    (b"sges", "`sges` game archive block"),
    (b"segs", "Xbox 360 `sges` game archive block"),
    (b"UCFX", "`UCFX` game asset container"),
    (b"XFCU", "Xbox 360 `UCFX` game asset container"),
    (b"BIK", "Bink movie"),
    (b"KB2", "Bink 2 movie"),
    (b"GFX", "Scaleform Flash movie"),
    (b"CFX", "compressed Scaleform Flash movie"),
    (b"XEX1", "Xbox 360 executable"),
    (b"XEX2", "Xbox 360 executable"),
    (b"CON ", "Xbox 360 content package"),
    (b"LIVE", "Xbox 360 content package"),
    (b"PIRS", "Xbox 360 content package"),
    (b"MZ", "Windows program"),
];

/// Signatures of disc images, at fixed offsets.
const DISC_MAGICS: &[(usize, &[u8], &str)] = &[
    (0x8001, b"CD001", "ISO 9660 disc image"),
    (0x1_0000, b"MICROSOFT*XBOX*MEDIA", "Xbox disc image"),
];

/// How much of a file's start the signatures need.
const HEAD_LEN: usize = 0x1_0000 + 20;

/// What the check needs to know about a file's contents.
struct Contents {
    head: Vec<u8>,
    len: u64,
    /// Holds a NUL byte or is not UTF-8.
    binary: bool,
}

impl Contents {
    fn read(mut from: impl Read) -> io::Result<Self> {
        let mut head = Vec::new();
        let mut len = 0;
        let mut binary = false;
        // Bytes of a character split between two reads.
        let mut carried = 0;
        let mut buf = vec![0; 64 * 1024];
        loop {
            let read = match from.read(&mut buf[carried..]) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            let new = &buf[carried..carried + read];
            let room = HEAD_LEN - head.len();
            head.extend_from_slice(&new[..read.min(room)]);
            len += read as u64;
            if binary {
                carried = 0;
                continue;
            }
            binary = new.contains(&0);
            let filled = carried + read;
            carried = 0;
            if let Err(e) = std::str::from_utf8(&buf[..filled]) {
                if e.error_len().is_some() {
                    binary = true;
                } else {
                    carried = filled - e.valid_up_to();
                    buf.copy_within(e.valid_up_to()..filled, 0);
                }
            }
        }
        Ok(Self {
            head,
            len,
            binary: binary || carried > 0,
        })
    }
}

/// Every reason to refuse the file at `path` with these contents.
fn reasons(path: &str, contents: &Contents) -> Vec<String> {
    let mut reasons = Vec::new();
    if let Some(extension) = Path::new(path).extension().and_then(|e| e.to_str()) {
        for (refused, what) in REFUSED_EXTENSIONS {
            if extension.eq_ignore_ascii_case(refused) {
                reasons.push(format!("named like a {what} (.{refused})"));
            }
        }
    }
    // Text may start with the same letters; the real formats are binary.
    if contents.binary {
        let at_start = MAGICS
            .iter()
            .find(|(magic, _)| contents.head.starts_with(magic))
            .map(|(_, what)| what);
        let on_disc = DISC_MAGICS
            .iter()
            .find(|(at, magic, _)| {
                contents
                    .head
                    .get(*at..)
                    .is_some_and(|rest| rest.starts_with(magic))
            })
            .map(|(_, _, what)| what);
        if let Some(what) = at_start.or(on_disc) {
            reasons.push(format!("contents are a {what}"));
        }
        if contents.len > MAX_BINARY_LEN {
            reasons.push(format!(
                "binary of {} bytes, over the {MAX_BINARY_LEN}-byte limit",
                contents.len
            ));
        }
    }
    reasons
}

/// Variables that point git at a repository, whatever `-C` says. Git sets
/// them for hooks and for `git rebase --exec`.
#[cfg(test)]
const GIT_REPOSITORY_VARS: [&str; 5] = [
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
];

fn git(root: &Path) -> Command {
    let mut git = Command::new("git");
    git.arg("-C").arg(root);
    // The tests' throwaway repositories must never reach a real one. The
    // command itself keeps them, so a hook's index is the one checked.
    #[cfg(test)]
    for name in GIT_REPOSITORY_VARS {
        git.env_remove(name);
    }
    git
}

/// Checks every file in the index of the repository at `root`, both as staged
/// and as in the working tree. Returns one `path: reason` line per problem.
pub fn check(root: &Path) -> anyhow::Result<Vec<String>> {
    let listed = git(root)
        .args(["ls-files", "--stage", "-z"])
        .output()
        .context("running git ls-files")?;
    ensure!(
        listed.status.success(),
        "git ls-files failed: {}",
        String::from_utf8_lossy(&listed.stderr).trim()
    );

    // One process answers for every staged blob, one request at a time.
    let mut cat = git(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("running git cat-file")?;
    let mut requests = cat.stdin.take().context("no pipe to git cat-file")?;
    let mut answers = BufReader::new(cat.stdout.take().context("no pipe from git cat-file")?);

    let mut problems = BTreeSet::new();
    for entry in listed.stdout.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        // `<mode> <object> <stage>\t<path>`
        let tab = entry
            .iter()
            .position(|&b| b == b'\t')
            .context("unexpected git ls-files output")?;
        let info = std::str::from_utf8(&entry[..tab])?;
        let mut info = info.split(' ');
        let (Some(mode), Some(object)) = (info.next(), info.next()) else {
            bail!("unexpected git ls-files output");
        };
        // A submodule is a commit, not a file.
        if mode == "160000" {
            continue;
        }
        let path = String::from_utf8_lossy(&entry[tab + 1..]).into_owned();
        let mut report = |contents: &Contents| {
            for reason in reasons(&path, contents) {
                problems.insert(format!("{path}: {reason}"));
            }
        };

        writeln!(requests, "{object}")?;
        requests.flush()?;
        let mut header = String::new();
        answers.read_line(&mut header)?;
        // `<object> <type> <size>`, then the contents and a newline.
        let size: u64 = header
            .trim_end()
            .rsplit(' ')
            .next()
            .and_then(|size| size.parse().ok())
            .with_context(|| format!("{path}: git cannot read the staged file"))?;
        let mut blob = (&mut answers).take(size);
        let staged = Contents::read(&mut blob)?;
        ensure!(staged.len == size, "{path}: git cat-file output cut short");
        answers.read_exact(&mut [0])?;
        report(&staged);

        let on_disk = root.join(&path);
        // A deleted file has no working copy, and a link is checked as staged.
        if fs::symlink_metadata(&on_disk).is_ok_and(|m| m.is_file()) {
            let file = fs::File::open(&on_disk).with_context(|| format!("opening {path}"))?;
            report(&Contents::read(file).with_context(|| format!("reading {path}"))?);
        }
    }
    drop(requests);
    ensure!(cat.wait()?.success(), "git cat-file failed");
    Ok(problems.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A made-up archive: the `FFCS` header's first words and padding.
    fn sample_archive() -> Vec<u8> {
        let mut bytes = b"FFCS".to_vec();
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.resize(64, 0);
        bytes
    }

    fn check_bytes(path: &str, bytes: &[u8]) -> Vec<String> {
        reasons(path, &Contents::read(bytes).unwrap())
    }

    #[test]
    fn an_archive_is_refused_by_content_and_by_name() {
        assert_eq!(
            check_bytes("docs/notes.md", &sample_archive()),
            ["contents are a PC `FFCS` game archive"]
        );
        assert_eq!(
            check_bytes("data/VZ.WAD", b"not really"),
            ["named like a game archive (.wad)"]
        );
    }

    #[test]
    fn every_signature_is_refused_in_a_binary() {
        for (magic, what) in MAGICS {
            let mut bytes = magic.to_vec();
            bytes.resize(32, 0);
            assert_eq!(check_bytes("a", &bytes), [format!("contents are a {what}")]);
        }
        for (at, magic, what) in DISC_MAGICS {
            let mut bytes = vec![0; *at];
            bytes.extend_from_slice(magic);
            assert_eq!(
                check_bytes("a", &bytes)[0],
                format!("contents are a {what}")
            );
        }
    }

    #[test]
    fn a_binary_over_the_limit_is_refused() {
        let at_limit = vec![0; MAX_BINARY_LEN as usize];
        assert!(check_bytes("a.bin", &at_limit).is_empty());
        let over = vec![0; MAX_BINARY_LEN as usize + 1];
        assert_eq!(
            check_bytes("a.bin", &over),
            ["binary of 262145 bytes, over the 262144-byte limit"]
        );
        // No NUL byte, but not text either.
        let not_utf8 = vec![0xFF; MAX_BINARY_LEN as usize + 1];
        assert_eq!(check_bytes("a.bin", &not_utf8).len(), 1);
    }

    #[test]
    fn source_and_text_pass() {
        assert!(check_bytes("src/main.rs", b"fn main() {}\n").is_empty());
        assert!(check_bytes("notes.md", b"LIVE and CON are package magics\n").is_empty());
        // Large text, with characters split across the 64 KiB reads.
        let large = "é€".repeat(MAX_BINARY_LEN as usize);
        assert!(check_bytes("large.rs", large.as_bytes()).is_empty());
    }

    /// A throwaway repository, removed when dropped.
    struct Repo(PathBuf);

    impl Repo {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("xtask-check-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            let repo = Self(path);
            repo.git(&["init", "--quiet"]);
            repo
        }

        fn git(&self, args: &[&str]) {
            assert!(git(&self.0).args(args).status().unwrap().success());
        }

        fn write(&self, path: &str, bytes: &[u8]) {
            fs::write(self.0.join(path), bytes).unwrap();
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_git_commands_drop_inherited_repository_variables() {
        let command = git(Path::new("."));
        for name in GIT_REPOSITORY_VARS {
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| key == name && value.is_none()),
                "{name} is inherited"
            );
        }
    }

    #[test]
    fn staged_files_are_checked_and_named() {
        let repo = Repo::new("staged");
        repo.write("main.rs", b"fn main() {}\n");
        repo.write("sample.dat", &sample_archive());
        repo.write("big.bin", &vec![0; MAX_BINARY_LEN as usize + 1]);
        repo.write("untracked.wad", &sample_archive());
        repo.git(&["add", "main.rs", "sample.dat", "big.bin"]);
        // What is staged counts even when the working copy has moved on.
        repo.write("sample.dat", b"clean now\n");
        fs::remove_file(repo.0.join("big.bin")).unwrap();
        assert_eq!(
            check(&repo.0).unwrap(),
            [
                "big.bin: binary of 262145 bytes, over the 262144-byte limit",
                "sample.dat: contents are a PC `FFCS` game archive",
            ]
        );
    }

    #[test]
    fn a_tracked_files_working_copy_is_checked() {
        let repo = Repo::new("tracked");
        repo.write("main.rs", b"fn main() {}\n");
        repo.git(&["add", "main.rs"]);
        assert!(check(&repo.0).unwrap().is_empty());
        repo.write("main.rs", &sample_archive());
        assert_eq!(
            check(&repo.0).unwrap(),
            ["main.rs: contents are a PC `FFCS` game archive"]
        );
    }
}
