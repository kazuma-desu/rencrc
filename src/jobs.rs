//! Blocking, process-serialized jobs. Callbacks run synchronously and must not
//! re-enter `run` or `apply`. Set the shared cancellation flag to stop work.

use crate::files::{self, Rename, Snapshot};
use crate::sfv::{self, SfvError};
use crate::tags::{self, Candidate, Case, Edit, Format, Mode, TagError};
use Status::*;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const MIB: usize = 1 << 20;
static QUEUE: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    Calculate,
    Extract,
    Verify,
    Append,
    Remove,
    Replace,
    Reformat,
    CreateSfv(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Job<'a> {
    pub operation: Operation,
    pub inputs: Vec<PathBuf>,
    pub filters: files::Options,
    pub recognition: Mode<'a>,
    pub format: Format,
    pub case: Case,
    /// One-based candidate number, valid for one file only.
    pub select: Option<usize>,
    /// Implicit when no other verification source is supplied.
    pub filename: bool,
    pub require_tag: bool,
    /// Parse user text with [`sfv::parse_crc`] before constructing a job.
    pub expected: Option<u32>,
    pub manifest: Option<PathBuf>,
    /// 1–16 simultaneous readers.
    pub workers: usize,
    /// Bytes per worker, 1 through 4 MiB.
    pub buffer_size: usize,
}

impl Job<'_> {
    pub fn new(operation: Operation, inputs: Vec<PathBuf>) -> Self {
        Self {
            operation,
            inputs,
            filters: files::Options::default(),
            recognition: Mode::Strict,
            format: Format::Brackets,
            case: Case::Upper,
            select: None,
            filename: false,
            require_tag: false,
            expected: None,
            manifest: None,
            workers: 1,
            buffer_size: MIB,
        }
    }

    fn uses_filename(&self) -> bool {
        self.filename || self.require_tag || (self.expected.is_none() && self.manifest.is_none())
    }

    fn valid(&self) -> bool {
        let selectable = match self.operation {
            Operation::Verify => self.uses_filename(),
            Operation::Extract | Operation::Remove | Operation::Replace | Operation::Reformat => {
                true
            }
            Operation::Calculate | Operation::Append | Operation::CreateSfv(_) => false,
        };
        let sources =
            self.manifest.is_some() || self.filename || self.require_tag || self.expected.is_some();
        (1..=16).contains(&self.workers)
            && (1..=4 * MIB).contains(&self.buffer_size)
            && (!sources || self.operation == Operation::Verify)
            && self.select.is_none_or(|n| n != 0 && selectable)
            && (self.inputs.len() == 1 || (self.select.is_none() && self.expected.is_none()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Calculated,
    Extracted,
    Matched,
    Skipped,
    Planned,
    Applied,
    Mismatch,
    Ambiguous,
    MissingTag,
    MissingReference,
    SourceConflict,
    DestinationConflict,
    Stale,
    Invalid,
    IoError,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Filename(usize),
    Literal,
    Manifest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Match,
    Mismatch,
    Missing,
}

#[derive(Clone, Debug)]
pub struct Comparison {
    pub source: Source,
    pub expected: Option<u32>,
    pub outcome: Outcome,
}

#[derive(Clone, Debug)]
pub struct FileResult {
    pub path: PathBuf,
    pub status: Status,
    pub candidates: Vec<Candidate>,
    pub calculated: Option<u32>,
    pub comparisons: Vec<Comparison>,
    pub destination: Option<PathBuf>,
    /// Companion paths, never additional edits.
    pub warnings: Vec<PathBuf>,
    pub error: Option<String>,
    pub bytes: u64,
    pub total: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Start,
    Read,
    Apply,
    Done,
}

#[derive(Clone, Copy, Debug)]
pub struct Event<'a> {
    pub phase: Phase,
    pub path: &'a Path,
    /// Zero-based position in the final results.
    pub index: usize,
    pub bytes: u64,
    pub total: u64,
    pub status: Option<Status>,
}

#[derive(Debug)]
#[must_use]
pub struct Report {
    pub results: Vec<FileResult>,
    pub summary: BTreeMap<Status, usize>,
    pub exit_code: u8,
    pub preview: Option<Preview>,
}

/// Private, single-use authorization. Changing the displayed report cannot
/// redirect an edit. Discard this token when inputs or options change.
#[derive(Debug)]
pub struct Preview {
    results: Vec<FileResult>,
    changes: Changes,
}

#[derive(Debug)]
enum Changes {
    Renames(Vec<(usize, Rename)>),
    Manifest(PathBuf, Vec<(String, u32, Metadata)>),
}

impl Report {
    fn finish(results: Vec<FileResult>, cancel: &AtomicBool, verify: bool) -> Self {
        let mut summary = BTreeMap::new();
        let mut exit_code = u8::from(results.is_empty());
        for row in &results {
            *summary.entry(row.status).or_default() += 1;
            exit_code = exit_code.max(match row.status {
                Cancelled => 130,
                Invalid | IoError => 2,
                Mismatch | Ambiguous | MissingTag | MissingReference | SourceConflict
                | DestinationConflict | Stale => 1,
                Calculated | Extracted | Matched | Skipped | Planned | Applied => 0,
            });
        }
        if verify && !summary.contains_key(&Matched) {
            exit_code = exit_code.max(1);
        }
        if cancel.load(Ordering::SeqCst) {
            exit_code = 130;
        }
        Self {
            results,
            summary,
            exit_code,
            preview: None,
        }
    }
}

impl FileResult {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            status: Cancelled,
            candidates: vec![],
            calculated: None,
            comparisons: vec![],
            destination: None,
            warnings: vec![],
            error: None,
            bytes: 0,
            total: 0,
        }
    }

    fn event(&self, index: usize, phase: Phase) -> Event<'_> {
        Event {
            phase,
            path: &self.path,
            index,
            bytes: self.bytes,
            total: self.total,
            status: (phase == Phase::Done).then_some(self.status),
        }
    }

    fn fail(&mut self, status: Status, error: impl ToString) {
        self.status = status;
        self.error = Some(error.to_string());
    }

    fn io_error(&mut self, e: io::Error) {
        let status = match e.kind() {
            io::ErrorKind::AlreadyExists => DestinationConflict,
            io::ErrorKind::InvalidData | io::ErrorKind::NotFound | io::ErrorKind::InvalidInput => {
                Stale
            }
            _ => IoError,
        };
        self.fail(status, e);
    }

    fn ambiguous(&self, job: &Job<'_>) -> bool {
        // A leading group name can resemble a checksum even if its value matches.
        job.select.is_none()
            && match self.candidates.as_slice() {
                [] => false,
                [tag] => {
                    tag.span.start == 0
                        && self
                            .path
                            .file_stem()
                            .is_some_and(|s| tag.span.end < s.len())
                }
                _ => true,
            }
    }

    fn verify(&mut self, job: &Job<'_>, manifest: Option<u32>) {
        let mut compare = |source, expected| {
            let outcome = match expected {
                None => Outcome::Missing,
                Some(_) if expected == self.calculated => Outcome::Match,
                Some(_) => Outcome::Mismatch,
            };
            self.comparisons.push(Comparison {
                source,
                expected,
                outcome,
            });
        };
        if job.uses_filename() {
            if self.candidates.is_empty() {
                compare(Source::Filename(1), None);
            }
            for (i, tag) in self.candidates.iter().enumerate() {
                if job.select.is_none_or(|n| n == i + 1) {
                    compare(Source::Filename(i + 1), Some(tag.value));
                }
            }
        }
        if job.expected.is_some() {
            compare(Source::Literal, job.expected);
        }
        if job.manifest.is_some() {
            compare(Source::Manifest, manifest);
        }
        let mut values = self.comparisons.iter().filter_map(|c| c.expected);
        self.status = if self.ambiguous(job) {
            Ambiguous
        } else if job.manifest.is_some() && manifest.is_none() {
            MissingReference
        } else if job.require_tag && self.candidates.is_empty() {
            MissingTag
        } else if let Some(first) = values.next() {
            if values.any(|v| v != first) {
                SourceConflict
            } else if Some(first) == self.calculated {
                Matched
            } else {
                Mismatch
            }
        } else {
            Skipped
        };
    }
}

// A worker returns only the material needed to validate a later write.
enum Pending {
    Rename(Snapshot, PathBuf),
    Entry(String, u32, Metadata),
}

struct Work<'a> {
    job: &'a Job<'a>,
    cancel: &'a AtomicBool,
    references: HashMap<PathBuf, u32>,
    output: Option<PathBuf>,
    emit: Mutex<&'a mut (dyn FnMut(Event<'_>) + Send)>,
}

impl Work<'_> {
    fn send(&self, event: Event<'_>) {
        self.emit.lock().unwrap_or_else(|e| e.into_inner())(event);
    }

    fn hash(
        &self,
        index: usize,
        row: &mut FileResult,
        buffer: &mut Vec<u8>,
    ) -> io::Result<(Snapshot, (Metadata, u32))> {
        buffer.resize(self.job.buffer_size, 0);
        Snapshot::read(&row.path.clone(), |file| {
            let meta = file.metadata()?;
            row.total = meta.len();
            let mut last = 0;
            let crc = crate::stream(file, buffer, |bytes| {
                row.bytes = bytes;
                if bytes - last >= MIB as u64 || (bytes == row.total && bytes > last) {
                    self.send(row.event(index, Phase::Read));
                    last = bytes;
                }
                if self.cancel.load(Ordering::SeqCst) {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                Ok(())
            })?;
            Ok((meta, crc))
        })
    }

    fn process(
        &self,
        index: usize,
        row: &mut FileResult,
        buffer: &mut Vec<u8>,
    ) -> Result<Option<Pending>, TagError> {
        use Operation::*;
        let job = self.job;
        let name = row
            .path
            .file_name()
            .ok_or(TagError::InvalidComponent)?
            .to_owned();
        let op = &job.operation;
        if !matches!(op, Calculate | CreateSfv(_)) && (*op != Verify || job.uses_filename()) {
            row.candidates = tags::extract(&name, job.recognition)?;
            if job.select.is_some_and(|n| n > row.candidates.len()) {
                return Err(TagError::InvalidSelection);
            }
        }
        let tagged = !row.candidates.is_empty();
        match op {
            Extract => {
                row.status = if tagged { Extracted } else { Skipped };
                return Ok(None);
            }
            Append if tagged => return Err(TagError::AlreadyTagged),
            Remove | Reformat | Replace if !tagged => return Err(TagError::MissingTag),
            Replace if row.ambiguous(job) => return Err(TagError::Ambiguous),
            Remove | Reformat => {
                let edit = if *op == Remove {
                    Edit::Remove(job.select)
                } else {
                    Edit::Reformat(job.select, job.format, job.case)
                };
                let destination = row
                    .path
                    .with_file_name(tags::edit(name, job.recognition, edit)?);
                return match Snapshot::capture(&row.path) {
                    Ok(snapshot) => Ok(Some(Pending::Rename(snapshot, destination))),
                    Err(e) => {
                        row.io_error(e);
                        Ok(None)
                    }
                };
            }
            _ => {}
        }
        let reference = if job.manifest.is_some() {
            match row.path.canonicalize() {
                Ok(path) => self.references.get(&path).copied(),
                Err(e) => {
                    row.io_error(e);
                    return Ok(None);
                }
            }
        } else {
            None
        };
        if *op == Verify && !tagged && job.expected.is_none() && reference.is_none() {
            row.verify(job, reference);
            return Ok(None);
        }
        let (snapshot, (meta, crc)) = match self.hash(index, row, buffer) {
            Ok(value) => value,
            Err(e)
                if e.kind() == io::ErrorKind::Interrupted && self.cancel.load(Ordering::SeqCst) =>
            {
                row.status = Cancelled;
                return Ok(None);
            }
            Err(e) => {
                row.io_error(e);
                return Ok(None);
            }
        };
        row.calculated = Some(crc);
        let path = &row.path;
        let edit = match op {
            Calculate => {
                row.status = Calculated;
                return Ok(None);
            }
            Verify => {
                row.verify(job, reference);
                return Ok(None);
            }
            CreateSfv(_) => {
                let output = self.output.as_ref().ok_or(TagError::InvalidComponent)?;
                let relative = path.canonicalize().and_then(|p| {
                    let parent = output.parent().ok_or(io::ErrorKind::InvalidInput)?;
                    let name = p
                        .strip_prefix(parent)
                        .map_err(|_| io::ErrorKind::InvalidInput)?;
                    name.iter()
                        .map(|s| s.to_str().ok_or(io::ErrorKind::InvalidData.into()))
                        .collect::<io::Result<Vec<_>>>()
                        .map(|parts| parts.join("/"))
                });
                let relative = match relative {
                    Ok(s) => s,
                    Err(e) => {
                        row.fail(Invalid, e);
                        return Ok(None);
                    }
                };
                if let Err(e) = sfv::validate_name(Path::new(&relative)) {
                    row.fail(Invalid, e);
                    return Ok(None);
                }
                return Ok(Some(Pending::Entry(relative, crc, meta)));
            }
            Append => Edit::Append(crc),
            Replace => Edit::Replace(job.select, crc),
            Extract | Remove | Reformat => {
                unreachable!("name-only operations returned before hashing")
            }
        };
        let destination = path.with_file_name(tags::edit(name, job.recognition, edit)?);
        Ok(Some(Pending::Rename(snapshot, destination)))
    }

    fn visit(&self, i: usize, row: &mut FileResult, buffer: &mut Vec<u8>) -> Option<Pending> {
        if row.status == IoError || self.cancel.load(Ordering::SeqCst) {
            return None;
        }
        self.send(row.event(i, Phase::Start));
        if self.cancel.load(Ordering::SeqCst) {
            return None;
        }
        match self.process(i, row, buffer) {
            Ok(Some(change)) => {
                row.status = Planned;
                row.destination = match &change {
                    Pending::Rename(_, dest) => Some(dest.clone()),
                    Pending::Entry(..) => self.output.clone(),
                };
                Some(change)
            }
            Ok(None) => None,
            Err(e) => {
                let status = match e {
                    TagError::MissingTag if self.job.operation == Operation::Replace => MissingTag,
                    TagError::MissingTag | TagError::AlreadyTagged | TagError::Unchanged => Skipped,
                    TagError::Ambiguous => Ambiguous,
                    _ => Invalid,
                };
                row.fail(status, e);
                None
            }
        }
    }
}

fn require_absent(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn output_path(path: &Path) -> io::Result<PathBuf> {
    if files::requires_directory(path) || path.file_name().is_none() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Making the path absolute can shorten a spelling the OS rejects.
    require_absent(path)?;
    let absolute = std::path::absolute(path)?;
    let name = absolute
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let parent = absolute
        .parent()
        .ok_or(io::ErrorKind::InvalidInput)?
        .canonicalize()?;
    let output = parent.join(name);
    if output.as_os_str() != path.as_os_str() {
        require_absent(&output)?;
    }
    Ok(output)
}

/// Discover, compare or plan. No mutation occurs here. Results follow input
/// order, with native sorting within each directory and first occurrence winning.
pub fn run(job: Job<'_>, cancel: &AtomicBool, emit: impl FnMut(Event<'_>) + Send) -> Report {
    run_with_plan(job, cancel, |_, _| {}, emit)
}

/// Like [`run`], but hands `plan` everything discovered, with one row per
/// result in event index order, before the first file is checked. Discovery
/// errors are rows, not entries in the selection. A job rejected or cancelled
/// before that point has no plan.
pub fn run_with_plan(
    mut job: Job<'_>,
    cancel: &AtomicBool,
    plan: impl FnOnce(&files::Selection, &[FileResult]),
    mut emit: impl FnMut(Event<'_>) + Send,
) -> Report {
    let _guard = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let mut reject = |path: PathBuf, status, message: String| {
        let mut row = FileResult::new(path);
        row.fail(status, message);
        emit(row.event(0, Phase::Done));
        Report::finish(vec![row], cancel, false)
    };
    let verify = job.operation == Operation::Verify;
    let single = job.select.is_some() || job.expected.is_some();
    if !job.valid() {
        return reject(PathBuf::new(), Invalid, "invalid job options".into());
    }
    let mut references = HashMap::new();
    let cancelled = || cancel.load(Ordering::SeqCst);
    if let Some(path) = &job.manifest {
        let entries = match sfv::read_until_cancelled(path, cancelled) {
            Ok(_) if cancelled() => return reject(path.clone(), Cancelled, "cancelled".into()),
            Ok(entries) => entries,
            Err(e) => {
                return reject(
                    path.clone(),
                    if matches!(e, SfvError::Io(_)) {
                        IoError
                    } else {
                        Invalid
                    },
                    e.to_string(),
                );
            }
        };
        let implicit = job.inputs.is_empty();
        for entry in entries {
            if cancelled() {
                return reject(path.clone(), Cancelled, "cancelled".into());
            }
            if implicit {
                job.inputs.push(entry.path.clone());
            }
            if references.insert(entry.path, entry.crc).is_some() {
                return reject(
                    path.clone(),
                    Invalid,
                    "duplicate resolved manifest entry".into(),
                );
            }
        }
    }
    let output = if let Operation::CreateSfv(path) = &job.operation {
        match output_path(path) {
            Ok(p) => Some(p),
            Err(e) => {
                return reject(
                    path.clone(),
                    match e.kind() {
                        io::ErrorKind::AlreadyExists => DestinationConflict,
                        io::ErrorKind::InvalidInput => Invalid,
                        _ => IoError,
                    },
                    e.to_string(),
                );
            }
        }
    } else {
        None
    };
    let mut ranks = HashMap::new();
    let mut selection =
        files::select_with_origin(&job.inputs, job.filters, cancelled, |path, index| {
            if job.inputs.len() > 1 {
                ranks.entry(path.as_os_str().to_owned()).or_insert(index);
            }
        });
    if cancelled() {
        return Report::finish(Vec::new(), cancel, verify);
    }
    if single && selection.files.len() > 1 {
        return reject(
            job.inputs[0].clone(),
            Invalid,
            "expected exactly one file".into(),
        );
    }
    let mut results: Vec<_> = selection
        .files
        .iter()
        .cloned()
        .map(FileResult::new)
        .collect();
    for (video, sub) in std::mem::take(&mut selection.companions) {
        if let Ok(i) = results.binary_search_by(|r| r.path.cmp(&video)) {
            results[i].warnings.push(sub);
        }
    }
    results.extend(
        std::mem::take(&mut selection.errors)
            .into_iter()
            .map(|(path, e)| {
                let mut row = FileResult::new(path);
                row.fail(IoError, e);
                row
            }),
    );
    if !ranks.is_empty() {
        results
            .sort_by_cached_key(|r| ranks.get(r.path.as_os_str()).copied().unwrap_or(usize::MAX));
    }
    plan(&selection, &results);
    drop(selection);
    let work = Work {
        job: &job,
        cancel,
        references,
        output,
        emit: Mutex::new(&mut emit),
    };
    let mut pending: Vec<_> = results.iter().map(|_| None).collect();
    let workers = job.workers.min(results.len());
    let queue = Mutex::new(results.iter_mut().zip(&mut pending).enumerate());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                let mut buffer = Vec::new();
                loop {
                    let next = queue.lock().unwrap_or_else(|e| e.into_inner()).next();
                    let Some((i, (row, slot))) = next else { break };
                    *slot = work.visit(i, row, &mut buffer);
                    if row.status != Planned {
                        work.send(row.event(i, Phase::Done));
                    }
                }
            });
        }
    });
    let mut indices = vec![];
    let mut proposals = vec![];
    let mut entries = vec![];
    for (i, change) in pending.into_iter().enumerate() {
        match change {
            Some(Pending::Rename(src, dst)) => {
                indices.push(i);
                proposals.push((src, dst));
            }
            Some(Pending::Entry(name, crc, meta)) => entries.push((name, crc, meta)),
            None => {}
        }
    }
    let mut renames = vec![];
    for (i, edit) in indices.into_iter().zip(files::preview(proposals)) {
        match edit {
            Ok(edit) => renames.push((i, edit)),
            Err(e) => results[i].io_error(e),
        }
        work.send(results[i].event(i, Phase::Done));
    }
    let changes = if let Some(path) = work.output.as_ref() {
        let complete = entries.len() == results.len() && !entries.is_empty();
        for (i, row) in results
            .iter_mut()
            .enumerate()
            .filter(|(_, r)| r.status == Planned)
        {
            if !complete {
                row.status = Skipped;
            }
            work.send(row.event(i, Phase::Done));
        }
        complete.then(|| Changes::Manifest(path.clone(), entries))
    } else {
        (!renames.is_empty()).then_some(Changes::Renames(renames))
    };
    let mut report = Report::finish(results, cancel, verify);
    if report.exit_code != 130 {
        report.preview = changes.map(|changes| Preview {
            results: report.results.clone(),
            changes,
        });
    }
    report
}

// Snapshot's validation is private to Rename. For an SFV retain the metadata
// from the checked handle, not an open descriptor per file or a second hash.
fn unchanged(before: &Metadata, file: &fs::File) -> io::Result<bool> {
    let now = file.metadata()?;
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        let key = |m: &Metadata| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec());
        key(before) == key(&now)
    };
    #[cfg(not(unix))]
    let identity = before.created()? == now.created()?;
    Ok(identity && before.len() == now.len() && before.modified()? == now.modified()?)
}

/// Consume a preview once. Successful renames retain both original path and
/// destination. A cancelled batch does not roll back completed changes.
pub fn apply(preview: Preview, cancel: &AtomicBool, mut emit: impl FnMut(Event<'_>)) -> Report {
    let _guard = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let Preview {
        mut results,
        changes,
    } = preview;
    match changes {
        Changes::Renames(edits) => {
            for (i, edit) in edits {
                let row = &mut results[i];
                emit(row.event(i, Phase::Apply));
                if cancel.load(Ordering::SeqCst) {
                    row.status = Cancelled;
                } else {
                    match edit.apply() {
                        Ok(()) => row.status = Applied,
                        Err(e) => row.io_error(e),
                    }
                }
                emit(row.event(i, Phase::Done));
            }
        }
        Changes::Manifest(path, entries) => {
            for (i, (row, (_, _, before))) in results.iter_mut().zip(&entries).enumerate() {
                emit(row.event(i, Phase::Apply));
                if cancel.load(Ordering::SeqCst) {
                    break;
                }
                match Snapshot::read(&row.path, |file| unchanged(before, file)) {
                    Ok((_, true)) => {}
                    Ok((_, false)) => row.status = Stale,
                    Err(e) => row.io_error(e),
                }
            }
            let (status, error) = if cancel.load(Ordering::SeqCst) {
                (Cancelled, None)
            } else if results.iter().any(|r| r.status != Planned) {
                (Skipped, None)
            } else {
                let rows = entries.into_iter().map(|(name, crc, _)| (name, crc));
                match sfv::write_until(&path, rows, || cancel.load(Ordering::SeqCst)) {
                    Ok(sfv::Publication::Published) => (Applied, None),
                    Ok(sfv::Publication::Cancelled) => (Cancelled, None),
                    Err(e) => (
                        match e {
                            SfvError::Exists(_) => DestinationConflict,
                            SfvError::Io(_) => IoError,
                            _ => Invalid,
                        },
                        Some(e.to_string()),
                    ),
                }
            };
            for (i, row) in results.iter_mut().enumerate() {
                if row.status == Planned {
                    row.status = status;
                    row.error = error.clone();
                }
                emit(row.event(i, Phase::Done));
            }
        }
    }
    Report::finish(results, cancel, false)
}
