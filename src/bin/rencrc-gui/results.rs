use crate::{Page, State, display};
use rencrc::jobs::{FileResult, Status};
use rune::{El, LiveRegion, ScrollSpec, TextEdit, col, row, text};
use rune_kit::{Badge, BadgeVariant, Button, Cell, Kit, Table, TableColumn, TableStyle};
use std::{borrow::Cow, path::Path};

impl Page {
    fn results(&self) -> &[FileResult] {
        self.review.report().map_or(&[], |r| &r.results)
    }

    pub fn filter_rows(&mut self) {
        let query = self.filter.text.to_lowercase();
        self.shown = self
            .results()
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                query.is_empty()
                    || name(&r.path).to_lowercase().contains(&query)
                    || format!("{:?}", r.status).to_lowercase().contains(&query)
            })
            .map(|(i, _)| i)
            .collect();
        if self.selected().is_none() {
            if let Some(i) = self.shown.first() {
                self.table.select(i.to_string());
            } else {
                self.table.reset_selection();
            }
        }
    }

    fn selected(&self) -> Option<&FileResult> {
        let index = self.table.cursor()?.parse::<usize>().ok()?;
        self.shown.binary_search(&index).ok()?;
        self.results().get(index)
    }
}

fn name(path: &Path) -> String {
    display(path.file_name().map_or(path, Path::new))
}

fn crc(value: Option<u32>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{v:08X}"))
}

fn panel(k: &Kit) -> El {
    col()
        .min_h(0.)
        .min_w(0.)
        .radius(k.radius.lg)
        .fill(k.c.bg_base)
        .border(1., k.c.border_base)
        .clip_rounded(k.radius.lg)
}

fn paragraph(k: &Kit, value: impl Into<String>) -> El {
    text(value.into())
        .font(k.ty.ui)
        .color(k.c.text_base)
        .wrap_anywhere()
        .w_full()
}

fn table(s: &State, compact: bool) -> El {
    let k = s.kit();
    let mut files = Table::new(
        |s: &State| &s.page().table,
        |s: &mut State| &mut s.page_mut().table,
        |s: &State| s.page().shown.len(),
        |s: &State, pos| Cow::Owned(s.page().shown[pos].to_string()),
    )
    .name("File results")
    .column(TableColumn::new("name", "File name").flex(1.).min(110.));
    if !compact {
        files = files.column(TableColumn::new("tags", "Candidates").width(115.));
    }
    files
        .column(
            TableColumn::new("crc", "Calculated")
                .label("Calculated CRC32")
                .width(110.),
        )
        .column(TableColumn::new("status", "Outcome").width(166.))
        .cell(|s: &State, pos, column| {
            let p = s.page();
            let file = &p.results()[p.shown[pos]];
            match column {
                "name" => Cell::text(name(&file.path)),
                "tags" => match file.candidates.as_slice() {
                    [] => Cell::text("—").muted(),
                    [one] => Cell::text(crc(Some(one.value))).mono(),
                    many => Cell::text(format!("{} tags", many.len())),
                },
                "crc" => Cell::text(crc(file.calculated)).mono(),
                _ => Cell::text(format!("{:?}", file.status)),
            }
        })
        .style(TableStyle {
            row_height: 40.,
            header_height: 38.,
            cell_pad: 10.,
            selected: k.alpha(k.c.border_focus, if k.dark { 0.32 } else { 0.18 }),
            ..TableStyle::from_kit(k)
        })
        .zebra(true)
        .scroll_bar(true)
        .build(s, k)
        .grow(1.)
        .min_h(0.)
}

fn detail(s: &State, file: &FileResult) -> El {
    let k = s.kit();
    let variant = match file.status {
        Status::Matched | Status::Applied | Status::Calculated | Status::Extracted => {
            BadgeVariant::Success
        }
        Status::Skipped | Status::Cancelled | Status::Planned => BadgeVariant::Neutral,
        Status::Ambiguous | Status::MissingTag | Status::MissingReference => BadgeVariant::Warning,
        Status::Stale
        | Status::IoError
        | Status::Invalid
        | Status::DestinationConflict
        | Status::SourceConflict
        | Status::Mismatch => BadgeVariant::Danger,
    };
    let caption = |label| text(label).font(k.ty.small_medium).color(k.c.text_muted);
    let mut info = col()
        .w_full()
        .gap(8.)
        .child(
            row().child(
                Badge::new(format!("{:?}", file.status))
                    .variant(variant)
                    .standard()
                    .build(k),
            ),
        )
        .child(caption("Source"))
        .child(paragraph(k, name(&file.path)));
    if let Some(dest) = &file.destination {
        info = info
            .child(caption(if file.status == Status::Applied {
                "Destination"
            } else {
                "Proposed destination"
            }))
            .child(paragraph(k, name(dest)));
    }
    if file.calculated.is_some() {
        info = info.child(paragraph(
            k,
            format!("Calculated CRC32   {}", crc(file.calculated)),
        ));
    }
    if file.status == Status::Ambiguous {
        info = info.child(paragraph(
            k,
            "Tag unclear. Choose a candidate for this file and run again.",
        ));
    }
    for (i, candidate) in file.candidates.iter().enumerate() {
        let label = format!(
            "#{}   {:08X}   ·   bytes {}..{}",
            i + 1,
            candidate.value,
            candidate.span.start,
            candidate.span.end
        );
        info = info.child(paragraph(k, label));
        if file.status == Status::Ambiguous {
            let path = file.path.clone();
            info = info.child(
                Button::new(format!("Use #{} · this file only", i + 1))
                    .on_press(move |s: &mut State| {
                        let form = s.page_mut().edit();
                        form.inputs = vec![path.clone()];
                        form.candidate = TextEdit::new((i + 1).to_string());
                    })
                    .build(k),
            );
        }
    }
    for cmp in &file.comparisons {
        info = info.child(paragraph(
            k,
            format!(
                "{:?}   {}   ·   {:?}",
                cmp.source,
                crc(cmp.expected),
                cmp.outcome
            ),
        ));
    }
    for warning in &file.warnings {
        info = info.child(paragraph(k, format!("Companion: {}", display(warning))));
    }
    if let Some(error) = &file.error {
        info = info.child(paragraph(k, error.escape_debug().to_string()));
    }
    if let Some(parent) = file.path.parent().filter(|p| !p.as_os_str().is_empty()) {
        info = info
            .child(caption("Source folder"))
            .child(paragraph(k, display(parent)));
    }
    if let Some(parent) = file.destination.as_deref().and_then(Path::parent)
        && Some(parent) != file.path.parent()
    {
        info = info
            .child(caption("Destination folder"))
            .child(paragraph(k, display(parent)));
    }
    info
}

pub fn workspace(s: &State, compact: bool) -> El {
    let k = s.kit();
    let p = s.page();
    let files = if p.review.report().is_none() {
        crate::controls::inputs(s)
    } else if p.shown.is_empty() {
        col()
            .grow(1.)
            .padding(16.)
            .child(paragraph(k, "No results to display."))
    } else {
        table(s, compact)
    };
    let info = if let Some(file) = p.selected() {
        detail(s, file)
    } else if p.review.report().is_some() {
        paragraph(
            k,
            "No row selected. Filtering never changes the Apply count.",
        )
    } else {
        paragraph(
            k,
            "Run a check or preview a change to inspect names, tags and CRC32 values. Apply includes all planned changes, even filtered rows.",
        )
    };
    row()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(12.)
        .child(panel(k).grow(1.).child(files))
        .child(
            panel(k)
                .w(if compact { 286. } else { 380. })
                .padding(16.)
                .gap(12.)
                .role("region")
                .label("File details")
                .live_region(LiveRegion::Polite)
                .child(
                    text("File details")
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base),
                )
                .child(
                    col()
                        .key(format!("details-{}", p.table.cursor().unwrap_or("none")))
                        .focusable(true)
                        .scroll(ScrollSpec::default())
                        .min_h(0.)
                        .grow(1.)
                        .child(info),
                ),
        )
}
