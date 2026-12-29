#![cfg(feature = "gui")]

// Exercise the binary's actual handlers as well as the form mapping.
include!("../src/bin/rencrc-gui/main.rs");

mod temp;

use model::Action;
use rencrc::jobs::Operation;
use rencrc::tags::{Case, Format, Mode};
use std::{collections::BTreeMap, fs};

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
    fn added_folder_lists_before_run_and_follows_the_options(cx: &mut TestAppContext) {
        let dir = crate::temp::tempdir().unwrap();
        let show = dir.path().join("Show");
        crate::write(&show, &[("Season 1/a.mkv", 1), ("cover.jpg", 1)]);
        cx.update(gpui_component::init);
        let mut state = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| State::new(vec![], window, cx));
            state = Some(view.clone());
            Root::new(view, window, cx)
        });
        let state = state.unwrap();
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        let names = |cx: &VisualTestContext| {
            state.read_with(cx, |state, _| {
                let page = state.page();
                assert!(page.listing.is_none() && page.review.report().is_none());
                crate::names(&page.tree, &page.shown)
            })
        };
        state.update_in(cx, |state, window, cx| {
            state.add(vec![show.clone()], window, cx);
        });
        cx.run_until_parked();
        assert_eq!(names(cx), ["Show", "Season 1", "cover.jpg"]);
        let excluded = |cx: &VisualTestContext| {
            state.read_with(cx, |state, _| state.page().tree.totals().excluded)
        };
        assert_eq!(excluded(cx), 0);
        activate(cx, "Options");
        activate(cx, "Video only");
        cx.run_until_parked();
        assert_eq!(names(cx), ["Show", "Season 1", "cover.jpg"]);
        assert_eq!(excluded(cx), 1);
        // The keyboard opens a folder, and a new listing keeps it open.
        cx.update(|window, cx| {
            let focus = state.read(cx).focus.clone();
            focus.focus(window, cx);
        });
        cx.simulate_keystrokes("down right");
        activate(cx, "Video only");
        cx.run_until_parked();
        assert_eq!(names(cx), ["Show", "Season 1", "a.mkv", "cover.jpg"]);
        activate(cx, "Remove Show");
        cx.run_until_parked();
        assert!(names(cx).is_empty());
        state.read_with(cx, |state, _| {
            assert!(state.page().review.form().inputs.is_empty());
        });
    }

    #[gpui::test]
    fn rejected_job_replaces_the_tree_under_a_selected_file(cx: &mut TestAppContext) {
        let dir = crate::temp::tempdir().unwrap();
        let show = dir.path().join("Show");
        crate::write(&show, &[("a.mkv", 1), ("b.mkv", 1)]);
        let taken = dir.path().join("taken.sfv");
        fs::write(&taken, "").unwrap();
        cx.update(gpui_component::init);
        let mut state = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| State::new(vec![show], window, cx));
            state = Some(view.clone());
            Root::new(view, window, cx)
        });
        let state = state.unwrap();
        cx.run_until_parked();
        state.update_in(cx, |state, window, cx| {
            state.select(2, window, cx);
            assert_eq!(state.page().selected, Some(2));
            let form = state.page_mut().review.edit();
            form.action = Action::Create;
            form.manifest = taken.to_str().unwrap().into();
            preview(state);
            let page = state.page();
            assert_eq!(crate::names(&page.tree, &page.shown), ["taken.sfv"]);
            assert_eq!(page.selected, Some(0));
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

fn write(root: &std::path::Path, files: &[(&str, usize)]) {
    for (name, len) in files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![b'x'; *len]).unwrap();
    }
}

fn listed(root: &std::path::Path, options: files::Options) -> Tree {
    let inputs = [root.to_owned()];
    let listing = files::list(&inputs, options, || false, |_| {});
    Tree::build(&inputs, &listing, &[], None)
}

fn names(tree: &Tree, shown: &[usize]) -> Vec<String> {
    let nodes = tree.nodes();
    shown.iter().map(|&i| tree::name(&nodes[i].path)).collect()
}

const ALL: files::Options = files::Options {
    recursive: true,
    videos_only: false,
};

#[test]
fn tree_opens_one_level_and_adds_up_folders() {
    let dir = temp::tempdir().unwrap();
    let root = dir.path().join("Show");
    write(
        &root,
        &[
            ("Season 1/a.mkv", 30),
            ("Season 1/b.mkv", 10),
            ("c.mkv", 60),
        ],
    );
    write(&root, &[("cover.jpg", 5)]);
    let videos = files::Options {
        videos_only: true,
        ..ALL
    };
    let mut tree = listed(&root, videos);
    let shown = tree.visible("", None);
    assert_eq!(
        names(&tree, &shown),
        ["Show", "Season 1", "c.mkv", "cover.jpg"]
    );
    let totals = tree.nodes()[0].totals.clone();
    assert_eq!((totals.files, totals.size, totals.excluded), (3, 100, 1));
    tree.toggle(1);
    assert_eq!(tree.visible("", None).len(), 6);
    let excluded = tree.visible("", Some(Only::Excluded));
    assert_eq!(names(&tree, &excluded), ["Show", "cover.jpg"]);
}

#[test]
fn progress_climbs_to_every_folder_and_cancelled_files_are_not_done() {
    use jobs::Status::*;
    let dir = temp::tempdir().unwrap();
    let root = dir.path().join("Show");
    write(
        &root,
        &[
            ("Season 1/a.mkv", 30),
            ("Season 1/b.mkv", 10),
            ("c.mkv", 60),
        ],
    );
    let inputs = [root.clone()];
    let job = jobs::Job::new(Operation::Calculate, inputs.to_vec());
    let mut job = job;
    job.filters = ALL;
    let mut tree = Tree::default();
    let plan = |listing: &files::Selection, rows: &[jobs::FileResult]| {
        tree = Tree::build(&inputs, listing, rows, None);
    };
    let _ = jobs::run_with_plan(job, &AtomicBool::new(false), plan, |_| {});
    let tick = |bytes, total, status| Tick {
        bytes,
        total,
        status,
    };
    assert_eq!(tree.tick(0, tick(15, 30, None)), 15);
    assert_eq!(tree.current(1).unwrap().path, root.join("Season 1/a.mkv"));
    let season = |tree: &Tree| tree.nodes()[1].totals.clone();
    assert_eq!((season(&tree).read, season(&tree).done), (15, 0));
    assert!((tree.nodes()[0].totals.fraction(true) - 0.15).abs() < 1e-6);
    assert_eq!(tree.tick(0, tick(30, 30, Some(Matched))), 15);
    // Skipped without being read: finished, but nothing was read.
    assert_eq!(tree.tick(1, tick(0, 0, Some(Skipped))), 0);
    assert_eq!((season(&tree).read, season(&tree).done), (40, 2));
    tree.tick(2, tick(20, 60, None));
    tree.tick(2, tick(20, 60, Some(Cancelled)));
    let all = tree.nodes()[0].totals.clone();
    assert_eq!((all.read, all.done, all.files), (60, 2, 3));
    let outcomes = BTreeMap::from([(Matched, 1), (Skipped, 1), (Cancelled, 1)]);
    assert_eq!(all.outcomes, outcomes);
    // Applying moves an outcome instead of counting the file twice.
    tree.tick(0, tick(30, 30, Some(Applied)));
    let all = &tree.nodes()[0].totals;
    assert_eq!((all.done, all.outcomes.get(&Matched)), (2, None));
}

#[test]
fn filters_open_folders_and_keep_a_named_folder_whole() {
    let dir = temp::tempdir().unwrap();
    let root = dir.path().join("Show");
    write(
        &root,
        &[
            ("Season 1/a.mkv", 1),
            ("Season 2/a.mkv", 1),
            ("Season 2/b.mkv", 1),
        ],
    );
    let tree = listed(&root, ALL);
    let shown = tree.visible("b.mkv", None);
    assert_eq!(names(&tree, &shown), ["Show", "Season 2", "b.mkv"]);
    let shown = tree.visible("season 2", None);
    assert_eq!(names(&tree, &shown), ["Show", "Season 2", "a.mkv", "b.mkv"]);
    assert_eq!(tree.visible("", None).len(), 3);
}

#[test]
fn inputs_keep_their_order_and_only_they_can_be_removed() {
    let dir = temp::tempdir().unwrap();
    write(
        dir.path(),
        &[("z/1.mkv", 1), ("a/2.mkv", 1), ("a/3.mkv", 1)],
    );
    let inputs = ["z", "a"].map(|name| dir.path().join(name));
    let listing = files::list(&inputs, ALL, || false, |_| {});
    let mut tree = Tree::build(&inputs, &listing, &[], None);
    let shown = tree.visible("", None);
    assert_eq!(names(&tree, &shown), ["z", "1.mkv", "a", "2.mkv", "3.mkv"]);
    assert!(tree.inputs_at(1).is_empty());
    assert_eq!(tree.inputs_at(0), [inputs[0].clone()]);
    tree.remove(0);
    let shown = tree.visible("", None);
    assert_eq!(names(&tree, &shown), ["a", "2.mkv", "3.mkv"]);
    assert_eq!((tree.parent(2), tree.totals().files), (Some(0), 2));
}

#[test]
fn stopped_listing_marks_its_folder() {
    let dir = temp::tempdir().unwrap();
    write(dir.path(), &[("a/1.mkv", 1), ("b/2.mkv", 1)]);
    let inputs = ["a", "b"].map(|name| dir.path().join(name));
    let seen = std::cell::Cell::new(0);
    let listing = files::list(&inputs, ALL, || seen.get() == 2, |n| seen.set(n));
    let tree = Tree::build(&inputs, &listing, &[], None);
    let partial: Vec<_> = tree.nodes().iter().map(|n| n.partial).collect();
    assert_eq!(partial, [false, false, true]);
}

#[test]
fn manifest_entries_hang_off_the_manifest_folder() {
    let dir = temp::tempdir().unwrap();
    write(dir.path(), &[("Season 1/a.mkv", 1), ("b.mkv", 1)]);
    let manifest = dir.path().join("all.sfv");
    fs::write(&manifest, "Season 1/a.mkv 00000000\nb.mkv 00000000\n").unwrap();
    let form = Form {
        action: Action::Check,
        manifest: manifest.to_str().unwrap().into(),
        ..Form::default()
    };
    let tree = planned(form);
    let folder = tree::name(&dir.path().canonicalize().unwrap());
    let shown = tree.visible("", None);
    assert_eq!(names(&tree, &shown), [folder.as_str(), "Season 1", "b.mkv"]);
    assert_eq!(tree.nodes()[0].totals.files, 2);
}

/// The tree a real worker sends for this form, with its final report applied.
fn planned(form: Form) -> Tree {
    let inputs = form.inputs.clone();
    let (sender, requests) = mpsc::channel();
    let request = Request {
        index: 0,
        cancel: Arc::new(AtomicBool::new(false)),
        work: Work::Run(Box::new(form)),
    };
    assert!(sender.send(request).is_ok());
    drop(sender);
    let (updates, received) = async_channel::unbounded();
    worker(requests, updates);
    let mut tree = None;
    while let Ok(update) = received.try_recv() {
        match update {
            Update::Planned(_, plan) => tree = Some(plan),
            Update::Finished(_, report) => {
                tree.as_mut().unwrap().sync(&inputs, &report.unwrap());
            }
            _ => {}
        }
    }
    tree.unwrap()
}

#[test]
fn run_lists_again_and_finishes_with_every_outcome() {
    let dir = temp::tempdir().unwrap();
    write(dir.path(), &[("gone.mkv", 1), ("Season 1/a.mkv", 1)]);
    assert_eq!(listed(dir.path(), ALL).totals().files, 2);
    fs::remove_file(dir.path().join("gone.mkv")).unwrap();
    write(dir.path(), &[("Season 1/new.mkv", 7)]);
    let tree = planned(Form {
        inputs: vec![dir.path().to_owned()],
        ..Form::default()
    });
    let shown = tree.visible("mkv", None);
    assert_eq!(names(&tree, &shown)[1..], ["Season 1", "a.mkv", "new.mkv"]);
    let totals = &tree.nodes()[0].totals;
    assert_eq!((totals.done, totals.read), (2, 8));
    let outcomes = BTreeMap::from([(jobs::Status::Calculated, 2)]);
    assert_eq!(totals.outcomes, outcomes);
}

#[test]
fn job_summary_shows_size_speed_and_time_left() {
    let mut meter = Meter::default();
    let start = Instant::now();
    meter.add(start, 0);
    meter.add(start + Duration::from_secs(2), 1_280_000_000);
    let mut totals = tree::Totals {
        files: 1_200,
        done: 24,
        size: 12_000_000_000,
        read: 3_040_000_000,
        ..Default::default()
    };
    assert_eq!(
        meter.summary(&totals, true),
        "3.0 / 12.0 GB · 640.0 MB/s · 14 s left"
    );
    assert_eq!(meter.summary(&totals, false), "24 / 1,200 files");
    totals.size = 0;
    assert_eq!(meter.summary(&totals, true), "24 / 1,200 files");
}
