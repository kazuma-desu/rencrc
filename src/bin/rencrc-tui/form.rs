use rencrc::{
    jobs::{Job, Operation as Op},
    sfv,
    tags::{Case, Format, Mode},
};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Operation,
    Paths,
    Recognition,
    Pattern,
    Selection,
    Filename,
    Require,
    Expected,
    Manifest,
    Output,
    Style,
    Lowercase,
    Recursive,
    Video,
    Workers,
}
use Field::*;

const OPS: [&str; 9] = [
    "Calculate",
    "Extract",
    "Verify",
    "Append",
    "Remove",
    "Replace",
    "Reformat",
    "SFV create",
    "SFV verify",
];

#[derive(Clone)]
pub struct Form {
    pub paths: Vec<PathBuf>,
    pub path: usize,
    op: usize,
    recognition: usize,
    style: usize,
    workers: usize,
    recursive: bool,
    video: bool,
    filename: bool,
    require: bool,
    lower: bool,
    pub pattern: String,
    pub selection: String,
    pub expected: String,
    pub manifest: String,
    pub output: String,
}

impl Form {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        Self {
            paths,
            path: 0,
            op: 0,
            recognition: 0,
            style: 0,
            workers: 1,
            recursive: false,
            video: false,
            filename: false,
            require: false,
            lower: false,
            pattern: String::new(),
            selection: String::new(),
            expected: String::new(),
            manifest: String::new(),
            output: String::new(),
        }
    }

    pub fn name(&self) -> &'static str {
        OPS[self.op]
    }

    pub fn fields(&self) -> Vec<Field> {
        let mut fields = vec![Operation, Paths];
        if matches!(self.op, 1..=6) {
            fields.push(Recognition);
            if self.recognition == 2 {
                fields.push(Pattern);
            }
            if self.op != 3 {
                fields.push(Selection);
            }
        }
        match self.op {
            2 => fields.extend([Filename, Require, Expected, Manifest]),
            6 => fields.extend([Style, Lowercase]),
            7 => fields.push(Output),
            8 => fields.push(Manifest),
            _ => {}
        }
        fields.extend([Recursive, Video, Workers]);
        fields
    }

    pub fn text(&mut self, field: Field) -> Option<&mut String> {
        match field {
            Pattern => Some(&mut self.pattern),
            Selection => Some(&mut self.selection),
            Expected => Some(&mut self.expected),
            Manifest => Some(&mut self.manifest),
            Output => Some(&mut self.output),
            _ => None,
        }
    }

    pub fn step(&mut self, field: Field, forward: bool) {
        let cycle = |n: usize, len: usize| {
            if forward {
                (n + 1) % len
            } else {
                (n + len - 1) % len
            }
        };
        match field {
            Operation => self.op = cycle(self.op, OPS.len()),
            Paths if !self.paths.is_empty() => self.path = cycle(self.path, self.paths.len()),
            Recognition => self.recognition = cycle(self.recognition, 3),
            Style => self.style = cycle(self.style, 3),
            Workers => self.workers = 1 + cycle(self.workers - 1, 16),
            Filename => self.filename = !self.filename,
            Require => self.require = !self.require,
            Lowercase => self.lower = !self.lower,
            Recursive => self.recursive = !self.recursive,
            Video => self.video = !self.video,
            _ => {}
        }
    }

    pub fn display(&self, field: Field) -> (&'static str, String) {
        let check = |b| {
            if b {
                "[x]".to_owned()
            } else {
                "[ ]".to_owned()
            }
        };
        match field {
            Operation => (
                "Operation",
                format!("< {} >  {}/9", self.name(), self.op + 1),
            ),
            Paths => (
                "Paths",
                self.paths.get(self.path).map_or_else(
                    || "n to add".into(),
                    |p| format!("{}/{} {}", self.path + 1, self.paths.len(), p.display()),
                ),
            ),
            Recognition => (
                "Tags",
                ["Strict", "Extended", "Custom"][self.recognition].into(),
            ),
            Pattern => ("Regex", self.pattern.clone()),
            Selection => ("Candidate #", self.selection.clone()),
            Filename => ("Filename", check(self.filename)),
            Require => ("Require tag", check(self.require)),
            Expected => ("Expected hex", self.expected.clone()),
            Manifest => ("SFV input", self.manifest.clone()),
            Output => ("SFV output", self.output.clone()),
            Style => (
                "Style",
                ["[brackets]", "(parentheses)", "{braces}"][self.style].into(),
            ),
            Lowercase => ("Lowercase", check(self.lower)),
            Recursive => ("Recursive", check(self.recursive)),
            Video => ("Video only", check(self.video)),
            Workers => ("Workers", self.workers.to_string()),
        }
    }

    pub fn job(&self) -> Result<Job<'_>, &'static str> {
        let op = match self.op {
            0 => Op::Calculate,
            1 => Op::Extract,
            2 => Op::Verify,
            3 => Op::Append,
            4 => Op::Remove,
            5 => Op::Replace,
            6 => Op::Reformat,
            7 if self.output.is_empty() => return Err("Set SFV output"),
            7 => Op::CreateSfv(self.output.clone().into()),
            8 if self.manifest.is_empty() => return Err("Set SFV input"),
            8 => Op::Verify,
            _ => return Err("Unknown operation"),
        };
        let mut job = Job::new(op, self.paths.clone());
        job.filters.recursive = self.recursive;
        job.filters.videos_only = self.video;
        job.workers = self.workers;
        for field in self.fields() {
            match field {
                Recognition => {
                    job.recognition = match self.recognition {
                        0 => Mode::Strict,
                        1 => Mode::Extended,
                        _ if self.pattern.is_empty() => {
                            return Err("Set custom regex with one CRC capture");
                        }
                        _ => Mode::Custom(&self.pattern),
                    }
                }
                Selection if !self.selection.is_empty() => {
                    job.select = Some(
                        self.selection
                            .parse()
                            .ok()
                            .filter(|n| *n > 0)
                            .ok_or("Candidate must be 1 or greater")?,
                    );
                }
                Expected if !self.expected.is_empty() => {
                    job.expected = Some(
                        sfv::parse_crc(&self.expected)
                            .map_err(|_| "Expected CRC needs eight hex digits")?,
                    );
                }
                Manifest if !self.manifest.is_empty() => {
                    job.manifest = Some(self.manifest.clone().into())
                }
                Filename => job.filename = self.filename,
                Require => job.require_tag = self.require,
                Style => {
                    job.format = [Format::Brackets, Format::Parentheses, Format::Braces][self.style]
                }
                Lowercase if self.lower => job.case = Case::Lower,
                _ => {}
            }
        }
        if job.inputs.is_empty() && job.manifest.is_none() {
            return Err("Add a path with n");
        }
        if (job.expected.is_some() || job.select.is_some()) && job.inputs.len() != 1 {
            return Err("Literal or candidate needs one input");
        }
        if job.operation == Op::Verify
            && !job.filename
            && !job.require_tag
            && (job.manifest.is_some() || job.expected.is_some())
            && job.select.is_some()
        {
            return Err("Enable Filename to select a candidate");
        }
        Ok(job)
    }
}
