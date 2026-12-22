#![cfg(all(feature = "cli", feature = "tui", feature = "gui"))]

#[path = "../src/bin/rencrc-gui/model.rs"]
pub mod gui;
#[path = "../src/bin/rencrc-tui/form.rs"]
pub mod tui;

use gui::Action::{self, *};
use rencrc::jobs::Outcome::Mismatch as Disagree;
use rencrc::{
    jobs::{self, Job, Operation as Op, Outcome::Match, Source::*, Status::*},
    tags::{Case, Format, Mode},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command, sync::atomic::AtomicBool};
use tui::Field;

mod temp;

const CRC: u32 = 0xcbf4_3926;
const PLAIN: &str = "--apply 星;$(echo) [x].mkv";
const TAGGED: &str = "--apply 星;$(echo) [x] [CBF43926].mkv";
const CUSTOM: &str = "Show #11111111 #deadbeef.mkv";
const PATTERN: &str = "#([a-f0-9]{8})";
const SFV: &str = "season list.sfv";
type Disk = BTreeMap<String, Vec<u8>>;

fn snapshot(root: &Path) -> Disk {
    fs::read_dir(root)
        .unwrap()
        .map(|entry| {
            let file = entry.unwrap();
            assert!(file.file_type().unwrap().is_file());
            let name = file.file_name().into_string().unwrap();
            (name, fs::read(file.path()).unwrap())
        })
        .collect()
}

fn forms(action: Action, root: &Path, job: &mut Job<'static>) -> (tui::Form, gui::Form) {
    let sfv = root.join(SFV);
    let mut t = tui::Form::new(job.inputs.clone());
    for _ in Action::ALL.iter().take_while(|&&a| a != action) {
        t.step(Field::Operation, true);
    }
    let mut g = gui::Form {
        action,
        inputs: job.inputs.clone(),
        ..Default::default()
    };
    g.manifest = sfv.to_str().unwrap().into();
    if matches!(action, Verify | Check) {
        t.manifest = g.manifest.clone();
        job.manifest = Some(sfv);
    }
    match action {
        Verify => {
            t.step(Field::Filename, true);
            t.expected = "cbf43926".into();
            g.filename = true;
            g.literal = t.expected.clone();
            job.filename = true;
            job.expected = Some(CRC);
        }
        Replace => {
            t.step(Field::Recognition, false);
            t.pattern = PATTERN.into();
            t.selection = "2".into();
            g.pattern = PATTERN.into();
            g.candidate = "2".into();
            job.recognition = Mode::Custom(PATTERN);
            job.select = Some(2);
        }
        Reformat => {
            t.step(Field::Style, false);
            t.step(Field::Lowercase, true);
            g.format = Format::Braces;
            g.lower = true;
            job.format = Format::Braces;
            job.case = Case::Lower;
        }
        Create => {
            t.output = g.manifest.clone();
            job.operation = Op::CreateSfv(root.join(SFV));
        }
        Calculate | Extract | Append | Remove | Check => {}
    }
    (t, g)
}

#[test]
fn nine_workflows_agree_on_results_and_exact_files() {
    for action in Action::ALL {
        exercise(action, false);
    }
}

#[test]
fn malformed_sfv_cannot_report_success() {
    exercise(Check, true);
}

fn exercise(action: Action, malformed: bool) {
    const FIXED: &str = "Show #11111111 #CBF43926.mkv";
    const WRONG: &str = "Show [DEADBEEF].mkv";
    const STYLED: &str = "Show {deadbeef}.mkv";
    let create = Op::CreateSfv(SFV.into());
    let checked = (!malformed).then_some(CRC);
    let (operation, op, input, destination, crc) = match action {
        Calculate => ("calculate", Op::Calculate, PLAIN, None, Some(CRC)),
        Extract => ("extract", Op::Extract, TAGGED, None, None),
        Verify => ("verify", Op::Verify, TAGGED, None, Some(CRC)),
        Append => ("append", Op::Append, PLAIN, Some(TAGGED), Some(CRC)),
        Remove => ("remove", Op::Remove, TAGGED, Some(PLAIN), None),
        Replace => ("replace", Op::Replace, CUSTOM, Some(FIXED), Some(CRC)),
        Reformat => ("reformat", Op::Reformat, WRONG, Some(STYLED), None),
        Create => ("sfv_create", create, PLAIN, Some(SFV), Some(CRC)),
        Check => ("sfv_verify", Op::Verify, PLAIN, None, checked),
    };
    let reported = if malformed { SFV } else { input };
    // Manifest rows and the manifest a job writes are canonical paths, which
    // on Windows carry the verbatim prefix; other rows keep the input spelling.
    let expected = |root: &Path| {
        let canonical = root.canonicalize().unwrap();
        let path = if action == Check && !malformed {
            canonical.join(reported)
        } else {
            root.join(reported)
        };
        let dest = destination.map(|name| {
            if action == Create {
                canonical.join(name)
            } else {
                root.join(name)
            }
        });
        (path, dest)
    };
    let manifest = format!("{PLAIN} CBF43926\n").into_bytes();
    let mut before = Disk::from([
        (input.into(), b"123456789".to_vec()),
        ("keep.txt".into(), b"sentinel".to_vec()),
    ]);
    match action {
        Verify => before.insert(SFV.into(), format!("{TAGGED} 00000000\n").into_bytes()),
        Check if malformed => before.insert(SFV.into(), b"bad CRC\n".to_vec()),
        Check => before.insert(SFV.into(), manifest.clone()),
        _ => None,
    };
    let mut after = before.clone();
    if action == Create {
        after.insert(SFV.into(), manifest);
    } else if let Some(name) = destination {
        let bytes = after.remove(input).unwrap();
        after.insert(name.into(), bytes);
    }
    let fresh = || {
        let dir = temp::tempdir().unwrap();
        for (name, bytes) in &before {
            fs::write(dir.path().join(name), bytes).unwrap();
        }
        assert_eq!(snapshot(dir.path()), before);
        dir
    };

    let dir = fresh();
    let root = dir.path();
    let mut rows = vec![];
    for apply in [false, true] {
        let mode = match (apply, destination) {
            (true, None) => break,
            (true, Some(_)) => "apply",
            (false, Some(_)) => "preview",
            (false, None) => "read",
        };
        let mut cli = Command::new(env!("CARGO_BIN_EXE_rencrc"));
        cli.current_dir(root)
            .args(operation.split('_'))
            .arg("--json");
        match action {
            Verify => cli.args(["--filename", "--expected", "cbf43926", "--sfv", SFV]),
            Replace => cli.args(["--pattern", PATTERN, "--select", "2"]),
            Reformat => cli.args(["--format", "braces", "--lowercase"]),
            Create | Check => cli.arg(root.join(SFV)),
            Calculate | Extract | Append | Remove => &mut cli,
        };
        if apply {
            cli.arg("--apply");
        }
        if action != Check {
            cli.args(["--", input]);
        }
        let (status, label, exit) = match action {
            Calculate => (Calculated, "calculated", 0),
            Extract => (Extracted, "extracted", 0),
            Verify => (SourceConflict, "source_conflict", 1),
            Check if malformed => (Invalid, "invalid", 2),
            Check => (Matched, "matched", 0),
            _ if apply => (Applied, "applied", 0),
            _ => (Planned, "planned", 0),
        };
        let output = cli.output().unwrap();
        assert_eq!(output.status.code(), Some(i32::from(exit)), "{output:?}");
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        eprintln!("{result}");
        assert_eq!(result["version"], 1);
        assert_eq!(result["operation"], operation);
        assert_eq!(result["mode"], mode);
        assert_eq!(result["exit_code"], exit);
        assert_eq!(result["summary"], json!({(label): 1}));
        assert_eq!(result["results"].as_array().unwrap().len(), 1);
        let row = &result["results"][0];
        let (path, dest) = expected(root);
        assert_eq!(row["path"], json!(path));
        assert_eq!(row.get("destination"), Some(&json!(dest)));
        assert_eq!(row["status"], label);
        let error = (exit != 0).then_some(label);
        assert_eq!(row.get("error_code"), Some(&json!(error)));
        let hex = crc.map(|v| format!("{v:08X}"));
        assert_eq!(row.get("calculated"), Some(&json!(hex)));
        assert_eq!(&snapshot(root), if apply { &after } else { &before });
        rows.push((status, exit, row.clone()));
    }
    dir.close().unwrap();

    for surface in ["library", "terminal", "desktop"] {
        let dir = fresh();
        let root = dir.path();
        let paths = (action != Check).then(|| root.join(input));
        let mut direct = Job::new(op.clone(), paths.into_iter().collect());
        let (terminal, desktop) = forms(action, root, &mut direct);
        let job = match surface {
            "terminal" => terminal.job().unwrap(),
            "desktop" => desktop.job().unwrap(),
            "library" => direct.clone(),
            _ => unreachable!(),
        };
        assert_eq!(job.operation, direct.operation);
        let cancel = AtomicBool::new(false);
        let mut report = jobs::run(job, &cancel, |_| {});
        for &(status, exit, ref cli) in &rows {
            if status == Applied {
                report = jobs::apply(report.preview.take().unwrap(), &cancel, |_| {});
            }
            eprintln!("{surface} {operation} {:?}", report.results);
            assert_eq!(report.exit_code, exit);
            assert_eq!(report.summary, BTreeMap::from([(status, 1)]));
            assert_eq!(report.preview.is_some(), status == Planned);
            assert_eq!(report.results.len(), 1);
            let row = &report.results[0];
            let (path, dest) = expected(root);
            assert_eq!(row.path, path);
            assert_eq!(row.destination, dest);
            assert_eq!(row.status, status);
            assert_eq!(row.calculated, crc);
            check_references(action, row, cli);
            let expected = if status == Applied { &after } else { &before };
            assert_eq!(&snapshot(root), expected);
        }
        dir.close().unwrap();
    }
}

fn check_references(action: Action, row: &jobs::FileResult, cli: &Value) {
    let tags: &[u32] = match action {
        Extract | Verify | Remove => &[CRC],
        Replace => &[0x11111111, 0xdeadbeef],
        Reformat => &[0xdeadbeef],
        Calculate | Append | Create | Check => &[],
    };
    let candidates = cli["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), tags.len());
    assert_eq!(row.candidates.len(), tags.len());
    for ((tag, wire), value) in row.candidates.iter().zip(candidates).zip(tags) {
        assert_eq!(tag.value, *value);
        assert_eq!(wire["value"], format!("{value:08X}"));
        assert_eq!(wire["span"], json!(tag.span));
        assert_eq!(wire["digits"], json!(tag.digits));
    }
    let checks = match action {
        Verify => vec![
            (Filename(1), CRC, Match, "filename", Some(1), "match"),
            (Literal, CRC, Match, "literal", None, "match"),
            (Manifest, 0, Disagree, "manifest", None, "mismatch"),
        ],
        Check if row.status == Matched => {
            vec![(Manifest, CRC, Match, "manifest", None, "match")]
        }
        _ => vec![],
    };
    let comparisons = cli["comparisons"].as_array().unwrap();
    assert_eq!(comparisons.len(), checks.len());
    assert_eq!(row.comparisons.len(), checks.len());
    for (i, (src, crc, result, source, candidate, outcome)) in checks.into_iter().enumerate() {
        let c = &row.comparisons[i];
        assert_eq!((c.source, c.expected, c.outcome), (src, Some(crc), result));
        let expected = json!({
            "source": source, "candidate": candidate,
            "expected": format!("{crc:08X}"), "outcome": outcome
        });
        assert_eq!(comparisons[i], expected);
    }
}
