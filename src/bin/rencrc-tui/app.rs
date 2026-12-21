use crate::{
    form::{Field, Form},
    queue::{Entry, Queue},
};
use crossterm::event::KeyCode::{self, *};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Form(Field),
    Results,
    Detail,
    Summary,
    Queue,
}
#[derive(Clone, Copy)]
pub enum Edit {
    Add,
    Filter,
    Field(Field),
}
pub enum Modal {
    Help,
    Confirm(bool),
    Input(Edit, String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Displayed {
    Hidden,
    Other,
    Review,
    Confirm(bool),
}

pub const MIN_SIZE: (u16, u16) = (48, 14);

pub struct App {
    pub displayed: Displayed,
    pub queue: Queue,
    pub index: usize,
    pub focus: Focus,
    pub modal: Option<Modal>,
    pub message: &'static str,
}

impl App {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        let mut queue = Queue::default();
        queue.entries.push(Entry::new(Form::new(paths)));
        Self {
            queue,
            displayed: Displayed::Hidden,
            index: 0,
            focus: Focus::Form(Field::Operation),
            modal: None,
            message: "",
        }
    }
    pub fn current(&self) -> &Entry {
        &self.queue.entries[self.index]
    }
    pub fn busy(&self) -> bool {
        self.queue.busy()
    }
    pub fn tick(&mut self) {
        self.queue.tick();
    }

    fn tab(&mut self, forward: bool) {
        let mut stops = self
            .current()
            .form
            .fields()
            .into_iter()
            .map(Focus::Form)
            .collect::<Vec<_>>();
        stops.extend([Focus::Results, Focus::Detail, Focus::Summary, Focus::Queue]);
        let n = stops.len();
        let i = stops
            .iter()
            .position(|s| *s == self.focus)
            .unwrap_or_default();
        self.focus = stops[if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        }];
    }

    fn edit(&mut self, edit: Edit, value: String) {
        let entry = &mut self.queue.entries[self.index];
        match edit {
            Edit::Filter => {
                entry.filter = value;
                entry.refilter();
                self.focus = Focus::Results;
            }
            Edit::Add if !value.is_empty() => {
                entry.edited(Field::Paths);
                entry.form.path = entry.form.paths.len();
                entry.form.paths.push(value.into());
                self.focus = Focus::Form(Field::Operation);
            }
            Edit::Field(field) => {
                if let Some(text) = entry.form.text(field)
                    && *text != value
                {
                    *text = value;
                    entry.edited(field);
                }
            }
            Edit::Add => {}
        }
    }

    fn dialog(&mut self, modal: Modal, key: KeyCode) {
        match (modal, key) {
            (_, Esc) | (Modal::Help, _) => {}
            (Modal::Input(edit, value), Enter) => self.edit(edit, value),
            (Modal::Input(edit, mut value), key) => {
                match key {
                    Backspace => {
                        value.pop();
                    }
                    Delete => value.clear(),
                    Char(c) if !c.is_control() => value.push(c),
                    _ => {}
                }
                self.modal = Some(Modal::Input(edit, value));
            }
            (Modal::Confirm(_), Char('y' | 'Y')) | (Modal::Confirm(true), Enter) => {
                if let Some(token) = self.queue.entries[self.index]
                    .report
                    .as_mut()
                    .and_then(|r| r.preview.take())
                {
                    self.queue.submit(self.index, Some(token));
                    self.focus = Focus::Results;
                }
            }
            (Modal::Confirm(_), Char('n' | 'N') | Enter) => {}
            (Modal::Confirm(yes), Left | Right | Tab | Char(' ')) => {
                self.modal = Some(Modal::Confirm(!yes))
            }
            (Modal::Confirm(_), Char('c')) => self.queue.cancel(self.index),
            (modal, _) => self.modal = Some(modal),
        }
    }

    // A resize can arrive behind a key from the old frame. Do not allow
    // either to carry authorization across the next redraw.
    pub fn suspend(&mut self) {
        self.displayed = Displayed::Hidden;
        if matches!(self.modal, Some(Modal::Confirm(_))) {
            self.modal = None;
            self.focus = Focus::Results;
        }
    }

    pub fn paste(&mut self, text: &str) {
        if self.displayed != Displayed::Hidden
            && let Some(Modal::Input(_, value)) = &mut self.modal
        {
            value.push_str(text);
        }
    }

    pub fn key(&mut self, key: KeyCode) -> bool {
        if self.displayed == Displayed::Hidden {
            if key == Char('c') {
                self.modal = None;
                self.queue.cancel(self.index);
            }
            return key == Char('q');
        }
        // A batch may contain several keys but only one displayed frame.
        let shown = std::mem::replace(&mut self.displayed, Displayed::Other);
        if let Some(Modal::Confirm(yes)) = self.modal
            && (matches!(key, Char('y' | 'Y')) || (yes && key == Enter))
            && shown != Displayed::Confirm(yes)
        {
            return false;
        }
        if let Some(modal) = self.modal.take() {
            self.dialog(modal, key);
            return false;
        }
        self.message = "";
        let i = self.index;
        let locked = self.queue.locked(i);
        let entry = &mut self.queue.entries[i];
        match key {
            Char('q') => return true,
            Char('?') => self.modal = Some(Modal::Help),
            Tab | BackTab => self.tab(key == Tab),
            Esc => self.focus = Focus::Form(Field::Operation),
            Char('+') => {
                let draft = Entry::new(entry.form.clone());
                self.index = self.queue.entries.len();
                self.queue.entries.push(draft);
                self.focus = Focus::Form(Field::Operation);
            }
            Char('c') => self.queue.cancel(i),
            Char('/') => self.modal = Some(Modal::Input(Edit::Filter, entry.filter.clone())),
            Char('a') => {
                if entry.report.as_ref().is_some_and(|r| r.preview.is_some()) {
                    if shown == Displayed::Review {
                        self.modal = Some(Modal::Confirm(false));
                    } else {
                        self.focus = Focus::Results;
                        self.message = "Review results, then a to apply";
                    }
                } else {
                    self.message = "No pending edits";
                }
            }
            Char('n') if !locked => self.modal = Some(Modal::Input(Edit::Add, String::new())),
            Delete
                if self.focus == Focus::Form(Field::Paths)
                    && !locked
                    && !entry.form.paths.is_empty() =>
            {
                entry.edited(Field::Paths);
                entry.form.paths.remove(entry.form.path);
                entry.form.path = entry.form.path.saturating_sub(1);
            }
            Enter if !locked => match entry.form.job() {
                Ok(_) => {
                    self.queue.submit(i, None);
                    self.focus = Focus::Results;
                }
                Err(e) => self.message = e,
            },
            Left | Right | Up | Down | Char(' ') => {
                let next = matches!(key, Right | Down | Char(' '));
                let move_by = if next { 1 } else { -1 };
                match self.focus {
                    Focus::Queue => {
                        self.index = i
                            .saturating_add_signed(move_by)
                            .min(self.queue.entries.len() - 1)
                    }
                    Focus::Results => {
                        entry.row = entry
                            .row
                            .saturating_add_signed(move_by)
                            .min(entry.visible.len().saturating_sub(1));
                        entry.scroll = 0;
                    }
                    Focus::Detail | Focus::Summary => {
                        entry.scroll = if next {
                            entry.scroll.saturating_add(1)
                        } else {
                            entry.scroll.saturating_sub(1)
                        }
                    }
                    Focus::Form(field) if !locked => {
                        if let Some(value) = entry.form.text(field) {
                            self.modal = Some(Modal::Input(Edit::Field(field), value.clone()));
                        } else {
                            if field != Field::Paths {
                                entry.edited(field);
                            }
                            entry.form.step(field, next);
                        }
                    }
                    Focus::Form(_) => self.message = "Job locked: + copy or c cancel",
                }
            }
            _ => {}
        }
        false
    }
}
