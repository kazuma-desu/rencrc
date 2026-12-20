//! Pure CRC32 operations on a single native basename, never on file contents.

use regex::RegexBuilder;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Custom patterns replace, rather than supplement, the built-in rules.
#[derive(Clone, Copy, Debug, Default)]
pub enum Mode<'a> {
    #[default]
    Strict,
    Extended,
    Custom(&'a str),
}

/// Half-open byte ranges relative to the original basename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub span: Range<usize>,
    pub digits: Range<usize>,
    pub value: u32,
}

/// A rejected input or a reason not to write a new name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagError {
    UnsupportedName,
    InvalidComponent,
    InvalidPattern,
    InvalidCapture,
    Overlap,
    Ambiguous,
    InvalidSelection,
    MissingTag,
    AlreadyTagged,
    EmptyStem,
    Unchanged,
}

impl std::fmt::Display for TagError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for TagError {}

fn component(path: &Path) -> Result<&str, TagError> {
    let name = path.to_str().ok_or(TagError::UnsupportedName)?;
    #[cfg(not(windows))]
    let length = name.len();
    #[cfg(windows)]
    let length = name.encode_utf16().count();
    if length > 255 || matches!(name, "" | "." | "..") || name.contains(['/', '\\', '\0']) {
        return Err(TagError::InvalidComponent);
    }
    #[cfg(windows)]
    {
        let base = name
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        if name.ends_with([' ', '.'])
            || name.contains(['<', '>', ':', '"', '|', '?', '*'])
            || name.chars().any(|c| c < ' ')
            || matches!(
                base.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || ["COM", "LPT"].iter().any(|p| {
                base.strip_prefix(*p)
                    .is_some_and(|s| s.chars().count() == 1 && "123456789¹²³".contains(s))
            })
        {
            return Err(TagError::InvalidComponent);
        }
    }
    Ok(name)
}

fn value(digits: &str) -> Result<u32, TagError> {
    if digits.len() != 8 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(TagError::InvalidCapture);
    }
    u32::from_str_radix(digits, 16).map_err(|_| TagError::InvalidCapture)
}

// The regex compiler has already validated syntax. Decode only explicit literals:
// testing whether a pattern can match a separator would also reject wildcards.
fn has_separator(pattern: &str) -> bool {
    for (offset, token) in pattern.match_indices(['/', '\\']) {
        if token == "/" {
            return true;
        }
        let mut chars = pattern[offset + 1..].chars();
        let width = match chars.next() {
            Some('\\') => return true,
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => continue,
        };
        // Verbose mode permits whitespace and comments between hex digits.
        let mut digits = String::new();
        let mut braced = false;
        while let Some(ch) = chars.next() {
            match ch {
                '{' => braced = true,
                '}' => break,
                '#' => chars.by_ref().take_while(|&c| c != '\n').for_each(drop),
                c if c.is_whitespace() => continue,
                c => digits.push(c),
            }
            if !braced && digits.len() == width {
                break;
            }
        }
        if matches!(u8::from_str_radix(&digits, 16), Ok(b'/' | b'\\')) {
            return true;
        }
    }
    false
}

fn custom(stem: &str, pattern: &str) -> Result<Vec<Candidate>, TagError> {
    if pattern.len() > 1024 {
        return Err(TagError::InvalidPattern);
    }
    let regex = RegexBuilder::new(pattern)
        .size_limit(1024 * 1024)
        .build()
        .map_err(|_| TagError::InvalidPattern)?;
    if regex.captures_len() != 2 || has_separator(pattern) {
        return Err(TagError::InvalidPattern);
    }
    let mut tags = Vec::new();
    let mut start = 0;
    while let Some(captures) = regex.captures_at(stem, start) {
        let whole = captures.get(0).ok_or(TagError::InvalidCapture)?;
        let digits = captures.get(1).ok_or(TagError::InvalidCapture)?;
        let tag = Candidate {
            span: whole.range(),
            digits: digits.range(),
            value: value(digits.as_str())?,
        };
        if tags
            .last()
            .is_some_and(|prev: &Candidate| prev.span.end > tag.span.start)
        {
            return Err(TagError::Overlap);
        }
        // Search one character past the start, not the end: overlapping matches are unsafe.
        let first = whole
            .as_str()
            .chars()
            .next()
            .ok_or(TagError::InvalidCapture)?;
        start = whole.start() + first.len_utf8();
        tags.push(tag);
    }
    Ok(tags)
}

fn candidates(stem: &str, mode: Mode<'_>) -> Result<Vec<Candidate>, TagError> {
    let extended = match mode {
        Mode::Strict => false,
        Mode::Extended => true,
        Mode::Custom(pattern) => return custom(stem, pattern),
    };
    let mut tags = Vec::new();
    let bytes = stem.as_bytes();
    // One window per digit offset, so shared delimiters cannot lose or duplicate a tag.
    for (i, window) in bytes.windows(8).enumerate() {
        if !window.iter().all(u8::is_ascii_hexdigit) {
            continue;
        }
        let end = i + 8;
        let pair = (bytes[..i].last().copied(), bytes.get(end).copied());
        let bounded = |b: Option<u8>| b.is_none_or(|c| b".-_~ ".contains(&c));
        let span = match pair {
            (Some(b'['), Some(b']')) | (Some(b'('), Some(b')')) | (Some(b'{'), Some(b'}')) => {
                i - 1..end + 1
            }
            (left, right) if extended && bounded(left) && bounded(right) => i..end,
            _ => continue,
        };
        tags.push(Candidate {
            span,
            digits: i..end,
            value: value(&stem[i..end])?,
        });
    }
    Ok(tags)
}

fn split(path: &Path) -> Result<(&str, &str), TagError> {
    let name = component(path)?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or(TagError::InvalidComponent)?;
    Ok((stem, &name[stem.len()..]))
}

/// Extract candidates in basename order, excluding the final extension.
///
/// # Errors
/// Rejects invalid basenames, invalid patterns or captures and overlapping matches.
pub fn extract(name: impl AsRef<Path>, mode: Mode<'_>) -> Result<Vec<Candidate>, TagError> {
    let (stem, _) = split(name.as_ref())?;
    candidates(stem, mode)
}

#[derive(Clone, Copy, Debug)]
pub enum Format {
    Brackets,
    Parentheses,
    Braces,
}

#[derive(Clone, Copy, Debug)]
pub enum Case {
    Upper,
    Lower,
}

/// Selection is one-based and applies only to this invocation.
#[derive(Clone, Copy, Debug)]
pub enum Edit {
    Append(u32),
    Remove(Option<usize>),
    Replace(Option<usize>, u32),
    Reformat(Option<usize>, Format, Case),
}

/// Propose a new basename without reading or writing any file.
///
/// # Errors
/// Propagates extraction errors and refuses ambiguous, invalid or redundant edits.
pub fn edit(name: impl AsRef<Path>, mode: Mode<'_>, edit: Edit) -> Result<PathBuf, TagError> {
    let (stem, suffix) = split(name.as_ref())?;
    let tags = candidates(stem, mode)?;
    let select = |selection: Option<usize>| match (selection, tags.as_slice()) {
        (Some(n), _) => n
            .checked_sub(1)
            .and_then(|i| tags.get(i))
            .ok_or(TagError::InvalidSelection),
        (None, []) => Err(TagError::MissingTag),
        (None, [tag]) if tag.span.start != 0 || tag.span.end == stem.len() => Ok(tag),
        (None, _) => Err(TagError::Ambiguous),
    };
    let mut result = stem.to_owned();
    match edit {
        Edit::Append(crc) => {
            if !tags.is_empty() {
                return Err(TagError::AlreadyTagged);
            }
            result.push_str(&format!(" [{crc:08X}]"));
        }
        Edit::Remove(index) => {
            let mut span = select(index)?.span.clone();
            if stem[..span.start].ends_with(' ') {
                span.start -= 1;
            }
            result.replace_range(span, "");
        }
        Edit::Replace(index, crc) => {
            result.replace_range(select(index)?.digits.clone(), &format!("{crc:08X}"));
        }
        Edit::Reformat(index, format, case) => {
            let tag = select(index)?;
            let digits = match case {
                Case::Upper => format!("{:08X}", tag.value),
                Case::Lower => format!("{:08x}", tag.value),
            };
            let replacement = match format {
                Format::Brackets => format!("[{digits}]"),
                Format::Parentheses => format!("({digits})"),
                Format::Braces => format!("{{{digits}}}"),
            };
            result.replace_range(tag.span.clone(), &replacement);
        }
    }
    if result.is_empty() {
        return Err(TagError::EmptyStem);
    }
    if result == stem {
        return Err(TagError::Unchanged);
    }
    result.push_str(suffix);
    component(Path::new(&result))?;
    Ok(result.into())
}
