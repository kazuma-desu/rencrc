use std::fs;
use std::path::Path;

use rencrc::calculate;
use rencrc::sfv::{SfvError, parse_crc, read_sfv, write_sfv};
use tempfile::tempdir;

fn write_media(root: &Path, name: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, b"123456789").unwrap();
}

#[test]
fn nested() {
    let dir = tempdir().unwrap();
    write_media(dir.path(), "Season 1/01.mkv");
    let manifest = dir.path().join("release.sfv");
    let crc = calculate(&b"123456789"[..]).unwrap();
    write_sfv(&manifest, [("Season 1/01.mkv", crc)]).unwrap();
    assert_eq!(
        fs::read_to_string(&manifest).unwrap(),
        "Season 1/01.mkv CBF43926\n"
    );

    let entries = read_sfv(&manifest).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "Season 1/01.mkv");
    assert_eq!(entries[0].crc, 0xcbf4_3926);
    assert_eq!(
        entries[0].path,
        dir.path()
            .canonicalize()
            .unwrap()
            .join("Season 1")
            .join("01.mkv")
    );
}

#[test]
fn formats() {
    let dir = tempdir().unwrap();
    write_media(dir.path(), "Season 1/01.mkv");
    write_media(dir.path(), "a b  c.mkv");
    let manifest = dir.path().join("x.sfv");
    let text = "\u{feff}; generated\r\n\r\n  ; indented comment\r\nSeason 1\\01.mkv\tcbf43926\r\na b  c.mkv   CBF43926  \r\n";
    fs::write(&manifest, text).unwrap();
    let entries = read_sfv(&manifest).unwrap();
    let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Season 1/01.mkv", "a b  c.mkv"]);
    assert!(entries.iter().all(|e| e.crc == 0xcbf4_3926));
}

#[test]
fn oversized_comment_is_a_line_error_even_without_newline() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("list.sfv");
    let limit = 65_536;
    fs::write(&path, format!(";{}\n", "x".repeat(limit - 2))).unwrap();
    assert!(read_sfv(&path).unwrap().is_empty());
    for suffix in ["", "\n"] {
        fs::write(&path, format!("\n;{}{suffix}", "x".repeat(limit))).unwrap();
        assert!(matches!(
            read_sfv(&path),
            Err(SfvError::Line { line: 2, .. })
        ));
    }
}

#[test]
fn indented_data_must_not_select_a_different_file() {
    let dir = tempdir().unwrap();
    write_media(dir.path(), "a b");
    let path = dir.path().join("list.sfv");
    for indent in [" ", "\t", "\u{a0}"] {
        fs::write(&path, format!(" \t\n ; comment\n{indent}a b CBF43926\n")).unwrap();
        assert!(matches!(
            read_sfv(&path),
            Err(SfvError::Line { line: 3, .. })
        ));
    }
}

#[test]
fn write_sorted() {
    let dir = tempdir().unwrap();
    let manifest = dir.path().join("out.sfv");
    write_sfv(
        &manifest,
        [
            ("b.mkv", 0xab_u32),
            ("out.sfv", 1),
            ("a/z.mkv", 0xdead_beef),
        ],
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(&manifest).unwrap(),
        "a/z.mkv DEADBEEF\nb.mkv 000000AB\n"
    );
    let leftovers: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
    assert_eq!(leftovers.len(), 1);
}

#[cfg(unix)]
#[test]
fn writer_skips_output_through_directory_aliases() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let root = dir.path();
    write_media(root, "other/a.sfv");
    symlink(".", root.join("here")).unwrap();
    symlink("here", root.join("chain")).unwrap();
    symlink("..", root.join("other/back")).unwrap();
    let manifest = root.join("a.sfv");

    write_sfv(
        &manifest,
        [
            ("a.sfv", 1),
            ("here/a.sfv", 2),
            ("chain/here/a.sfv", 3),
            ("other/back/a.sfv", 4),
            ("other/a.sfv", 0xcbf4_3926),
            ("here/missing/a.sfv", 5),
        ],
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(manifest).unwrap(),
        "here/missing/a.sfv 00000005\nother/a.sfv CBF43926\n"
    );
}

#[test]
fn supplied() {
    assert_eq!(parse_crc("cbf43926").unwrap(), 0xcbf4_3926);
    for bad in [
        "",
        "cbf4392",
        "cbf439260",
        "0xcbf4392",
        "cbf4392g",
        " cbf43926",
        "cbf43926\n",
    ] {
        assert!(parse_crc(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn invalid() {
    let dir = tempdir().unwrap();
    write_media(dir.path(), "ok.mkv");
    let manifest = dir.path().join("m.sfv");
    let cases = [
        ("; c\nok.mkv/ CBF43926\n", 2),
        ("ok.mkv/. CBF43926\n", 1),
        ("ok.mkv\\ CBF43926\n", 1),
        ("ok.mkv\\. CBF43926\n", 1),
        ("../escape.mkv CBF43926\n", 1),
        ("a/../ok.mkv CBF43926\n", 1),
        ("a\\..\\ok.mkv CBF43926\n", 1),
        ("/etc/passwd CBF43926\n", 1),
        ("C:\\x.mkv CBF43926\n", 1),
        ("; c\nmissing.mkv CBF43926\n", 2),
        ("ok.mkv CBF43926\nok.mkv CBF43926\n", 2),
        ("ok.mkv CBF43926\n./ok.mkv 00000000\n", 2),
        ("ok.mkv CBF4392G\n", 1),
        ("ok.mkv CBF439\n", 1),
        ("\nCBF43926\n", 2),
    ];
    for (text, line) in cases {
        fs::write(&manifest, text).unwrap();
        let error = read_sfv(&manifest).unwrap_err();
        assert!(
            error.to_string().contains(&format!("line {line}")),
            "{text:?}: {error}"
        );
    }
    fs::write(&manifest, b"ok.mkv CBF43926\n\xff\n").unwrap();
    assert!(
        read_sfv(&manifest)
            .unwrap_err()
            .to_string()
            .contains("line 2")
    );

    let sentinel = dir.path().join("keep.sfv");
    fs::write(&sentinel, "sentinel").unwrap();
    let error = write_sfv(&sentinel, [("ok.mkv", 1_u32)]).unwrap_err();
    assert!(matches!(error, SfvError::Exists(_)));
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "sentinel");
    let count = fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(count, 3, "no staged leftovers");
}

#[test]
fn unrepresentable() {
    let dir = tempdir().unwrap();
    let manifest = dir.path().join("o.sfv");
    for name in [
        "a\nb.mkv",
        "a\rb.mkv",
        ";c.mkv",
        " lead.mkv",
        "trail.mkv ",
        "a\\b.mkv",
        "../x.mkv",
        "/abs.mkv",
        "",
        "a/./b.mkv",
    ] {
        assert!(write_sfv(&manifest, [(name, 1_u32)]).is_err(), "{name:?}");
    }
    assert!(write_sfv(&manifest, [("a.mkv", 1_u32), ("a.mkv", 2)]).is_err());
    assert!(!manifest.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn stage_collision() {
    let dir = tempdir().unwrap();
    let pid = std::process::id();
    for n in 0..50 {
        fs::write(
            dir.path().join(format!(".edge.sfv.{pid}.{n}.tmp")),
            "unrelated",
        )
        .unwrap();
    }
    let manifest = dir.path().join("edge.sfv");
    write_sfv(&manifest, [("a.mkv", 0xcbf4_3926_u32)]).unwrap();
    assert_eq!(fs::read_to_string(&manifest).unwrap(), "a.mkv CBF43926\n");
    for n in 0..50 {
        let stage = dir.path().join(format!(".edge.sfv.{pid}.{n}.tmp"));
        assert_eq!(fs::read_to_string(stage).unwrap(), "unrelated");
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 51);
}

#[test]
fn bom_ambiguity() {
    let dir = tempdir().unwrap();
    let manifest = dir.path().join("edge.sfv");
    assert!(write_sfv(&manifest, [("\u{feff};lost", 0xcbf4_3926_u32)]).is_err());
    assert!(write_sfv(&manifest, [("\u{feff}a.mkv", 0xcbf4_3926_u32)]).is_err());
    assert!(!manifest.exists());
}

#[test]
fn normalized_drive() {
    let dir = tempdir().unwrap();
    let manifest = dir.path().join("m.sfv");
    fs::write(&manifest, "./C:test CBF43926\n").unwrap();
    let error = read_sfv(&manifest).unwrap_err().to_string();
    assert!(error.starts_with("line 1:"), "{error}");
    assert!(error.contains("drive prefix"), "{error}");
}

#[test]
fn unicode_separator() {
    let dir = tempdir().unwrap();
    write_media(dir.path(), "Season 1/01.mkv");
    let manifest = dir.path().join("m.sfv");
    fs::write(&manifest, "Season 1/01.mkv\u{a0}CBF43926\n").unwrap();
    let entries = read_sfv(&manifest).unwrap();
    assert_eq!(entries[0].name, "Season 1/01.mkv");
    assert_eq!(entries[0].crc, 0xcbf4_3926);
}

#[test]
fn not_regular() {
    let dir = tempdir().unwrap();
    write_media(dir.path(), "Season 1/01.mkv");
    let manifest = dir.path().join("m.sfv");
    fs::write(&manifest, "; c\nSeason 1 CBF43926\n").unwrap();
    let error = read_sfv(&manifest).unwrap_err();
    assert!(error.to_string().contains("line 2"), "{error}");
    assert!(error.to_string().contains("regular"), "{error}");
}

#[cfg(unix)]
#[test]
fn fifo_manifest_without_writer() {
    use std::process::Command;
    use std::time::{Duration, Instant};

    const CHILD: &str = "RENCRC_TEST_FIFO_MANIFEST";
    if let Some(pipe) = std::env::var_os(CHILD) {
        let error = read_sfv(Path::new(&pipe)).unwrap_err();
        assert!(matches!(error, SfvError::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput));
        std::process::exit(42); // A filter matching zero tests must not pass.
    }

    let dir = tempdir().unwrap();
    let pipe = dir.path().join("manifest");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "fifo_manifest_without_writer"])
        .env(CHILD, pipe)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.code(), Some(42));
            return;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("reading a writerless FIFO blocked");
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
}

#[test]
fn nonregular_manifest() {
    let dir = tempdir().unwrap();
    let reject = |path: &Path| {
        let error = read_sfv(path).unwrap_err();
        assert!(matches!(error, SfvError::Io(e) if e.kind() == std::io::ErrorKind::InvalidInput));
    };
    reject(dir.path());
    #[cfg(unix)]
    reject(Path::new("/dev/null"));
}

#[cfg(unix)]
#[test]
fn special_file() {
    let dir = tempdir().unwrap();
    let fifo = std::ffi::CString::new(dir.path().join("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let manifest = dir.path().join("m.sfv");
    fs::write(&manifest, "pipe CBF43926\n").unwrap();
    let error = read_sfv(&manifest).unwrap_err();
    assert!(error.to_string().contains("line 1"), "{error}");
    assert!(error.to_string().contains("regular"), "{error}");
}

#[cfg(unix)]
#[test]
fn link_escape() {
    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    fs::write(outside.path().join("secret.mkv"), b"x").unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
    let manifest = dir.path().join("m.sfv");
    fs::write(&manifest, "link/secret.mkv CBF43926\n").unwrap();
    let error = read_sfv(&manifest).unwrap_err();
    assert!(error.to_string().contains("line 1"), "{error}");
}

#[cfg(unix)]
#[test]
fn writer_rejects_escaping_links() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let secret = outside.path().join("secret");
    let keep = dir.path().join("keep.sfv");
    let output = dir.path().join("out.sfv");
    fs::write(&secret, b"outside").unwrap();
    fs::write(&keep, b"keep\0me").unwrap();
    symlink(&secret, dir.path().join("direct")).unwrap();
    symlink(outside.path(), dir.path().join("link")).unwrap();

    for name in ["direct", "link/secret", "link/missing", "link/out.sfv"] {
        for path in [&output, &keep] {
            let result = write_sfv(path, [("absent", 1), (name, 2)]);
            assert!(
                matches!(result, Err(SfvError::Unrepresentable(_))),
                "{name}"
            );
            assert!(!output.try_exists().unwrap());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
            assert_eq!(fs::read(&keep).unwrap(), b"keep\0me");
            assert_eq!(fs::read(&secret).unwrap(), b"outside");
        }
    }
}
