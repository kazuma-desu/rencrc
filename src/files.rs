//! Native file discovery and single-use, same-directory rename previews.
//! Batches are not atomic. A concurrent writer can still change the source
//! or an ancestor between final validation and the native no-replace call.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub recursive: bool,
    pub videos_only: bool,
}

/// Why a listed path takes no part in the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Excluded {
    NotVideo,
    NotRecursive,
    Link,
    Special,
}

#[derive(Debug, Default)]
pub struct Selection {
    pub files: Vec<PathBuf>,
    /// Byte length of each file when it was listed, parallel to `files`.
    pub sizes: Vec<u64>,
    /// Folders whose entries were listed.
    pub folders: Vec<PathBuf>,
    pub excluded: Vec<(PathBuf, Excluded)>,
    /// Input positions with the path each one resolved to.
    pub roots: Vec<(usize, PathBuf)>,
    /// Input positions that cancellation left incomplete.
    pub unlisted: Vec<usize>,
    /// Warning pairs (video, subtitle), not instructions to rename either.
    pub companions: Vec<(PathBuf, PathBuf)>,
    pub errors: Vec<(PathBuf, io::Error)>,
}

const VIDEO: &[&str] = &[
    "mkv", "mp4", "avi", "webm", "mov", "m4v", "ts", "m2ts", "mpg", "mpeg", "wmv", "ogv",
];
const SUBTITLE: &[&str] = &["ass", "ssa", "srt", "vtt", "sub", "idx"];

fn matches_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .is_some_and(|ext| extensions.iter().any(|s| ext.eq_ignore_ascii_case(s)))
}

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

// Components strips both trailing separators and a final `/.`.
pub(crate) fn requires_directory(path: &Path) -> bool {
    let raw = path.as_os_str().as_encoded_bytes();
    raw.strip_suffix(b".")
        .unwrap_or(raw)
        .last()
        .is_some_and(|b| std::path::is_separator(char::from(*b)))
}

fn inspect(path: &Path) -> io::Result<Option<(PathBuf, Metadata)>> {
    // Walk the original spelling: never erase a missing, linked or non-directory
    // ancestor by resolving `..` before inspecting the preceding component.
    let mut checked = PathBuf::new();
    let mut components = path.components().peekable();
    while let Some(component) = components.next() {
        if component == Component::ParentDir {
            // Inspecting a directory entry doesn't prove we can search through it.
            fs::symlink_metadata(checked.join(component))?;
            checked.pop();
        } else {
            checked.push(component);
        }
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        let meta = fs::symlink_metadata(&checked)?;
        if linked(&meta) {
            // Links are never followed. A linked input is skipped, but one reached
            // through a linked folder (macOS /tmp and /var) is reported, not dropped.
            if components.peek().is_none() {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a parent folder is a symbolic link; use the resolved path",
            ));
        }
        if components.peek().is_none() {
            if meta.is_file() && requires_directory(path) {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            // Short component lookups can succeed even when the full spelling fails.
            if checked.as_os_str() != path.as_os_str() && linked(&fs::symlink_metadata(path)?) {
                return Ok(None);
            }
            return Ok(Some((checked, meta)));
        }
        if !meta.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
    }
    Err(io::ErrorKind::InvalidInput.into())
}

fn absolute_input(path: &Path) -> io::Result<PathBuf> {
    if path.as_os_str().is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Windows absolute() can collapse parent components before inspection.
    if path.is_absolute() {
        Ok(path.to_owned())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

/// Return native absolute paths. Explicit files bypass the directory filter.
pub fn select(inputs: impl IntoIterator<Item = impl AsRef<Path>>, options: Options) -> Selection {
    select_with_origin(inputs, options, || false, |_, _| {})
}

/// Select without reading contents. `progress` receives the number of files
/// and folders found so far. Cancelling keeps what was found.
pub fn list(
    inputs: impl IntoIterator<Item = impl AsRef<Path>>,
    options: Options,
    cancelled: impl Fn() -> bool,
    mut progress: impl FnMut(usize),
) -> Selection {
    let mut count = 0;
    select_with_origin(inputs, options, cancelled, |_, _| {
        count += 1;
        progress(count);
    })
}

pub(crate) fn select_with_origin(
    inputs: impl IntoIterator<Item = impl AsRef<Path>>,
    options: Options,
    cancelled: impl Fn() -> bool,
    mut origin: impl FnMut(&Path, usize),
) -> Selection {
    let mut result = Selection::default();
    let mut pending = Vec::new();
    let mut spellings = BTreeSet::new();
    for (index, input) in inputs.into_iter().enumerate() {
        match absolute_input(input.as_ref()) {
            Ok(path) => {
                if spellings.insert(path.as_os_str().to_owned()) {
                    pending.push((path, true, index));
                }
            }
            Err(e) => {
                origin(input.as_ref(), index);
                result.roots.push((index, input.as_ref().to_owned()));
                result.errors.push((input.as_ref().to_owned(), e));
            }
        }
    }
    // Visit roots in input order so the first traversal owns a shared directory.
    pending.reverse();
    let mut dirs = BTreeSet::new();
    let mut subtitles = Vec::new();
    let mut found = Vec::new();
    'list: while let Some((path, explicit, index)) = pending.pop() {
        if cancelled() {
            pending.push((path, explicit, index));
            break;
        }
        let entry = inspect(&path);
        if explicit {
            let root = match &entry {
                Ok(Some((path, _))) => path,
                _ => &path,
            };
            result.roots.push((index, root.clone()));
        }
        let (path, meta) = match entry {
            Ok(Some(entry)) => entry,
            Ok(None) => {
                result.excluded.push((path, Excluded::Link));
                continue;
            }
            Err(e) => {
                origin(&path, index);
                result.errors.push((path, e));
                continue;
            }
        };
        if meta.is_dir() {
            if !explicit && !options.recursive {
                result.excluded.push((path, Excluded::NotRecursive));
                continue;
            }
            if !dirs.insert(path.clone()) {
                continue;
            }
            origin(&path, index);
            result.folders.push(path.clone());
            match fs::read_dir(&path) {
                Ok(entries) => {
                    for entry in entries {
                        if cancelled() {
                            pending.push((path, false, index));
                            break 'list;
                        }
                        match entry {
                            Ok(entry) => pending.push((entry.path(), false, index)),
                            Err(e) => result.errors.push((path.clone(), e)),
                        }
                    }
                }
                Err(e) => result.errors.push((path, e)),
            }
        } else if meta.is_file() {
            if matches_extension(&path, SUBTITLE) {
                subtitles.push(path.clone());
            }
            if explicit || !options.videos_only || matches_extension(&path, VIDEO) {
                origin(&path, index);
                found.push((path, meta.len()));
            } else {
                result.excluded.push((path, Excluded::NotVideo));
            }
        } else {
            result.excluded.push((path, Excluded::Special));
        }
    }
    found.sort();
    found.dedup_by(|a, b| a.0 == b.0);
    (result.files, result.sizes) = found.into_iter().unzip();
    result.folders.sort();
    // An input can bring back what a folder scan left out.
    let (files, folders) = (&result.files, &result.folders);
    result
        .excluded
        .retain(|(p, _)| files.binary_search(p).is_err() && folders.binary_search(p).is_err());
    result.excluded.sort();
    result.excluded.dedup_by(|a, b| a.0 == b.0);
    if !pending.is_empty() {
        result.unlisted = pending.into_iter().map(|(_, _, index)| index).collect();
        result.unlisted.sort_unstable();
        result.unlisted.dedup();
        return result;
    }
    let mut videos = BTreeMap::<_, Vec<_>>::new();
    for video in &result.files {
        if cancelled() {
            return result;
        }
        if !matches_extension(video, VIDEO) {
            continue;
        }
        videos
            .entry(video.with_extension(""))
            .or_default()
            .push(video);
        // Explicit video without a directory input: look for warnings only.
        if let Some(parent) = video.parent()
            && dirs.insert(parent.to_owned())
        {
            let mut scan = || -> io::Result<()> {
                for entry in fs::read_dir(parent)? {
                    if cancelled() {
                        return Ok(());
                    }
                    let path = entry?.path();
                    if matches_extension(&path, SUBTITLE)
                        && inspect(&path)?.is_some_and(|(_, m)| m.is_file())
                    {
                        subtitles.push(path);
                    }
                }
                Ok(())
            };
            if let Err(e) = scan() {
                result.errors.push((parent.to_owned(), e));
            }
        }
    }
    for sub in subtitles {
        if cancelled() {
            return result;
        }
        let stem = sub.with_extension("");
        let language = stem.extension().and_then(|s| s.to_str()).is_some_and(|s| {
            let mut parts = s.split('-');
            parts.next().is_some_and(|code| {
                (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphabetic())
            }) && parts
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
        });
        for key in std::iter::once(stem.clone()).chain(language.then(|| stem.with_extension(""))) {
            if let Some(matches) = videos.get(&key) {
                for video in matches {
                    result.companions.push(((*video).clone(), sub.clone()));
                }
            }
        }
    }
    result.companions.sort();
    result.companions.dedup();
    result
        .errors
        .sort_by(|a, b| a.0.as_os_str().cmp(b.0.as_os_str()));
    result
}

#[derive(Debug, PartialEq)]
struct Stamp {
    volume: u64,
    id: u128,
    size: u64,
    modified: std::time::SystemTime,
    changed: (i64, i64),
}

fn stamp(file: &File) -> io::Result<Stamp> {
    let meta = file.metadata()?;
    if !meta.is_file() || linked(&meta) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(unix)]
    let (volume, id, changed) = {
        use std::os::unix::fs::MetadataExt;
        (
            meta.dev(),
            u128::from(meta.ino()),
            (meta.ctime(), meta.ctime_nsec()),
        )
    };
    #[cfg(windows)]
    let (volume, id, changed) = {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_BASIC_INFO, FILE_ID_INFO, FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx,
        };
        let mut identity = FILE_ID_INFO::default();
        let mut basic = FILE_BASIC_INFO::default();
        for (class, ptr, size) in [
            (
                FileIdInfo,
                (&raw mut identity).cast(),
                size_of::<FILE_ID_INFO>(),
            ),
            (
                FileBasicInfo,
                (&raw mut basic).cast(),
                size_of::<FILE_BASIC_INFO>(),
            ),
        ] {
            let len = u32::try_from(size).map_err(io::Error::other)?;
            // SAFETY: each class is paired with a live, aligned output of its exact size.
            if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), class, ptr, len) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        (
            identity.VolumeSerialNumber,
            u128::from_ne_bytes(identity.FileId.Identifier),
            (basic.ChangeTime, 0),
        )
    };
    Ok(Stamp {
        volume,
        id,
        size: meta.len(),
        modified: meta.modified()?,
        changed,
    })
}

fn open_regular(path: &Path) -> io::Result<File> {
    if !inspect(path)?.is_some_and(|(_, m)| m.is_file()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(path)
}

/// Original identity and timestamps, without retaining a descriptor per edit.
#[derive(Debug)]
pub struct Snapshot {
    path: PathBuf,
    before: Stamp,
}

impl Snapshot {
    /// Capture identity for edits that do not read contents.
    pub fn capture(path: &Path) -> io::Result<Self> {
        Self::read(path, |_| Ok(())).map(|(snapshot, ())| snapshot)
    }

    /// Discard the reader's result if the handle or path changed during the read.
    pub fn read<T>(
        path: &Path,
        read: impl FnOnce(&File) -> io::Result<T>,
    ) -> io::Result<(Self, T)> {
        let path = absolute_input(path)?;
        let file = open_regular(&path)?;
        let before = stamp(&file)?;
        let snapshot = Self { path, before };
        let value = read(&file)?;
        snapshot.validate(&file)?;
        Ok((snapshot, value))
    }

    fn validate(&self, file: &File) -> io::Result<()> {
        if stamp(file)? != self.before || stamp(&open_regular(&self.path)?)? != self.before {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "source changed"));
        }
        Ok(())
    }
}

/// An individually applicable member of a checked batch.
#[derive(Debug)]
pub struct Rename {
    source: Snapshot,
    destination: PathBuf,
}

impl Rename {
    pub fn source(&self) -> &Path {
        &self.source.path
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    /// Revalidate immediately before committing. Native failures are final,
    /// including unsupported filesystems; never retry with ordinary rename.
    pub fn apply(self) -> io::Result<()> {
        let file = open_regular(self.source())?;
        self.source.validate(&file)?;
        exclusive(self.source(), self.destination())
    }
}

/// Check the whole batch before any mutation. Results correspond to input order.
/// Conservatively reject case aliases even on case-sensitive volumes.
pub fn preview(proposals: Vec<(Snapshot, PathBuf)>) -> Vec<io::Result<Rename>> {
    let mut claimed = BTreeSet::new();
    let mut conflicts = BTreeSet::new();
    let edits: Vec<io::Result<_>> = proposals
        .into_iter()
        .map(|(source, path)| {
            let destination = std::path::absolute(path)?;
            let name = destination.file_name().ok_or(io::ErrorKind::InvalidInput)?;
            if destination.parent() != source.path.parent() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let folded = name
                .to_str()
                .map_or_else(|| name.to_ascii_lowercase(), |s| s.to_lowercase().into());
            let key = destination
                .parent()
                .ok_or(io::ErrorKind::InvalidInput)?
                .canonicalize()?
                .join(folded);
            if !claimed.insert(key.clone()) {
                conflicts.insert(key.clone());
            }
            Ok((
                key,
                Rename {
                    source,
                    destination,
                },
            ))
        })
        .collect();
    edits
        .into_iter()
        .map(|entry| {
            let (key, edit) = entry?;
            if conflicts.contains(&key) {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            match fs::symlink_metadata(edit.destination()) {
                Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(edit),
                Err(e) => Err(e),
            }
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    Ok(renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?)
}

#[cfg(target_os = "macos")]
fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: both C strings remain alive for the synchronous call.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
fn exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        units.push(0);
        Ok(units)
    };
    let from = wide(from)?;
    let to = wide(to)?;
    // SAFETY: live terminated UTF-16 buffers; zero flags forbid replace and copy.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn exclusive(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}
