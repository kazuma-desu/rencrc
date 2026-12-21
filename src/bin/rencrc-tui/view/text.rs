use ratatui::{prelude::*, widgets::Paragraph};
use rencrc::jobs::FileResult;
use std::fmt::Write;

pub(super) fn safe(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

pub(super) fn details(r: &FileResult) -> String {
    let mut s = format!("Old: {}", safe(&r.path.to_string_lossy()));
    if let Some(path) = &r.destination {
        let _ = write!(s, "\nNew: {}", safe(&path.to_string_lossy()));
    }
    if let Some(v) = r.calculated {
        let _ = write!(s, "\nCRC32: {v:08X}");
    }
    if let Some(err) = &r.error {
        let _ = write!(s, "\n{}", safe(err));
    }
    for path in &r.warnings {
        let _ = write!(s, "\nWarning: companion {}", safe(&path.to_string_lossy()));
    }
    for (n, c) in r.candidates.iter().enumerate() {
        let _ = write!(s, "\n#{} {:08X} bytes {:?}", n + 1, c.value, c.span);
    }
    for c in &r.comparisons {
        let expected = c
            .expected
            .map_or_else(|| "-".into(), |v| format!("{v:08X}"));
        let _ = write!(s, "\n{:?}: {expected}  {:?}", c.source, c.outcome);
    }
    s
}

// Keep the unique end of a long path visible in compact forms.
pub(super) fn compact(value: String, width: usize) -> String {
    let line = Line::from(value.as_str());
    let mut remaining = line.width();
    if remaining <= width {
        return value;
    }
    let mut start = 0;
    for g in line.styled_graphemes(Style::default()) {
        start += g.symbol.len();
        remaining -= Span::raw(g.symbol).width();
        if remaining < width {
            break;
        }
    }
    format!("…{}", &value[start..])
}

// Split only between display graphemes. Count the same lines we render so
// scrolling remains bounded when the terminal changes width.
pub(super) fn inspect(f: &mut Frame, area: Rect, text: String, offset: &mut u16) {
    let mut rows = vec![];
    for line in text.lines() {
        let mut row = String::new();
        let mut width = 0;
        let line = Line::from(line);
        for g in line.styled_graphemes(Style::default()) {
            let w = Span::raw(g.symbol).width();
            if width + w > usize::from(area.width) {
                rows.push(Line::from(row));
                row = String::new();
                width = 0;
            }
            row.push_str(g.symbol);
            width += w;
        }
        rows.push(Line::from(row));
    }
    let last = rows.len().saturating_sub(usize::from(area.height));
    *offset = (*offset).min(u16::try_from(last).unwrap_or(u16::MAX));
    f.render_widget(Paragraph::new(rows).scroll((*offset, 0)), area);
}
