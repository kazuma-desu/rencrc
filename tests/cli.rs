mod temp;

use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs, io,
    path::Path,
    process::{Command, Output},
    sync::LazyLock,
};

const BIN: &str = env!("CARGO_BIN_EXE_rencrc");

fn command(dir: &Path) -> Command {
    let mut command = Command::new(BIN);
    command.current_dir(dir);
    command
}

static SCHEMA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../docs/result-v1.schema.json")).unwrap());
static CRC: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("^[0-9A-F]{8}$").unwrap());

// Validate the schema vocabulary used by this contract without another dependency.
// An unsupported keyword is a test failure, not a quietly ignored constraint.
fn conforms(schema: &Value, value: &Value) -> bool {
    let properties = schema["properties"].as_object();
    schema
        .as_object()
        .unwrap()
        .iter()
        .all(|(key, rule)| match key.as_str() {
            "$schema" | "$defs" | "title" | "description" | "properties" => true,
            "$ref" => conforms(
                SCHEMA
                    .pointer(rule.as_str().unwrap().strip_prefix('#').unwrap())
                    .unwrap(),
                value,
            ),
            "const" => value == rule,
            "enum" => rule.as_array().unwrap().contains(value),
            "oneOf" => {
                rule.as_array()
                    .unwrap()
                    .iter()
                    .filter(|s| conforms(s, value))
                    .count()
                    == 1
            }
            "minimum" => value.as_i64().is_none_or(|n| n >= rule.as_i64().unwrap()),
            "maximum" => value.as_i64().is_none_or(|n| n <= rule.as_i64().unwrap()),
            "pattern" => value.as_str().is_none_or(|s| {
                assert_eq!(CRC.as_str(), rule.as_str().unwrap());
                CRC.is_match(s)
            }),
            "type" => {
                let actual = match value {
                    Value::Null => "null",
                    Value::Bool(_) => "boolean",
                    Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
                    Value::Number(_) => "number",
                    Value::String(_) => "string",
                    Value::Array(_) => "array",
                    Value::Object(_) => "object",
                };
                rule == actual
                    || rule
                        .as_array()
                        .is_some_and(|types| types.iter().any(|t| t == actual))
            }
            "required" => value.as_object().is_none_or(|obj| {
                rule.as_array()
                    .unwrap()
                    .iter()
                    .all(|k| obj.contains_key(k.as_str().unwrap()))
            }),
            "items" => value
                .as_array()
                .is_none_or(|a| a.iter().all(|v| conforms(rule, v))),
            "propertyNames" => value
                .as_object()
                .is_none_or(|obj| obj.keys().all(|k| conforms(rule, &json!(k)))),
            "additionalProperties" => value.as_object().is_none_or(|obj| {
                obj.iter().all(|(k, v)| {
                    if let Some(property) = properties.and_then(|p| p.get(k)) {
                        conforms(property, v)
                    } else {
                        rule.as_bool().unwrap_or_else(|| conforms(rule, v))
                    }
                })
            }),
            _ => panic!("unhandled schema keyword: {key}"),
        })
}

fn checked(output: Output, code: i32) -> Value {
    let result: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&output.stderr)));
    assert!(!output.stdout.contains(&0x1b));
    assert_eq!(output.status.code(), Some(code), "{result}");
    assert!(conforms(&SCHEMA, &result), "schema violation: {result}");
    assert_eq!(result["exit_code"], code);
    let mut counts = BTreeMap::new();
    for row in result["results"].as_array().unwrap() {
        *counts.entry(row["status"].as_str().unwrap()).or_insert(0) += 1;
    }
    assert_eq!(result["summary"], json!(counts));
    result
}

fn json_job(dir: &Path, args: &[&str], code: i32) -> Value {
    checked(
        command(dir).args(args).arg("--json").output().unwrap(),
        code,
    )
}

#[test]
fn filename_and_sfv_disagree_without_hiding_either_comparison() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let path = "Show--01 [CBF43926].mkv";
    fs::write(dir.path().join(path), b"123456789")?;
    fs::write(dir.path().join("list.sfv"), format!("{path} 00000000\n"))?;
    let result = json_job(
        dir.path(),
        &["verify", path, "--filename", "--sfv", "list.sfv"],
        1,
    );
    assert_eq!(result["results"][0]["status"], "source_conflict");
    let comparisons = &result["results"][0]["comparisons"];
    assert_eq!(comparisons[0]["source"], "filename");
    assert_eq!(comparisons[0]["outcome"], "match");
    assert_eq!(comparisons[1]["source"], "manifest");
    assert_eq!(comparisons[1]["outcome"], "mismatch");
    dir.close()
}

#[test]
fn edits_preview_apply_and_restore_exact_names() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    let name = "Show--01.mkv";
    let tagged = "Show--01 [CBF43926].mkv";
    let wrong = "Show--01 [00000000].mkv";
    let reformatted = "Show--01 (cbf43926).mkv";
    fs::write(root.join(name), b"123456789")?;
    let preview = json_job(root, &["append", "."], 0);
    assert_eq!(preview["mode"], "preview");
    assert_eq!(
        preview["results"][0]["destination"],
        root.join(tagged).to_str().unwrap()
    );
    assert!(!root.join(tagged).exists());
    assert_eq!(fs::read(root.join(name))?, b"123456789");
    let applied = json_job(root, &["append", ".", "--apply"], 0);
    assert_eq!(applied["mode"], "apply");
    assert_eq!(applied["summary"], json!({"applied": 1}));
    assert!(!root.join(name).exists());
    assert_eq!(fs::read(root.join(tagged))?, b"123456789");
    let verified = json_job(root, &["verify", "."], 0);
    assert_eq!(verified["summary"], json!({"matched": 1}));
    fs::rename(root.join(tagged), root.join(wrong))?;
    let mismatch = json_job(root, &["verify", "."], 1);
    assert_eq!(mismatch["results"][0]["error_code"], "mismatch");
    let replaced = json_job(root, &["replace", wrong, "--apply"], 0);
    assert_eq!(replaced["results"][0]["candidates"][0]["value"], "00000000");
    assert_eq!(replaced["results"][0]["calculated"], "CBF43926");
    assert!(root.join(tagged).is_file());
    json_job(
        root,
        &[
            "reformat",
            tagged,
            "--format",
            "parentheses",
            "--lowercase",
            "--apply",
        ],
        0,
    );
    assert!(root.join(reformatted).is_file());
    json_job(root, &["remove", ".", "--apply"], 0);
    assert_eq!(fs::read(root.join(name))?, b"123456789");
    assert_eq!(fs::read_dir(root)?.count(), 1);
    dir.close()
}

#[test]
fn discovery_patterns_and_manifest_use_shared_file_policy() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("Extras"))?;
    let name = "Extras/a-CBF43926.mkv";
    fs::write(root.join(name), b"123456789")?;
    fs::write(root.join("Extras/a-CBF43926.en.srt"), b"subtitle")?;
    let empty = json_job(root, &["calculate", ".", "--video-only"], 1);
    assert_eq!(empty["results"], json!([]));
    assert_eq!(empty["summary"], json!({}));
    let calculated = json_job(
        root,
        &["calculate", ".", "-r", "--video-only", "--jobs", "2"],
        0,
    );
    let row = &calculated["results"][0];
    assert_eq!(row["calculated"], "CBF43926");
    assert_eq!(
        row["warnings"][0]["path"],
        root.join("Extras")
            .join("a-CBF43926.en.srt")
            .to_str()
            .unwrap()
    );
    for field in [
        "destination",
        "destination_native",
        "path_native",
        "error_code",
    ] {
        assert_eq!(row[field], Value::Null);
    }
    for field in ["candidates", "comparisons"] {
        assert_eq!(row[field], json!([]));
    }
    let extracted = json_job(root, &["extract", name, "--extended", "--select", "1"], 0);
    assert_eq!(extracted["results"][0]["calculated"], Value::Null);
    assert_eq!(
        extracted["results"][0]["candidates"][0]["value"],
        "CBF43926"
    );
    let literal = json_job(root, &["verify", name, "--expected", "cbf43926"], 0);
    assert_eq!(
        literal["results"][0]["comparisons"],
        json!([
            {"source": "literal", "candidate": null, "expected": "CBF43926", "outcome": "match"}
        ])
    );
    let custom = json_job(root, &["verify", name, "--pattern=-([[:xdigit:]]{8})"], 0);
    assert_eq!(custom["summary"], json!({"matched": 1}));
    let sfv_preview = json_job(root, &["sfv", "create", "list.sfv", name], 0);
    assert_eq!(sfv_preview["operation"], "sfv_create");
    assert!(!root.join("list.sfv").exists());
    json_job(root, &["sfv", "create", "list.sfv", name, "--apply"], 0);
    assert_eq!(
        fs::read_to_string(root.join("list.sfv"))?,
        "Extras/a-CBF43926.mkv CBF43926\n"
    );
    for args in [
        &["sfv", "verify", "list.sfv"][..],
        &["verify", "--sfv", "list.sfv"][..],
    ] {
        assert_eq!(json_job(root, args, 0)["summary"], json!({"matched": 1}));
    }
    fs::write(root.join("list.sfv"), "not a manifest\n")?;
    assert_eq!(
        json_job(root, &["sfv", "verify", "list.sfv"], 2)["summary"],
        json!({"invalid": 1})
    );
    dir.close()
}

#[test]
fn verify_sfv_discovery_flags_require_paths() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("Extras"))?;
    fs::write(root.join("notes.txt"), b"123456789")?;
    fs::write(root.join("Extras/show.mkv"), b"abc")?;
    fs::write(
        root.join("list.sfv"),
        "notes.txt CBF43926\nExtras/show.mkv 352441C2\n",
    )?;

    for flag in ["--recursive", "-r", "--video-only"] {
        let out = command(root)
            .args(["verify", "--sfv", "list.sfv", flag, "--json"])
            .output()?;
        assert_eq!(out.status.code(), Some(2), "{flag}");
        assert!(out.stdout.is_empty(), "{flag}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("Usage:"),
            "{flag}"
        );
    }

    for (path, expected) in [
        ("notes.txt", root.join("notes.txt")),
        (".", root.join("Extras").join("show.mkv")),
    ] {
        let result = json_job(
            root,
            &["verify", "--sfv", "list.sfv", path, "-r", "--video-only"],
            0,
        );
        assert_eq!(result["summary"], json!({"matched": 1}));
        assert_eq!(result["results"][0]["path"], json!(expected));
    }
    dir.close()
}

#[test]
fn mixed_results_keep_rows_and_exit_priorities() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    fs::write(root.join("untagged.mkv"), b"123456789")?;
    let all_missing = json_job(root, &["verify", "."], 1);
    assert_eq!(all_missing["summary"], json!({"skipped": 1}));
    assert_eq!(
        all_missing["results"][0]["comparisons"][0]["outcome"],
        "missing"
    );
    assert_eq!(
        all_missing["results"][0]["comparisons"][0]["expected"],
        Value::Null
    );
    for n in 0..23 {
        fs::write(root.join(format!("{n:02} [CBF43926].mkv")), b"123456789")?;
    }
    let mixed = json_job(root, &["verify", ".", "--jobs", "4"], 0);
    assert_eq!(mixed["summary"], json!({"matched": 23, "skipped": 1}));
    let strict = json_job(root, &["verify", ".", "--require-tag"], 1);
    assert_eq!(strict["summary"], json!({"matched": 23, "missing_tag": 1}));
    for n in 0..2 {
        fs::write(root.join(format!("{n:02}.mkv")), b"sentinel")?;
    }
    let conflicts = json_job(root, &["remove", ".", "--apply"], 1);
    assert_eq!(
        conflicts["summary"],
        json!({"applied": 21, "destination_conflict": 2, "skipped": 3})
    );
    for n in 0..2 {
        assert_eq!(fs::read(root.join(format!("{n:02}.mkv")))?, b"sentinel");
        assert_eq!(
            fs::read(root.join(format!("{n:02} [CBF43926].mkv")))?,
            b"123456789"
        );
    }
    let mixed = json_job(root, &["verify", "00.mkv/blocked", "01 [CBF43926].mkv"], 2);
    assert_eq!(mixed["results"][0]["status"], "io_error");
    assert_eq!(mixed["results"][1]["status"], "matched");
    dir.close()
}

#[test]
fn syntax_errors_stay_off_json_stdout() -> io::Result<()> {
    let dir = temp::tempdir()?;
    for args in [
        &["verify", "a", "--expected", "ZZ"][..],
        &["verify", "a", "b", "--expected", "CBF43926"],
        &["verify", "--sfv", "list.sfv", "--extended"],
        &["verify", "a", "--apply"],
        &["calculate", "a", "--filename"],
        &["calculate", "a", "--jobs", "17"],
        &["extract", "a", "b", "--select", "1"],
        &["extract", "a", "--select", "0"],
        &["extract", "a", "--extended", "--pattern", "([0-9]{8})"],
        &["extract", "a", "--pattern", "("],
        &["remove", "a", "--format", "braces"],
        &["sfv", "create", "list.sfv"],
        &["append"],
    ] {
        let out = command(dir.path()).args(args).arg("--json").output()?;
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
    dir.close()
}

// APFS refuses names that are not UTF-8, so macOS cannot hold this input.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn native_paths_survive_json_without_terminal_escapes() -> io::Result<()> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let dir = temp::tempdir()?;
    let name = OsStr::from_bytes(b"file-\xff-\x1b[31m\n--apply.mkv");
    let path = dir.path().join(name);
    fs::write(&path, b"123456789")?;
    let result = checked(
        command(dir.path())
            .args(["calculate", "--json", "--"])
            .arg(name)
            .output()?,
        0,
    );
    assert_eq!(
        result["results"][0]["path_native"],
        json!({
            "encoding": "unix_bytes", "units": path.as_os_str().as_bytes()
        })
    );
    assert_eq!(result["results"][0]["calculated"], "CBF43926");
    assert_eq!(fs::read(&path)?, b"123456789");
    dir.close()
}

#[cfg(unix)]
#[test]
fn launches_only_absolute_siblings_and_forwards_paths() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp::tempdir()?;
    let cwd = dir.path().join("outside");
    let package = dir.path().join("package with spaces");
    fs::create_dir(&cwd)?;
    fs::create_dir(&package)?;
    let bin = package.join("rencrc");
    fs::copy(BIN, &bin)?;
    for ui in ["tui", "gui"] {
        let filename = format!("rencrc-{ui}");
        let script = "#!/bin/sh\nprintf '%s\\n%s\\n' \"$0\" \"$1\"\n";
        let decoy = cwd.join(&filename);
        fs::write(&decoy, script)?;
        fs::set_permissions(&decoy, fs::Permissions::from_mode(0o755))?;
        let launch = || {
            Command::new(&bin)
                .current_dir(&cwd)
                .env("PATH", &cwd)
                .args([ui, "name with spaces.mkv"])
                .output()
        };
        let companion = package.join(filename);
        let missing = launch()?;
        assert_eq!(missing.status.code(), Some(2));
        assert!(missing.stdout.is_empty());
        assert!(String::from_utf8_lossy(&missing.stderr).contains(companion.to_str().unwrap()));
        fs::write(&companion, script)?;
        fs::set_permissions(&companion, fs::Permissions::from_mode(0o755))?;
        let found = launch()?;
        assert!(found.status.success());
        assert_eq!(
            String::from_utf8_lossy(&found.stdout),
            format!("{}\nname with spaces.mkv\n", companion.display())
        );
    }
    dir.close()
}

#[cfg(unix)]
#[test]
fn sigint_after_progress_keeps_completed_and_unstarted_rows() -> io::Result<()> {
    use std::{
        io::{BufRead, BufReader},
        process::Stdio,
        sync::mpsc,
        thread,
        time::Duration,
    };

    let dir = temp::tempdir()?;
    fs::write(dir.path().join("first"), b"123456789")?;
    fs::write(dir.path().join("third"), b"123456789")?;
    fs::File::create(dir.path().join("large"))?.set_len(8 * 1024 * 1024 * 1024)?;
    let mut child = command(dir.path())
        .args(["calculate", "first", "large", "third", "missing", "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let pid = child.id().to_string();
    let mut stderr = BufReader::new(child.stderr.take().unwrap());
    let (progress_tx, progress_rx) = mpsc::channel();
    let (signal_tx, signal_rx) = mpsc::channel();
    let (output_tx, output_rx) = mpsc::channel();
    let send_signal = |signal: &str| Command::new("kill").args(["-s", signal, &pid]).status();
    let output = thread::scope(|scope| {
        let reader = scope.spawn(move || -> io::Result<()> {
            let mut line = String::new();
            while stderr.read_line(&mut line)? != 0 {
                if line.starts_with("read ") && line.contains("/large\"") {
                    progress_tx.send(()).map_err(io::Error::other)?;
                    // Backpressure keeps the pipeline from finishing before SIGINT.
                    signal_rx
                        .recv_timeout(Duration::from_secs(20))
                        .map_err(io::Error::other)?;
                    break;
                }
                line.clear();
            }
            drop(progress_tx);
            io::copy(&mut stderr, &mut io::sink())?;
            Ok(())
        });
        scope.spawn(move || {
            let _ = output_tx.send(child.wait_with_output());
        });
        let observed = progress_rx.recv_timeout(Duration::from_secs(20));
        let signal = if observed.is_ok() { "INT" } else { "KILL" };
        let signalled = send_signal(signal);
        if observed.is_ok() {
            signal_tx.send(()).map_err(io::Error::other)?;
        }
        let output = output_rx.recv_timeout(Duration::from_secs(20));
        if output.is_err() {
            assert!(
                send_signal("KILL")?.success(),
                "child did not exit and could not be killed"
            );
        }
        assert!(signalled?.success(), "could not send {signal} to rencrc");
        observed.expect("no progress from large input");
        reader.join().expect("stderr reader panicked")?;
        output.expect("rencrc did not exit after SIGINT")
    })?;
    let result = checked(output, 130);
    assert_eq!(
        result["summary"],
        json!({"calculated": 1, "cancelled": 2, "io_error": 1})
    );
    assert_eq!(result["results"][0]["calculated"], "CBF43926");
    assert_eq!(result["results"][1]["calculated"], Value::Null);
    assert_eq!(result["results"][2]["status"], "cancelled");
    dir.close()
}
