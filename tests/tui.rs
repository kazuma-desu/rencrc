#![cfg(feature = "tui")]

#[path = "../src/bin/rencrc-tui/app.rs"]
mod app;
#[path = "../src/bin/rencrc-tui/form.rs"]
mod form;
#[path = "../src/bin/rencrc-tui/queue.rs"]
mod queue;
#[path = "../src/bin/rencrc-tui/view.rs"]
mod view;

use app::App;
use crossterm::event::KeyCode::*;
use form::{Field::*, Form};
use ratatui::{Terminal, backend::TestBackend};
use rencrc::{
    jobs::Operation::*,
    tags::{Case, Format, Mode},
};
use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

#[test]
fn all_workflows_map_only_relevant_fields() {
    let mut form = Form::new(vec!["雪.mkv".into()]);
    form.manifest = "list.sfv".into();
    form.output = "out.sfv".into();
    form.expected = "CBF43926".into();
    form.selection = "2".into();
    form.pattern = "([A-F0-9]{8})".into();
    for field in [
        Recursive,
        Video,
        Filename,
        Require,
        Lowercase,
        Recognition,
        Recognition,
        Style,
    ] {
        form.step(field, true);
    }
    for _ in 1..16 {
        form.step(Workers, true);
    }
    for (i, op) in [
        Calculate,
        Extract,
        Verify,
        Append,
        Remove,
        Replace,
        Reformat,
        CreateSfv("out.sfv".into()),
        Verify,
    ]
    .into_iter()
    .enumerate()
    {
        let job = form.job().unwrap();
        assert_eq!(job.operation, op);
        assert_eq!(job.inputs, [PathBuf::from("雪.mkv")]);
        assert!(job.filters.recursive && job.filters.videos_only);
        assert_eq!(job.workers, 16);
        if (1..=6).contains(&i) {
            assert!(matches!(job.recognition, Mode::Custom("([A-F0-9]{8})")));
        }
        assert_eq!(job.select, matches!(i, 1 | 2 | 4 | 5 | 6).then_some(2));
        assert_eq!(job.expected, (i == 2).then_some(0xcbf43926));
        assert_eq!(job.filename, i == 2);
        assert_eq!(job.require_tag, i == 2);
        assert_eq!(job.manifest, matches!(i, 2 | 8).then(|| "list.sfv".into()));
        if i == 6 {
            assert!(matches!(
                (job.format, job.case),
                (Format::Parentheses, Case::Lower)
            ));
            form.step(Style, true);
            assert!(matches!(form.job().unwrap().format, Format::Braces));
        }
        form.step(Operation, true);
    }
    form.step(Operation, true);
    form.step(Recognition, false);
    assert!(matches!(form.job().unwrap().recognition, Mode::Extended));
    form.selection = "0".into();
    assert!(form.job().is_err());
    form.step(Operation, true);
    form.selection.clear();
    form.expected = "ZZ".into();
    assert!(form.job().is_err());
}

fn finish(app: &mut App) {
    let until = Instant::now() + Duration::from_secs(10);
    while app.busy() {
        app.tick();
        assert!(Instant::now() < until, "job did not finish");
        std::thread::yield_now();
    }
}

#[test]
fn resize_unicode_and_escape_keep_review_bound_to_original_options() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("月雪.mkv");
    fs::write(&path, b"123456789")?;
    let mut app = App::new(vec![path.clone()]);
    for key in [Right, Right, Right, Enter] {
        frame(&mut app, 60, 18);
        app.key(key);
    }
    finish(&mut app);
    let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
    for (w, h) in [(100, 30), (60, 18), (12, 3), (60, 18)] {
        terminal.backend_mut().resize(w, h);
        let frame = terminal.draw(|f| app.draw(f)).unwrap();
        if w >= 60 {
            let footer = frame
                .buffer
                .content
                .rchunks_exact(usize::from(w))
                .next()
                .unwrap()
                .iter()
                .map(|c| c.symbol())
                .collect::<String>();
            assert!(footer.contains("q quit"), "{footer}");
            let row = frame
                .buffer
                .content
                .chunks_exact(usize::from(w))
                .nth(3)
                .unwrap();
            let start = row.iter().position(|c| c.symbol() == "月").unwrap();
            let cells = row[start..start + 8]
                .iter()
                .map(|c| c.symbol())
                .collect::<Vec<_>>();
            assert_eq!(cells, ["月", " ", "雪", " ", ".", "m", "k", "v"]);
            let text = row
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != start + 1 && *i != start + 3)
                .map(|(_, c)| c.symbol())
                .collect::<String>();
            assert!(
                text.contains("月雪.mkv") && text.contains("CBF43926"),
                "{text}"
            );
        }
    }
    for key in [Char('a'), Esc, Char('/'), Char('雪'), Esc] {
        frame(&mut app, 60, 18);
        app.key(key);
    }
    assert!(app.current().report.as_ref().unwrap().preview.is_some());
    for key in [Esc, Right, Char('a'), Char('y')] {
        frame(&mut app, 60, 18);
        app.key(key);
    }
    finish(&mut app);
    assert!(app.current().report.is_none());
    assert_eq!(fs::read(path)?, b"123456789");
    dir.close()
}

#[test]
fn queued_preview_cannot_be_applied_after_cancel() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("one.mkv");
    fs::write(&path, [])?;
    let mut app = App::new(vec![path.clone()]);
    for key in [
        Right,
        Right,
        Right,
        Enter,
        Char('+'),
        Enter,
        Char('c'),
        Char('a'),
        Char('y'),
    ] {
        frame(&mut app, 60, 18);
        app.key(key);
    }
    finish(&mut app);
    assert!(app.current().report.is_none());
    assert!(path.exists());
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    dir.close()
}

#[test]
fn filtered_apply_defaults_to_no_and_consumes_entire_review_once() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    for name in ["one.mkv", "two.mkv"] {
        fs::write(dir.path().join(name), b"123456789")?;
    }
    let mut app = App::new(vec![dir.path().into()]);
    for key in [Right, Right, Right, Enter] {
        frame(&mut app, 60, 18);
        app.key(key);
    }
    finish(&mut app);
    for key in [
        Char('/'),
        Char('o'),
        Char('n'),
        Char('e'),
        Enter,
        Char('a'),
        Enter,
    ] {
        frame(&mut app, 60, 18);
        app.key(key);
    }
    finish(&mut app);
    assert_eq!(app.current().visible.len(), 1);
    assert!(dir.path().join("one.mkv").exists() && dir.path().join("two.mkv").exists());
    for key in [Char('a'), Right, Enter] {
        frame(&mut app, 60, 18);
        app.key(key);
    }
    finish(&mut app);
    for name in ["one [CBF43926].mkv", "two [CBF43926].mkv"] {
        assert_eq!(fs::read(dir.path().join(name))?, b"123456789");
    }
    assert!(app.current().report.as_ref().unwrap().preview.is_none());
    dir.close()
}

fn frame(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let rendered = terminal.draw(|f| app.draw(f)).unwrap();
    rendered
        .buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect()
}

#[test]
fn resize_notice_blocks_hidden_jobs_and_edits_but_keeps_safe_keys() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Show--01.mkv");
    fs::write(&path, b"123456789")?;
    for (w, h) in [(40, 12), (47, 30), (100, 13)] {
        let mut app = App::new(vec![path.clone()]);
        assert_eq!(frame(&mut app, w, h).trim(), "Resize to 48 x 14");
        for key in [Right, Right, Right, Enter] {
            app.key(key);
        }
        finish(&mut app);
        for key in [Char('a'), Char('y')] {
            frame(&mut app, w, h);
            app.key(key);
        }
        finish(&mut app);
        assert_eq!(fs::read(&path)?, b"123456789");
        assert!(app.current().report.is_none());
        assert_eq!(app.current().form.name(), "Calculate");
        app.key(Char('n'));
        assert!(app.modal.is_none());
        assert!(app.key(Char('q')));
    }
    dir.close()
}

#[test]
fn shrink_disarms_selected_yes_and_requires_fresh_review_and_confirmation() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("one.mkv");
    fs::write(&path, b"123456789")?;
    let mut app = App::new(vec![path.clone()]);
    frame(&mut app, 48, 14);
    for key in [Right, Right, Right, Enter] {
        app.key(key);
    }
    finish(&mut app);
    assert!(frame(&mut app, 48, 14).contains("Planned"));
    app.key(Char('a'));
    assert!(frame(&mut app, 48, 14).contains("Confirm apply"));
    app.key(Right);
    assert!(frame(&mut app, 48, 14).contains("[Yes]"));
    frame(&mut app, 40, 12);
    for key in [Enter, Char('a'), Char('y')] {
        app.key(key);
    }
    finish(&mut app);
    assert_eq!(fs::read(&path)?, b"123456789");
    let restored = frame(&mut app, 48, 14);
    assert!(restored.contains("Planned") && !restored.contains("Confirm apply"));
    app.key(Char('a'));
    app.key(Char('y'));
    app.key(Enter); // The default No can always decline, even within a burst.
    finish(&mut app);
    assert!(path.exists());
    assert!(frame(&mut app, 48, 14).contains("Results"));
    app.key(Char('a'));
    app.key(Char('y')); // same batch, before a confirmation frame
    finish(&mut app);
    assert!(path.exists());
    assert!(frame(&mut app, 48, 14).contains("Confirm apply"));
    app.key(Char('y'));
    finish(&mut app);
    assert_eq!(
        fs::read(dir.path().join("one [CBF43926].mkv"))?,
        b"123456789"
    );
    dir.close()
}

#[test]
fn hidden_paste_and_resize_events_cannot_edit_a_draft() {
    let mut app = App::new(vec![]);
    frame(&mut app, 60, 18);
    app.key(Char('n'));
    frame(&mut app, 60, 18);
    app.paste("月.mkv");
    app.suspend();
    app.paste("ay\r");
    app.key(Enter);
    assert!(app.current().form.paths.is_empty());
    frame(&mut app, 60, 18);
    app.key(Enter);
    assert_eq!(app.current().form.paths, [PathBuf::from("月.mkv")]);
    frame(&mut app, 40, 12);
    app.key(Char('c'));
    assert_eq!(app.current().state, "Cancelled");
}

fn remove_second(path: PathBuf) -> App {
    let mut app = App::new(vec![path]);
    frame(&mut app, 60, 18);
    for k in [
        Right,
        Right,
        Right,
        Right,
        Tab,
        Tab,
        Tab,
        Char(' '),
        Char('2'),
        Enter,
    ] {
        app.key(k);
    }
    assert_eq!(app.current().form.job().unwrap().select, Some(2));
    app
}

#[test]
fn remove_requires_a_new_candidate_after_replacing_input() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let a = dir.path().join("A [DEADBEEF] [CBF43926].mkv");
    let z = dir.path().join("Z [11111111] [22222222].mkv");
    fs::write(&a, b"123456789")?;
    fs::write(&z, b"second")?;
    let mut app = remove_second(a.clone());
    app.key(Enter);
    finish(&mut app);
    assert_eq!(
        app.current().report.as_ref().unwrap().results[0].destination,
        Some(dir.path().join("A [DEADBEEF].mkv"))
    );
    for key in [Esc, Tab, Delete, Char('n')] {
        app.key(key);
    }
    app.paste(z.to_str().unwrap());
    app.key(Enter);
    app.key(Enter);
    finish(&mut app);
    let report = app.current().report.as_ref().unwrap();
    assert_eq!(report.results[0].path, z);
    assert_eq!(report.results[0].status, rencrc::jobs::Status::Ambiguous);
    assert!(report.preview.is_none() && report.results[0].destination.is_none());
    assert_eq!(fs::read(a)?, b"123456789");
    assert_eq!(fs::read(z)?, b"second");
    dir.close()
}

#[test]
fn candidate_is_invalidated_by_each_path_edit_but_not_aborted_input() {
    let mut app = remove_second("A.mkv".into());
    for k in [Char('n'), Char('Z'), Esc] {
        app.key(k);
    }
    assert_eq!(app.current().form.job().unwrap().select, Some(2));
    let mut added = remove_second("A.mkv".into());
    for k in [Char('n'), Char('Z'), Enter] {
        added.key(k);
    }
    assert!(added.current().form.selection.is_empty());
    for k in [Esc, Tab, Delete] {
        app.key(k);
    }
    assert!(app.current().form.selection.is_empty());
}

#[test]
fn recognition_change_invalidates_candidate_even_if_mode_is_restored() {
    let mut app = remove_second("A.mkv".into());
    for k in [BackTab, Right, Left] {
        app.key(k);
    }
    assert_eq!(app.current().form.job().unwrap().select, None);
}

#[test]
fn changing_but_not_resaving_a_pattern_invalidates_candidate() {
    let mut app = remove_second("A.mkv".into());
    for k in [BackTab, Left, Tab, Char(' ')] {
        app.key(k);
    }
    app.paste(r"\[([A-F0-9]{8})\]");
    for k in [
        Enter,
        Tab,
        Char(' '),
        Delete,
        Char('2'),
        Enter,
        BackTab,
        Char(' '),
        Enter,
    ] {
        app.key(k);
    }
    assert_eq!(app.current().form.job().unwrap().select, Some(2));
    app.key(Char(' '));
    app.key(Delete);
    app.paste(r"\[([0-9A-F]{8})\]");
    app.key(Enter);
    assert_eq!(app.current().form.job().unwrap().select, None);
}
