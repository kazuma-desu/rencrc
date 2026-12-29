mod controls;
mod model;
mod results;
mod tree;
mod ui;

use gpui::{
    App, AppContext, Context, ExternalPaths, FocusHandle, KeyBinding, PathPromptOptions,
    ScrollStrategy, UniformListScrollHandle, Window, WindowBounds, WindowDecorations,
    WindowOptions, px, size,
};
use gpui_component::{Root, Theme, TitleBar};
use model::{Form, Review, display};
use rencrc::{
    files,
    jobs::{self, Phase, Preview, Report},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tree::{Meter, Only, Tick, Tree};

/// What a listing depends on.
type Listed = (Vec<PathBuf>, bool, bool);

struct Listing {
    cancel: Arc<AtomicBool>,
    count: usize,
}

struct Page {
    review: Review,
    fields: controls::Fields,
    cancel: Option<Arc<AtomicBool>>,
    message: String,
    tree: Tree,
    listing: Option<Listing>,
    listed: Option<Listed>,
    /// Tells a current listing from one that has been replaced.
    generation: u64,
    meter: Meter,
    /// Changes finished and planned while applying.
    applying: Option<(usize, usize)>,
    shown: Vec<usize>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    query: String,
    only: Option<Only>,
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
            tree: Tree::default(),
            listing: None,
            listed: None,
            generation: 0,
            meter: Meter::default(),
            applying: None,
            shown: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            query: String::new(),
            only: None,
        };
        page.review.edit().inputs = paths;
        page.refresh();
        page
    }

    fn edit(&mut self) -> &mut Form {
        self.message.clear();
        if self.review.report().is_some() {
            self.review.edit();
            self.tree.reset();
            // Applied changes renamed files, so list them again.
            self.listed = None;
            self.refresh();
        }
        self.review.edit()
    }

    /// Show the latest listing or report without a filter from the last one.
    fn refresh(&mut self) {
        let selected = self.selected_path();
        if let Some(report) = self.review.report() {
            self.tree.sync(&self.review.form().inputs, report);
        }
        self.reselect(selected);
        self.only = None;
        self.layout();
    }

    fn replace_tree(&mut self, mut tree: Tree) {
        tree.keep_open(&self.tree);
        let selected = self.selected_path();
        self.tree = tree;
        self.reselect(selected);
        self.layout();
    }

    fn selected_path(&self) -> Option<PathBuf> {
        Some(self.tree.nodes().get(self.selected?)?.path.clone())
    }

    /// Rows move when the tree is rebuilt, so a selection follows its path.
    fn reselect(&mut self, path: Option<PathBuf>) {
        self.selected = path.and_then(|path| self.tree.nodes().iter().position(|n| n.path == path));
    }

    fn filtering(&self) -> bool {
        self.only.is_some() || !self.query.is_empty()
    }

    /// Recompute the shown rows. A selection that closing a folder hides
    /// moves up to that folder.
    fn layout(&mut self) {
        self.shown = self.tree.visible(&self.query, self.only);
        while let Some(i) = self.selected
            && self.shown.binary_search(&i).is_err()
        {
            self.selected = self.tree.parent(i);
        }
        self.selected = self.selected.or(self.shown.first().copied());
    }

    fn filter_rows(&mut self) {
        self.layout();
        self.reveal();
    }

    fn reveal(&self) {
        if let Some(i) = self.selected
            && let Ok(pos) = self.shown.binary_search(&i)
        {
            self.scroll.scroll_to_item(pos, ScrollStrategy::Center);
        }
    }

    fn drop_listing(&mut self) {
        if let Some(listing) = self.listing.take() {
            listing.cancel.store(true, Ordering::SeqCst);
        }
        self.generation += 1;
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
        } else if let Some(listing) = &self.listing {
            // The partial listing arrives as usual and is marked as such.
            listing.cancel.store(true, Ordering::SeqCst);
            self.message = "Listing stopped. Run lists everything again.".into();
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
    Started(usize),
    Planned(usize, Tree),
    Progress(usize, HashMap<usize, Tick>),
    Finished(usize, Result<Report, &'static str>),
    Listing(usize, u64, usize),
    Listed(usize, u64, Tree),
}

fn worker(requests: mpsc::Receiver<Request>, updates: async_channel::Sender<Update>) {
    for Request {
        index,
        cancel,
        work,
    } in requests
    {
        let mut last = Instant::now();
        let mut ticks = HashMap::new();
        let progress = |event: jobs::Event<'_>| {
            if event.phase == Phase::Apply {
                return;
            }
            let tick = Tick {
                bytes: event.bytes,
                total: event.total,
                status: event.status,
            };
            ticks.insert(event.index, tick);
            if last.elapsed() < Duration::from_millis(80) {
                return;
            }
            last = Instant::now();
            match updates.try_send(Update::Progress(index, std::mem::take(&mut ticks))) {
                Ok(()) => {}
                // The window is behind; send these with the next batch.
                Err(async_channel::TrySendError::Full(Update::Progress(_, unsent))) => {
                    ticks = unsent;
                }
                Err(_) => cancel.store(true, Ordering::SeqCst),
            }
        };
        let result = if cancel.load(Ordering::SeqCst) {
            Err("Cancelled before starting")
        } else if updates.send_blocking(Update::Started(index)).is_err() {
            break;
        } else {
            match work {
                Work::Run(form) => form.job().map(|job| {
                    // Entries of a manifest checked on its own hang off its folder.
                    let base = job
                        .manifest
                        .as_ref()
                        .filter(|_| form.inputs.is_empty())
                        .and_then(|path| path.parent()?.canonicalize().ok());
                    let plan = |listing: &files::Selection, rows: &[jobs::FileResult]| {
                        let tree = Tree::build(&form.inputs, listing, rows, base.as_deref());
                        // A closed window also cancels through `progress`.
                        let _ = updates.send_blocking(Update::Planned(index, tree));
                    };
                    jobs::run_with_plan(job, &cancel, plan, progress)
                }),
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
    listings: async_channel::Sender<Update>,
    updates: async_channel::Receiver<Update>,
}

impl Drop for State {
    fn drop(&mut self) {
        for page in &self.pages {
            let listing = page.listing.as_ref().map(|listing| &listing.cancel);
            for cancel in page.cancel.iter().chain(listing) {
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
        let listings = tx.clone();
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
                        state.update(update, window, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.observe_self(Self::list_inputs).detach();
        let mut state = Self {
            pages: vec![first],
            current: 0,
            focus,
            inspector_open: true,
            options_open: false,
            sender: Some(sender),
            worker,
            listings,
            updates,
        };
        state.list_inputs(cx);
        state
    }

    /// Runs after every change, so whatever edits the inputs or the options a
    /// listing depends on needs no call of its own.
    fn list_inputs(&mut self, cx: &mut Context<Self>) {
        let index = self.current;
        let page = &mut self.pages[index];
        if page.cancel.is_some() || page.review.report().is_some() {
            return;
        }
        let form = page.review.form();
        let current = page
            .listed
            .as_ref()
            .is_some_and(|(inputs, recursive, videos)| {
                *inputs == form.inputs && (*recursive, *videos) == (form.recursive, form.videos)
            });
        if current {
            return;
        }
        let inputs = form.inputs.clone();
        let options = files::Options {
            recursive: form.recursive,
            videos_only: form.videos,
        };
        page.listed = Some((inputs.clone(), form.recursive, form.videos));
        page.drop_listing();
        if inputs.is_empty() {
            page.replace_tree(Tree::default());
            cx.notify();
            return;
        }
        page.tree.await_inputs(&inputs);
        page.layout();
        let cancel = Arc::new(AtomicBool::new(false));
        page.listing = Some(Listing {
            cancel: cancel.clone(),
            count: 0,
        });
        let generation = page.generation;
        let updates = self.listings.clone();
        cx.background_spawn(async move {
            let mut last = Instant::now();
            let listing = files::list(
                &inputs,
                options,
                || cancel.load(Ordering::SeqCst),
                |count| {
                    if last.elapsed() >= Duration::from_millis(80) {
                        last = Instant::now();
                        // Only a count; the next one replaces a dropped one.
                        let _ = updates.try_send(Update::Listing(index, generation, count));
                    }
                },
            );
            let tree = Tree::build(&inputs, &listing, &[], None);
            // Fails only when the window is gone.
            let _ = updates.send(Update::Listed(index, generation, tree)).await;
        })
        .detach();
        cx.notify();
    }

    fn update(&mut self, update: Update, window: &mut Window, cx: &mut Context<Self>) {
        match update {
            Update::Started(i) => {
                let page = &mut self.pages[i];
                page.message = match page.applying {
                    Some(_) => String::new(),
                    None => "Listing files…".into(),
                };
            }
            Update::Planned(i, tree) => {
                let page = &mut self.pages[i];
                page.message.clear();
                page.meter = Meter::default();
                page.replace_tree(tree);
            }
            Update::Progress(i, ticks) => {
                let page = &mut self.pages[i];
                let mut moved = 0;
                for (row, tick) in ticks {
                    moved += page.tree.tick(row, tick);
                    if let Some((done, _)) = &mut page.applying {
                        *done += usize::from(tick.status.is_some());
                    }
                }
                page.meter.add(Instant::now(), moved);
            }
            Update::Finished(i, result) => self.finish(i, result, window, cx),
            Update::Listing(i, generation, count) => {
                let page = &mut self.pages[i];
                if page.generation == generation
                    && let Some(listing) = &mut page.listing
                {
                    listing.count = count;
                }
            }
            Update::Listed(i, generation, tree) => {
                let page = &mut self.pages[i];
                if page.generation == generation {
                    page.listing = None;
                    if page.review.report().is_none() {
                        page.replace_tree(tree);
                    }
                }
            }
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
        let form = page.edit();
        for path in paths {
            if !form.inputs.contains(&path) {
                form.inputs.push(path);
            }
        }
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

    /// Take an added file or folder off the list. Rows inside a folder stay.
    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_mut();
        let gone = page.tree.inputs_at(index);
        if page.cancel.is_some() || gone.is_empty() {
            return;
        }
        page.reset_candidate(window, cx);
        page.edit().inputs.retain(|input| !gone.contains(input));
        page.selected = None;
        page.tree.remove(index);
        page.layout();
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        let page = self.page_mut();
        // A filter opens every folder that has a match.
        if !page.filtering() {
            page.tree.toggle(index);
            page.layout();
            cx.notify();
        }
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
        if page.shown.binary_search(&index).is_ok() {
            page.selected = Some(index);
            page.reveal();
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
            .and_then(|i| page.tree.nodes().get(i)?.row)
            .and_then(|row| page.review.report()?.results.get(row))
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
        page.replace_tree(Tree::default());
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
        page.drop_listing();
        let planned = page.review.apply_count();
        let work = if apply {
            let Some(token) = page.review.take_preview() else {
                return;
            };
            page.applying = planned.map(|n| (0, n));
            Work::Apply(token)
        } else {
            let form = Box::new(page.edit().clone());
            page.listed = Some((form.inputs.clone(), form.recursive, form.videos));
            Work::Run(form)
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
        page.applying = None;
        match result {
            Err(reason) => {
                page.message = reason.into();
                page.listed = None;
            }
            Ok(mut report) => {
                if cancelled || report.exit_code == 130 {
                    report.preview = None;
                }
                let code = report.exit_code;
                page.review.finish(report);
                page.refresh();
                page.message = if cancelled || code == 130 {
                    "Cancelled · completed changes kept"
                } else if page.review.report().is_some_and(|r| r.results.is_empty()) {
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
