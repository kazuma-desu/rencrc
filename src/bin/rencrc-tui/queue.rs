use crate::form::{Field, Form};
use rencrc::jobs::{self, Preview, Report};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
};

pub struct Entry {
    pub form: Form,
    pub state: &'static str,
    pub report: Option<Report>,
    pub filter: String,
    pub visible: Vec<usize>,
    pub row: usize,
    pub scroll: u16,
}

impl Entry {
    pub fn new(form: Form) -> Self {
        Self {
            form,
            state: "Draft",
            report: None,
            filter: String::new(),
            visible: vec![],
            row: 0,
            scroll: 0,
        }
    }
    pub fn edited(&mut self, field: Field) {
        // Candidate numbers belong to the original inputs and matching rules.
        if matches!(field, Field::Paths | Field::Recognition | Field::Pattern) {
            self.form.selection.clear();
        }
        self.reset();
    }
    fn reset(&mut self) {
        self.report = None;
        self.state = "Draft";
        self.filter.clear();
        self.refilter();
    }
    pub fn refilter(&mut self) {
        self.scroll = 0;
        self.row = 0;
        self.visible.clear();
        let filter = self.filter.to_lowercase();
        if let Some(report) = &self.report {
            for (i, r) in report.results.iter().enumerate() {
                if filter.is_empty()
                    || format!(
                        "{} {:?} {}",
                        r.path.display(),
                        r.status,
                        r.destination
                            .as_deref()
                            .map_or_else(String::new, |p| p.display().to_string())
                    )
                    .to_lowercase()
                    .contains(&filter)
                {
                    self.visible.push(i);
                }
            }
        }
    }
}

struct Running {
    index: usize,
    cancel: Arc<AtomicBool>,
    events: Receiver<String>,
    handle: JoinHandle<Result<Report, &'static str>>,
}

#[derive(Default)]
pub struct Queue {
    pub entries: Vec<Entry>,
    pending: VecDeque<(usize, Option<Preview>)>,
    running: Option<Running>,
    pub progress: String,
}

impl Queue {
    pub fn locked(&self, i: usize) -> bool {
        self.running.as_ref().is_some_and(|r| r.index == i)
            || self.pending.iter().any(|(index, _)| *index == i)
    }
    pub fn busy(&self) -> bool {
        self.running.is_some() || !self.pending.is_empty()
    }

    pub fn submit(&mut self, i: usize, preview: Option<Preview>) {
        let entry = &mut self.entries[i];
        entry.reset();
        entry.state = if preview.is_some() {
            "Queued apply"
        } else {
            "Queued"
        };
        self.pending.push_back((i, preview));
        if self.running.is_none() {
            self.tick();
        }
    }

    pub fn cancel(&mut self, i: usize) {
        let entry = &mut self.entries[i];
        if let Some(r) = self.running.as_ref().filter(|r| r.index == i) {
            r.cancel.store(true, Ordering::SeqCst);
            entry.state = "Stopping";
        } else {
            self.pending.retain(|(index, _)| *index != i);
            entry.reset();
            entry.state = "Cancelled";
        }
    }

    pub fn tick(&mut self) {
        if let Some(r) = &self.running {
            if let Ok(event) = r.events.try_recv() {
                self.progress = event;
            }
            if !r.handle.is_finished() {
                return;
            }
        }
        if let Some(r) = self.running.take() {
            self.progress.clear();
            let entry = &mut self.entries[r.index];
            match r.handle.join() {
                Ok(Ok(mut report)) => {
                    if r.cancel.load(Ordering::SeqCst) {
                        report.preview = None;
                    }
                    entry.state = if report.exit_code == 130 || r.cancel.load(Ordering::SeqCst) {
                        "Cancelled"
                    } else if report.preview.is_some() {
                        "Preview"
                    } else {
                        "Done"
                    };
                    entry.report = Some(report);
                    entry.refilter();
                }
                Ok(Err(message)) => entry.state = message,
                Err(_) => entry.state = "Worker failed",
            }
        }
        if let Some((index, preview)) = self.pending.pop_front() {
            let entry = &mut self.entries[index];
            entry.state = if preview.is_some() {
                "Applying"
            } else {
                "Running"
            };
            let form = entry.form.clone();
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            let (tx, events) = mpsc::sync_channel(1);
            let handle = thread::spawn(move || {
                let emit = |e: jobs::Event<'_>| {
                    let _ = tx.try_send(format!(
                        "#{} {:?} {}  {}/{} B  {}",
                        index + 1,
                        e.phase,
                        e.index + 1,
                        e.bytes,
                        e.total,
                        e.path.display()
                    ));
                };
                Ok(match preview {
                    Some(token) => jobs::apply(token, &flag, emit),
                    None => jobs::run(form.job()?, &flag, emit),
                })
            });
            self.running = Some(Running {
                index,
                cancel,
                events,
                handle,
            });
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        if let Some(r) = self.running.take() {
            r.cancel.store(true, Ordering::SeqCst);
            let _ = r.handle.join();
        }
    }
}
