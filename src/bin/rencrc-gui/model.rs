use rencrc::{
    jobs::{Job, Operation, Preview, Report, Status},
    sfv,
    tags::{Case, Format, Mode},
};
use rune::TextEdit;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    Calculate,
    Extract,
    Verify,
    Append,
    Remove,
    Replace,
    Reformat,
    Create,
    Check,
}

impl Action {
    pub const ALL: [Self; 9] = [
        Self::Calculate,
        Self::Extract,
        Self::Verify,
        Self::Append,
        Self::Remove,
        Self::Replace,
        Self::Reformat,
        Self::Create,
        Self::Check,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Calculate => "Calculate",
            Self::Extract => "Extract",
            Self::Verify => "Verify",
            Self::Append => "Append",
            Self::Remove => "Remove",
            Self::Replace => "Replace",
            Self::Reformat => "Reformat",
            Self::Create => "Create SFV",
            Self::Check => "Verify SFV",
        }
    }

    pub fn selectable(self) -> bool {
        matches!(
            self,
            Self::Extract | Self::Verify | Self::Remove | Self::Replace | Self::Reformat
        )
    }

    pub fn writes(self) -> bool {
        matches!(
            self,
            Self::Append | Self::Remove | Self::Replace | Self::Reformat | Self::Create
        )
    }
}

#[derive(Clone)]
pub struct Form {
    pub inputs: Vec<PathBuf>,
    pub action: Action,
    pub recursive: bool,
    pub videos: bool,
    pub workers: usize,
    pub extended: bool,
    pub pattern: TextEdit,
    pub candidate: TextEdit,
    pub format: Format,
    pub lower: bool,
    pub filename: bool,
    pub require: bool,
    pub literal: TextEdit,
    pub manifest: TextEdit,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            inputs: vec![],
            action: Action::Calculate,
            recursive: false,
            videos: false,
            workers: 1,
            extended: false,
            pattern: TextEdit::default(),
            candidate: TextEdit::default(),
            format: Format::Brackets,
            lower: false,
            filename: false,
            require: false,
            literal: TextEdit::default(),
            manifest: TextEdit::default(),
        }
    }
}

impl Form {
    pub fn job(&self) -> Result<Job<'_>, &'static str> {
        let manifest = (!self.manifest.text.is_empty()).then(|| PathBuf::from(&self.manifest.text));
        let op = match self.action {
            Action::Calculate => Operation::Calculate,
            Action::Extract => Operation::Extract,
            Action::Verify | Action::Check => Operation::Verify,
            Action::Append => Operation::Append,
            Action::Remove => Operation::Remove,
            Action::Replace => Operation::Replace,
            Action::Reformat => Operation::Reformat,
            Action::Create => {
                Operation::CreateSfv(manifest.clone().ok_or("Enter an SFV output path.")?)
            }
        };
        let mut job = Job::new(op, self.inputs.clone());
        job.workers = self.workers;
        job.filters.recursive = self.recursive;
        job.filters.videos_only = self.videos;
        if self.action.selectable() || self.action == Action::Append {
            job.recognition = if !self.pattern.text.is_empty() {
                Mode::Custom(&self.pattern.text)
            } else if self.extended {
                Mode::Extended
            } else {
                Mode::Strict
            };
        }
        if self.action.selectable() && !self.candidate.text.is_empty() {
            job.select = Some(
                self.candidate
                    .text
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("Choose a candidate number starting at 1.")?,
            );
        }
        if self.action == Action::Reformat {
            job.format = self.format;
            job.case = if self.lower { Case::Lower } else { Case::Upper };
        }
        if self.action == Action::Verify {
            job.filename = self.filename;
            job.require_tag = self.require;
            if !self.literal.text.is_empty() {
                job.expected = Some(
                    sfv::parse_crc(&self.literal.text)
                        .map_err(|_| "Expected CRC32 needs eight hex digits.")?,
                );
            }
            job.manifest = manifest;
        } else if self.action == Action::Check {
            job.manifest = Some(manifest.ok_or("Enter an SFV manifest path.")?);
        }
        if job.inputs.is_empty() && job.manifest.is_none() {
            return Err("Add files or a folder first.");
        }
        Ok(job)
    }
}

#[derive(Default)]
pub struct Review {
    form: Form,
    report: Option<Report>,
}

impl Review {
    pub fn form(&self) -> &Form {
        &self.form
    }

    // Rune also borrows a lens for caret moves. Invalidate on change, not focus.
    pub fn text_lens(&mut self, lens: fn(&mut Form) -> &mut TextEdit) -> &mut TextEdit {
        lens(&mut self.form)
    }

    pub fn edit(&mut self) -> &mut Form {
        self.report = None;
        &mut self.form
    }

    pub fn report(&self) -> Option<&Report> {
        self.report.as_ref()
    }

    pub fn finish(&mut self, mut report: Report) {
        if report.summary.contains_key(&Status::Ambiguous) {
            report.preview = None;
        }
        self.report = Some(report);
    }

    pub fn apply_count(&self) -> Option<usize> {
        let report = self.report()?;
        report.preview.as_ref()?;
        report.summary.get(&Status::Planned).copied()
    }

    pub fn take_preview(&mut self) -> Option<Preview> {
        self.report.as_mut()?.preview.take()
    }
}

pub fn display(path: &Path) -> String {
    match path.to_str() {
        Some(s) => s.escape_debug().to_string(),
        None => format!("{:?} (non-Unicode)", path.as_os_str()),
    }
}
