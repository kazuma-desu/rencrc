mod controls;
mod model;
mod results;
mod ui;

use gpui::{
    App, AppContext, Context, ExternalPaths, FocusHandle, KeyBinding, PathPromptOptions,
    ScrollStrategy, UniformListScrollHandle, Window, WindowBounds, WindowDecorations,
    WindowOptions, px, size,
};
use gpui_component::{Root, Theme, TitleBar};
use model::{Form, Review, display};
use rencrc::jobs::{self, Preview, Report, Status};
use std::{
    path::{Path, PathBuf},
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
    fields: controls::Fields,
    cancel: Option<Arc<AtomicBool>>,
    message: String,
    shown: Vec<usize>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    search: Vec<String>,
    query: String,
    outcome: Option<Status>,
}

impl Page {
    fn new(
        paths: Vec<PathBuf>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<State>,
    ) -> Self {
        let mut page = Self {
            review: Review::default(),
            fields: controls::Fields::new(index, window, cx),
            cancel: None,
            message: String::new(),
            shown: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            search: Vec::new(),
            query: String::new(),
            outcome: None,
        };
        page.review.edit().inputs = paths;
        page.refresh();
        page
    }

    fn edit(&mut self) -> &mut Form {
        self.message.clear();
        if self.review.report().is_some() {
            self.review.edit();
            self.refresh();
        }
        self.review.edit()
    }

    fn refresh(&mut self) {
        let name = |path: &Path| display(path.file_name().map_or(path, Path::new)).to_lowercase();
        self.search = match self.review.report() {
            Some(report) => report
                .results
                .iter()
                .map(|row| {
                    let mut text = name(&row.path);
                    text.push(' ');
                    text.push_str(&results::label(row.status).to_lowercase());
                    text
                })
                .collect(),
            None => self.review.form().inputs.iter().map(|p| name(p)).collect(),
        };
        self.outcome = None;
        self.filter_rows();
    }

    fn filter_rows(&mut self) {
        self.shown.clear();
        let report = self.review.report();
        self.shown.extend((0..self.search.len()).filter(|&i| {
            self.outcome
                .is_none_or(|status| report.is_some_and(|r| r.results[i].status == status))
                && (self.query.is_empty() || self.search[i].contains(&self.query))
        }));
        let pos = self
            .selected
            .and_then(|i| self.shown.binary_search(&i).ok())
            .unwrap_or(0);
        self.selected = self.shown.get(pos).copied();
        if self.selected.is_some() {
            self.scroll.scroll_to_item(pos, ScrollStrategy::Center);
        }
    }

    fn reset_candidate(&mut self, window: &mut Window, cx: &mut App) {
        self.edit().candidate.clear();
        self.fields
            .candidate
            .update(cx, |field, cx| field.set_value("", window, cx));
    }

    fn stop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::SeqCst);
            self.message = "Cancelling…".into();
        } else if self.review.take_preview().is_some() {
            self.edit();
            self.message = "Preview cancelled. No changes made.".into();
        }
    }
}

enum Work {
    Run(Box<Form>),
    Apply(Preview),
}

struct Request {
    index: usize,
    cancel: Arc<AtomicBool>,
    work: Work,
}

enum Update {
    Progress(usize, String),
    Finished(usize, Result<Report, &'static str>),
}

fn worker(requests: mpsc::Receiver<Request>, updates: async_channel::Sender<Update>) {
    for Request {
        index,
        cancel,
        work,
    } in requests
    {
        let mut last = None;
        let progress = |event: jobs::Event<'_>| {
            if last.is_some_and(|t: Instant| t.elapsed() < Duration::from_millis(80)) {
                return;
            }
            last = Some(Instant::now());
            let name = display(event.path.file_name().map_or(event.path, Path::new));
            let line = format!(
                "{:?} #{} · {} / {} bytes · {name}",
                event.phase,
                event.index + 1,
                event.bytes,
                event.total
            );
            if updates.try_send(Update::Progress(index, line)).is_err() && updates.is_closed() {
                cancel.store(true, Ordering::SeqCst);
            }
        };
        let result = if cancel.load(Ordering::SeqCst) {
            Err("Cancelled before starting")
        } else {
            match work {
                Work::Run(form) => form.job().map(|job| jobs::run(job, &cancel, progress)),
                Work::Apply(token) => Ok(jobs::apply(token, &cancel, progress)),
            }
        };
        if updates
            .send_blocking(Update::Finished(index, result))
            .is_err()
        {
            break;
        }
    }
}

struct State {
    pages: Vec<Page>,
    current: usize,
    focus: FocusHandle,
    inspector_open: bool,
    options_open: bool,
    sender: Option<mpsc::Sender<Request>>,
    worker: Option<thread::JoinHandle<()>>,
    updates: async_channel::Receiver<Update>,
}

impl Drop for State {
    fn drop(&mut self) {
        for page in &self.pages {
            if let Some(cancel) = &page.cancel {
                cancel.store(true, Ordering::SeqCst);
            }
        }
        self.updates.close();
        self.sender.take();
        if self
            .worker
            .take()
            .is_some_and(|handle| handle.join().is_err())
        {
            eprintln!("rencrc: job worker panicked");
        }
    }
}

impl State {
    fn new(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let (sender, requests) = mpsc::channel();
        let (tx, updates) = async_channel::bounded(32);
        let mut first = Page::new(paths, 0, window, cx);
        let worker = match thread::Builder::new()
            .name("rencrc jobs".into())
            .spawn(move || worker(requests, tx))
        {
            Ok(handle) => Some(handle),
            Err(err) => {
                first.message = format!("Cannot start job worker: {err}");
                None
            }
        };
        let events = updates.clone();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(update) = events.recv().await {
                if this
                    .update_in(cx, |state, window, cx| {
                        match update {
                            Update::Progress(i, line) => state.pages[i].message = line,
                            Update::Finished(i, result) => state.finish(i, result, window, cx),
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            pages: vec![first],
            current: 0,
            focus,
            inspector_open: true,
            options_open: false,
            sender: Some(sender),
            worker,
            updates,
        }
    }

    fn page(&self) -> &Page {
        &self.pages[self.current]
    }
    fn page_mut(&mut self) -> &mut Page {
        &mut self.pages[self.current]
    }

    fn add(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_mut();
        if paths.is_empty() || page.cancel.is_some() {
            return;
        }
        page.reset_candidate(window, cx);
        page.edit().inputs.extend(paths);
        page.refresh();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_mut();
        if page.cancel.is_some() {
            return;
        }
        page.reset_candidate(window, cx);
        page.edit().inputs.clear();
        page.query.clear();
        page.fields
            .filter
            .update(cx, |field, cx| field.set_value("", window, cx));
        page.refresh();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn picker(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.page().cancel.is_some() {
            return;
        }
        let index = self.current;
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            this.update_in(cx, |s, window, cx| {
                if s.current != index {
                    return;
                }
                match answer {
                    Ok(Ok(Some(paths))) => s.add(paths, window, cx),
                    Ok(Ok(None)) => {}
                    Ok(Err(err)) => s.page_mut().message = format!("Cannot open picker: {err}"),
                    Err(_) => s.page_mut().message = "File picker closed unexpectedly".into(),
                }
                cx.notify();
            })
        })
        .detach();
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_mut();
        if let Ok(pos) = page.shown.binary_search(&index) {
            page.selected = Some(index);
            page.scroll.scroll_to_item(pos, ScrollStrategy::Center);
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_mut();
        if page.cancel.is_some() {
            return;
        }
        let Some(row) = page
            .selected
            .and_then(|i| page.review.report()?.results.get(i))
        else {
            return;
        };
        if index == 0 || index > row.candidates.len() {
            return;
        }
        let path = row.path.clone();
        let form = page.edit();
        form.inputs = vec![path];
        form.candidate = index.to_string();
        page.fields.candidate.update(cx, |field, cx| {
            field.set_value(index.to_string(), window, cx)
        });
        page.refresh();
        page.message = format!("Using tag #{index} for this file only. Run again to review.");
        self.options_open = true;
        cx.notify();
    }

    fn cancel(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.page_mut().stop();
        cx.notify();
    }

    fn submit(&mut self, apply: bool, cx: &mut Context<Self>) {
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
        if let Some(sender) = &self.sender
            && sender
                .send(Request {
                    index,
                    cancel,
                    work,
                })
                .is_err()
        {
            self.page_mut().cancel = None;
            self.page_mut().message = "Job worker stopped. Restart rencrc.".into();
        }
        cx.notify();
    }

    fn finish(
        &mut self,
        index: usize,
        result: Result<Report, &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = &mut self.pages[index];
        let cancelled = page
            .cancel
            .take()
            .is_some_and(|flag| flag.load(Ordering::SeqCst));
        match result {
            Err(reason) => page.message = reason.into(),
            Ok(mut report) => {
                if cancelled || report.exit_code == 130 {
                    report.preview = None;
                }
                let code = report.exit_code;
                // A directory input can expand to many rows, and the engine sorts
                // results. Keep the selected path, not its old screen position.
                page.selected = page.selected.and_then(|i| {
                    let path = match page.review.report() {
                        Some(old) => &old.results.get(i)?.path,
                        None => page.review.form().inputs.get(i)?,
                    };
                    report.results.iter().position(|r| r.path == *path)
                });
                page.review.finish(report);
                page.refresh();
                page.message = if cancelled || code == 130 {
                    "Cancelled · completed changes kept"
                } else if page.search.is_empty() {
                    "No files selected"
                } else if page.review.apply_count().is_some() {
                    "Preview · no changes yet"
                } else if code != 0 {
                    "Review required"
                } else {
                    "Complete"
                }
                .into();
                if index == self.current {
                    self.focus.focus(window, cx);
                }
            }
        }
    }
}

fn main() {
    let paths = std::env::args_os().skip(1).map(PathBuf::from).collect();
    gpui_platform::application()
        .with_assets(gpui_kit_assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            ui::bind(cx);
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1320.), px(840.)), cx)),
                window_min_size: Some(size(px(800.), px(600.))),
                window_decorations: Some(WindowDecorations::Client),
                app_id: Some("rencrc".into()),
                ..TitleBar::window_options()
            };
            let window = cx.open_window(options, move |window, cx| {
                window.set_window_title("rencrc");
                Theme::sync_system_appearance(Some(window), cx);
                ui::palette(cx);
                let view = cx.new(|cx| State::new(paths, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            });
            cx.spawn(async move |_| {
                if let Err(e) = window.await {
                    eprintln!("Cannot open rencrc: {e:#}");
                    std::process::exit(1);
                }
            })
            .detach();
            cx.activate(true);
        });
}
