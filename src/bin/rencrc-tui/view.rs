use crate::{
    app::{App, Displayed, Edit, Focus, MIN_SIZE, Modal},
    queue::Entry,
};
use ratatui::{
    prelude::*,
    widgets::{Block, List, ListState, Paragraph, Row, Table, TableState, Wrap},
};
use rencrc::jobs::Status;
use std::fmt::Write;

#[path = "view/text.rs"]
mod text;
use self::text::{compact, details, inspect, safe};

fn panel(title: impl Into<Line<'static>>, active: bool) -> Block<'static> {
    let block = Block::bordered().title(title);
    if active {
        block.border_style(Style::new().cyan().bold())
    } else {
        block
    }
}
fn highlight() -> Style {
    Style::new().reversed().bold()
}

impl App {
    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        if area.width < MIN_SIZE.0 || area.height < MIN_SIZE.1 {
            self.suspend();
            f.render_widget(
                Paragraph::new(format!("Resize to {} x {}", MIN_SIZE.0, MIN_SIZE.1)),
                area,
            );
            return;
        }
        self.displayed = match (&self.modal, self.focus) {
            (Some(Modal::Confirm(yes)), _) => Displayed::Confirm(*yes),
            (None, Focus::Results | Focus::Detail) if self.current().report.is_some() => {
                Displayed::Review
            }
            _ => Displayed::Other,
        };
        let [top, body, status, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let e = self.current();
        let title = format!(
            " rencrc   Job {}/{}   {}   {}",
            self.index + 1,
            self.queue.entries.len(),
            e.form.name(),
            e.state
        );
        f.render_widget(Line::from(title).bold().reversed(), top);
        let hint = match self.focus {
            Focus::Form(_) if area.width < 60 => " Space edit  Tab next  Enter run  n add  ? help",
            Focus::Queue if area.width < 60 => " Arrows select  Tab form  + copy  c cancel",
            _ if area.width < 60 => " / find Tab Esc form  a apply  c cancel  q quit",
            Focus::Form(_) => " Arrows/Space edit   Tab next   Enter run   n add   ? help",
            Focus::Queue => " Arrows select   Tab form   + copy   c cancel   ? help",
            _ => " / filter  Tab next  Esc form  a apply  c cancel  q quit",
        };
        let note = if !self.message.is_empty() {
            self.message.to_owned()
        } else if !self.queue.progress.is_empty() {
            safe(&self.queue.progress)
        } else if let Some(r) = &e.report {
            format!(
                " {} rows  |  exit {}  |  {}",
                r.results.len(),
                r.exit_code,
                r.summary
                    .iter()
                    .map(|(s, n)| format!("{s:?} {n}"))
                    .collect::<Vec<_>>()
                    .join("   ")
            )
        } else {
            " + copy job   Shift-Tab queue   c cancel   q quit".into()
        };
        f.render_widget(Line::from(note).bold(), status);
        let hint = match self.modal {
            Some(Modal::Confirm(_)) => " y yes   n no   Esc back",
            Some(Modal::Input(..)) => " Enter save   Esc discard   Del clear",
            Some(Modal::Help) => " Any key to return",
            None => hint,
        };
        f.render_widget(Line::from(hint), keys);
        if let Some(modal) = &self.modal {
            self.dialog_view(f, body, modal);
            return;
        }
        match self.focus {
            Focus::Form(field) => {
                let fields = e.form.fields();
                let items = fields.iter().map(|&k| {
                    let (label, value) = e.form.display(k);
                    format!(
                        " {label:<15} {}",
                        if value.is_empty() {
                            "Space to edit".into()
                        } else {
                            compact(safe(&value), usize::from(body.width.saturating_sub(21)))
                        }
                    )
                });
                let mut state =
                    ListState::default().with_selected(fields.iter().position(|&v| v == field));
                let block = panel(" Job settings ", true);
                f.render_stateful_widget(
                    List::new(items)
                        .block(block)
                        .highlight_symbol("> ")
                        .highlight_style(highlight()),
                    body,
                    &mut state,
                );
            }
            Focus::Queue => {
                let rows = self.queue.entries.iter().enumerate().map(|(i, e)| {
                    format!(
                        " {:>2}  {:<12} {:<14} {} paths",
                        i + 1,
                        e.form.name(),
                        e.state,
                        e.form.paths.len()
                    )
                });
                let mut state = ListState::default().with_selected(Some(self.index));
                f.render_stateful_widget(
                    List::new(rows)
                        .block(panel(" Queue ", true))
                        .highlight_style(highlight())
                        .highlight_symbol("> "),
                    body,
                    &mut state,
                );
            }
            Focus::Summary => {
                let e = &mut self.queue.entries[self.index];
                let mut text = String::new();
                if let Some(report) = &e.report {
                    let _ = writeln!(
                        text,
                        "{} rows   Exit {}",
                        report.results.len(),
                        report.exit_code
                    );
                    for (s, n) in &report.summary {
                        let _ = writeln!(text, "{s:<24?} {n}");
                    }
                }
                for field in e.form.fields() {
                    let (k, v) = e.form.display(field);
                    let _ = writeln!(text, "{k}: {}", safe(&v));
                }
                let block = panel(" Summary / settings ", true);
                inspect(f, block.inner(body), text, &mut e.scroll);
                f.render_widget(block, body);
            }
            Focus::Results | Focus::Detail => {
                results(f, body, &mut self.queue.entries[self.index], self.focus)
            }
        }
    }

    fn dialog_view(&self, f: &mut Frame, area: Rect, modal: &Modal) {
        let e = self.current();
        let (title, text) = match modal {
            Modal::Help => (
                " Keyboard ",
                concat!(
                    "Tab / Shift-Tab   Fields, results, detail, summary, queue\n",
                    "Arrows or Space   Change value / open text editor\n",
                    "n add path   Delete removes selected path from job\n",
                    "+ copy draft   Enter run or queue   c cancel job\n",
                    "Esc back to form or discard dialog   q quit\n",
                    "/ filter rows   a review all edits   y yes   n no\n",
                    "Verify defaults to filename; extra sources add checks.\n",
                    "SFV verify: no paths checks all manifest entries.\n",
                    "Candidate starts at 1. Regex: one CRC capture.\n",
                    "Cancel does not undo completed edits."
                )
                .into(),
            ),
            Modal::Input(edit, value) => {
                let label = match edit {
                    Edit::Add => "Add path",
                    Edit::Filter => "Filter",
                    Edit::Field(field) => e.form.display(*field).0,
                };
                let block = panel(label, true);
                let mut bottom = u16::MAX;
                inspect(
                    f,
                    block.inner(area),
                    format!("{}_", safe(value)),
                    &mut bottom,
                );
                f.render_widget(block, area);
                return;
            }
            Modal::Confirm(yes) => {
                let Some(r) = &e.report else { return };
                let planned = r.summary.get(&Status::Planned).copied().unwrap_or_default();
                let choice = if *yes {
                    " No     [Yes]"
                } else {
                    "[No]     Yes"
                };
                let total = r.results.len();
                let hidden = total - e.visible.len();
                (
                    " Confirm apply ",
                    format!(
                        "{}: apply {planned} planned rows?\n{total} total including {hidden} filtered out.\n\n{choice}    Arrows + Enter or y/n\nEsc returns without writing.",
                        e.form.name()
                    ),
                )
            }
        };
        f.render_widget(
            Paragraph::new(text)
                .block(panel(title, true))
                .wrap(Wrap { trim: false }),
            area,
        );
    }
}

fn results(f: &mut Frame, area: Rect, e: &mut Entry, focus: Focus) {
    let Some(report) = &e.report else {
        f.render_widget(
            Paragraph::new(e.state).block(panel(" Results ", true)),
            area,
        );
        return;
    };
    let [table, detail] = Layout::vertical([
        Constraint::Length(if focus == Focus::Detail {
            4
        } else {
            (area.height / 2).max(5)
        }),
        Constraint::Min(3),
    ])
    .areas(area);
    let title = format!(
        " Results {}/{}  {} ",
        e.visible.len(),
        report.results.len(),
        safe(&e.filter)
    );
    let height = usize::from(table.height.saturating_sub(3));
    let start = e.row.saturating_sub(height.saturating_sub(1));
    let rows = e.visible.iter().skip(start).take(height).map(|&i| {
        let r = &report.results[i];
        let name = r.path.file_name().unwrap_or_default().to_string_lossy();
        Row::new([
            format!("{:?}", r.status),
            r.calculated
                .map_or_else(|| "-".into(), |v| format!("{v:08X}")),
            safe(&name),
        ])
    });
    let table_widget = Table::new(
        rows,
        [
            Constraint::Length(20),
            Constraint::Length(8),
            Constraint::Min(1),
        ],
    )
    .header(Row::new(["Status", "CRC32", "Name"]).bold())
    .block(panel(title, focus == Focus::Results))
    .row_highlight_style(highlight());
    f.render_stateful_widget(
        table_widget,
        table,
        &mut TableState::default().with_selected(Some(e.row - start)),
    );
    let text = e.visible.get(e.row).map_or_else(
        || "No visible rows".into(),
        |&i| details(&report.results[i]),
    );
    let block = panel(" Detail   Up/Down scroll ", focus == Focus::Detail);
    inspect(f, block.inner(detail), text, &mut e.scroll);
    f.render_widget(block, detail);
}
