use crate::model::display;
use rencrc::{
    files::{Excluded, Selection},
    jobs::{FileResult, Report, Status},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    Excluded(Excluded),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Reading,
    Done(Status),
}

/// What a row and everything under it add up to. Excluded paths only count
/// as excluded.
#[derive(Clone, Debug, Default)]
pub struct Totals {
    pub files: usize,
    pub done: usize,
    pub size: u64,
    pub read: u64,
    pub excluded: usize,
    pub outcomes: BTreeMap<Status, usize>,
}

impl Totals {
    /// Share finished, by bytes when the job reads contents.
    pub fn fraction(&self, reads: bool) -> f32 {
        let (done, all) = if reads && self.size > 0 {
            (self.read as f64, self.size as f64)
        } else {
            (self.done as f64, self.files.max(1) as f64)
        };
        (done / all) as f32
    }
}

pub struct Node {
    pub path: PathBuf,
    pub kind: Kind,
    pub state: State,
    pub depth: usize,
    pub open: bool,
    /// Listing was stopped, or has not finished, somewhere under this input.
    pub partial: bool,
    pub error: Option<String>,
    pub row: Option<usize>,
    pub totals: Totals,
    parent: Option<usize>,
    end: usize,
    search: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    Status(Status),
    Excluded,
}

#[derive(Clone, Copy, Debug)]
pub struct Tick {
    pub bytes: u64,
    pub total: u64,
    pub status: Option<Status>,
}

/// Rows in display order: every folder is followed by its whole subtree.
#[derive(Default)]
pub struct Tree {
    nodes: Vec<Node>,
    /// Result index to node.
    rows: Vec<usize>,
    /// Inputs as given, with the path each resolved to.
    roots: Vec<(PathBuf, PathBuf)>,
    reading: Vec<usize>,
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

pub fn name(path: &Path) -> String {
    display(path.file_name().map_or(path, Path::new))
}

pub fn label(status: Status) -> &'static str {
    match status {
        Status::Calculated => "Calculated",
        Status::Extracted => "Extracted",
        Status::Matched => "Matched",
        Status::Applied => "Applied",
        Status::Planned => "Planned",
        Status::Skipped => "Skipped",
        Status::Cancelled => "Cancelled",
        Status::Ambiguous => "Ambiguous",
        Status::MissingTag => "Missing tag",
        Status::MissingReference => "Missing ref.",
        Status::SourceConflict => "CRC conflict",
        Status::DestinationConflict => "Name taken",
        Status::Stale => "Stale",
        Status::Invalid => "Invalid",
        Status::IoError => "I/O error",
        Status::Mismatch => "Mismatch",
    }
}

pub fn reason(excluded: Excluded) -> &'static str {
    match excluded {
        Excluded::NotVideo => "Not a video",
        Excluded::NotRecursive => "Recursive is off",
        Excluded::Link => "Link, not followed",
        Excluded::Special => "Special file",
    }
}

pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl Tree {
    /// Lay out what a listing or a job's plan found. `rows` are the job's
    /// results so far. Paths below `base` get the folders between them, for
    /// manifest entries that no folder listing covers.
    pub fn build(
        inputs: &[PathBuf],
        listing: &Selection,
        rows: &[FileResult],
        base: Option<&Path>,
    ) -> Self {
        let mut found = BTreeMap::new();
        for path in &listing.folders {
            found.insert(path.clone(), (Kind::Folder, 0));
        }
        for (path, &size) in listing.files.iter().zip(&listing.sizes) {
            found.insert(path.clone(), (Kind::File, size));
        }
        for (path, why) in &listing.excluded {
            let entry = (Kind::Excluded(*why), 0);
            found.entry(path.clone()).or_insert(entry);
        }
        let failed = listing.errors.iter().map(|(path, _)| path);
        for path in failed.chain(rows.iter().map(|row| &row.path)) {
            if !found.contains_key(path) {
                found.insert(path.clone(), (Kind::File, 0));
            }
        }
        let resolved: HashMap<_, _> = listing.roots.iter().map(|(i, p)| (*i, p)).collect();
        let mut roots = Vec::new();
        let mut partial = HashSet::new();
        for (i, input) in inputs.iter().enumerate() {
            let stopped = listing.unlisted.binary_search(&i).is_ok();
            let Some(path) = resolved
                .get(&i)
                .map(|path| (*path).clone())
                .or_else(|| stopped.then(|| absolute(input)))
            else {
                continue;
            };
            if stopped {
                found.entry(path.clone()).or_insert((Kind::Folder, 0));
                partial.insert(path.clone());
            }
            roots.push((input.clone(), path));
        }
        if let Some(base) = base {
            let between: Vec<_> = found
                .keys()
                .flat_map(|path| path.ancestors().skip(1))
                .filter(|path| path.starts_with(base))
                .map(Path::to_owned)
                .collect();
            for path in between {
                found.entry(path).or_insert((Kind::Folder, 0));
            }
        }

        let mut nodes: Vec<Node> = Vec::with_capacity(found.len());
        let mut tops = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        for (path, (kind, size)) in found {
            while let Some(&top) = stack.last() {
                if nodes[top].kind == Kind::Folder && path.starts_with(&nodes[top].path) {
                    break;
                }
                stack.pop();
            }
            let i = nodes.len();
            if stack.is_empty() {
                tops.push(i);
            }
            nodes.push(Node {
                state: State::Waiting,
                depth: stack.len(),
                open: stack.is_empty(),
                partial: partial.contains(&path),
                error: None,
                row: None,
                totals: Totals {
                    files: usize::from(kind == Kind::File),
                    excluded: usize::from(matches!(kind, Kind::Excluded(_))),
                    size,
                    ..Totals::default()
                },
                parent: stack.last().copied(),
                end: i + 1,
                search: name(&path).to_lowercase(),
                path,
                kind,
            });
            stack.push(i);
        }

        // Paths sort like the job checks them, except that inputs keep the
        // order they were added in.
        let mut order = HashMap::new();
        for (_, path) in &roots {
            let next = order.len();
            order.entry(path.as_path()).or_insert(next);
        }
        let mut groups: Vec<_> = tops
            .iter()
            .enumerate()
            .map(|(i, &start)| (start, tops.get(i + 1).copied().unwrap_or(nodes.len())))
            .collect();
        groups.sort_by_key(|&(start, _)| {
            order
                .get(nodes[start].path.as_path())
                .copied()
                .unwrap_or(usize::MAX)
        });
        drop(order);
        let mut old: Vec<_> = nodes.into_iter().map(Some).collect();
        let mut nodes: Vec<Node> = Vec::with_capacity(old.len());
        for (start, end) in groups {
            let shift = nodes.len();
            for mut node in old[start..end].iter_mut().filter_map(Option::take) {
                node.parent = node.parent.map(|p| p - start + shift);
                node.end = node.end - start + shift;
                nodes.push(node);
            }
        }
        for i in (0..nodes.len()).rev() {
            if let Some(p) = nodes[i].parent {
                nodes[p].end = nodes[p].end.max(nodes[i].end);
                let Totals {
                    files,
                    size,
                    excluded,
                    ..
                } = nodes[i].totals;
                let into = &mut nodes[p].totals;
                into.files += files;
                into.size += size;
                into.excluded += excluded;
            }
        }

        let (rows_at, failed_at) = {
            let at: HashMap<_, _> = nodes
                .iter()
                .enumerate()
                .map(|(i, node)| (node.path.as_path(), i))
                .collect();
            let rows: Vec<_> = rows.iter().map(|row| at[row.path.as_path()]).collect();
            let failed: Vec<_> = listing
                .errors
                .iter()
                .map(|(path, e)| (at[path.as_path()], e.to_string()))
                .collect();
            (rows, failed)
        };
        let mut tree = Self {
            nodes,
            rows: rows_at,
            roots,
            reading: Vec::new(),
        };
        for (i, error) in failed_at {
            tree.nodes[i].error = Some(error);
            tree.settle(i, Status::IoError);
        }
        for (row, result) in rows.iter().enumerate() {
            let i = tree.rows[row];
            tree.nodes[i].row = Some(row);
            tree.nodes[i].error = result.error.clone();
            if result.status == Status::IoError {
                tree.settle(i, Status::IoError);
            }
        }
        tree
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn totals(&self) -> Totals {
        let mut sum = Totals::default();
        let mut i = 0;
        while let Some(node) = self.nodes.get(i) {
            let t = &node.totals;
            sum.files += t.files;
            sum.done += t.done;
            sum.size += t.size;
            sum.read += t.read;
            sum.excluded += t.excluded;
            i = node.end;
        }
        sum
    }

    /// Rows for inputs that are still being listed.
    pub fn await_inputs(&mut self, inputs: &[PathBuf]) {
        let missing: Vec<_> = inputs
            .iter()
            .filter(|input| {
                let path = absolute(input);
                !self.nodes.iter().any(|node| {
                    node.depth == 0
                        && (node.path == path
                            || (node.kind == Kind::Folder && path.starts_with(&node.path)))
                })
            })
            .cloned()
            .collect();
        let waiting = Selection {
            unlisted: (0..missing.len()).collect(),
            ..Selection::default()
        };
        let extra = Self::build(&missing, &waiting, &[], None);
        let shift = self.nodes.len();
        self.nodes.extend(extra.nodes.into_iter().map(|mut node| {
            node.parent = node.parent.map(|p| p + shift);
            node.end += shift;
            node
        }));
        self.roots.extend(extra.roots);
    }

    /// Folders stay open or closed when a new listing replaces an old one.
    pub fn keep_open(&mut self, old: &Self) {
        let was: HashMap<_, _> = old
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::Folder)
            .map(|n| (n.path.as_path(), n.open))
            .collect();
        for node in &mut self.nodes {
            if let Some(&open) = was.get(node.path.as_path()) {
                node.open = open;
            }
        }
    }

    /// Forget results after an edit; what was listed stays.
    pub fn reset(&mut self) {
        self.rows.clear();
        self.reading.clear();
        for node in &mut self.nodes {
            node.state = State::Waiting;
            node.row = None;
            node.error = None;
            node.totals.done = 0;
            node.totals.read = 0;
            node.totals.outcomes.clear();
        }
    }

    /// The inputs that removing this row takes away. Empty for rows inside
    /// an added folder.
    pub fn inputs_at(&self, i: usize) -> Vec<PathBuf> {
        let Some(node) = self.nodes.get(i).filter(|node| node.depth == 0) else {
            return Vec::new();
        };
        self.roots
            .iter()
            .filter(|(_, path)| *path == node.path)
            .map(|(input, _)| input.clone())
            .collect()
    }

    pub fn remove(&mut self, i: usize) {
        let end = self.nodes[i].end;
        let gone = self.nodes.drain(i..end).next();
        self.roots
            .retain(|(_, path)| gone.as_ref().is_none_or(|node| *path != node.path));
        for node in &mut self.nodes[i..] {
            node.parent = node.parent.map(|p| p - (end - i));
            node.end -= end - i;
        }
        self.rows.clear();
        self.reading.clear();
    }

    fn climb(&mut self, i: usize, mut change: impl FnMut(&mut Totals)) {
        let mut at = Some(i);
        while let Some(i) = at {
            change(&mut self.nodes[i].totals);
            at = self.nodes[i].parent;
        }
    }

    fn settle(&mut self, i: usize, status: Status) {
        self.reading.retain(|&r| r != i);
        let node = &mut self.nodes[i];
        let before = std::mem::replace(&mut node.state, State::Done(status));
        if before == State::Done(status) {
            return;
        }
        let finished = |status| status != Status::Cancelled;
        let had = matches!(before, State::Done(s) if finished(s));
        // A folder's own error is an outcome, not one more file.
        let credit = !had && finished(status) && node.kind == Kind::File;
        let rest = node.totals.size - node.totals.read;
        self.climb(i, |t| {
            if let State::Done(old) = before
                && let Some(n) = t.outcomes.get_mut(&old)
            {
                *n -= 1;
                if *n == 0 {
                    t.outcomes.remove(&old);
                }
            }
            *t.outcomes.entry(status).or_default() += 1;
            if credit {
                t.done += 1;
                t.read += rest;
            }
        });
    }

    /// Apply one event and return the bytes actually read since the last.
    pub fn tick(&mut self, row: usize, tick: Tick) -> u64 {
        let Some(&i) = self.rows.get(row) else {
            return 0;
        };
        let Totals {
            size: old_size,
            read: old_read,
            ..
        } = self.nodes[i].totals;
        // The size is unknown until the file is open, and can have changed.
        let size = if tick.total > 0 { tick.total } else { old_size };
        let read = tick.bytes.max(old_read).min(size);
        self.climb(i, |t| {
            t.size = t.size - old_size + size;
            t.read = t.read - old_read + read;
        });
        match tick.status {
            Some(status) => self.settle(i, status),
            None if self.nodes[i].state == State::Waiting => {
                self.nodes[i].state = State::Reading;
                self.reading.push(i);
            }
            None => {}
        }
        read.saturating_sub(old_read)
    }

    /// Match the final report, which also covers events that were dropped. A
    /// job that never got as far as a plan shows its report on its own.
    pub fn sync(&mut self, inputs: &[PathBuf], report: &Report) {
        if report.results.is_empty() {
            return;
        }
        let same = self.rows.len() == report.results.len()
            && self
                .rows
                .iter()
                .zip(&report.results)
                .all(|(&i, result)| self.nodes[i].path == result.path);
        if !same {
            let listing = Selection {
                roots: inputs.iter().map(|p| absolute(p)).enumerate().collect(),
                ..Selection::default()
            };
            let old = std::mem::replace(self, Self::build(inputs, &listing, &report.results, None));
            self.keep_open(&old);
        }
        for (row, result) in report.results.iter().enumerate() {
            self.settle(self.rows[row], result.status);
        }
    }

    /// The file being read inside a folder.
    pub fn current(&self, i: usize) -> Option<&Node> {
        let inside = i + 1..self.nodes[i].end;
        let at = self.reading.iter().filter(|r| inside.contains(r)).min()?;
        Some(&self.nodes[*at])
    }

    pub fn toggle(&mut self, i: usize) {
        if self.nodes[i].kind == Kind::Folder {
            self.nodes[i].open = !self.nodes[i].open;
        }
    }

    pub fn parent(&self, i: usize) -> Option<usize> {
        self.nodes[i].parent
    }

    /// Rows inside open folders, or with a filter every match and the folders
    /// above it. A folder whose name matches keeps its contents.
    pub fn visible(&self, query: &str, only: Option<Only>) -> Vec<usize> {
        let mut shown = Vec::new();
        if query.is_empty() && only.is_none() {
            let mut i = 0;
            while let Some(node) = self.nodes.get(i) {
                shown.push(i);
                i = if node.kind == Kind::Folder && !node.open {
                    node.end
                } else {
                    i + 1
                };
            }
            return shown;
        }
        let mut keep = vec![false; self.nodes.len()];
        let mut inside = 0;
        for (i, node) in self.nodes.iter().enumerate() {
            let folder = node.kind == Kind::Folder;
            let named = query.is_empty()
                || i < inside
                || node.search.contains(query)
                || match (node.state, node.kind) {
                    (_, Kind::Excluded(why)) => reason(why).to_lowercase().contains(query),
                    (State::Done(status), _) => label(status).to_lowercase().contains(query),
                    _ => false,
                };
            if folder && !query.is_empty() && node.search.contains(query) {
                inside = inside.max(node.end);
            }
            let wanted = match only {
                None => true,
                Some(Only::Status(status)) => node.state == State::Done(status),
                Some(Only::Excluded) => matches!(node.kind, Kind::Excluded(_)),
            };
            let mut at = (named && wanted).then_some(i);
            while let Some(i) = at.filter(|&i| !keep[i]) {
                keep[i] = true;
                at = self.nodes[i].parent;
            }
        }
        shown.extend((0..keep.len()).filter(|&i| keep[i]));
        shown
    }
}

#[derive(Default)]
pub struct Meter {
    samples: VecDeque<(Instant, u64)>,
    moved: u64,
}

impl Meter {
    pub fn add(&mut self, now: Instant, bytes: u64) {
        self.moved += bytes;
        self.samples.push_back((now, self.moved));
        while self
            .samples
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > Duration::from_secs(4))
        {
            self.samples.pop_front();
        }
    }

    fn speed(&self) -> Option<f64> {
        let ((first, from), (last, to)) = (self.samples.front()?, self.samples.back()?);
        let seconds = last.duration_since(*first).as_secs_f64();
        (seconds >= 0.5 && to > from).then(|| (to - from) as f64 / seconds)
    }

    /// The whole job: "3.4 / 12.0 GB · 640.0 MB/s · 14 s left".
    pub fn summary(&self, totals: &Totals, reads: bool) -> String {
        if !reads || totals.size == 0 {
            return format!("{} / {} files", count(totals.done), count(totals.files));
        }
        let mut line = rencrc::size_progress(totals.read, totals.size);
        if let Some(speed) = self.speed() {
            let left = ((totals.size - totals.read) as f64 / speed).ceil() as u64;
            let left = match left {
                0..60 => format!("{left} s"),
                60..3600 => format!("{} min {} s", left / 60, left % 60),
                _ => format!("{} h {} min", left / 3600, left / 60 % 60),
            };
            line += &format!(" · {}/s · {left} left", rencrc::size(speed as u64));
        }
        line
    }
}
