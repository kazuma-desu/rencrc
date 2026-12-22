//! SFV manifests: streaming read and no-clobber atomic write.

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

/// One manifest record resolved against the manifest directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SfvEntry {
    /// Normalized relative name using `/` separators.
    pub name: String,
    /// Existing file inside the canonical manifest directory.
    pub path: PathBuf,
    pub crc: u32,
}

#[derive(Debug)]
pub enum SfvError {
    Io(io::Error),
    /// A malformed record, or a record that is unsafe or unusable.
    Line {
        line: usize,
        message: String,
    },
    /// A name or checksum that cannot be written back losslessly.
    Unrepresentable(String),
    /// The output manifest already exists and was left untouched.
    Exists(PathBuf),
}

impl fmt::Display for SfvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Line { line, message } => write!(f, "line {line}: {message}"),
            Self::Unrepresentable(message) => write!(f, "not representable in SFV: {message}"),
            Self::Exists(path) => write!(f, "{} already exists", path.display()),
        }
    }
}

impl std::error::Error for SfvError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for SfvError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Parses a supplied checksum: exactly eight hexadecimal digits.
///
/// # Errors
/// Returns [`SfvError::Unrepresentable`] for any other text.
pub fn parse_crc(text: &str) -> Result<u32, SfvError> {
    if text.len() == 8 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(u32::from_str_radix(text, 16).expect("eight hex digits fit u32"))
    } else {
        Err(SfvError::Unrepresentable(format!(
            "checksum {text:?} is not eight hex digits"
        )))
    }
}

fn manifest_root(manifest: &Path) -> io::Result<PathBuf> {
    manifest
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .canonicalize()
}

fn open_manifest(manifest: &Path) -> io::Result<File> {
    let require_regular = |metadata: fs::Metadata| {
        if metadata.is_file() {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "manifest is not a regular file",
            ))
        }
    };
    require_regular(fs::metadata(manifest)?)?;
    // The path can become a FIFO between metadata and open.
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.read(true).open(manifest)?;
    require_regular(file.metadata()?)?;
    Ok(file)
}

const MAX_RECORD: usize = 65_536;

/// Reads a regular manifest with at most 65,536 bytes per physical line
/// (including any BOM and line ending), resolving records against its directory
/// (never the process working directory) and requiring each file to exist
/// inside that directory.
///
/// # Errors
/// Fails on I/O errors and on the first invalid record, naming its line.
pub fn read_sfv(manifest: &Path) -> Result<Vec<SfvEntry>, SfvError> {
    read_until_cancelled(manifest, || false)
}

pub(crate) fn read_until_cancelled(
    manifest: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<SfvEntry>, SfvError> {
    let root = manifest_root(manifest)?;
    let mut reader = BufReader::new(open_manifest(manifest)?);
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut raw = Vec::new();
    let mut line = 0;
    loop {
        if cancelled() {
            return Ok(Vec::new());
        }
        raw.clear();
        let mut record = reader.by_ref().take(MAX_RECORD as u64 + 1);
        if record.read_until(b'\n', &mut raw)? == 0 {
            return Ok(entries);
        }
        line += 1;
        let fail = |message: String| SfvError::Line { line, message };
        if raw.len() > MAX_RECORD {
            return Err(fail(format!("record exceeds {MAX_RECORD} bytes")));
        }
        let bytes = if line == 1 {
            raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw)
        } else {
            &raw
        };
        let text = std::str::from_utf8(bytes).map_err(|_| fail("invalid UTF-8".into()))?;
        let text = text.trim_end_matches(['\n', '\r']);
        if text.trim().is_empty() || text.trim_start().starts_with(';') {
            continue;
        }
        if text.starts_with(char::is_whitespace) {
            return Err(fail("leading whitespace before file name".into()));
        }
        let text = text.trim_end();
        let (split, separator) = text
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .ok_or_else(|| fail("missing file name or checksum".into()))?;
        let crc = parse_crc(&text[split + separator.len_utf8()..])
            .map_err(|error| fail(error.to_string()))?;
        let name = normalize_read(text[..split].trim_end()).map_err(fail)?;
        if !seen.insert(name.clone()) {
            return Err(fail(format!("duplicate entry {name:?}")));
        }
        let joined = root.join(&name);
        let path = joined.canonicalize().map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                fail(format!("missing file {name:?}"))
            } else {
                fail(format!("cannot resolve {name:?}: {error}"))
            }
        })?;
        if !path.starts_with(&root) {
            return Err(fail(format!("{name:?} escapes the manifest directory")));
        }
        if !fs::metadata(&path)?.is_file() {
            return Err(fail(format!("{name:?} is not a regular file")));
        }
        entries.push(SfvEntry { name, path, crc });
    }
}

fn normalize_read(raw: &str) -> Result<String, String> {
    if raw.contains('\0') {
        return Err("name contains NUL".into());
    }
    let slashed = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for (index, part) in slashed.split('/').enumerate() {
        if index == 0 && part.is_empty() && slashed.len() > 1 {
            return Err(format!("absolute path {raw:?} is not allowed"));
        }
        match part {
            "" | "." => {}
            ".." => return Err(format!("{raw:?} contains '..'")),
            _ => parts.push(part),
        }
    }
    if parts
        .first()
        .is_some_and(|first| is_drive(first.as_bytes()))
    {
        return Err(format!("drive prefix in {raw:?} is not allowed"));
    }
    if parts.is_empty() {
        return Err("empty file name".into());
    }
    if slashed.ends_with('/') || slashed.ends_with("/.") {
        return Err(format!("{raw:?} ends with a directory component"));
    }
    Ok(parts.join("/"))
}

fn is_drive(part: &[u8]) -> bool {
    part.len() >= 2 && part[0].is_ascii_alphabetic() && part[1] == b':'
}

pub(crate) fn validate_name(raw: &Path) -> Result<&str, SfvError> {
    let bad = |why: &str| SfvError::Unrepresentable(format!("{raw:?}: {why}"));
    let text = raw.to_str().ok_or_else(|| bad("not valid UTF-8"))?;
    if text.is_empty() {
        return Err(bad("empty"));
    }
    if text.len() > MAX_RECORD - b" 00000000\n".len() {
        return Err(bad("record too long"));
    }
    if text.chars().any(|c| matches!(c, '\n' | '\r' | '\0' | '\\')) {
        return Err(bad("contains newline, NUL or backslash"));
    }
    if text.trim() != text {
        return Err(bad("leading or trailing whitespace"));
    }
    if text.starts_with(';') || text.starts_with('\u{feff}') {
        return Err(bad("would read back as a comment or be taken for a BOM"));
    }
    if text.starts_with('/') || is_drive(text.as_bytes()) {
        return Err(bad("absolute path"));
    }
    if text.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(bad("empty, '.' or '..' component"));
    }
    Ok(text)
}

fn is_output_alias(root: &Path, name: &str, output_name: &str) -> Result<bool, SfvError> {
    let mut path = root.to_owned();
    let mut parts = Path::new(name).iter();
    while let Some(part) = parts.next() {
        path.push(part);
        // Missing names are allowed, but not through a link outside the root.
        match path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        let resolved = path.canonicalize()?;
        if !resolved.starts_with(root) {
            return Err(SfvError::Unrepresentable(format!(
                "{name:?} escapes the manifest directory"
            )));
        }
        // The leaf may not exist until publication. Compare its resolved parent.
        if resolved == root && parts.as_path() == Path::new(output_name) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Writes a manifest of `(relative path, checksum)` pairs, sorted by path
/// with uppercase checksums. An entry naming the manifest itself is skipped.
/// The manifest is staged beside its destination and linked into place only
/// after it was written completely; an existing manifest is never replaced.
///
/// # Errors
/// [`SfvError::Unrepresentable`] for names that cannot round-trip or are
/// duplicated or escape the manifest directory, [`SfvError::Exists`] when
/// `manifest` exists, else I/O errors. Missing entries are allowed.
pub fn write_sfv<P: AsRef<Path>>(
    manifest: &Path,
    entries: impl IntoIterator<Item = (P, u32)>,
) -> Result<(), SfvError> {
    write_until(manifest, entries, || false).map(|_| ())
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Publication {
    Cancelled,
    Published,
}

pub(crate) fn write_until<P: AsRef<Path>>(
    manifest: &Path,
    entries: impl IntoIterator<Item = (P, u32)>,
    cancelled: impl Fn() -> bool,
) -> Result<Publication, SfvError> {
    let output_name = manifest
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| SfvError::Unrepresentable(format!("output name {manifest:?}")))?;
    let mut rows = Vec::new();
    for (path, crc) in entries {
        if cancelled() {
            return Ok(Publication::Cancelled);
        }
        let name = validate_name(path.as_ref())?;
        if name != output_name {
            rows.push((name.to_owned(), crc));
        }
    }
    rows.sort();
    if let Some(pair) = rows.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        return Err(SfvError::Unrepresentable(format!(
            "duplicate entry {:?}",
            pair[0].0
        )));
    }

    let root = manifest_root(manifest)?;
    let mut checked = Vec::with_capacity(rows.len());
    for row in rows {
        if cancelled() {
            return Ok(Publication::Cancelled);
        }
        if !is_output_alias(&root, &row.0, output_name)? {
            checked.push(row);
        }
    }

    if cancelled() {
        return Ok(Publication::Cancelled);
    }
    #[cfg(target_os = "linux")]
    let (directory, file) = {
        use rustix::fs::{Mode, OFlags, open, openat};

        if crate::files::requires_directory(manifest) {
            return Err(SfvError::Io(io::ErrorKind::InvalidInput.into()));
        }
        // Check the original spelling before using a directory-relative basename.
        match fs::symlink_metadata(manifest) {
            Ok(_) => return Err(SfvError::Exists(manifest.to_owned())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let directory = open(
            &root,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?;
        let file = openat(
            &directory,
            ".",
            OFlags::TMPFILE | OFlags::WRONLY | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o666),
        )
        .map_err(io::Error::from)?;
        (directory, File::from(file))
    };
    #[cfg(not(target_os = "linux"))]
    let (staged, file) = named_stage(manifest, output_name)?;
    let publish = || {
        let mut out = BufWriter::new(file);
        for (name, crc) in checked {
            if cancelled() {
                return Ok(Publication::Cancelled);
            }
            writeln!(out, "{name} {crc:08X}")?;
        }
        let file = out.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.sync_all()?;
        if cancelled() {
            return Ok(Publication::Cancelled);
        }
        #[cfg(target_os = "linux")]
        let linked = {
            use rustix::fs::{AtFlags, CWD, linkat};
            use std::os::fd::AsRawFd;

            // Link the still-open inode. Closing it discards an unpublished stage.
            let source = format!("/proc/self/fd/{}", file.as_raw_fd());
            linkat(
                CWD,
                source,
                &directory,
                output_name,
                AtFlags::SYMLINK_FOLLOW,
            )
            .map_err(io::Error::from)
        };
        #[cfg(not(target_os = "linux"))]
        let linked = fs::hard_link(&staged, manifest);
        match linked {
            Ok(()) => Ok(Publication::Published),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Err(SfvError::Exists(manifest.to_owned()))
            }
            Err(error) => Err(error.into()),
        }
    };
    let result = publish();
    #[cfg(not(target_os = "linux"))]
    let _ = fs::remove_file(&staged);
    result
}

#[cfg(not(target_os = "linux"))]
fn named_stage(manifest: &Path, output_name: &str) -> io::Result<(PathBuf, File)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut attempts = 0;
    loop {
        let staged = manifest.with_file_name(format!(
            ".{output_name}.{}.{}.tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
        {
            Ok(file) => return Ok((staged, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempts < 100 => {
                attempts += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

#[test]
fn cancellation_after_sync_discards_complete_stage() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("out.sfv");
    // A single short line stays buffered until the final flush and sync.
    let result = write_until(&manifest, [("a", 1)], || {
        assert!(!manifest.exists());
        #[cfg(target_os = "linux")]
        return complete_stage(dir.path()).is_some();
        #[cfg(not(target_os = "linux"))]
        fs::read_dir(dir.path())
            .unwrap()
            .any(|entry| fs::read(entry.unwrap().path()).unwrap() == b"a 00000001\n")
    });
    assert_eq!(result.unwrap(), Publication::Cancelled);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn manifest_is_private_until_publication() {
    use std::os::unix::fs::MetadataExt;

    for action in ["publish", "cancel", "conflict"] {
        let dir = tempfile::tempdir().unwrap();
        let manifest = dir.path().join("out.sfv");
        let unrelated = dir
            .path()
            .join(format!(".out.sfv.{}.0.tmp", std::process::id()));
        let inode = std::cell::Cell::new(None);
        let result = write_until(&manifest, [("a", 1)], || {
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
            let Some(stage) = complete_stage(dir.path()) else {
                return false;
            };
            assert_eq!(stage.nlink(), 0);
            inode.set(Some(stage.ino()));
            fs::write(&unrelated, "keep").unwrap();
            if action == "conflict" {
                fs::write(&manifest, "occupied").unwrap();
            }
            action == "cancel"
        });
        let written = inode.get().unwrap();
        assert_eq!(fs::read(&unrelated).unwrap(), b"keep");
        match action {
            "publish" => {
                assert_eq!(result.unwrap(), Publication::Published);
                assert_eq!(fs::metadata(&manifest).unwrap().ino(), written);
                assert_eq!(fs::read(&manifest).unwrap(), b"a 00000001\n");
            }
            "cancel" => {
                assert_eq!(result.unwrap(), Publication::Cancelled);
                assert!(!manifest.exists());
            }
            _ => {
                assert!(matches!(result, Err(SfvError::Exists(_))));
                assert_eq!(fs::read(&manifest).unwrap(), b"occupied");
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
fn complete_stage(dir: &Path) -> Option<fs::Metadata> {
    fs::read_dir("/proc/self/fd").unwrap().find_map(|entry| {
        let fd = entry.ok()?.path();
        let metadata = fd.metadata().ok()?;
        (metadata.is_file()
            && fs::read_link(&fd).ok()?.parent() == Some(dir)
            && fs::read(&fd).ok()? == b"a 00000001\n")
            .then_some(metadata)
    })
}
