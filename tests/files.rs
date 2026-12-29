use rencrc::files::{Excluded, Options, Snapshot, list, preview, select};
use std::{fs, io, path::Path};

mod temp;

#[test]
fn selection() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("Extras"))?;
    let names = ["Show.en.ass", "Show.mkv", "cover.jpg", "Extras/nested.mkv"];
    for name in names {
        fs::write(root.join(name), name)?;
    }
    let result = select([root], Options::default());
    assert!(result.errors.is_empty());
    assert_eq!(
        result.files,
        names[..3].iter().map(|n| root.join(n)).collect::<Vec<_>>()
    );
    assert_eq!(
        result.companions,
        [(root.join("Show.mkv"), root.join("Show.en.ass"))]
    );
    let recursive = Options {
        recursive: true,
        ..Options::default()
    };
    assert_eq!(select([root], recursive).files.len(), 4);
    fs::write(root.join(".hidden"), [])?;
    fs::write(root.join("Show.extra.en.srt"), [])?;
    fs::hard_link(root.join("Show.mkv"), root.join("Other.M2TS"))?;
    let missing = root.join("missing");
    let all = select([root, root, &missing], Options::default());
    assert_eq!(all.files.len(), 6);
    assert!(all.files.contains(&root.join(".hidden")));
    fs::write(root.join("Show.trailer.srt"), [])?;
    assert_eq!(all.errors[0].0, missing);
    let filtered = select(
        [root, &root.join("cover.jpg")],
        Options {
            videos_only: true,
            ..recursive
        },
    );
    assert_eq!(filtered.companions, result.companions);
    assert_eq!(
        filtered.files,
        [
            root.join("Extras").join("nested.mkv"),
            root.join("Other.M2TS"),
            root.join("Show.mkv"),
            root.join("cover.jpg"),
        ]
    );
    assert_eq!(
        select([root.join("Show.mkv")], Options::default()).companions,
        result.companions
    );
    dir.close()
}

#[test]
fn selection_validates_each_spelling_before_filtering() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    let video = root.join("Show.mkv");
    let cover = root.join("cover.jpg");
    fs::write(&video, [])?;
    fs::write(&cover, [])?;
    let filtered = Options {
        videos_only: true,
        recursive: false,
    };
    for (valid, bad, expected) in [
        (video.as_path(), video.join(""), &video),
        (video.as_path(), video.join("."), &video),
        (cover.as_path(), cover.join(""), &cover),
        (root, cover.join(""), &video),
    ] {
        for inputs in [[valid, &bad], [&bad, valid]] {
            let result = select(inputs, filtered);
            assert_eq!(result.files, std::slice::from_ref(expected));
            assert_eq!(result.errors.len(), 1);
            assert_eq!(result.errors[0].0.as_os_str(), bad.as_os_str());
            assert_eq!(result.errors[0].1.kind(), io::ErrorKind::NotADirectory);
        }
    }
    dir.close()
}

#[test]
fn selection_deduplicates_only_validated_parent_aliases() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    let extras = root.join("Extras");
    fs::create_dir(&extras)?;
    let video = root.join("Show.mkv");
    let other = root.join("Other.mkv");
    fs::write(&video, [])?;
    fs::hard_link(&video, &other)?;
    let alias = extras.join("..").join("Show.mkv");
    let missing = root.join("missing").join("..").join("Show.mkv");
    for inputs in [
        [&video, &alias, &other, &missing],
        [&missing, &other, &alias, &video],
    ] {
        let result = select(inputs, Options::default());
        assert_eq!(result.files, [other.clone(), video.clone()]);
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.errors[0].0.as_os_str(), missing.as_os_str());
        assert_eq!(result.errors[0].1.kind(), io::ErrorKind::NotFound);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&extras, root.join("link"))?;
        let through = root.join("link/../Show.mkv");
        let refused = select([&through], Options::default());
        assert!(refused.files.is_empty());
        assert_eq!(refused.errors.len(), 1);
        assert_eq!(refused.errors[0].0, through);
        assert_eq!(refused.errors[0].1.kind(), io::ErrorKind::InvalidInput);
    }
    dir.close()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn selection_rejects_overlong_spelling_before_explicit_bypass() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    let video = root.join("Show.mkv");
    fs::create_dir(root.join("Extras"))?;
    fs::write(&video, [])?;
    fs::write(root.join("cover.jpg"), [])?;
    let bad = root.join(format!("{}cover.jpg", "Extras/../".repeat(420)));
    let control = fs::symlink_metadata(&bad).unwrap_err();
    assert_eq!(control.raw_os_error(), Some(libc::ENAMETOOLONG));

    let filtered = Options {
        videos_only: true,
        recursive: false,
    };
    let results = [
        select([&bad], filtered),
        select([root, &bad], filtered),
        select([&bad, root], filtered),
    ];
    let only_video = std::slice::from_ref(&video);
    for (result, expected) in results.iter().zip([&[][..], only_video, only_video]) {
        assert_eq!(result.files, expected, "{results:?}");
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.errors[0].0.as_os_str(), bad.as_os_str());
        assert_eq!(result.errors[0].1.raw_os_error(), control.raw_os_error());
    }
    dir.close()
}

#[cfg(unix)]
#[test]
fn selection_reports_denied_parent_traversal_before_filtering() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp::tempdir()?;
    let root = dir.path();
    let video = root.join("Show.mkv");
    let locked = root.join("locked");
    let bad = locked.join("../cover.jpg");
    fs::write(&video, [])?;
    fs::write(root.join("cover.jpg"), [])?;
    fs::create_dir(&locked)?;
    let filtered = Options {
        videos_only: true,
        recursive: false,
    };
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000))?;
    let control = fs::symlink_metadata(&bad);
    let results = [
        select([&bad], filtered),
        select([root, &bad], filtered),
        select([&bad, root], filtered),
    ];
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700))?;
    // Privileged processes may bypass mode bits entirely.
    if control.is_ok() {
        return dir.close();
    }
    assert_eq!(control.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    let only_video = std::slice::from_ref(&video);
    for (result, expected) in results.iter().zip([&[][..], only_video, only_video]) {
        assert_eq!(result.files, expected, "{results:?}");
        assert_eq!(result.errors.len(), 1);
        assert_eq!(result.errors[0].0.as_os_str(), bad.as_os_str());
        assert_eq!(result.errors[0].1.kind(), io::ErrorKind::PermissionDenied);
    }
    dir.close()
}

#[cfg(unix)]
#[test]
fn selection_skips_links_special_files_and_preserves_native_names() -> io::Result<()> {
    use std::os::unix::{ffi::OsStrExt, fs::symlink, net::UnixListener};
    let dir = temp::tempdir()?;
    let p = dir.path();
    // APFS refuses names that are not UTF-8, so macOS keeps a valid native name.
    let raw: &[u8] = if cfg!(target_os = "macos") {
        "ネイティブ.mkv".as_bytes()
    } else {
        b"\xff.mkv"
    };
    let native = p.join(std::ffi::OsStr::from_bytes(raw));
    fs::write(&native, [])?;
    symlink(&native, p.join("link"))?;
    symlink(p, p.join("loop"))?;
    let link = select([p.join("link/")], Options::default());
    assert!(link.files.is_empty() && link.errors.is_empty());
    assert_eq!(link.excluded, [(p.join("link"), Excluded::Link)]);
    let socket = UnixListener::bind(p.join("socket"))?;
    let through = [
        p.join("loop/link"),
        p.join("loop").join(native.file_name().unwrap()),
    ];
    let found = select(
        [p, &through[0], &through[1]],
        Options {
            recursive: true,
            videos_only: false,
        },
    );
    assert_eq!(found.files, [native]);
    let refused: Vec<_> = found
        .errors
        .iter()
        .map(|(path, e)| (path, e.kind()))
        .collect();
    assert_eq!(
        refused,
        through
            .iter()
            .map(|path| (path, io::ErrorKind::InvalidInput))
            .collect::<Vec<_>>()
    );
    drop(socket);
    dir.close()
}

#[test]
fn listing_explains_what_it_leaves_out() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let root = dir.path();
    let extras = root.join("Extras");
    fs::create_dir(&extras)?;
    fs::write(extras.join("nested.mkv"), b"12345")?;
    fs::write(root.join("Show.mkv"), b"123")?;
    fs::write(root.join("cover.jpg"), b"1")?;
    let videos = Options {
        recursive: false,
        videos_only: true,
    };
    let found = select([root], videos);
    assert_eq!(found.files, [root.join("Show.mkv")]);
    assert_eq!(found.sizes, [3]);
    assert_eq!(found.folders, [root]);
    assert_eq!(
        found.excluded,
        [
            (extras.clone(), Excluded::NotRecursive),
            (root.join("cover.jpg"), Excluded::NotVideo),
        ]
    );
    // Adding an excluded path itself brings it back.
    let found = select([root, &extras, &root.join("cover.jpg")], videos);
    assert_eq!(found.files.len(), 3);
    assert!(found.excluded.is_empty());
    dir.close()
}

#[test]
fn stopped_listing_keeps_what_it_found_and_names_the_rest() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let folders = ["a", "b", "c"].map(|name| dir.path().join(name));
    for folder in &folders {
        fs::create_dir(folder)?;
        fs::write(folder.join("1.mkv"), b"1")?;
    }
    let seen = std::cell::Cell::new(0);
    // Folder a, its file, then folder b.
    let found = list(
        &folders,
        Options::default(),
        || seen.get() == 3,
        |n| seen.set(n),
    );
    assert_eq!(found.files, [folders[0].join("1.mkv")]);
    assert_eq!(found.unlisted, [1, 2]);
    dir.close()
}

fn proposal(path: &Path, name: &str) -> io::Result<(Snapshot, std::path::PathBuf)> {
    Ok((Snapshot::capture(path)?, path.with_file_name(name)))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn races_unsupported_primitive_never_falls_back() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let src = dir.path().join("src");
    fs::write(&src, b"untouched")?;
    let edit = preview(vec![proposal(&src, "dst")?]).remove(0)?;
    std::thread::spawn(move || {
        // Return EOPNOTSUPP for renameat2 only on this disposable thread.
        let mut filter = [
            libc::sock_filter {
                code: 0x20,
                jt: 0,
                jf: 0,
                k: 0,
            },
            libc::sock_filter {
                code: 0x15,
                jt: 0,
                jf: 1,
                k: u32::try_from(libc::SYS_renameat2).unwrap(),
            },
            libc::sock_filter {
                code: 6,
                jt: 0,
                jf: 0,
                k: libc::SECCOMP_RET_ERRNO | libc::EOPNOTSUPP.unsigned_abs(),
            },
            libc::sock_filter {
                code: 6,
                jt: 0,
                jf: 0,
                k: libc::SECCOMP_RET_ALLOW,
            },
        ];
        let prog = libc::sock_fprog {
            len: 4,
            filter: filter.as_mut_ptr(),
        };
        // SAFETY: prctl copies the live four-instruction array synchronously.
        unsafe {
            assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
            assert_eq!(
                libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &raw const prog
                ),
                0
            );
        }
        assert_eq!(
            edit.apply().unwrap_err().raw_os_error(),
            Some(libc::EOPNOTSUPP)
        );
    })
    .join()
    .unwrap();
    assert_eq!(fs::read(&src)?, b"untouched");
    assert!(!dir.path().join("dst").try_exists()?);
    dir.close()
}

#[test]
fn races_collision_swap_and_safe_apply() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let p = dir.path();
    let src = p.join("src");
    fs::write(&src, b"123456789")?;
    let (snapshot, crc) = Snapshot::read(&src, |file| rencrc::calculate(file))?;
    assert_eq!(crc, 0xcbf43926);
    let edit = preview(vec![(snapshot, p.join("dst"))]).remove(0)?;
    fs::write(p.join("dst"), b"sentinel")?;
    assert_eq!(
        edit.apply().unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(p.join("dst"))?, b"sentinel");
    assert_eq!(fs::read(&src)?, b"123456789");
    let stale = preview(vec![proposal(&src, "new")?]).remove(0)?;
    fs::rename(&src, p.join("old"))?;
    fs::write(&src, b"987654321")?;
    assert!(stale.apply().is_err());
    assert!(!p.join("new").try_exists()?);
    assert_eq!(fs::read(&src)?, b"987654321");
    assert!(Snapshot::read(&src, |_| fs::write(&src, b"changed")).is_err());
    preview(vec![proposal(&src, "new")?]).remove(0)?.apply()?;
    assert_eq!(fs::read(p.join("new"))?, b"changed");
    assert!(!src.try_exists()?);
    dir.close()
}

#[test]
fn races_all_claimants_and_chains() -> io::Result<()> {
    let dir = temp::tempdir()?;
    let p = dir.path();
    for name in ["a", "b", "c", "d", "e", "f"] {
        fs::write(p.join(name), name)?;
    }
    let mut edits = preview(vec![
        proposal(&p.join("a"), "out")?,
        proposal(&p.join("b"), "out")?,
        proposal(&p.join("c"), "OUT")?,
        proposal(&p.join("d"), "free")?,
        proposal(&p.join("e"), "d")?,
        proposal(&p.join("f"), "sub/move")?,
    ]);
    edits.remove(3)?.apply()?;
    assert_eq!(edits.len(), 5);
    assert!(edits.iter().all(Result::is_err));
    assert_eq!(fs::read(p.join("free"))?, b"d");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("missing", p.join("broken"))?;
        assert!(preview(vec![proposal(&p.join("a"), "broken")?])[0].is_err());
        assert_eq!(fs::read_link(p.join("broken"))?, Path::new("missing"));
    }
    dir.close()
}
