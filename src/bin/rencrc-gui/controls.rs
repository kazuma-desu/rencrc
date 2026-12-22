use crate::{Form, State, model::Action};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use rencrc::tags::Format;

pub struct Fields {
    pub filter: Entity<InputState>,
    pub pattern: Entity<InputState>,
    pub candidate: Entity<InputState>,
    literal: Entity<InputState>,
    manifest: Entity<InputState>,
}

#[derive(Clone, Copy)]
enum Field {
    Filter,
    Pattern,
    Candidate,
    Literal,
    Manifest,
}

impl Fields {
    pub fn new(index: usize, window: &mut Window, cx: &mut Context<State>) -> Self {
        let mut input = |kind: Field, label: &'static str| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(label));
            cx.subscribe_in(
                &field,
                window,
                move |state, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        state.focus.focus(window, cx);
                        return;
                    }
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
                    let page = &mut state.pages[index];
                    match kind {
                        Field::Filter => {
                            page.query = value.to_lowercase();
                            page.filter_rows();
                        }
                        Field::Pattern => {
                            page.reset_candidate(window, cx);
                            page.edit().pattern = value;
                        }
                        Field::Literal => page.edit().literal = value,
                        Field::Candidate => page.edit().candidate = value,
                        Field::Manifest => page.edit().manifest = value,
                    }
                    cx.notify();
                },
            )
            .detach();
            field
        };
        Self {
            filter: input(Field::Filter, "Filter files or status"),
            pattern: input(Field::Pattern, "Custom regex"),
            candidate: input(Field::Candidate, "Tag #"),
            literal: input(Field::Literal, "Expected CRC32"),
            manifest: input(Field::Manifest, "SFV file path"),
        }
    }
}

fn field(input: &Entity<InputState>, label: &'static str, width: f32) -> Div {
    div()
        .w(px(width))
        .child(Input::new(input).aria_label(label).small())
}

impl State {
    pub fn toggle_extended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.page_mut();
        page.reset_candidate(window, cx);
        let f = page.edit();
        f.extended = !f.extended;
        cx.notify();
    }

    pub fn operations(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let page = self.page();
        let action = page.review.form().action;
        let mut group = v_flex().w_full().gap_1();
        for actions in Action::ALL.chunks(if compact { 5 } else { 9 }) {
            let mut bar = h_flex().gap_1();
            for &choice in actions {
                bar = bar.child(
                    Button::new(choice.label())
                        .ghost()
                        .small()
                        .label(choice.label())
                        .selected(action == choice)
                        .disabled(page.cancel.is_some())
                        .on_click(cx.listener(move |state, _, window, cx| {
                            if state.page().review.form().action != choice {
                                state.page_mut().edit().action = choice;
                                state.options_open = matches!(
                                    choice,
                                    Action::Verify
                                        | Action::Create
                                        | Action::Check
                                        | Action::Reformat
                                );
                                state.focus.focus(window, cx);
                                cx.notify();
                            }
                        })),
                );
            }
            group = group.child(bar);
        }
        group
    }

    pub fn options(&self, cx: &mut Context<Self>) -> Div {
        let page = self.page();
        let f = page.review.form();
        let fields = &page.fields;
        let toggle = |label: &'static str, checked: bool, get: fn(&mut Form) -> &mut bool| {
            Checkbox::new(label)
                .small()
                .label(label)
                .checked(checked)
                .on_click(cx.listener(move |state, value: &bool, _, cx| {
                    *get(state.page_mut().edit()) = *value;
                    cx.notify();
                }))
        };
        let mut row = h_flex()
            .gap_3()
            .flex_wrap()
            .child(toggle("Recursive", f.recursive, |f| &mut f.recursive))
            .child(toggle("Video only", f.videos, |f| &mut f.videos))
            .child(
                h_flex()
                    .gap_1()
                    .child("Workers")
                    .child(
                        Button::new("less")
                            .small()
                            .label("−")
                            .accessibility_label("Fewer workers")
                            .disabled(f.workers == 1)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.page_mut().edit().workers -= 1;
                                cx.notify();
                            })),
                    )
                    .child(div().w(px(22.)).text_center().child(f.workers.to_string()))
                    .child(
                        Button::new("more")
                            .small()
                            .label("+")
                            .accessibility_label("More workers")
                            .disabled(f.workers == 16)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.page_mut().edit().workers += 1;
                                cx.notify();
                            })),
                    ),
            );
        if f.action.selectable() || f.action == Action::Append {
            if f.pattern.is_empty() {
                row = row.child(
                    Checkbox::new("extended")
                        .small()
                        .label("Extended")
                        .checked(f.extended)
                        .on_click(cx.listener(|s, _, window, cx| s.toggle_extended(window, cx))),
                );
            }
            row = row.child(field(&fields.pattern, "Custom regex", 158.));
        }
        if f.action.selectable() {
            row = row.child(field(&fields.candidate, "Tag #", 74.));
        }
        let mut options = v_flex().gap_2().text_size(px(13.)).child(row);
        match f.action {
            Action::Verify => {
                options = options.child(
                    h_flex()
                        .gap_3()
                        .flex_wrap()
                        .child(toggle("Filename", f.filename, |f| &mut f.filename))
                        .child(toggle("Require tag", f.require, |f| &mut f.require))
                        .child(field(&fields.literal, "Expected CRC32", 160.))
                        .child(field(&fields.manifest, "SFV input path", 280.)),
                )
            }
            Action::Create | Action::Check => {
                let create = f.action == Action::Create;
                options =
                    options.child(
                        h_flex()
                            .gap_3()
                            .child(if create { "Output" } else { "Manifest" })
                            .child(field(
                                &fields.manifest,
                                if create {
                                    "SFV output path"
                                } else {
                                    "SFV input path"
                                },
                                330.,
                            ))
                            .child(div().text_color(cx.theme().muted_foreground).child(
                                if create {
                                    "Choose a new .sfv path"
                                } else {
                                    "No inputs checks all entries"
                                },
                            )),
                    );
            }
            Action::Reformat => {
                let mut style = h_flex().gap_2().child("Tag style");
                for (format, label) in [
                    (Format::Brackets, "[ ]"),
                    (Format::Parentheses, "( )"),
                    (Format::Braces, "{ }"),
                ] {
                    style = style.child(
                        Button::new(label)
                            .small()
                            .label(label)
                            .selected(
                                std::mem::discriminant(&f.format)
                                    == std::mem::discriminant(&format),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.page_mut().edit().format = format;
                                cx.notify();
                            })),
                    );
                }
                options =
                    options.child(style.child(toggle("Lowercase", f.lower, |f| &mut f.lower)));
            }
            _ => {}
        }
        options
    }
}
