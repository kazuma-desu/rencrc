use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum, error::ErrorKind, value_parser};
use rencrc::{
    files,
    jobs::{self, FileResult, Job, Operation, Outcome, Phase, Report, Source, Status},
    sfv,
    tags::{self, Case, Format, Mode, TagError},
};
use serde::Serialize;
use std::{
    ffi::OsStr,
    io::{self, Write},
    num::NonZeroUsize,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Parser)]
#[command(about = "Calculate, verify and manage filename CRC32 tags")]
#[command(after_help = "\
Examples:
  rencrc append ./season --json
  rencrc append ./season --apply
  rencrc verify './Show [CBF43926].mkv' --filename --sfv season.sfv --json
  rencrc sfv create season.sfv ./media --apply

Changes are previewed unless --apply is given. No command prompts.
Exit codes: 0 success, 1 check/selection/edit failure, 2 invalid request or I/O,
130 cancelled. Syntax errors use stderr even with --json (no result object).
JSON result contract: docs/result-v1.schema.json.")]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Calculate the checksum of each selected file.
    Calculate(Scan),
    /// Read tag candidates without reading file contents.
    Extract {
        #[command(flatten)]
        scan: Scan,
        #[command(flatten)]
        tags: SelectTags,
    },
    /// Compare against filename tags by default, or against the requested sources.
    Verify {
        #[command(flatten)]
        scan: Scan,
        #[command(flatten)]
        tags: SelectTags,
        /// Compare against filename tags, including when other sources are requested.
        #[arg(long)]
        filename: bool,
        /// Compare against this SFV; without PATHs, use its entries.
        #[arg(long, value_name = "PATH")]
        sfv: Option<PathBuf>,
        /// Compare against exactly eight hexadecimal digits (one file only).
        #[arg(long, value_name = "HEX", value_parser = sfv::parse_crc)]
        expected: Option<u32>,
        /// Treat an absent filename tag as a failure.
        #[arg(long)]
        require_tag: bool,
    },
    /// Append the calculated checksum to untagged names.
    Append {
        #[command(flatten)]
        edit: Edit,
        #[command(flatten)]
        tags: Recognition,
    },
    /// Remove the selected tag.
    Remove {
        #[command(flatten)]
        edit: Edit,
        #[command(flatten)]
        tags: SelectTags,
    },
    /// Replace the selected tag's value with the calculated checksum.
    Replace {
        #[command(flatten)]
        edit: Edit,
        #[command(flatten)]
        tags: SelectTags,
    },
    /// Change the selected tag's notation without changing its checksum.
    Reformat {
        #[command(flatten)]
        edit: Edit,
        #[command(flatten)]
        tags: SelectTags,
        #[arg(long, value_enum, default_value = "brackets")]
        format: Style,
        #[arg(long)]
        lowercase: bool,
    },
    /// Create or check an SFV manifest.
    Sfv {
        #[command(subcommand)]
        command: Manifest,
    },
    /// Start the packaged terminal UI.
    Tui {
        #[arg(value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
    /// Start the packaged desktop UI.
    Gui {
        #[arg(value_name = "PATH")]
        paths: Vec<PathBuf>,
    },
}

#[derive(Subcommand)]
enum Manifest {
    /// Create an SFV without overwriting an existing file.
    Create {
        output: PathBuf,
        #[command(flatten)]
        edit: Edit,
    },
    /// Check the files listed in an SFV.
    Verify {
        manifest: PathBuf,
        #[command(flatten)]
        output: Output,
    },
}

#[derive(Args)]
struct Output {
    /// Number of simultaneous workers.
    #[arg(long, value_name = "N", default_value_t = 1, value_parser = value_parser!(u8).range(1..=16))]
    jobs: u8,
    /// Write one versioned JSON result to stdout.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct Scan {
    #[arg(value_name = "PATH")]
    paths: Vec<PathBuf>,
    /// Recurse into subdirectories.
    #[arg(short, long)]
    recursive: bool,
    /// Only discover videos in directories (explicit files are unaffected).
    #[arg(long)]
    video_only: bool,
    #[command(flatten)]
    output: Output,
}

#[derive(Args)]
struct Edit {
    #[command(flatten)]
    scan: Scan,
    /// Perform the planned edits instead of previewing them.
    #[arg(long)]
    apply: bool,
}

#[derive(Args)]
struct Recognition {
    /// Also accept delimited bare CRC32 tags.
    #[arg(long, conflicts_with = "pattern")]
    extended: bool,
    /// Use a custom pattern with one checksum capture instead of built-in recognition.
    #[arg(long, value_name = "REGEX", value_parser = parse_pattern)]
    pattern: Option<String>,
}

fn parse_pattern(pattern: &str) -> Result<String, TagError> {
    // Recognition owns regex policy; capture contents are validated on real names.
    match tags::extract("probe", Mode::Custom(pattern)) {
        Err(TagError::InvalidPattern) => Err(TagError::InvalidPattern),
        _ => Ok(pattern.into()),
    }
}

#[derive(Args)]
struct SelectTags {
    #[command(flatten)]
    recognition: Recognition,
    /// Select a one-based candidate number (one file only).
    #[arg(long, value_name = "N")]
    select: Option<NonZeroUsize>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Style {
    Brackets,
    Parentheses,
    Braces,
}

impl Scan {
    fn job(self, operation: Operation) -> (Job<'static>, bool) {
        let mut job = Job::new(operation, self.paths);
        job.workers = usize::from(self.output.jobs);
        job.filters = files::Options {
            recursive: self.recursive,
            videos_only: self.video_only,
        };
        (job, self.output.json)
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum RunMode {
    Read,
    Preview,
    Apply,
}

struct Request<'a> {
    job: Job<'a>,
    mode: RunMode,
    json: bool,
    operation: &'static str,
}

impl Request<'_> {
    fn read(scan: Scan, op: Operation, operation: &'static str) -> Self {
        let (job, json) = scan.job(op);
        Self {
            job,
            mode: RunMode::Read,
            json,
            operation,
        }
    }

    fn edit(edit: Edit, op: Operation, operation: &'static str) -> Self {
        let mut request = Self::read(edit.scan, op, operation);
        request.mode = if edit.apply {
            RunMode::Apply
        } else {
            RunMode::Preview
        };
        request
    }

    fn tags(mut self, tags: &Recognition, select: Option<NonZeroUsize>) -> Request<'_> {
        self.job.select = select.map(NonZeroUsize::get);
        let recognition = match tags.pattern.as_deref() {
            Some(pattern) => Mode::Custom(pattern),
            None if tags.extended => Mode::Extended,
            None => Mode::Strict,
        };
        Request {
            job: Job {
                recognition,
                ..self.job
            },
            ..self
        }
    }
}

fn main() -> ExitCode {
    match execute(Cli::parse().command) {
        Ok(code) => code.into(),
        Err(error) => {
            eprintln!("rencrc: {error}");
            2.into()
        }
    }
}

fn execute(action: Action) -> io::Result<u8> {
    let request = match action {
        Action::Calculate(scan) => Request::read(scan, Operation::Calculate, "calculate"),
        Action::Extract { scan, ref tags } => {
            Request::read(scan, Operation::Extract, "extract").tags(&tags.recognition, tags.select)
        }
        Action::Verify {
            scan,
            ref tags,
            filename,
            sfv,
            expected,
            require_tag,
        } => {
            if sfv.is_some() && scan.paths.is_empty() && (scan.recursive || scan.video_only) {
                usage("--recursive (-r) and --video-only require a PATH");
            }
            if !(filename || require_tag || (sfv.is_none() && expected.is_none()))
                && (tags.select.is_some()
                    || tags.recognition.extended
                    || tags.recognition.pattern.is_some())
            {
                usage("tag options require filename verification");
            }
            let mut request = Request::read(scan, Operation::Verify, "verify")
                .tags(&tags.recognition, tags.select);
            request.job.filename = filename;
            request.job.manifest = sfv;
            request.job.expected = expected;
            request.job.require_tag = require_tag;
            request
        }
        Action::Append { edit, ref tags } => {
            Request::edit(edit, Operation::Append, "append").tags(tags, None)
        }
        Action::Remove { edit, ref tags } => {
            Request::edit(edit, Operation::Remove, "remove").tags(&tags.recognition, tags.select)
        }
        Action::Replace { edit, ref tags } => {
            Request::edit(edit, Operation::Replace, "replace").tags(&tags.recognition, tags.select)
        }
        Action::Reformat {
            edit,
            ref tags,
            format,
            lowercase,
        } => {
            let mut request = Request::edit(edit, Operation::Reformat, "reformat")
                .tags(&tags.recognition, tags.select);
            request.job.format = match format {
                Style::Brackets => Format::Brackets,
                Style::Parentheses => Format::Parentheses,
                Style::Braces => Format::Braces,
            };
            request.job.case = if lowercase { Case::Lower } else { Case::Upper };
            request
        }
        Action::Sfv {
            command: Manifest::Create { output, edit },
        } => Request::edit(edit, Operation::CreateSfv(output), "sfv_create"),
        Action::Sfv {
            command: Manifest::Verify { manifest, output },
        } => {
            let mut job = Job::new(Operation::Verify, vec![]);
            job.workers = usize::from(output.jobs);
            job.manifest = Some(manifest);
            Request {
                job,
                mode: RunMode::Read,
                json: output.json,
                operation: "sfv_verify",
            }
        }
        Action::Tui { paths } => return launch("rencrc-tui", paths),
        Action::Gui { paths } => return launch("rencrc-gui", paths),
    };
    if (request.job.select.is_some() || request.job.expected.is_some())
        && request.job.inputs.len() != 1
    {
        usage("--select and --expected each require exactly one PATH");
    }
    if request.job.manifest.is_none() && request.job.inputs.is_empty() {
        usage("at least one PATH is required");
    }
    run(request)
}

fn usage(message: &str) -> ! {
    Cli::command()
        .error(ErrorKind::InvalidValue, message)
        .exit()
}

fn launch(name: &str, paths: Vec<PathBuf>) -> io::Result<u8> {
    let path =
        std::env::current_exe()?.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let status = Command::new(&path).args(paths).status().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("cannot launch packaged companion {path:?}: {error}"),
        )
    })?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(1))
}

fn run(request: Request<'_>) -> io::Result<u8> {
    let Request {
        job,
        mode,
        json,
        operation,
    } = request;
    let cancel = Arc::new(AtomicBool::new(false));
    let signal = Arc::clone(&cancel);
    ctrlc::set_handler(move || signal.store(true, Ordering::SeqCst)).map_err(io::Error::other)?;
    let progress = |event: jobs::Event<'_>| {
        if event.phase == Phase::Read {
            // A closed diagnostics pipe must not abort file workers.
            let _ = writeln!(
                io::stderr().lock(),
                "read {:?}: {}",
                event.path,
                rencrc::size_progress(event.bytes, event.total)
            );
        }
    };
    let mut report = jobs::run(job, &cancel, progress);
    if matches!(mode, RunMode::Apply)
        && let Some(preview) = report.preview.take()
    {
        report = jobs::apply(preview, &cancel, progress);
    }
    let exit_code = if cancel.load(Ordering::SeqCst) {
        130
    } else {
        report.exit_code
    };
    for row in &report.results {
        if let Some(detail) = &row.error {
            // Keep the authoritative result on stdout even if stderr is closed.
            let _ = writeln!(io::stderr().lock(), "{:?}: {detail:?}", row.path);
        }
    }
    let result = ResultV1::new(operation, mode, report, exit_code);
    let mut stdout = io::stdout().lock();
    let output = if json {
        serde_json::to_writer(&mut stdout, &result)
            .map_err(io::Error::other)
            .and_then(|()| writeln!(stdout))
    } else {
        result.human(&mut stdout)
    }
    .and_then(|()| stdout.flush());
    match output {
        Ok(()) => Ok(exit_code),
        Err(error) if exit_code == 130 => {
            let _ = writeln!(io::stderr().lock(), "rencrc: {error}");
            Ok(130)
        }
        Err(error) => Err(error),
    }
}

#[derive(Serialize)]
struct ResultV1 {
    version: u8,
    operation: &'static str,
    mode: RunMode,
    results: Vec<Row>,
    summary: std::collections::BTreeMap<&'static str, usize>,
    exit_code: u8,
}

#[derive(Serialize)]
struct Row {
    #[serde(flatten)]
    input: NativePath,
    status: &'static str,
    candidates: Vec<Candidate>,
    calculated: Option<String>,
    comparisons: Vec<Comparison>,
    destination: Option<String>,
    destination_native: Option<NativeUnits>,
    warnings: Vec<NativePath>,
    error_code: Option<&'static str>,
}

#[derive(Serialize)]
struct Candidate {
    span: std::ops::Range<usize>,
    digits: std::ops::Range<usize>,
    value: String,
}

#[derive(Debug, Serialize)]
struct Comparison {
    source: &'static str,
    candidate: Option<usize>,
    expected: Option<String>,
    outcome: &'static str,
}

#[derive(Serialize)]
struct NativePath {
    path: String,
    path_native: Option<NativeUnits>,
}

#[derive(Serialize)]
struct NativeUnits {
    encoding: &'static str,
    #[cfg(unix)]
    units: Vec<u8>,
    #[cfg(windows)]
    units: Vec<u16>,
}

impl NativePath {
    fn new(path: &Path) -> Self {
        let path_native = path
            .to_str()
            .is_none()
            .then(|| NativeUnits::new(path.as_os_str()));
        Self {
            path: path.to_string_lossy().into_owned(),
            path_native,
        }
    }
}

impl NativeUnits {
    #[cfg(unix)]
    fn new(path: &OsStr) -> Self {
        use std::os::unix::ffi::OsStrExt;
        Self {
            encoding: "unix_bytes",
            units: path.as_bytes().to_vec(),
        }
    }

    #[cfg(windows)]
    fn new(path: &OsStr) -> Self {
        use std::os::windows::ffi::OsStrExt;
        Self {
            encoding: "windows_utf16",
            units: path.encode_wide().collect(),
        }
    }
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Calculated => "calculated",
        Status::Extracted => "extracted",
        Status::Matched => "matched",
        Status::Skipped => "skipped",
        Status::Planned => "planned",
        Status::Applied => "applied",
        Status::Mismatch => "mismatch",
        Status::Ambiguous => "ambiguous",
        Status::MissingTag => "missing_tag",
        Status::MissingReference => "missing_reference",
        Status::SourceConflict => "source_conflict",
        Status::DestinationConflict => "destination_conflict",
        Status::Stale => "stale",
        Status::Invalid => "invalid",
        Status::IoError => "io_error",
        Status::Cancelled => "cancelled",
    }
}

fn hex(crc: u32) -> String {
    format!("{crc:08X}")
}

impl From<FileResult> for Row {
    fn from(row: FileResult) -> Self {
        let status = status_name(row.status);
        let error_code = match row.status {
            Status::Calculated
            | Status::Extracted
            | Status::Matched
            | Status::Skipped
            | Status::Planned
            | Status::Applied => None,
            _ => Some(status),
        };
        let (destination, destination_native) = row.destination.map_or((None, None), |path| {
            let path = NativePath::new(&path);
            (Some(path.path), path.path_native)
        });
        Self {
            input: NativePath::new(&row.path),
            status,
            candidates: row
                .candidates
                .into_iter()
                .map(|tag| Candidate {
                    span: tag.span,
                    digits: tag.digits,
                    value: hex(tag.value),
                })
                .collect(),
            calculated: row.calculated.map(hex),
            comparisons: row
                .comparisons
                .into_iter()
                .map(|check| {
                    let (source, candidate) = match check.source {
                        Source::Filename(index) => ("filename", Some(index)),
                        Source::Literal => ("literal", None),
                        Source::Manifest => ("manifest", None),
                    };
                    let outcome = match check.outcome {
                        Outcome::Match => "match",
                        Outcome::Mismatch => "mismatch",
                        Outcome::Missing => "missing",
                    };
                    Comparison {
                        source,
                        candidate,
                        expected: check.expected.map(hex),
                        outcome,
                    }
                })
                .collect(),
            destination,
            destination_native,
            error_code,
            warnings: row
                .warnings
                .iter()
                .map(|path| NativePath::new(path))
                .collect(),
        }
    }
}

impl ResultV1 {
    fn new(operation: &'static str, mode: RunMode, report: Report, exit_code: u8) -> Self {
        Self {
            version: 1,
            operation,
            mode,
            exit_code,
            results: report.results.into_iter().map(Row::from).collect(),
            summary: report
                .summary
                .into_iter()
                .map(|(status, count)| (status_name(status), count))
                .collect(),
        }
    }

    fn human(&self, output: &mut impl Write) -> io::Result<()> {
        for row in &self.results {
            write!(output, "{:?}: {}", row.input.path, row.status)?;
            if let Some(crc) = &row.calculated {
                write!(output, " CRC32 {crc}")?;
            }
            if let Some(path) = &row.destination {
                write!(output, " -> {path:?}")?;
            }
            writeln!(output)?;
            for (i, tag) in row.candidates.iter().enumerate() {
                writeln!(
                    output,
                    "  tag {}: {} (bytes {:?})",
                    i + 1,
                    tag.value,
                    tag.span
                )?;
            }
            for check in &row.comparisons {
                writeln!(
                    output,
                    "  {} {:?}: {}",
                    check.source, check.expected, check.outcome
                )?;
            }
            for warning in &row.warnings {
                writeln!(output, "  companion: {:?}", warning.path)?;
            }
        }
        write!(output, "{} file(s)", self.results.len())?;
        for (status, count) in &self.summary {
            write!(output, ", {status}={count}")?;
        }
        writeln!(output, "; exit {}", self.exit_code)
    }
}
