use crate::{Page, State, controls, results};
use rencrc::jobs::Status;
use rune::{
    ColorScheme, Cx, El, Key, KeyEvent, LiveRegion, TextEdit, TextStyle, Tx, col, el, row, text,
};
use rune_kit::{Button, ButtonVariant, Kit, PaletteSeed, Switch, TextInput};

pub fn kit(dark: bool) -> Kit {
    let (bg, fg, accent) = if dark {
        ("#0f1218", "#e9e6de", "#ff5a36")
    } else {
        ("#f6f2e9", "#1b1d22", "#cf3a1a")
    };
    let color = |hex| rune::hex(hex).expect("static six-digit theme colour");
    Kit::from_palette(PaletteSeed {
        bg: color(bg),
        fg: color(fg),
        accent: color(accent),
    })
    .with_text_scale(1.1)
}

fn theme(s: &mut State, tx: &mut Tx) {
    s.dark = !s.dark;
    tx.set_color_scheme(if s.dark {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    });
}

pub fn key(s: &mut State, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.is_command('f') {
        tx.focus("filter", true);
    } else if event.is_command('t') {
        theme(s, tx);
    } else if event.is_command('q') {
        tx.quit();
    } else if event.is_command('n') {
        new_job(s);
    } else if event.is_command('r') {
        s.submit(false);
    } else if event.key == Key::Escape {
        s.page_mut().cancel();
    } else {
        return false;
    }
    true
}

fn new_job(s: &mut State) {
    s.current = s.pages.len();
    s.pages.push(Page::new(vec![]));
}

pub fn bar() -> El {
    row().w_full().items_center().gap(8.)
}

fn header(s: &State) -> El {
    let k = s.kit();
    let busy = s.pages.iter().filter(|page| page.cancel.is_some()).count();
    bar()
        .child(
            text("rencrc")
                .font(k.text(TextStyle::new(22., 700.).mono()))
                .color(k.c.text_base),
        )
        .child(el().grow(1.))
        .child(
            Button::new("Previous")
                .disabled(s.current == 0)
                .on_press(|s: &mut State| s.current = s.current.saturating_sub(1))
                .build(k),
        )
        .child(
            text(format!(
                "Job {} / {}  ·  {busy} active",
                s.current + 1,
                s.pages.len()
            ))
            .font(k.ty.ui)
            .color(k.c.text_base),
        )
        .child(
            Button::new("Next")
                .disabled(s.current + 1 == s.pages.len())
                .on_press(|s: &mut State| s.current = (s.current + 1).min(s.pages.len() - 1))
                .build(k),
        )
        .child(Button::new("New job").on_press(new_job).build(k))
        .child(el().grow(1.))
        .child(
            Switch::new(s.dark)
                .key("theme")
                .label("Dark theme")
                .on_toggle_tx(theme)
                .build(k),
        )
}

fn commands(s: &State) -> El {
    let k = s.kit();
    let page = s.page();
    let review = &page.review;
    let busy = page.cancel.is_some();
    let count = review.apply_count();
    let apply = count.map_or_else(
        || "Apply".into(),
        |n| {
            let total = review.report().map_or(0, |r| r.results.len());
            format!("Apply {n} of {total}")
        },
    );
    let primary = ButtonVariant::Contrast;
    bar()
        .child(controls::picker(s, false))
        .child(controls::picker(s, true))
        .child(
            Button::new(format!("Clear ({})", review.form().inputs.len()))
                .disabled(busy || review.form().inputs.is_empty())
                .on_press(|s: &mut State| s.page_mut().edit_candidates().inputs.clear())
                .build(k),
        )
        .child(el().grow(1.))
        .child(
            Button::new(if review.form().action.writes() {
                "Preview"
            } else {
                "Run"
            })
            .variant(if count.is_some() {
                ButtonVariant::Neutral
            } else {
                primary
            })
            .disabled(busy)
            .on_press(|s: &mut State| s.submit(false))
            .build(k),
        )
        .child(
            Button::new(apply)
                .disabled(count.is_none() || busy)
                .variant(if count.is_some() {
                    primary
                } else {
                    ButtonVariant::Neutral
                })
                .on_press(|s: &mut State| s.submit(true))
                .build(k),
        )
        .child(
            Button::new("Cancel")
                .disabled(!busy && count.is_none())
                .on_press(|s: &mut State| s.page_mut().cancel())
                .build(k),
        )
}

fn toolbar(s: &State) -> El {
    let k = s.kit();
    let p = s.page();
    let filter = TextInput::new(&p.filter)
        .label("Filter results")
        .placeholder("Filter results")
        .leading_icon(k.glyph.search)
        .width(Some(205.))
        .on_edit(|s: &mut State| &mut s.page_mut().filter)
        .on_change(|s: &mut State, _| s.page_mut().filter_rows())
        .on_key_preview(|_: &mut State, event, tx| {
            let focus = matches!(event.key, Key::Down | Key::Enter);
            if focus {
                tx.focus("results", true);
            }
            focus
        })
        .clear_button()
        .clear_button_label("Clear filter")
        .on_action(|s: &mut State, _| {
            s.page_mut().filter = TextEdit::default();
            s.page_mut().filter_rows();
        })
        .build(k)
        .key("filter");
    let summary = if let Some(report) = p.review.report() {
        let count = |status| report.summary.get(&status).copied().unwrap_or(0);
        format!(
            "{} / {} shown   ·   {} conflicts   ·   {} skipped   ·   {} ambiguous",
            p.shown.len(),
            report.results.len(),
            count(Status::DestinationConflict) + count(Status::SourceConflict),
            count(Status::Skipped),
            count(Status::Ambiguous)
        )
    } else {
        "Drop files or folders anywhere in this window".into()
    };
    bar().child(filter).child(
        text(summary)
            .font(k.ty.ui)
            .color(k.c.text_muted)
            .live_region(LiveRegion::Polite),
    )
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let k = s.kit();
    let page = s.page();
    let compact = cx.window_width() < 1020.;
    let mut body = col()
        .key(format!("job-{}", s.current))
        .w_full()
        .h_full()
        .padding(if compact { 12. } else { 20. })
        .gap(if compact { 8. } else { 12. })
        .fill(k.c.layer_01)
        .child(header(s))
        .child(commands(s));
    if page.cancel.is_none() {
        body = body
            .child(controls::operations(s, compact))
            .child(controls::options(s));
    } else {
        body = body.child(
            text(format!(
                "{} · queued or running",
                page.review.form().action.label()
            ))
            .font(k.ty.ui_medium)
            .color(k.c.text_base),
        );
    }
    let message = if page.message.is_empty() {
        "Read only until Apply"
    } else {
        &page.message
    };
    body.child(toolbar(s))
        .child(results::workspace(s, compact))
        .child(
            bar()
                .child(
                    text(message)
                        .font(k.ty.ui)
                        .color(k.c.text_base)
                        .min_w(0.)
                        .grow(1.)
                        .live_region(LiveRegion::Polite),
                )
                .child(
                    text(if compact {
                        "Ctrl+F  Filter     Esc  Cancel"
                    } else {
                        "↑ ↓  Select     Ctrl+F  Filter     Ctrl+R  Run / Preview     Esc  Cancel"
                    })
                    .font(k.ty.small)
                    .color(k.c.text_muted),
                ),
        )
        .on_drop_files(|s: &mut State, files, _| s.page_mut().add(files))
}
