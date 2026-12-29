use crate::{
    Page, State, display,
    tree::{Kind, Node, State as Progress, count, label, name, reason},
};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    scroll::ScrollableElement,
    v_flex,
};
use rencrc::jobs::{FileResult, Outcome, Source, Status};
use std::{ops::Range, path::Path};

fn crc(value: Option<u32>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{v:08X}"))
}

fn expected(file: &FileResult) -> String {
    if file.comparisons.is_empty() {
        return match file.candidates.as_slice() {
            [] => crc(None),
            [tag] => crc(Some(tag.value)),
            tags => format!("{} tags", tags.len()),
        };
    }
    let mut values = file.comparisons.iter().filter_map(|cmp| cmp.expected);
    match values.next() {
        Some(first) if values.any(|v| v != first) => "Multiple".into(),
        value => crc(value),
    }
}

pub(crate) fn status(status: Status, cx: &App) -> (&'static str, Hsla) {
    let theme = cx.theme();
    let (good, warning, bad) = if theme.is_dark() {
        (0x74dbad, 0xffca75, 0xff9398)
    } else {
        (0x07663c, 0x834900, 0xaf2338)
    };
    let color = match status {
        Status::Calculated | Status::Extracted | Status::Matched | Status::Applied => {
            rgb(good).into()
        }
        Status::Planned => theme.primary,
        Status::Skipped | Status::Cancelled => theme.muted_foreground,
        Status::Ambiguous | Status::MissingTag | Status::MissingReference => rgb(warning).into(),
        _ => rgb(bad).into(),
    };
    (label(status), color)
}

fn mono(cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(13.))
}

// 1px list border + 2px selection edge + 10px aligns text with the controls above.
fn line() -> Div {
    h_flex()
        .w_full()
        .h(px(36.))
        .pl(px(10.))
        .pr(px(12.))
        .gap(px(10.))
}

fn columns(row: Div, expected: Div, calculated: Div, outcome: Div) -> Div {
    row.child(expected.flex_none().w(px(76.)).truncate())
        .child(calculated.flex_none().w(px(80.)).truncate())
        .child(outcome.flex_none().w(px(96.)).truncate())
}

// The three result columns together, for rows that show one value instead.
fn wide(row: Div, text: String, fraction: Option<f32>, cx: &App) -> Div {
    let theme = cx.theme();
    row.child(
        v_flex()
            .flex_none()
            .w(px(272.))
            .gap(px(4.))
            .text_size(px(12.))
            .text_color(theme.muted_foreground)
            .child(div().w_full().truncate().child(text))
            .when_some(fraction, |block, fraction| {
                let bar = div().w_full().h(px(3.)).rounded_full();
                block.child(
                    bar.bg(theme.border).child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(theme.primary)
                            .w(relative(fraction.clamp(0., 1.))),
                    ),
                )
            }),
    )
}

impl Page {
    fn reads(&self) -> bool {
        self.review.form().action.reads()
    }

    fn running(&self) -> bool {
        self.cancel.is_some() && self.applying.is_none()
    }

    fn folder_progress(&self, node: &Node) -> (String, Option<f32>) {
        let t = &node.totals;
        let mut parts = Vec::new();
        let mut fraction = None;
        if node.partial {
            parts.push(match self.listing {
                Some(_) => "Listing…".to_owned(),
                None => "Not fully listed".to_owned(),
            });
        }
        if let Progress::Done(status) = node.state {
            parts.push(label(status).to_owned());
        }
        if node.error.is_some() && t.files == 0 {
            // Nothing in it could be listed, so there is nothing to count.
        } else if self.running() {
            let done = t.fraction(self.reads());
            if self.reads() && t.size > 0 {
                parts.push(format!("{}%", (done * 100.) as u32));
            }
            parts.push(format!("{}/{} files", count(t.done), count(t.files)));
            fraction = Some(done);
        } else if self.review.report().is_none() {
            if !node.partial || t.files > 0 {
                parts.push(format!("{} files", count(t.files)));
                parts.push(rencrc::size(t.size));
            }
        } else {
            // Problems sort last, but must survive a summary cut short.
            let outcomes = t.outcomes.iter().rev();
            parts.extend(outcomes.map(|(&s, &n)| format!("{} {}", count(n), label(s))));
        }
        if t.excluded > 0 {
            parts.push(format!("{} excluded", count(t.excluded)));
        }
        (parts.join(" · "), fraction)
    }

    fn file_progress(&self, node: &Node) -> (String, Option<f32>) {
        let t = &node.totals;
        match node.state {
            Progress::Reading if self.reads() && t.size > 0 => {
                let done = t.fraction(true);
                let bytes = rencrc::size_progress(t.read, t.size);
                (format!("{}% · {bytes}", (done * 100.) as u32), Some(done))
            }
            Progress::Reading => ("Checking…".into(), None),
            _ if self.running() => (format!("Waiting · {}", rencrc::size(t.size)), None),
            _ => (rencrc::size(t.size), None),
        }
    }
}

impl State {
    fn file_row(&self, pos: usize, cx: &Context<Self>) -> AnyElement {
        let page = self.page();
        let index = page.shown[pos];
        let node = &page.tree.nodes()[index];
        let selected = page.selected == Some(index);
        let folder = node.kind == Kind::Folder;
        let open = folder && (node.open || page.filtering());
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let title = name(&node.path);
        // Where an added item is, or what a closed folder is busy with.
        let hint = match page.tree.current(index).filter(|_| folder && !open) {
            Some(current) => name(&current.path),
            None if node.depth == 0 => node
                .path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map_or_else(String::new, display),
            None => String::new(),
        };
        let arrow = div().flex_none().w(px(16.));
        let row = line()
            .pl(px(10. + 18. * node.depth.min(10) as f32))
            .text_size(px(13.))
            .border_l_2()
            .border_color(transparent_black())
            .when(selected, |row| {
                row.border_color(theme.primary)
                    .bg(theme.primary.opacity(0.14))
            })
            .map(|row| {
                if folder {
                    let icon = if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    };
                    row.child(
                        arrow
                            .id(("fold", index))
                            .child(Icon::new(icon).size(px(14.)).text_color(muted))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.stop_propagation();
                                s.toggle(index, cx);
                            })),
                    )
                } else if node.depth > 0 {
                    row.child(arrow)
                } else {
                    row
                }
            })
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .overflow_hidden()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_middle()
                            .when(folder, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .when(matches!(node.kind, Kind::Excluded(_)), |d| {
                                d.text_color(muted)
                            })
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_start()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child(hint),
                    ),
            )
            .when(
                node.depth == 0 && page.cancel.is_none() && !page.review.form().inputs.is_empty(),
                |row| {
                    row.child(
                        Button::new(("remove", index))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip("Remove · Delete")
                            .accessibility_label(format!("Remove {title}"))
                            .on_click(cx.listener(move |s, _, window, cx| {
                                cx.stop_propagation();
                                s.remove(index, window, cx);
                            })),
                    )
                },
            );
        let outcome = |state: Status| {
            let (label, color) = status(state, cx);
            h_flex()
                .gap_2()
                .text_color(color)
                .child(div().size(px(6.)).rounded_full().bg(color))
                .child(label)
        };
        let results = page.review.report().map(|report| &report.results);
        let file = node.row.and_then(|row| results?.get(row));
        let (row, text) = match (node.kind, node.state) {
            (Kind::Folder, _) => {
                let (text, fraction) = page.folder_progress(node);
                (wide(row, text.clone(), fraction, cx), text)
            }
            (Kind::Excluded(why), _) => {
                (wide(row, reason(why).into(), None, cx), reason(why).into())
            }
            (Kind::File, Progress::Done(state)) => {
                if let Some(file) = file {
                    let (expected, calculated) = (expected(file), crc(file.calculated));
                    let text = format!(
                        "{}, expected {expected}, calculated {calculated}",
                        label(state)
                    );
                    let row = columns(
                        row,
                        mono(cx).child(expected),
                        mono(cx).child(calculated),
                        outcome(state),
                    );
                    (row, text)
                } else {
                    // Values arrive with the report; until then only the outcome is known.
                    let row = row.child(outcome(state).flex_none().w(px(272.)));
                    (row, label(state).to_owned())
                }
            }
            (Kind::File, _) => {
                let (text, fraction) = page.file_progress(node);
                (wide(row, text.clone(), fraction, cx), text)
            }
        };
        row.id(("file-row", index))
            .role(Role::TreeItem)
            .aria_label(format!("{}, {text}", display(&node.path)))
            .aria_level(node.depth + 1)
            .when(folder, |row| row.aria_expanded(open))
            .aria_position_in_set(pos + 1)
            .aria_size_of_set(page.shown.len())
            .aria_selected(selected)
            .when(selected, |row| row.aria_active_descendant())
            .when(!selected, |row| row.hover(|s| s.bg(theme.muted)))
            .on_click(cx.listener(move |s, _, window, cx| s.select(index, window, cx)))
            .into_any_element()
    }

    pub(crate) fn results(&self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page = self.page();
        let theme = cx.theme();
        let report = page.review.report();
        let list = v_flex()
            .id("files")
            .role(Role::Tree)
            .aria_label(if report.is_some() {
                "File results"
            } else {
                "Input paths"
            })
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_1()
            .border_color(transparent_black())
            .focus_visible(|s| s.border_color(theme.primary));
        if page.shown.is_empty() {
            if report.is_none() && page.review.form().inputs.is_empty() && page.cancel.is_none() {
                return list
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        Icon::new(IconName::FolderOpen)
                            .size(px(40.))
                            .text_color(theme.primary),
                    )
                    .child(
                        div()
                            .text_size(px(21.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Drop files or folders here"),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child("Check CRC32 values or preview filename changes."),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .mt_2()
                            .child(
                                Button::new("empty-files")
                                    .icon(IconName::File)
                                    .label("Add files")
                                    .on_click(cx.listener(|s, _, w, c| s.picker(false, w, c))),
                            )
                            .child(
                                Button::new("empty-folder")
                                    .icon(IconName::FolderOpen)
                                    .label("Add folders")
                                    .on_click(cx.listener(|s, _, w, c| s.picker(true, w, c))),
                            ),
                    )
                    .into_any_element();
            }
            let message = match report {
                None if page.cancel.is_some() => "Listing files…",
                Some(r) if r.results.is_empty() => "No results to display.",
                _ => "No files match this filter.",
            };
            return list
                .aria_description(message)
                .items_center()
                .justify_center()
                .child(message)
                .into_any_element();
        }
        let mut header = line()
            .flex_none()
            .border_l_2()
            .border_color(transparent_black())
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .child(div().flex_1().child("File name"));
        header = if report.is_some() {
            columns(
                header,
                div().child("Expected"),
                div().child("Calculated"),
                div().child("Outcome"),
            )
        } else {
            let label = if page.running() { "Progress" } else { "Size" };
            header.child(div().flex_none().w(px(272.)).child(label))
        };
        let files = uniform_list(
            "file-list",
            page.shown.len(),
            cx.processor(|s, range: Range<usize>, _, cx| {
                range.map(|pos| s.file_row(pos, cx)).collect()
            }),
        )
        .track_scroll(&page.scroll)
        .size_full();
        list.child(
            div()
                .flex_none()
                .border_b_1()
                .border_color(theme.border)
                .child(header),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(files)
                .vertical_scrollbar(&page.scroll),
        )
        .into_any_element()
    }

    pub(crate) fn inspector(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page = self.page();
        let report = page.review.report();
        let selected = page.selected;
        let key = if report.is_some() { "result" } else { "input" };
        let scroll = window
            .use_keyed_state((key, selected.unwrap_or(usize::MAX)), cx, |_, _| {
                ScrollHandle::default()
            })
            .read(cx)
            .clone();
        let theme = cx.theme();
        let body = v_flex()
            .w_full()
            .flex_none()
            .px(px(20.))
            .py(px(18.))
            .gap(px(16.))
            .text_size(px(14.))
            .text_color(theme.foreground);
        let node = selected.and_then(|i| page.tree.nodes().get(i));
        let result = node
            .and_then(|node| node.row)
            .and_then(|row| report?.results.get(row));
        let body = match (node, result) {
            (Some(node), _) if node.kind == Kind::Folder => {
                body.children(self.folder_details(node, cx))
            }
            (Some(_), Some(file)) => body.child(self.details(file, cx)),
            (Some(node), None) => body.children(self.listed_details(node, cx)),
            (None, _) => body.child("No file selected. Filtering never changes the Apply count."),
        };
        div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(theme.background)
            .child(
                div()
                    .id("file-details")
                    .role(Role::Region)
                    .aria_label("File details")
                    .focusable()
                    .tab_stop(true)
                    .size_full()
                    .border_1()
                    .border_color(transparent_black())
                    .focus_visible(|s| s.border_color(theme.primary))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .on_key_down({
                        let scroll = scroll.clone();
                        move |event, window, cx| {
                            let mut offset = scroll.offset();
                            let height = scroll.bounds().size.height;
                            offset.y = match event.keystroke.key.as_str() {
                                "up" => offset.y + px(34.),
                                "down" => offset.y - px(34.),
                                "pageup" => offset.y + height,
                                "pagedown" => offset.y - height,
                                "home" => px(0.),
                                "end" => -scroll.max_offset().y,
                                _ => return,
                            };
                            scroll.set_offset(offset);
                            window.refresh();
                            cx.stop_propagation();
                        }
                    })
                    .child(body),
            )
            .vertical_scrollbar(&scroll)
            .into_any_element()
    }

    fn folder_details(&self, node: &Node, cx: &Context<Self>) -> Vec<Div> {
        let page = self.page();
        let t = &node.totals;
        let mut fields = vec![field("Folder", display(&node.path), cx)];
        if node.partial && page.listing.is_none() {
            let note = "Listing was stopped here. Run lists everything again.";
            fields.push(div().child(note));
        }
        fields.push(field("Size", rencrc::size(t.size), cx));
        let files = if page.running() || page.review.report().is_some() {
            format!("{} of {} checked", count(t.done), count(t.files))
        } else {
            count(t.files)
        };
        fields.push(field("Files", files, cx));
        if !t.outcomes.is_empty() {
            let mut outcomes = v_flex().gap_1();
            for (&state, &n) in &t.outcomes {
                let (label, color) = status(state, cx);
                outcomes = outcomes.child(
                    h_flex()
                        .child(div().flex_1().text_color(color).child(label))
                        .child(count(n)),
                );
            }
            fields.push(field("Outcomes", outcomes, cx));
        }
        if t.excluded > 0 {
            let text = format!("{} shown with the reason, not checked", count(t.excluded));
            fields.push(field("Excluded", text, cx));
        }
        if let Some(error) = &node.error {
            fields.push(problem(error, cx));
        }
        fields
    }

    fn listed_details(&self, node: &Node, cx: &Context<Self>) -> Vec<Div> {
        let mut fields = vec![field("Path", display(&node.path), cx)];
        if let Kind::Excluded(why) = node.kind {
            fields.push(field("Not checked", reason(why), cx));
            return fields;
        }
        fields.push(field("Size", rencrc::size(node.totals.size), cx));
        if let Some(error) = &node.error {
            fields.push(problem(error, cx));
        }
        if self.page().cancel.is_none() {
            let note = "Run a check or preview a change to inspect names, tags and CRC32 values.";
            fields.push(div().child(note));
        }
        fields
    }

    fn details(&self, file: &FileResult, cx: &Context<Self>) -> Div {
        let (label, color) = status(file.status, cx);
        let collision = file.status == Status::DestinationConflict;
        let mut body = v_flex().gap(px(16.)).child(
            div()
                .id("file-outcome")
                .role(Role::Status)
                .aria_label(label)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(label),
        );
        let source = name(&file.path);
        let manifest = self.page().review.form().action == crate::model::Action::Create;
        if manifest && let Some(path) = &file.destination {
            // SFV creation writes one manifest; the input keeps its name.
            let output = div()
                .when(collision, |d| d.line_through().text_color(color))
                .child(display(path));
            body = body
                .child(field("Source", source, cx))
                .child(field("Manifest", output, cx));
        } else if let Some(path) = &file.destination {
            let dest = name(path);
            let caption = if file.status == Status::Applied {
                "Destination"
            } else {
                "Proposed destination"
            };
            let old = changed(&source, &dest, status(Status::Mismatch, cx).1);
            let new = if collision {
                div().line_through().text_color(color).child(dest)
            } else {
                div().child(changed(&dest, &source, status(Status::Matched, cx).1))
            };
            body = body
                .child(field("Source", old, cx))
                .child(field(caption, new, cx));
        } else {
            body = body.child(field(
                if collision { "Destination" } else { "Source" },
                div().when(collision, |d| d.line_through()).child(source),
                cx,
            ));
        }
        if collision {
            body = body.child(
                div()
                    .text_color(color)
                    .child("The destination is already in use. No file will be overwritten."),
            );
        }
        if let Some(error) = &file.error
            && !collision
        {
            body = body.child(problem(error, cx));
        }
        if let Some(value) = file.calculated {
            body = body.child(field(
                "Calculated CRC32",
                mono(cx).child(crc(Some(value))),
                cx,
            ));
        }
        if !file.comparisons.is_empty() {
            let mut comparisons = v_flex().gap_1();
            for cmp in &file.comparisons {
                let source = match cmp.source {
                    Source::Filename(n) => format!("Tag #{n}"),
                    Source::Literal => "Literal".into(),
                    Source::Manifest => "SFV".into(),
                };
                let (label, color) = match cmp.outcome {
                    Outcome::Match => status(Status::Matched, cx),
                    Outcome::Mismatch => status(Status::Mismatch, cx),
                    Outcome::Missing => ("Missing", status(Status::MissingReference, cx).1),
                };
                comparisons = comparisons.child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(source))
                        .child(mono(cx).child(crc(cmp.expected)))
                        .child(div().w(px(78.)).text_color(color).child(label)),
                );
            }
            body = body.child(field("Expected CRC32", comparisons, cx));
        }
        let ambiguous = file.status == Status::Ambiguous;
        if ambiguous {
            body = body.child("Choose a tag for this file only, then run again.");
        }
        for (i, tag) in file.candidates.iter().enumerate() {
            let n = i + 1;
            let value = format!("#{n}   {:08X}", tag.value);
            let bytes = format!("Bytes {}..{}", tag.span.start, tag.span.end);
            body = body.child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex().flex_1().child(mono(cx).child(value)).child(
                            div()
                                .text_size(px(12.))
                                .text_color(cx.theme().muted_foreground)
                                .child(bytes),
                        ),
                    )
                    .when(ambiguous, |row| {
                        row.child(
                            Button::new(("use-candidate", n))
                                .small()
                                .label(format!("Use #{n}"))
                                .accessibility_label(format!("Use #{n} · this file only"))
                                .disabled(self.page().cancel.is_some())
                                .on_click(
                                    cx.listener(move |s, _, window, cx| s.choose(n, window, cx)),
                                ),
                        )
                    }),
            );
        }
        for path in &file.warnings {
            body = body.child(field("Companion", display(path), cx));
        }
        if let Some(parent) = file.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            body = body.child(field("Source folder", display(parent), cx));
        }
        if let Some(parent) = file.destination.as_deref().and_then(Path::parent)
            && Some(parent) != file.path.parent()
        {
            body = body.child(field("Destination folder", display(parent), cx));
        }
        body
    }
}

fn problem(error: &str, cx: &App) -> Div {
    div()
        .text_color(status(Status::IoError, cx).1)
        .child(error.escape_debug().to_string())
}

fn field(label: &'static str, value: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .w_full()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().line_height(relative(1.45)).child(value))
}

// Compare displayed characters, then highlight byte ranges on UTF-8 boundaries.
fn changed(text: &str, other: &str, color: Hsla) -> StyledText {
    let common = |(a, b): &(char, char)| a == b;
    let start: usize = text
        .chars()
        .zip(other.chars())
        .take_while(common)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let suffix: usize = text[start..]
        .chars()
        .rev()
        .zip(other[start..].chars().rev())
        .take_while(common)
        .map(|(ch, _)| ch.len_utf8())
        .sum();
    let end = text.len() - suffix;
    let highlight = HighlightStyle {
        color: Some(color),
        background_color: Some(color.opacity(0.12)),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    StyledText::new(text.to_owned())
        .with_highlights((start < end).then_some((start..end, highlight)))
}
