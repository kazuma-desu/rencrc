use rencrc::jobs::{Job, Operation::*, Outcome, Phase, Report, Source, Status::*, apply, run};
use rencrc::tags::{Case, Format};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{fs, io, path::Path};

// Same root policy as tests/files.rs: canonical Windows paths are verbatim.
fn fixture() -> io::Result<tempfile::TempDir> {
    if cfg!(windows) {
        tempfile::tempdir()
    } else {
        tempfile::tempdir_in(std::env::temp_dir().canonicalize()?)
    }
}

fn check(job: Job<'_>) -> Report {
    run(job, &AtomicBool::new(false), |_| {})
}

fn commit(report: Report) -> Report {
    apply(report.preview.unwrap(), &AtomicBool::new(false), |_| {})
}

#[test]
fn season_order_matches_and_pure_operations() -> io::Result<()> {
    let dir = fixture()?;
    let mut paths = Vec::new();
    for n in (1..=12).rev() {
        let path = dir.path().join(format!("{n:02} [CBF43926].mkv"));
        fs::write(&path, b"123456789")?;
        paths.push(path);
    }
    for (op, status) in [
        (Extract, Extracted),
        (Append, Skipped),
        (Remove, Planned),
        (Reformat, Planned),
    ] {
        let mut job = Job::new(op.clone(), paths.clone());
        job.workers = 4;
        job.format = Format::Braces;
        job.case = Case::Lower;
        let report = run(job, &AtomicBool::new(false), |e| {
            assert_ne!(e.phase, Phase::Read)
        });
        assert_eq!(report.summary[&status], 12);
        for (row, path) in report.results.iter().zip(&paths) {
            assert_eq!(&row.path, path);
            assert_eq!(row.calculated, None);
            assert_eq!(row.candidates[0].value, 0xcbf43926);
            assert_eq!(fs::read(path)?, b"123456789");
        }
        if op == Reformat {
            assert_eq!(
                report.results[0].destination,
                Some(dir.path().join("12 {cbf43926}.mkv"))
            );
        }
    }
    fs::write(dir.path().join("cover.jpg"), [])?;
    let report = check(Job::new(Verify, vec![dir.path().into()]));
    assert_eq!(report.exit_code, 0);
    assert_eq!(report.summary[&Matched], 12);
    assert_eq!(report.summary[&Skipped], 1);
    assert_eq!(
        check(Job::new(Calculate, vec![dir.path().into()])).summary[&Calculated],
        13
    );
    dir.close()
}

#[test]
fn season_validated_alias_keeps_first_input_rank() -> io::Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    fs::create_dir(root.join("Extras"))?;
    let z = root.join("z.mkv");
    let a = root.join("a.mkv");
    fs::write(&z, b"123456789")?;
    fs::write(&a, [])?;
    for workers in [1, 4] {
        let mut job = Job::new(Calculate, vec![root.join("Extras/../z.mkv"), a.clone()]);
        job.workers = workers;
        let report = check(job);
        assert_eq!(report.summary[&Calculated], 2);
        assert_eq!((&report.results[0].path, &report.results[1].path), (&z, &a));
    }
    dir.close()
}

#[test]
fn season_explicit_edits_only() -> io::Result<()> {
    let dir = fixture()?;
    let path = dir.path().join("Show--01.mkv");
    let tagged = dir.path().join("Show--01 [CBF43926].mkv");
    fs::write(&path, b"123456789")?;
    let plan = check(Job::new(Append, vec![path.clone()]));
    assert!(!tagged.exists());
    let row = &commit(plan).results[0];
    assert_eq!(
        (&row.path, row.destination.as_ref()),
        (&path, Some(&tagged))
    );
    fs::write(&tagged, [])?;
    assert_eq!(
        check(Job::new(Verify, vec![tagged.clone()])).results[0].status,
        Mismatch
    );
    assert_eq!(fs::read(&tagged)?, b"");
    let replaced = commit(check(Job::new(Replace, vec![tagged])));
    assert_eq!(replaced.results[0].status, Applied);
    assert_eq!(fs::read(dir.path().join("Show--01 [00000000].mkv"))?, b"");
    dir.close()
}

#[test]
fn season_sfv_preview_apply_and_verify_without_paths() -> io::Result<()> {
    let dir = fixture()?;
    let media = dir.path().join("a.mkv");
    let sfv = dir.path().join("list.sfv");
    fs::write(&media, b"123456789")?;
    let plan = check(Job::new(CreateSfv(sfv.clone()), vec![media.clone()]));
    assert!(!sfv.exists());
    assert_eq!(commit(plan).exit_code, 0);
    assert_eq!(fs::read_to_string(&sfv)?, "a.mkv CBF43926\n");
    let mut job = Job::new(Verify, vec![]);
    job.manifest = Some(sfv);
    let report = check(job);
    assert_eq!(report.results[0].path, media);
    assert_eq!(report.results[0].status, Matched);
    dir.close()
}

#[test]
fn sfv_preview_refuses_unrepresentable_names_without_a_token() -> io::Result<()> {
    let dir = fixture()?;
    let output = dir.path().join("list.sfv");
    let valid = dir.path().join("a b");
    fs::write(&valid, [])?;
    for name in [
        ";bad",
        "\u{feff}bad",
        " bad",
        #[cfg(unix)]
        "bad\nname",
        #[cfg(unix)]
        "bad ",
    ] {
        let bad = dir.path().join(name);
        fs::write(&bad, [])?;
        let report = check(Job::new(
            CreateSfv(output.clone()),
            vec![valid.clone(), bad],
        ));
        assert_eq!((report.exit_code, report.results[1].status), (2, Invalid));
        assert_eq!(report.results[0].status, Skipped);
        assert!(report.preview.is_none());
        assert!(!output.try_exists()?);
    }
    dir.close()
}

#[test]
fn cancelled_manifest_job_stops_before_malformed_data() -> io::Result<()> {
    let dir = fixture()?;
    let path = dir.path().join("bad.sfv");
    fs::write(&path, "invalid")?;
    let mut job = Job::new(Verify, vec![]);
    job.manifest = Some(path);
    let report = run(job, &AtomicBool::new(true), |_| {});
    assert_eq!(report.exit_code, 130);
    assert_eq!(report.results[0].status, Cancelled);
    dir.close()
}

#[test]
fn adverse_sfv_rejects_directory_only_output_spellings() -> io::Result<()> {
    let dir = fixture()?;
    let media = dir.path().join("a.mkv");
    fs::write(&media, b"123456789")?;
    let reports = ["new.sfv/", "new.sfv/."].map(|name| {
        let output = dir.path().join(name);
        let report = check(Job::new(CreateSfv(output.clone()), vec![media.clone()]));
        (output, report)
    });
    for (output, report) in reports {
        assert_eq!(report.exit_code, 2, "{output:?}");
        assert!(report.preview.is_none());
        let row = &report.results[0];
        assert_eq!(row.path.as_os_str(), output.as_os_str());
        assert_eq!(
            (row.status, row.bytes, &row.destination),
            (Invalid, 0, &None)
        );
    }
    assert!(!dir.path().join("new.sfv").try_exists()?);
    dir.close()
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn adverse_sfv_checks_original_spelling_before_shortening() -> io::Result<()> {
    let dir = tempfile::tempdir_in(".")?;
    let root = dir.path().canonicalize()?;
    let media = root.join("a.mkv");
    fs::write(&media, b"123456789")?;
    let relative = Path::new(root.file_name().unwrap());
    for base in [root.as_path(), relative] {
        let mut padding = ".//".to_owned();
        loop {
            let output = base.join(format!("{padding}new.sfv"));
            let native = fs::symlink_metadata(&output).unwrap_err();
            if native.kind() == io::ErrorKind::NotFound {
                padding = padding.repeat(2);
                continue;
            }
            assert_eq!(native.raw_os_error(), Some(libc::ENAMETOOLONG));
            let report = check(Job::new(CreateSfv(output.clone()), vec![media.clone()]));
            let row = &report.results[0];
            assert_eq!((report.exit_code, row.status, row.bytes), (2, IoError, 0));
            assert_eq!(row.path.as_os_str(), output.as_os_str());
            assert_eq!(row.error, Some(native.to_string()));
            assert!(report.preview.is_none() && row.destination.is_none());
            break;
        }
        let valid = base.join(".//.///new.sfv");
        let plan = check(Job::new(CreateSfv(valid), vec![media.clone()]));
        assert_eq!(plan.results[0].destination, Some(root.join("new.sfv")));
        assert!(plan.preview.is_some());
        assert!(!root.join("new.sfv").try_exists()?);
    }
    dir.close()
}

#[cfg(unix)]
#[test]
fn adverse_sfv_refuses_invalid_parents_and_occupied_leaves() -> io::Result<()> {
    use std::os::unix::fs::symlink;

    let dir = fixture()?;
    let root = dir.path();
    let media = root.join("a.mkv");
    fs::write(&media, b"original")?;
    fs::write(root.join("keep.sfv"), b"sentinel")?;
    symlink("absent", root.join("dangling"))?;
    symlink("loop", root.join("loop"))?;
    for (name, status, exit) in [
        ("missing/../new.sfv", IoError, 2),
        ("a.mkv/../new.sfv", IoError, 2),
        ("loop/new.sfv", IoError, 2),
        ("dangling/new.sfv", IoError, 2),
        ("keep.sfv", DestinationConflict, 1),
        ("dangling", DestinationConflict, 1),
        (".//a.mkv", DestinationConflict, 1),
    ] {
        let output = root.join(name);
        let report = check(Job::new(CreateSfv(output.clone()), vec![media.clone()]));
        let row = &report.results[0];
        assert_eq!(row.path.as_os_str(), output.as_os_str());
        assert_eq!((row.status, report.exit_code, row.bytes), (status, exit, 0));
        assert!(report.preview.is_none() && row.destination.is_none());
    }
    assert_eq!(fs::read(media)?, b"original");
    assert_eq!(fs::read(root.join("keep.sfv"))?, b"sentinel");
    assert_eq!(fs::read_link(root.join("dangling"))?, Path::new("absent"));
    assert!(!root.join("new.sfv").try_exists()?);
    dir.close()
}

#[test]
fn adverse_sources_one_stream_missing_and_malformed() -> io::Result<()> {
    let dir = fixture()?;
    let path = dir.path().join("a [CBF43926].mkv");
    let sfv = dir.path().join("list.sfv");
    fs::write(&path, b"123456789")?;
    fs::write(&sfv, "a [CBF43926].mkv 00000000\n")?;
    let mut job = Job::new(Verify, vec![path.clone()]);
    job.filename = true;
    job.expected = Some(0xcbf43926);
    job.manifest = Some(sfv.clone());
    let mut reads = vec![];
    let report = run(job.clone(), &AtomicBool::new(false), |e| {
        if e.phase == Phase::Read {
            reads.push((e.bytes, e.total));
        }
    });
    assert_eq!(reads, [(9, 9)]);
    assert_eq!(report.exit_code, 1);
    let row = &report.results[0];
    assert_eq!(row.status, SourceConflict);
    assert_eq!(
        row.comparisons
            .iter()
            .map(|c| (c.source, c.outcome))
            .collect::<Vec<_>>(),
        [
            (Source::Filename(1), Outcome::Match),
            (Source::Literal, Outcome::Match),
            (Source::Manifest, Outcome::Mismatch)
        ]
    );
    assert!(report.preview.is_none());
    fs::write(&sfv, "; empty\n")?;
    let missing = check(job.clone());
    assert_eq!(missing.results[0].status, MissingReference);
    assert_eq!(missing.results[0].comparisons[2].outcome, Outcome::Missing);
    for text in ["a [CBF43926].mkv ZZ\n", "absent.mkv 12345678\n"] {
        fs::write(&sfv, text)?;
        let invalid = check(job.clone());
        assert_eq!(invalid.exit_code, 2);
        assert!(
            invalid.results[0]
                .error
                .as_ref()
                .unwrap()
                .contains("line 1")
        );
    }
    assert_eq!(fs::read(path)?, b"123456789");
    dir.close()
}

#[test]
fn adverse_missing_ambiguous_and_priority() -> io::Result<()> {
    let dir = fixture()?;
    let plain = dir.path().join("plain");
    let many = dir.path().join("[DEADBEEF] title [00000000].mkv");
    fs::write(&plain, [])?;
    fs::write(&many, [])?;
    let mut job = Job::new(Verify, vec![plain]);
    assert_eq!(check(job.clone()).exit_code, 1);
    job.filename = true;
    job.expected = Some(0);
    assert_eq!(check(job.clone()).results[0].status, Matched);
    job.require_tag = true;
    assert_eq!(check(job).results[0].status, MissingTag);
    let mut job = Job::new(Verify, vec![many.clone()]);
    let report = check(job.clone());
    assert_eq!(report.results[0].status, Ambiguous);
    assert_eq!(report.results[0].comparisons[1].outcome, Outcome::Match);
    job.select = Some(2);
    assert_eq!(check(job).exit_code, 0);
    let job = Job::new(Verify, vec![dir.path().join("absent"), many]);
    let result = check(job.clone());
    assert_eq!(result.exit_code, 2);
    assert_eq!(result.summary[&Ambiguous], 1);
    assert_eq!(run(job, &AtomicBool::new(true), |_| {}).exit_code, 130);
    for workers in [0, 17] {
        let mut job = Job::new(Calculate, vec![dir.path().into()]);
        job.workers = workers;
        assert_eq!(check(job).exit_code, 2);
    }
    dir.close()
}

#[test]
fn adverse_stale_preview_and_late_destination() -> io::Result<()> {
    let dir = fixture()?;
    let src = dir.path().join("a [00000000]");
    let dst = dir.path().join("a");
    let sfv = dir.path().join("list.sfv");
    fs::write(&src, [])?;
    for op in [Remove, CreateSfv(sfv.clone())] {
        let plan = check(Job::new(op, vec![src.clone()]));
        fs::rename(&src, dir.path().join("old"))?;
        fs::write(&src, [])?;
        let report = commit(plan);
        assert_eq!(report.exit_code, 1);
        assert_eq!(report.results[0].status, Stale);
        assert!(!dst.exists() && !sfv.exists());
        fs::remove_file(dir.path().join("old"))?;
    }
    let plan = check(Job::new(Remove, vec![src.clone()]));
    fs::write(&dst, "sentinel")?;
    assert_eq!(commit(plan).results[0].status, DestinationConflict);
    assert_eq!(fs::read(dst)?, b"sentinel");
    assert!(src.exists());
    dir.close()
}

#[test]
fn adverse_partial_season_and_cancellation() -> io::Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    let mut paths = vec![];
    for i in 0..24 {
        let path = root.join(format!("{i} [00000000].mkv"));
        fs::write(&path, [i])?;
        paths.push(path);
        if i < 2 {
            fs::write(root.join(format!("{i}.mkv")), b"sentinel")?;
        }
    }
    let plan = check(Job::new(Remove, paths.clone()));
    assert_eq!(plan.summary[&Planned], 22);
    let report = commit(plan);
    assert_eq!(report.exit_code, 1);
    assert_eq!(report.summary[&Applied], 22);
    assert_eq!(report.summary[&DestinationConflict], 2);
    for (i, path) in (0u8..).zip(&paths) {
        let data = fs::read(root.join(format!("{i}.mkv")))?;
        assert_eq!(path.exists(), i < 2);
        if i < 2 {
            assert_eq!(data, b"sentinel");
        } else {
            assert_eq!(data, [i]);
        }
    }
    let cancel = AtomicBool::new(false);
    let plan = check(Job::new(Remove, vec![root.join("0 [00000000].mkv")]));
    assert_eq!(plan.results[0].status, DestinationConflict);
    let big = root.join("big");
    fs::File::create(&big)?.set_len(12 << 20)?;
    let mut job = Job::new(Append, vec![big.clone()]);
    job.buffer_size = 64 << 10;
    let mut progress = vec![];
    let report = run(job, &cancel, |e| {
        if e.phase == Phase::Read {
            progress.push(e.bytes);
            if e.bytes > 4 << 20 {
                cancel.store(true, Ordering::SeqCst);
            }
        }
    });
    assert_eq!(report.exit_code, 130);
    assert_eq!(report.results[0].status, Cancelled);
    assert!(report.preview.is_none());
    assert!(progress.len() <= 6 && progress.last().is_some_and(|n| *n < 12 << 20));
    assert_eq!(fs::metadata(big)?.len(), 12 << 20);
    dir.close()
}

#[test]
fn sfv_cancellation_before_validation_and_after_publication() -> io::Result<()> {
    let dir = fixture()?;
    let paths = ["a", "b"].map(|name| dir.path().join(name));
    for path in &paths {
        fs::write(path, [])?;
    }
    let output = dir.path().join("out.sfv");
    for (phase, expected) in [(Phase::Apply, Cancelled), (Phase::Done, Applied)] {
        let plan = check(Job::new(CreateSfv(output.clone()), paths.to_vec()));
        let flag = AtomicBool::new(false);
        let report = apply(plan.preview.unwrap(), &flag, |event| {
            if event.phase == phase && event.index == 0 {
                flag.store(true, Ordering::SeqCst);
            }
        });
        assert_eq!(report.exit_code, 130);
        assert_eq!(report.summary[&expected], 2);
        assert_eq!(output.try_exists()?, expected == Applied);
    }
    assert_eq!(fs::read(output)?, b"a 00000000\nb 00000000\n");
    dir.close()
}

#[test]
fn adverse_apply_cancellation_retains_completed() -> io::Result<()> {
    let dir = fixture()?;
    let paths = ["a [00000000]", "b [00000000]"].map(|p| dir.path().join(Path::new(p)));
    for p in &paths {
        fs::write(p, [])?;
    }
    let cancel = AtomicBool::new(false);
    let plan = check(Job::new(Remove, paths.to_vec()));
    let report = apply(plan.preview.unwrap(), &cancel, |e| {
        if e.status == Some(Applied) {
            cancel.store(true, Ordering::SeqCst);
        }
    });
    assert_eq!(report.exit_code, 130);
    assert_eq!(report.summary[&Applied], 1);
    assert_eq!(report.summary[&Cancelled], 1);
    assert!(dir.path().join("a").exists() && paths[1].exists());
    dir.close()
}

#[test]
fn adverse_no_selection_and_no_partial_manifest() -> io::Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    assert_eq!(check(Job::new(Calculate, vec![root.into()])).exit_code, 1);
    let a = root.join("a [DEADBEEF]");
    fs::write(&a, [])?;
    let sfv = root.join("out.sfv");
    let plan = check(Job::new(
        CreateSfv(sfv.clone()),
        vec![a.clone(), root.join("missing")],
    ));
    assert_eq!(plan.exit_code, 2);
    assert!(plan.preview.is_none());
    let plan = check(Job::new(CreateSfv(sfv.clone()), vec![a.clone()]));
    fs::write(&sfv, "keep")?;
    assert_eq!(commit(plan).results[0].status, DestinationConflict);
    assert_eq!(fs::read(sfv)?, b"keep");
    let mut job = Job::new(Verify, vec![a.clone(), root.join("missing")]);
    job.workers = 16;
    let cancel = AtomicBool::new(false);
    let result = run(job, &cancel, |event| {
        if event.phase == Phase::Done && event.status == Some(Mismatch) {
            cancel.store(true, Ordering::SeqCst);
        }
    });
    assert_eq!(result.summary[&Mismatch], 1);
    assert_eq!(result.summary[&IoError], 1);
    assert_eq!(result.exit_code, 130);
    dir.close()
}

#[test]
fn adverse_leading_group_requires_selection_even_when_matching() -> io::Result<()> {
    let dir = fixture()?;
    let path = dir.path().join("[00000000] title.mkv");
    fs::write(&path, [])?;
    let mut job = Job::new(Verify, vec![path]);
    let row = &check(job.clone()).results[0];
    assert_eq!(row.status, Ambiguous);
    assert_eq!(row.comparisons[0].outcome, Outcome::Match);
    job.select = Some(1);
    assert_eq!(check(job).exit_code, 0);
    dir.close()
}

#[test]
fn season_workers_bound_order_and_terminal_events() -> io::Result<()> {
    let dir = fixture()?;
    let mut paths = vec![];
    for n in (0..20).rev() {
        let p = dir.path().join(n.to_string());
        fs::write(&p, [n])?;
        paths.push(p);
    }
    let mut job = Job::new(Calculate, paths.clone());
    job.workers = 3;
    let mut active = std::collections::HashSet::new();
    let mut completed = vec![];
    let result = run(job, &AtomicBool::new(false), |e| {
        assert_eq!(e.path, paths[e.index]);
        match e.phase {
            Phase::Start => {
                assert!(active.insert(e.index));
                assert!(active.len() <= 3);
            }
            Phase::Read => assert_eq!((e.bytes, e.total), (1, 1)),
            Phase::Done => {
                assert!(active.remove(&e.index));
                assert_eq!(e.status, Some(Calculated));
                completed.push(e.index);
            }
            Phase::Apply => panic!("calculate cannot write"),
        }
    });
    completed.sort();
    assert_eq!(completed, (0..20).collect::<Vec<_>>());
    assert!(active.is_empty());
    assert_eq!(
        result
            .results
            .into_iter()
            .map(|r| r.path)
            .collect::<Vec<_>>(),
        paths
    );
    dir.close()
}
