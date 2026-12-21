#![cfg(feature = "gui")]

// Exercise the binary's actual Rune handlers as well as the form mapping.
include!("../src/bin/rencrc-gui/main.rs");

use model::Action;
use rencrc::jobs::{Operation, Status};
use rencrc::tags::{Case, Format, Mode};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use std::fs;

fn selected_file(dir: &tempfile::TempDir) -> Runtime<State> {
    let path = dir.path().join("A [DEADBEEF] [CBF43926].mkv");
    fs::write(&path, b"123456789").unwrap();
    let mut page = Page::new(vec![path]);
    page.edit().action = Action::Remove;
    let report = jobs::run(
        page.review.form().job().unwrap(),
        &AtomicBool::new(false),
        |_| {},
    );
    page.review.finish(report);
    page.filter_rows();
    let size = (1280., 800.);
    let app = App::new_with(AppSpec::without_init("rencrc", size, ui::view), move || {
        State {
            pages: vec![page],
            current: 0,
            sender: mpsc::channel().0,
            dark: false,
            kits: [ui::kit(false), ui::kit(true)],
        }
    });
    let mut rt = app.headless_runtime(size, Env::new(false, 1.));
    rt.frame(0.);
    rt.frame(1. / 60.);
    rt.click_by_role("button", "Use #2 · this file only");
    rt.frame(0.);
    assert_eq!(rt.state.page().review.form().job().unwrap().select, Some(2));
    rt
}

#[test]
fn clear_then_pick_requires_a_new_choice_before_apply() {
    let dir = tempfile::tempdir().unwrap();
    let z = dir.path().join("Z [11111111] [22222222].mkv");
    fs::write(&z, b"abc").unwrap();
    let mut rt = selected_file(&dir);
    rt.click_by_role("button", "Clear (1)");
    rt.frame(0.);
    rt.click_by_role("button", "Add files");
    rt.resolve_file_dialog_files(Some(vec![z.clone()])).unwrap();
    rt.frame(0.);
    let review = &mut rt.state.page_mut().review;
    let report = jobs::run(
        review.form().job().unwrap(),
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(report.results[0].path, z);
    assert_eq!(report.results[0].status, Status::Ambiguous);
    assert!(report.results[0].destination.is_none());
    review.finish(report);
    assert!(review.take_preview().is_none());
}

#[test]
fn clear_alone_empties_the_candidate_field() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = selected_file(&dir);
    rt.click_by_role("button", "Clear (1)");
    let form = rt.state.page().review.form();
    assert!(form.inputs.is_empty());
    assert!(form.candidate.text.is_empty());
}

#[test]
fn drop_discards_the_single_file_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = selected_file(&dir);
    rt.drop_files(vec!["Z.mkv".into()], Some((400., 400.)));
    rt.frame(0.);
    let job = rt.state.page().review.form().job().unwrap();
    assert_eq!(job.inputs.len(), 2);
    assert_eq!(job.select, None);
}

#[test]
fn cancelling_preview_and_picker_preserves_same_file_retry() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = selected_file(&dir);
    let review = &mut rt.state.page_mut().review;
    let report = jobs::run(
        review.form().job().unwrap(),
        &AtomicBool::new(false),
        |_| {},
    );
    review.finish(report);
    assert_eq!(review.apply_count(), Some(1));
    rt.frame(0.);
    rt.click_by_role("button", "Cancel");
    rt.frame(0.);
    assert!(rt.state.page().review.apply_count().is_none());
    rt.click_by_role("button", "Add files");
    rt.resolve_file_dialog_files(None).unwrap();
    let retry = rt.state.page().review.form().job().unwrap();
    assert_eq!(retry.select, Some(2));
    let report = jobs::run(retry, &AtomicBool::new(false), |_| {});
    assert_eq!(
        report.results[0].destination,
        Some(dir.path().join("A [DEADBEEF].mkv"))
    );
}

#[test]
fn extended_recognition_resets_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = selected_file(&dir);
    rt.click("Extended");
    rt.frame(0.);
    let form = rt.state.page().review.form();
    assert!(form.extended);
    assert_eq!(form.job().unwrap().select, None);
}

#[test]
fn editing_the_pattern_invalidates_the_number_not_just_the_preview() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = selected_file(&dir);
    rt.click("Custom regex");
    rt.frame(0.);
    assert_eq!(rt.state.page().review.form().job().unwrap().select, Some(2));
    rt.key(KeyEvent {
        key: Key::Text("([A-F0-9]{8})".into()),
        mods: Mods::default(),
    });
    rt.frame(0.);
    let form = rt.state.page().review.form();
    assert_eq!(form.pattern.text, "([A-F0-9]{8})");
    assert_eq!(form.job().unwrap().select, None);
}

#[test]
fn switching_workflows_excludes_hidden_fields() {
    let mut form = Form {
        manifest: TextEdit::new("season.sfv"),
        inputs: vec!["a.mkv".into()],
        candidate: TextEdit::new("1"),
        literal: TextEdit::new("ZZ"),
        ..Form::default()
    };
    for (action, operation, select) in [
        (Action::Calculate, Operation::Calculate, None),
        (Action::Extract, Operation::Extract, Some(1)),
        (Action::Append, Operation::Append, None),
        (Action::Remove, Operation::Remove, Some(1)),
        (Action::Replace, Operation::Replace, Some(1)),
        (
            Action::Create,
            Operation::CreateSfv("season.sfv".into()),
            None,
        ),
        (Action::Check, Operation::Verify, None),
    ] {
        form.action = action;
        let job = form.job().unwrap();
        assert_eq!((job.operation, job.select), (operation, select));
        assert_eq!(job.inputs, form.inputs);
        if action == Action::Check {
            assert_eq!(job.manifest, Some("season.sfv".into()));
        }
    }
    form.action = Action::Verify;
    assert!(form.job().is_err());
}

#[test]
fn manifest_only_and_control_characters_preserve_native_paths() {
    let mut form = Form {
        action: Action::Check,
        manifest: TextEdit::new("season.sfv"),
        ..Form::default()
    };
    assert!(form.job().unwrap().inputs.is_empty());
    let raw = "별\n星\t[DEADBEEF].mkv";
    form.inputs.push(raw.into());
    assert_eq!(model::display(&form.inputs[0]), "별\\n星\\t[DEADBEEF].mkv");
    assert_eq!(form.job().unwrap().inputs[0].as_os_str(), raw);
}

#[test]
fn ambiguous_candidate_blocks_whole_batch_even_with_planned_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut review = Review::default();
    review.edit().action = Action::Remove;
    for name in ["a [00000000].mkv", "b [00000000] [DEADBEEF].mkv"] {
        let path = dir.path().join(name);
        fs::write(&path, []).unwrap();
        review.edit().inputs.push(path);
    }
    let report = jobs::run(
        review.form().job().unwrap(),
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(report.summary[&Status::Ambiguous], 1);
    assert_eq!(report.summary[&Status::Planned], 1);
    review.finish(report);
    assert!(review.apply_count().is_none());
    assert!(review.take_preview().is_none());
}

#[test]
fn form_maps_discovery_recognition_sources_and_output() {
    let mut form = Form {
        action: Action::Verify,
        inputs: vec!["星.mkv".into()],
        recursive: true,
        videos: true,
        workers: 16,
        extended: true,
        candidate: TextEdit::new("2"),
        filename: true,
        require: true,
        literal: TextEdit::new("cbf43926"),
        manifest: TextEdit::new("set.sfv"),
        ..Form::default()
    };
    let job = form.job().unwrap();
    assert_eq!(job.operation, Operation::Verify);
    assert!(job.filters.recursive && job.filters.videos_only);
    assert_eq!(job.workers, 16);
    assert!(matches!(job.recognition, Mode::Extended));
    assert!(job.filename && job.require_tag);
    assert_eq!(job.expected, Some(0xcbf43926));
    assert_eq!(job.manifest, Some("set.sfv".into()));
    assert_eq!(job.select, Some(2));
    form.action = Action::Reformat;
    form.pattern = TextEdit::new("custom");
    form.format = Format::Braces;
    form.lower = true;
    let job = form.job().unwrap();
    assert_eq!(job.operation, Operation::Reformat);
    assert!(matches!(job.recognition, Mode::Custom("custom")));
    assert!(matches!(
        (job.format, job.case),
        (Format::Braces, Case::Lower)
    ));
    assert!(job.expected.is_none() && job.manifest.is_none() && !job.require_tag && !job.filename);
}

#[test]
fn editing_even_then_reverting_discards_authorization() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Show.mkv");
    fs::write(&path, b"123456789").unwrap();
    let mut review = Review::default();
    review.edit().inputs.push(path.clone());
    review.edit().action = Action::Append;
    let report = jobs::run(
        review.form().job().unwrap(),
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(report.results[0].status, Status::Planned);
    review.finish(report);
    assert_eq!(review.apply_count(), Some(1));
    review.edit().recursive = true;
    review.edit().recursive = false;
    assert!(review.take_preview().is_none());
    assert_eq!(fs::read(path).unwrap(), b"123456789");
}
