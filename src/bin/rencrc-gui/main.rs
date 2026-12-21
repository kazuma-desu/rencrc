mod controls;
mod model;
mod results;
mod ui;

use model::{Form, Review, display};
use rencrc::jobs::{self, Preview, Report};
use rune::{App, AppSpec, ColorScheme, TextEdit, Tx};
use rune_kit::{Kit, TableState};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

struct Page {
    review: Review,
    cancel: Option<Arc<AtomicBool>>,
    message: String,
    table: TableState,
    shown: Vec<usize>,
    filter: TextEdit,
}

impl Page {
    fn new(inputs: Vec<PathBuf>) -> Self {
        let mut review = Review::default();
        review.edit().inputs = inputs;
        Self {
            review,
            cancel: None,
            message: String::new(),
            table: TableState::new().key("results"),
            shown: vec![],
            filter: TextEdit::default(),
        }
    }

    fn edit(&mut self) -> &mut Form {
        self.message.clear();
        self.shown.clear();
        self.table.reset_selection();
        self.review.edit()
    }

    // A candidate number belongs to one input and one recognition rule.
    fn edit_candidates(&mut self) -> &mut Form {
        let form = self.edit();
        form.candidate = TextEdit::default();
        form
    }

    fn add(&mut self, paths: &[PathBuf]) {
        if self.cancel.is_none() && !paths.is_empty() {
            self.edit_candidates().inputs.extend_from_slice(paths);
        }
    }

    fn cancel(&mut self) {
        if let Some(flag) = &self.cancel {
            flag.store(true, Ordering::SeqCst);
            self.message = "Cancelling…".into();
        } else if self.review.take_preview().is_some() {
            self.edit();
            self.message = "Preview cancelled. No changes made.".into();
        }
    }
}

struct State {
    pages: Vec<Page>,
    current: usize,
    sender: mpsc::Sender<Request>,
    dark: bool,
    kits: [Kit; 2],
}

struct Request {
    index: usize,
    cancel: Arc<AtomicBool>,
    work: Work,
}

enum Work {
    Run(Box<Form>),
    Apply(Preview),
}

impl State {
    fn page(&self) -> &Page {
        &self.pages[self.current]
    }
    fn page_mut(&mut self) -> &mut Page {
        &mut self.pages[self.current]
    }
    fn kit(&self) -> &Kit {
        &self.kits[usize::from(self.dark)]
    }

    fn submit(&mut self, apply: bool) {
        let index = self.current;
        let page = self.page_mut();
        if page.cancel.is_some() {
            return;
        }
        let work = if apply {
            let Some(token) = page.review.take_preview() else {
                return;
            };
            Work::Apply(token)
        } else {
            Work::Run(Box::new(page.edit().clone()))
        };
        let cancel = Arc::new(AtomicBool::new(false));
        page.cancel = Some(cancel.clone());
        page.message = "Queued".into();
        if self
            .sender
            .send(Request {
                index,
                cancel,
                work,
            })
            .is_err()
        {
            let page = self.page_mut();
            page.cancel = None;
            page.message = "Job worker stopped. Restart rencrc.".into();
        }
    }

    fn finish(&mut self, index: usize, result: Result<Report, &'static str>, tx: &mut Tx) {
        let page = &mut self.pages[index];
        let cancelled = page
            .cancel
            .take()
            .is_some_and(|flag| flag.load(Ordering::SeqCst));
        match result {
            Err(reason) => page.message = reason.into(),
            Ok(mut report) => {
                if cancelled {
                    report.preview = None;
                }
                page.message = if cancelled || report.exit_code == 130 {
                    "Cancelled · completed changes kept".into()
                } else if report.results.is_empty() {
                    "No files selected".into()
                } else if report.preview.is_some()
                    && !report.summary.contains_key(&jobs::Status::Ambiguous)
                {
                    "Preview · no changes yet".into()
                } else if report.exit_code != 0 {
                    "Review required".into()
                } else {
                    "Complete".into()
                };
                page.review.finish(report);
                page.filter_rows();
                if index == self.current && !page.shown.is_empty() {
                    tx.focus("results", true);
                }
            }
        }
    }
}

fn main() -> Result<(), String> {
    let paths = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let (sender, receiver) = mpsc::channel::<Request>();
    let spec = AppSpec {
        min_size: Some((800., 600.)),
        on_key: Some(ui::key),
        ..AppSpec::without_init("rencrc", (1280., 800.), ui::view)
    };
    let app = App::new_with(spec, move || State {
        pages: vec![Page::new(paths)],
        current: 0,
        sender,
        kits: [ui::kit(false), ui::kit(true)],
        dark: false,
    })
    .args(Vec::<String>::new())
    .color_scheme(ColorScheme::Light)
    .on_quit(|s, _| {
        for page in &mut s.pages {
            page.cancel();
        }
    });
    let handle = app.handle();
    let worker = thread::Builder::new()
        .name("rencrc jobs".into())
        .spawn(move || {
            while let Ok(Request {
                index,
                cancel,
                work,
            }) = receiver.recv()
            {
                let mut last = None;
                let progress = |event: jobs::Event<'_>| {
                    if last.is_some_and(|t: Instant| t.elapsed() < Duration::from_millis(80)) {
                        return;
                    }
                    last = Some(Instant::now());
                    let name = display(
                        event
                            .path
                            .file_name()
                            .map_or(event.path, std::path::Path::new),
                    );
                    let line = format!(
                        "{:?} #{} · {} / {} bytes · {}",
                        event.phase,
                        event.index + 1,
                        event.bytes,
                        event.total,
                        name
                    );
                    handle.update(move |s: &mut State, _| s.pages[index].message = line);
                };
                let result = if cancel.load(Ordering::SeqCst) {
                    Err("Cancelled before starting")
                } else {
                    match work {
                        Work::Run(form) => form.job().map(|job| jobs::run(job, &cancel, progress)),
                        Work::Apply(token) => Ok(jobs::apply(token, &cancel, progress)),
                    }
                };
                handle.update(move |s: &mut State, tx| s.finish(index, result, tx));
            }
        })
        .map_err(|e| e.to_string())?;
    let result = app.try_run();
    worker.join().map_err(|_| "Job worker panicked")?;
    result
}
