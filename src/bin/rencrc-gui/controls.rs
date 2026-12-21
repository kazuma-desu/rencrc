use crate::{Form, State, model::Action, ui::bar};
use rencrc::tags::Format;
use rune::{El, FileDialogOptions, TextEdit, Tx, col, text};
use rune_kit::{Button, SegmentedControl, Switch, TextInput};

pub fn inputs(s: &State) -> El {
    let k = s.kit();
    let paths = &s.page().review.form().inputs;
    let mut body = col().gap(10.).padding(16.).w_full();
    let line = |label: String| {
        text(label)
            .font(k.ty.ui)
            .color(k.c.text_base)
            .wrap_anywhere()
            .w_full()
    };
    if paths.is_empty() {
        body = body.child(line("Add files or folders to get started.".into()));
    }
    for input in paths {
        body = body.child(line(crate::display(input)));
    }
    col()
        .key("inputs")
        .role("region")
        .label("Input paths")
        .grow(1.)
        .scroll(rune::ScrollSpec::default())
        .child(body)
}

pub fn operations(s: &State, compact: bool) -> El {
    let action = s.page().review.form().action;
    let per_row = if compact { 5 } else { Action::ALL.len() };
    let mut body = col().gap(8.).w_full();
    for (group, actions) in Action::ALL.chunks(per_row).enumerate() {
        let offset = group * per_row;
        let labels = actions.iter().map(|a| a.label()).collect::<Vec<_>>();
        let ops = SegmentedControl::new(&labels, actions.iter().position(|a| *a == action))
            .key(format!("operation-{group}"))
            .label("Operation")
            .width(None)
            .on_pick(move |s: &mut State, i, _| {
                s.page_mut().edit().action = Action::ALL[offset + i]
            })
            .build(s.kit());
        body = body.child(ops);
    }
    body
}

pub fn picker(s: &State, folder: bool) -> El {
    let label = if folder { "Add folders" } else { "Add files" };
    Button::new(label)
        .disabled(s.page().cancel.is_some())
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let index = s.current;
            let options = FileDialogOptions {
                title: label.into(),
                ..Default::default()
            };
            let answer = move |s: &mut State, result: rune::FileDialogFilesResult, _: &mut Tx| {
                let page = &mut s.pages[index];
                match result {
                    Ok(Some(paths)) => page.add(&paths),
                    Ok(None) => {}
                    Err(error) => page.message = format!("Cannot open picker: {error}"),
                }
            };
            if folder {
                tx.open_folders(options, answer);
            } else {
                tx.open_files(options, answer);
            }
        })
        .build(s.kit())
}

fn toggle(s: &State, label: &'static str, field: fn(&mut Form) -> &mut bool, value: bool) -> El {
    Switch::new(value)
        .key(label)
        .label(label)
        .on_toggle(move |s: &mut State| {
            let flag = field(s.page_mut().edit());
            *flag = !*flag;
        })
        .build(s.kit())
}

fn field(
    s: &State,
    label: &'static str,
    width: f32,
    value: &TextEdit,
    lens: fn(&mut Form) -> &mut TextEdit,
) -> El {
    TextInput::new(value)
        .label(label)
        .placeholder(label)
        .width(Some(width))
        .on_edit(move |s: &mut State| s.page_mut().review.text_lens(lens))
        .on_change(|s: &mut State, _| {
            s.page_mut().edit();
        })
        .build(s.kit())
        .key(label)
}

pub fn options(s: &State) -> El {
    let k = s.kit();
    let f = s.page().review.form();
    let mut common = bar()
        .child(toggle(s, "Recursive", |f| &mut f.recursive, f.recursive))
        .child(toggle(s, "Video only", |f| &mut f.videos, f.videos))
        .child(
            Button::new("−")
                .disabled(f.workers == 1)
                .on_press(|s: &mut State| s.page_mut().edit().workers -= 1)
                .build(k)
                .label("Fewer workers"),
        )
        .child(
            text(format!("Workers: {}", f.workers))
                .font(k.ty.ui)
                .color(k.c.text_base),
        )
        .child(
            Button::new("+")
                .disabled(f.workers == 16)
                .on_press(|s: &mut State| s.page_mut().edit().workers += 1)
                .build(k)
                .label("More workers"),
        );
    if f.action.selectable() || f.action == Action::Append {
        if f.pattern.text.is_empty() {
            common = common.child(
                Switch::new(f.extended)
                    .key("Extended")
                    .label("Extended")
                    .on_toggle(|s: &mut State| {
                        let form = s.page_mut().edit_candidates();
                        form.extended = !form.extended;
                    })
                    .build(k),
            );
        }
        common = common.child(
            TextInput::new(&f.pattern)
                .label("Custom regex")
                .placeholder("Custom regex")
                .width(Some(142.))
                .on_edit(|s: &mut State| s.page_mut().review.text_lens(|f| &mut f.pattern))
                .on_change(|s: &mut State, _| {
                    s.page_mut().edit_candidates();
                })
                .build(k)
                .key("Custom regex"),
        );
    }
    if f.action.selectable() {
        common = common.child(field(s, "Tag #", 74., &f.candidate, |f| &mut f.candidate));
    }
    let mut group = col().w_full().gap(8.).child(common);
    match f.action {
        Action::Verify => {
            group = group.child(
                bar()
                    .child(toggle(s, "Filename", |f| &mut f.filename, f.filename))
                    .child(toggle(s, "Require tag", |f| &mut f.require, f.require))
                    .child(field(s, "Expected CRC32", 160., &f.literal, |f| {
                        &mut f.literal
                    }))
                    .child(field(s, "SFV input path", 270., &f.manifest, |f| {
                        &mut f.manifest
                    })),
            );
        }
        Action::Create | Action::Check => {
            let create = f.action == Action::Create;
            group = group.child(
                bar()
                    .child(field(
                        s,
                        if create {
                            "SFV output path"
                        } else {
                            "SFV input path"
                        },
                        340.,
                        &f.manifest,
                        |f| &mut f.manifest,
                    ))
                    .child(
                        text(if create {
                            "Preview before writing a new manifest."
                        } else {
                            "No inputs checks all manifest entries."
                        })
                        .font(k.ty.ui)
                        .color(k.c.text_muted),
                    ),
            );
        }
        Action::Reformat => {
            let style = match f.format {
                Format::Brackets => 0,
                Format::Parentheses => 1,
                Format::Braces => 2,
            };
            group = group.child(
                bar()
                    .child(
                        SegmentedControl::new(
                            &["[Brackets]", "(Parentheses)", "{Braces}"],
                            Some(style),
                        )
                        .key("style")
                        .label("Tag format")
                        .fit()
                        .on_pick(|s: &mut State, i, _| {
                            s.page_mut().edit().format =
                                [Format::Brackets, Format::Parentheses, Format::Braces][i]
                        })
                        .build(k),
                    )
                    .child(toggle(s, "Lowercase", |f| &mut f.lower, f.lower)),
            );
        }
        Action::Calculate | Action::Extract | Action::Append | Action::Replace | Action::Remove => {
        }
    }
    group
}
