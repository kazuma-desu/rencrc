use crate::{
    ExternalPaths, KeyBinding, Page, State, results,
    tree::{Kind, Only, count},
};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, Theme, ThemeMode, TitleBar,
    button::{Button, ButtonVariants},
    h_flex,
    input::Input,
    resizable::{h_resizable, resizable_panel},
    v_flex,
};
use gpui_kit_assets::IconName;

actions!(
    rencrc,
    [
        Run,
        Cancel,
        NewJob,
        Filter,
        ToggleTheme,
        ToggleInspector,
        Quit,
        OpenFiles,
        OpenFolder
    ]
);

pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-r", Run, None),
        KeyBinding::new("escape", Cancel, None),
        KeyBinding::new("ctrl-n", NewJob, None),
        KeyBinding::new("ctrl-f", Filter, None),
        KeyBinding::new("ctrl-i", ToggleInspector, None),
        KeyBinding::new("ctrl-t", ToggleTheme, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("ctrl-o", OpenFiles, None),
        KeyBinding::new("ctrl-shift-o", OpenFolder, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

pub fn palette(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.font_family = "Noto Sans CJK JP".into();
        theme.mono_font_family = "Adwaita Mono".into();
        let dark = theme.is_dark();
        theme.primary = rgb(if dark { 0xa9adff } else { 0x5357cf }).into();
        theme.primary_foreground = rgb(if dark { 0x16162b } else { 0xffffff }).into();
        theme.primary_hover = rgb(if dark { 0xbec1ff } else { 0x4549bb }).into();
        theme.primary_active = rgb(if dark { 0x969bea } else { 0x353998 }).into();
    });
}

fn tool(id: &'static str, icon: IconName, tip: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(Icon::new(icon))
        .tooltip(tip)
        .accessibility_label(id)
}

impl State {
    fn theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = if cx.theme().is_dark() {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        Theme::change(mode, Some(window), cx);
        palette(cx);
        cx.notify();
    }

    fn switch(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == self.pages.len() {
            self.pages.push(Page::new(vec![], index, window, cx));
        }
        self.current = index;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn header(&self, cx: &mut Context<Self>) -> TitleBar {
        let page = self.page();
        let busy = self.pages.iter().filter(|p| p.cancel.is_some()).count();
        let multiple = self.pages.len() > 1;
        let dark = cx.theme().is_dark();
        TitleBar::new()
            .h(px(44.))
            .child(
                h_flex()
                    .pl_2()
                    .gap_2()
                    .child(
                        div()
                            .rounded_md()
                            .bg(cx.theme().primary)
                            .text_color(cx.theme().primary_foreground)
                            .font_bold()
                            .text_center()
                            .w(px(23.))
                            .line_height(px(23.))
                            .child("#"),
                    )
                    .child(div().font_bold().text_size(px(16.)).child("rencrc"))
                    .child(div().text_color(cx.theme().muted_foreground).child("/"))
                    .child(page.review.form().action.label()),
            )
            .child(
                h_flex()
                    .gap_1()
                    .pr_2()
                    .when(busy > 0, |b| b.child(format!("{busy} active")))
                    .when(multiple, |b| {
                        b.child(
                            tool("Previous job", IconName::ChevronLeft, "Previous job")
                                .disabled(self.current == 0)
                                .on_click(cx.listener(|s, _, w, c| {
                                    s.switch(s.current.saturating_sub(1), w, c)
                                })),
                        )
                        .child(format!("Job {} / {}", self.current + 1, self.pages.len()))
                        .child(
                            tool("Next job", IconName::ChevronRight, "Next job")
                                .disabled(self.current + 1 == self.pages.len())
                                .on_click(cx.listener(|s, _, w, c| s.switch(s.current + 1, w, c))),
                        )
                    })
                    .child(
                        tool("New job", IconName::Plus, "New job · Ctrl+N")
                            .label("New job")
                            .on_click(cx.listener(|s, _, w, c| s.switch(s.pages.len(), w, c))),
                    )
                    .child(
                        tool(
                            "Toggle theme",
                            if dark { IconName::Sun } else { IconName::Moon },
                            "Toggle theme · Ctrl+T",
                        )
                        .on_click(cx.listener(|s, _, w, c| s.theme(w, c))),
                    )
                    .child(
                        tool(
                            "Toggle inspector",
                            IconName::PanelRight,
                            "Toggle inspector · Ctrl+I",
                        )
                        .selected(self.inspector_open)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.inspector_open = !s.inspector_open;
                            cx.notify();
                        })),
                    ),
            )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let page = self.page();
        let f = page.review.form();
        let busy = page.cancel.is_some();
        let count = page.review.apply_count();
        let total = page.review.report().map_or(0, |r| r.results.len());
        h_flex()
            .w_full()
            .gap_2()
            .child(
                Button::new("files")
                    .icon(Icon::new(IconName::File))
                    .label("Add files")
                    .tooltip("Ctrl+O")
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, w, c| s.picker(false, w, c))),
            )
            .child(
                Button::new("folder")
                    .icon(Icon::new(IconName::FolderOpen))
                    .label("Add folders")
                    .tooltip("Ctrl+Shift+O")
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, w, c| s.picker(true, w, c))),
            )
            .when(!f.inputs.is_empty(), |bar| {
                bar.child(
                    Button::new("clear")
                        .ghost()
                        .label(format!("Clear ({})", f.inputs.len()))
                        .disabled(busy)
                        .on_click(cx.listener(|s, _, w, c| s.clear(w, c))),
                )
            })
            .child(div().flex_1())
            .child(
                tool("Options", IconName::Settings2, "Job options")
                    .label("Options")
                    .selected(self.options_open)
                    .disabled(busy)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.options_open = !s.options_open;
                        cx.notify();
                    })),
            )
            .when(busy || count.is_some() || page.listing.is_some(), |bar| {
                bar.child(
                    Button::new("cancel")
                        .label("Cancel")
                        .on_click(cx.listener(|s, _, w, c| s.cancel(w, c))),
                )
            })
            .when(!busy, |bar| {
                bar.child(
                    Button::new("run")
                        .label(if f.action.writes() { "Preview" } else { "Run" })
                        .when(count.is_none(), |b| b.primary())
                        .tooltip("Ctrl+R")
                        .on_click(cx.listener(|s, _, _, c| s.submit(false, c))),
                )
            })
            .when_some(count.filter(|_| !busy), |bar, n| {
                bar.child(
                    Button::new("apply")
                        .primary()
                        .label(format!("Apply {n} of {total}"))
                        .on_click(cx.listener(|s, _, _, c| s.submit(true, c))),
                )
            })
    }

    fn list_keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let page = self.page();
        let pos = page
            .selected
            .and_then(|i| page.shown.binary_search(&i).ok())
            .unwrap_or(0);
        let last = page.shown.len().saturating_sub(1);
        let next = match event.keystroke.key.as_str() {
            "up" => pos.saturating_sub(1),
            "down" => (pos + 1).min(last),
            "home" => 0,
            "end" => last,
            "pageup" => pos.saturating_sub(10),
            "pagedown" => (pos + 10).min(last),
            "delete" => {
                if let Some(i) = page.selected {
                    self.remove(i, window, cx);
                }
                return;
            }
            side @ ("left" | "right") => {
                let Some(i) = page.selected else { return };
                let node = &page.tree.nodes()[i];
                let folder = node.kind == Kind::Folder;
                let open = folder && (node.open || page.filtering());
                match (side, open) {
                    ("left", true) if !page.filtering() => return self.toggle(i, cx),
                    ("right", false) if folder => return self.toggle(i, cx),
                    ("right", true) => (pos + 1).min(last),
                    ("left", _) => match page.tree.parent(i) {
                        Some(parent) => return self.select(parent, window, cx),
                        None => return,
                    },
                    _ => return,
                }
            }
            _ => return,
        };
        if let Some(&index) = page.shown.get(next) {
            self.select(index, window, cx);
        }
    }
}

impl Render for State {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = window.viewport_size().width < px(985.);
        let page = self.page();
        let totals = page.tree.totals();
        let listed = totals.files + totals.excluded;
        let summary = if page.filtering() {
            let nodes = page.tree.nodes();
            let folder = |&&i: &&usize| nodes[i].kind != Kind::Folder;
            let shown = page.shown.iter().filter(folder).count();
            format!("{} / {} shown", count(shown), count(listed))
        } else {
            format!(
                "{} files · {}",
                count(totals.files),
                rencrc::size(totals.size)
            )
        };
        let reads = page.review.form().action.reads();
        let message = if let Some(listing) = &page.listing {
            format!("Listing… {} items · Esc stops", count(listing.count))
        } else if !page.message.is_empty() && page.cancel.is_some() {
            page.message.clone()
        } else if let Some((done, all)) = page.applying {
            format!("Applying {} / {} changes", count(done), count(all))
        } else if page.cancel.is_some() {
            page.meter.summary(&totals, reads)
        } else if page.review.apply_count().is_some() && page.filtering() {
            "Apply includes hidden planned files".into()
        } else if page.message.is_empty() {
            "Read only until Apply".into()
        } else {
            page.message.clone()
        };
        let border = cx.theme().border;
        let muted = cx.theme().muted_foreground;
        let list = self.results(window, cx);
        let body = if self.inspector_open && !page.tree.nodes().is_empty() {
            h_resizable("workspace")
                .child(
                    resizable_panel()
                        .size_range(px(420.)..Pixels::MAX)
                        .child(list),
                )
                .child(
                    resizable_panel()
                        .size(px(if compact { 304. } else { 365. }))
                        .size_range(px(300.)..px(700.))
                        .child(self.inspector(window, cx)),
                )
                .into_any_element()
        } else {
            list
        };
        let footer = h_flex()
            .flex_none()
            .h(px(32.))
            .px_3()
            .gap_3()
            .border_t_1()
            .border_color(border)
            .bg(cx.theme().secondary)
            .text_size(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(message),
            )
            .child(div().text_color(muted).child(if compact {
                "Ctrl+R  Run    Esc  Cancel"
            } else {
                "↑ ↓  Select      ← →  Folders      Ctrl+F  Filter      Ctrl+R  Run / Preview      Esc  Cancel"
            }));
        let commands = v_flex()
            .flex_none()
            .px_3()
            .py_3()
            .gap(px(10.))
            .border_b_1()
            .border_color(border)
            .child(self.toolbar(cx))
            .child(self.operations(compact, cx))
            .when(self.options_open && page.cancel.is_none(), |v| {
                v.child(self.options(cx))
            });
        let mut filters = h_flex()
            .id("outcomes")
            .flex_1()
            .min_w_0()
            .gap_2()
            .overflow_x_scroll();
        let outcomes = page.review.report().into_iter().flat_map(|r| &r.summary);
        let mut chips: Vec<_> = outcomes
            .map(|(&status, &n)| {
                let (label, color) = results::status(status, cx);
                (Only::Status(status), label, color, n)
            })
            .collect();
        if totals.excluded > 0 {
            chips.push((Only::Excluded, "Excluded", muted, totals.excluded));
        }
        for (i, (only, label, color, n)) in chips.into_iter().enumerate() {
            filters = filters.child(
                Button::new(("outcome", i))
                    .small()
                    .ghost()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .text_color(color)
                            .child(label)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(count(n))),
                    )
                    .accessibility_label(format!("Filter {label}"))
                    .selected(page.only == Some(only))
                    .on_click(cx.listener(move |s, _, window, cx| {
                        let page = s.page_mut();
                        page.only = (page.only != Some(only)).then_some(only);
                        page.filter_rows();
                        s.focus.focus(window, cx);
                        cx.notify();
                    })),
            );
        }
        let filter = h_flex()
            .h(px(44.))
            .flex_none()
            .px_3()
            .gap_3()
            .border_b_1()
            .border_color(border)
            .child(
                div().w(px(220.)).child(
                    Input::new(&page.fields.filter)
                        .small()
                        .prefix(Icon::new(IconName::Search))
                        .cleanable(true)
                        .aria_label("Filter results"),
                ),
            )
            .child(div().text_color(muted).text_size(px(12.)).child(summary))
            .child(filters);
        v_flex()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_size(px(14.))
            // GPUI 0.3 translates external drags after checking modality. A keyboard
            // selection otherwise suppresses the hover check used by on_drop.
            .on_drag_move::<ExternalPaths>(|drag, window, cx| {
                if window.last_input_was_keyboard() {
                    let movement = drag.event.clone();
                    window.defer(cx, move |window, cx| {
                        if cx.has_active_drag() {
                            window.dispatch_event(PlatformInput::MouseMove(movement), cx);
                        }
                    });
                }
            })
            .on_drop(
                cx.listener(|s, paths: &ExternalPaths, w, c| s.add(paths.paths().to_vec(), w, c)),
            )
            .on_key_down(cx.listener(Self::list_keys))
            .on_action(cx.listener(|s, _: &Run, _, c| s.submit(false, c)))
            .on_action(cx.listener(|s, _: &OpenFiles, w, c| s.picker(false, w, c)))
            .on_action(cx.listener(|s, _: &OpenFolder, w, c| s.picker(true, w, c)))
            .on_action(cx.listener(|s, _: &Cancel, w, c| s.cancel(w, c)))
            .on_action(cx.listener(|s, _: &ToggleTheme, w, c| s.theme(w, c)))
            .on_action(cx.listener(|s, _: &ToggleInspector, _, c| {
                s.inspector_open = !s.inspector_open;
                c.notify();
            }))
            .on_action(cx.listener(|s, _: &NewJob, w, c| s.switch(s.pages.len(), w, c)))
            .on_action(cx.listener(|s, _: &Filter, w, c| {
                s.page().fields.filter.update(c, |i, c| i.focus(w, c))
            }))
            .child(self.header(cx))
            .child(commands)
            .when(!page.tree.nodes().is_empty(), |v| v.child(filter))
            .child(v_flex().flex_1().min_h_0().overflow_hidden().child(body))
            .child(footer)
    }
}
