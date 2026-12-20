use rencrc::tags::{Case, Edit, Format, Mode, TagError, edit, extract};
use std::path::Path;

#[test]
fn roundtrip_preserves_release_text_and_final_extension() {
    for mode in [
        Mode::Strict,
        Mode::Extended,
        Mode::Custom(r"\[([a-fA-F0-9]{8})\]"),
    ] {
        for (name, tagged) in [
            (
                "雪--01 [1080p] .v2.mkv",
                "雪--01 [1080p] .v2 [CBF43926].mkv",
            ),
            (".hidden", ".hidden [CBF43926]"),
            ("episode", "episode [CBF43926]"),
            ("a  .mkv", "a   [CBF43926].mkv"),
        ] {
            let output = edit(name, mode, Edit::Append(0xcbf43926)).unwrap();
            assert_eq!(output, Path::new(tagged));
            assert_eq!(
                edit(output, mode, Edit::Remove(None)).unwrap(),
                Path::new(name)
            );
        }
    }
}

#[test]
fn roundtrip_spans_are_bytes_and_bare_delimiters_survive() {
    let name = "雪(0000000a){1234ABCD}[abcd1234].00000001-00000002_00000003~00000004 00000005.mkv";
    assert_eq!(extract(name, Mode::Strict).unwrap().len(), 3);
    let tags = extract(name, Mode::Extended).unwrap();
    assert_eq!(tags[0].span, 3..13);
    assert_eq!(tags[0].digits, 4..12);
    assert_eq!(
        tags.iter().map(|t| t.value).collect::<Vec<_>>(),
        [10, 0x1234abcd, 0xabcd1234, 1, 2, 3, 4, 5]
    );
    assert_eq!(
        edit(name, Mode::Extended, Edit::Remove(Some(5))).unwrap(),
        Path::new("雪(0000000a){1234ABCD}[abcd1234].00000001-_00000003~00000004 00000005.mkv")
    );
    for bad in [
        "[12345678)",
        "{123456789}",
        "a12345678",
        "12345678!",
        "x.DEADBEEF",
    ] {
        assert!(extract(bad, Mode::Extended).unwrap().is_empty(), "{bad}");
    }
}

#[test]
fn roundtrip_custom_edits_distinguish_capture_from_whole_match() {
    let mode = Mode::Custom(r"CRC=([[:xdigit:]]{8})!");
    let name = "[12345678]  CRC=000000aB!--.mkv";
    assert_eq!(
        edit(name, mode, Edit::Replace(None, 0xcd)).unwrap(),
        Path::new("[12345678]  CRC=000000CD!--.mkv")
    );
    for (format, case, expected) in [
        (Format::Braces, Case::Lower, "[12345678]  {000000ab}--.mkv"),
        (
            Format::Parentheses,
            Case::Upper,
            "[12345678]  (000000AB)--.mkv",
        ),
        (
            Format::Brackets,
            Case::Upper,
            "[12345678]  [000000AB]--.mkv",
        ),
    ] {
        assert_eq!(
            edit(name, mode, Edit::Reformat(None, format, case)).unwrap(),
            Path::new(expected)
        );
    }
}

#[test]
fn ambiguous_requires_one_based_selection_per_filename() {
    for (name, expected) in [
        (
            "[ABC12345] Show--01 [DEADBEEF].mkv",
            "[ABC12345] Show--01.mkv",
        ),
        (
            "[Group] Show - 01 [20240101] [DEADBEEF].mkv",
            "[Group] Show - 01 [20240101].mkv",
        ),
    ] {
        assert_eq!(
            edit(name, Mode::Strict, Edit::Remove(None)),
            Err(TagError::Ambiguous)
        );
        assert_eq!(
            edit(name, Mode::Strict, Edit::Remove(Some(2))).unwrap(),
            Path::new(expected)
        );
    }
    let leading = "[DEADBEEF] Show.mkv";
    assert_eq!(
        edit(leading, Mode::Strict, Edit::Replace(None, 1)),
        Err(TagError::Ambiguous)
    );
    assert_eq!(
        edit(leading, Mode::Strict, Edit::Remove(Some(1))).unwrap(),
        Path::new(" Show.mkv")
    );
    for index in [0, 2] {
        assert_eq!(
            edit(leading, Mode::Strict, Edit::Remove(Some(index))),
            Err(TagError::InvalidSelection)
        );
    }
}

#[test]
fn ambiguous_custom_refuses_invalid_patterns_and_captures_before_editing() {
    for pattern in [
        "(",
        "ABC",
        "(A)(B)",
        "/(.*)",
        r"\\(.*)",
        r"(\w{10000})",
        &format!("{}([0-9]{{8}})", "a".repeat(1024)),
    ] {
        assert_eq!(
            edit("show", Mode::Custom(pattern), Edit::Append(0)),
            Err(TagError::InvalidPattern)
        );
    }
    for pattern in ["()", "(Show)", "(........)", "(ABC)?Show", "(DEADBEEF|bad)"] {
        assert_eq!(
            edit(
                "Show DEADBEEF bad.mkv",
                Mode::Custom(pattern),
                Edit::Remove(Some(1))
            ),
            Err(TagError::InvalidCapture)
        );
    }
    assert_eq!(
        extract("123456789", Mode::Custom("([0-9]{8})")),
        Err(TagError::Overlap)
    );
}

#[test]
fn custom_rejects_encoded_separators_but_accepts_wildcards_and_other_literals() {
    for token in [
        r"\x2F",
        r"\x5C",
        r"\u002f",
        r"\u005C",
        r"\U0000002F",
        r"\U0000005c",
        r"\x{002F}",
        r"\x{5c}",
        r"\u{2F}",
        r"\u{000005c}",
        r"\U{0002f}",
        r"\U{5C}",
        r"[\x2f]",
        r"(?x)\x{ 5 c }",
        "(?x)# incomplete \\u\n\\x2f",
    ] {
        let pattern = format!("{token}([A-F0-9]{{8}})");
        assert_eq!(
            edit("Show.mkv", Mode::Custom(&pattern), Edit::Append(1)),
            Err(TagError::InvalidPattern),
            "{pattern}"
        );
    }
    for token in [".", r"\S", r"\x41", r"\u{12f}", r"\U000005ca"] {
        let pattern = format!("{token}([A-F0-9]{{8}})");
        assert_eq!(
            edit("Show.mkv", Mode::Custom(&pattern), Edit::Append(1)).unwrap(),
            Path::new("Show [00000001].mkv")
        );
    }
}

#[test]
fn invalid_or_redundant_destinations_are_nonwrites() {
    let name = "[DEADBEEF].mkv";
    assert_eq!(
        edit(name, Mode::Strict, Edit::Remove(None)),
        Err(TagError::EmptyStem)
    );
    assert_eq!(
        edit(name, Mode::Strict, Edit::Append(1)),
        Err(TagError::AlreadyTagged)
    );
    assert_eq!(
        edit(name, Mode::Strict, Edit::Replace(None, 0xdeadbeef)),
        Err(TagError::Unchanged)
    );
    assert_eq!(
        edit("a".repeat(245), Mode::Strict, Edit::Append(1)),
        Err(TagError::InvalidComponent)
    );
    for bad in ["", ".", "..", "../a", "x/y", "a\\b", "a\0b"] {
        assert_eq!(
            edit(bad, Mode::Strict, Edit::Append(1)),
            Err(TagError::InvalidComponent)
        );
    }
    assert_eq!(
        edit("[DEADBEEF]..", Mode::Strict, Edit::Remove(Some(1))),
        Err(TagError::InvalidComponent)
    );
}

#[cfg(any(unix, windows))]
#[test]
fn undecodable_names_never_get_lossy_edits() {
    use std::ffi::OsString;
    #[cfg(unix)]
    let name = <OsString as std::os::unix::ffi::OsStringExt>::from_vec(vec![0xff]);
    #[cfg(windows)]
    let name = <OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0xd800]);
    assert_eq!(
        edit(name, Mode::Strict, Edit::Append(0)),
        Err(TagError::UnsupportedName)
    );
}
