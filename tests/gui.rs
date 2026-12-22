#![cfg(feature = "gui")]

// Exercise the binary's actual handlers as well as the form mapping.
include!("../src/bin/rencrc-gui/main.rs");

mod temp;

use model::Action;
use rencrc::jobs::Operation;
use rencrc::tags::{Case, Format, Mode};
use std::fs;

#[cfg(feature = "gui-tests")]
mod visual {
    use super::{Action, AtomicBool, State, fs, jobs};
    use gpui::{
        AppContext, Entity, ExternalPaths, FileDropEvent, KeyUpEvent, Keystroke, TestAppContext,
        VisualTestContext, point, px, size,
    };
    use gpui_component::Root;

    // Follow the rendered tab order rather than assuming fixed button positions.
    fn activate(cx: &mut VisualTestContext, label: &str) {
        let mut labels = Vec::new();
        loop {
            let tree = cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                window.debug_a11y_tree_json().unwrap()
            });
            let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
            let id = tree["gpui_focus"].as_str().unwrap_or_default();
            let focused = tree["nodes"][id]["aria"]["label"]
                .as_str()
                .unwrap_or_default();
            if focused == label {
                cx.simulate_keystrokes("space");
                cx.simulate_event(KeyUpEvent {
                    keystroke: Keystroke::parse("space").unwrap(),
                });
                return;
            }
            labels.push(focused.to_owned());
            assert!(
                labels.len() <= tree["frame"]["tab_stop_count"].as_u64().unwrap() as usize,
                "could not focus {label:?}: {labels:?}"
            );
            cx.update(|window, cx| window.focus_next(cx));
        }
    }

    fn preview(state: &mut State) {
        let page = state.page_mut();
        let report = jobs::run(
            page.review.form().job().unwrap(),
            &AtomicBool::new(false),
            |_| {},
        );
        page.review.finish(report);
        page.refresh();
    }

    fn selected_file<'a>(
        cx: &'a mut TestAppContext,
        dir: &tempfile::TempDir,
    ) -> (Entity<State>, &'a mut VisualTestContext) {
        let path = dir.path().join("A [DEADBEEF] [CBF43926].mkv");
        fs::write(&path, b"123456789").unwrap();
        cx.update(gpui_component::init);
        let mut state = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                let mut state = State::new(vec![path], window, cx);
                state.page_mut().review.edit().action = Action::Remove;
                preview(&mut state);
                state
            });
            state = Some(view.clone());
            Root::new(view, window, cx)
        });
        let state = state.unwrap();
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        activate(cx, "Use #2 · this file only");
        state.read_with(cx, |state, cx| {
            let page = state.page();
            assert_eq!(page.review.form().job().unwrap().select, Some(2));
            assert_eq!(page.fields.candidate.read(cx).value(), "2");
        });
        (state, cx)
    }

    #[gpui::test]
    fn clear_then_pick_requires_a_new_choice_before_apply(cx: &mut TestAppContext) {
        let dir = crate::temp::tempdir().unwrap();
        let z = dir.path().join("Z [11111111] [22222222].mkv");
        fs::write(&z, b"abc").unwrap();
        let (state, cx) = selected_file(cx, &dir);
        activate(cx, "Clear (1)");
        activate(cx, "Add files");
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|_| Some(vec![z.clone()]));
        cx.run_until_parked();
        state.update(cx, |state, _| {
            preview(state);
            let review = &mut state.page_mut().review;
            let report = review.report().unwrap();
            assert_eq!(report.results[0].path, z);
            assert_eq!(report.results[0].status, jobs::Status::Ambiguous);
            assert!(report.results[0].destination.is_none());
            assert!(review.take_preview().is_none());
        });
    }

    #[gpui::test]
    fn clear_alone_empties_the_candidate_field(cx: &mut TestAppContext) {
        let dir = crate::temp::tempdir().unwrap();
        let (state, cx) = selected_file(cx, &dir);
        activate(cx, "Clear (1)");
        state.read_with(cx, |state, cx| {
            let page = state.page();
            assert!(page.review.form().inputs.is_empty());
            assert!(page.review.form().candidate.is_empty());
            assert!(page.fields.candidate.read(cx).value().is_empty());
        });
    }

    #[gpui::test]
    fn drop_discards_the_single_file_candidate(cx: &mut TestAppContext) {
        let dir = crate::temp::tempdir().unwrap();
        let (state, cx) = selected_file(cx, &dir);
        let position = point(px(400.), px(400.));
        cx.simulate_event(FileDropEvent::Entered {
            position,
            paths: ExternalPaths(["Z.mkv".into()].into_iter().collect()),
        });
        cx.simulate_event(FileDropEvent::Submit { position });
        state.read_with(cx, |state, _| {
            let job = state.page().review.form().job().unwrap();
            assert_eq!(job.inputs.len(), 2);
            assert_eq!(job.select, None);
        });
    }

    #[gpui::test]
    fn cancelling_preview_and_picker_preserves_same_file_retry(cx: &mut TestAppContext) {
        let dir = crate::temp::tempdir().unwrap();
        let (state, cx) = selected_file(cx, &dir);
        state.update(cx, |state, cx| {
            preview(state);
            assert_eq!(state.page().review.apply_count(), Some(1));
            cx.notify();
        });
        activate(cx, "Cancel");
        state.read_with(cx, |state, _| {
            assert!(state.page().review.apply_count().is_none());
        });
        activate(cx, "Add files");
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();
        state.read_with(cx, |state, _| {
            let retry = state.page().review.form().job().unwrap();
            assert_eq!(retry.select, Some(2));
            let report = jobs::run(retry, &AtomicBool::new(false), |_| {});
            assert_eq!(
                report.results[0].destination,
                Some(dir.path().join("A [DEADBEEF].mkv"))
            );
        });
    }

    #[gpui::test]
    fn extended_recognition_resets_selection(cx: &mut TestAppContext) {
        let dir = crate::temp::tempdir().unwrap();
        let (state, cx) = selected_file(cx, &dir);
        activate(cx, "Extended");
        state.read_with(cx, |state, _| {
            let form = state.page().review.form();
            assert!(form.extended);
            assert_eq!(form.job().unwrap().select, None);
        });
    }

    #[gpui::test]
    fn editing_the_pattern_invalidates_the_number_not_just_the_preview(cx: &mut TestAppContext) {
        let dir = crate::temp::tempdir().unwrap();
        let (state, cx) = selected_file(cx, &dir);
        cx.update(|window, cx| {
            let pattern = state.read(cx).page().fields.pattern.clone();
            pattern.update(cx, |input, cx| input.focus(window, cx));
            window.draw(cx).clear(cx);
        });
        state.read_with(cx, |state, _| {
            assert_eq!(state.page().review.form().job().unwrap().select, Some(2));
        });
        cx.simulate_input("([A-F0-9]{8})");
        state.read_with(cx, |state, _| {
            let form = state.page().review.form();
            assert_eq!(form.pattern, "([A-F0-9]{8})");
            assert_eq!(form.job().unwrap().select, None);
        });
    }
}

#[test]
fn switching_workflows_excludes_hidden_fields() {
    let mut form = Form {
        manifest: "season.sfv".into(),
        inputs: vec!["a.mkv".into()],
        candidate: "1".into(),
        literal: "ZZ".into(),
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
        manifest: "season.sfv".into(),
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
    let dir = crate::temp::tempdir().unwrap();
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
    assert_eq!(report.summary[&jobs::Status::Ambiguous], 1);
    assert_eq!(report.summary[&jobs::Status::Planned], 1);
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
        candidate: "2".into(),
        filename: true,
        require: true,
        literal: "cbf43926".into(),
        manifest: "set.sfv".into(),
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
    form.pattern = "custom".into();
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
    let dir = crate::temp::tempdir().unwrap();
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
    assert_eq!(report.results[0].status, jobs::Status::Planned);
    review.finish(report);
    assert_eq!(review.apply_count(), Some(1));
    review.edit().recursive = true;
    review.edit().recursive = false;
    assert!(review.take_preview().is_none());
    assert_eq!(fs::read(path).unwrap(), b"123456789");
}
