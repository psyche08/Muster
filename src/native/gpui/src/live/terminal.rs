//! Native terminal surface. Only the focused grid takes direct keys. Input
//! ordering, byte encoding, process lifetime and leases belong to AppCore.
mod grid;
mod history;
mod ime;
mod mouse;
mod paste;
mod selection;
use super::*;
use app::session_terminal_action::Action;
use std::cell::Cell;

pub(super) struct Panel {
    pub(super) input: Entity<InputState>,
    pub(super) reader: Option<history::Reader>,
    focus: FocusHandle,
    _blur: Subscription,
    pub(super) composition: ime::Composition,
    surface: Rc<grid::Surface>,
    selection: selection::Selection,
    pointer: mouse::Pointer,
    blink: Option<Task<()>>,
    show_cursor: bool,
    confirm: Option<Action>,
}
impl Panel {
    pub(super) fn hint() -> &'static str {
        t(
            "Compose text, then type it into the terminal",
            "在此编辑文本，再输入到终端",
        )
    }
    pub(super) fn stop_blink(&mut self) {
        self.blink = None;
        self.show_cursor = true;
    }
    pub(super) fn new(window: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(Self::hint()));
        cx.subscribe_in(&input, window, |d, field, e: &InputEvent, w, cx| {
            if field == &d.term.input && matches!(e, InputEvent::PressEnter { .. }) {
                d.type_text(w, cx);
            }
        })
        .detach();
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |d, _, cx| {
            d.term.composition.cancel();
            cx.notify();
        });
        Self {
            input,
            reader: None,
            focus,
            _blur: blur,
            composition: Default::default(),
            surface: Rc::default(),
            selection: Default::default(),
            pointer: Default::default(),
            blink: None,
            show_cursor: true,
            confirm: None,
        }
    }
}

pub(super) fn managed(action: Action) -> It {
    It::SessionTerminalAction(app::SessionTerminalAction {
        action: action as i32,
    })
}
fn key(name: &str) -> It {
    It::TerminalKey(app::TerminalKey {
        key: name.to_owned(),
    })
}

fn keystroke(k: &Keystroke) -> Option<It> {
    let m = k.modifiers;
    if m.platform {
        return None;
    }
    // Leave printable characters for the platform text handler. A single
    // physical key may be a dead key or just the start of a composition.
    if !m.control
        && !m.alt
        && (k.key.chars().count() == 1
            || k.key_char
                .as_ref()
                .is_some_and(|s| !s.is_empty() && !s.chars().any(char::is_control)))
    {
        return None;
    }
    let mut name = String::new();
    if m.control {
        name.push_str("ctrl-");
    }
    if m.alt {
        name.push_str("alt-");
    }
    if m.shift {
        name.push_str("shift-");
    }
    name.push_str(&k.key);
    Some(key(&name))
}

impl Desktop {
    pub(super) fn terminals(&self, cx: &Context<Self>) -> Div {
        let mut side = directory::sidebar();
        if let Some(list) = &self.vm.terminals {
            side = side.child(self.device_filter(&list.device_id, true, cx));
            let mut items = col()
                .flex_1()
                .min_h_0()
                .id("terminal-list")
                .overflow_y_scroll()
                .gap_2();
            if let Some(auth) = list
                .authorization
                .as_ref()
                .filter(|a| !a.app.is_empty() && !a.ready)
            {
                items = items.child(
                    settings::card()
                        .child(title(auth.app.clone()))
                        .child(subtle(auth.message.clone()))
                        .child(
                            action(
                                "authorize-terminal",
                                t("Request access", "申请权限"),
                                It::RequestTerminalAuthorization(Default::default()),
                                cx,
                            )
                            .disabled(auth.busy),
                        ),
                );
            }
            if list.can_create {
                let mut choices = col()
                    .flex_none()
                    .gap_1()
                    .child(subtle(t("New terminal", "新建终端")));
                for (i, src) in list.sources.iter().enumerate() {
                    choices = choices.child(
                        action(
                            ("new-terminal", i),
                            src.label.clone(),
                            It::TerminalCreate(app::TerminalCreate {
                                source: src.source.clone(),
                                ..Default::default()
                            }),
                            cx,
                        )
                        .disabled(self.vm.busy),
                    );
                }
                items = items.child(choices);
            }
            for msg in &list.errors {
                items = items.child(subtle(msg.clone()));
            }
            if list.loading {
                items = items.child(subtle(t("Loading…", "正在加载…")));
            }
            for (i, s) in list.sessions.iter().enumerate() {
                let active = self
                    .vm
                    .terminal
                    .as_ref()
                    .is_some_and(|v| v.device_id == s.device_id && v.session == s.id);
                let open = It::OpenTerminal(app::OpenTerminal {
                    device_id: s.device_id.clone(),
                    session: s.id.clone(),
                });
                items = items.child(
                    col()
                        .flex_none()
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .id(("term", i))
                        .cursor_pointer()
                        .when(active, |d| d.bg(rgb(0xdcefe9)))
                        .hover(|s| s.bg(rgb(0xe6f1ee)))
                        .child(title(s.title.clone()).truncate())
                        .child(subtle(format!("{}  ·  {}", s.device_name, s.source)).truncate())
                        .on_click(cx.listener(move |d, _, _, cx| d.dispatch(open.clone(), cx)))
                        .test_support(),
                );
            }
            side = side.child(items);
        }
        row()
            .gap_0()
            .size_full()
            .child(side)
            .child(self.terminal_body(None, cx))
    }

    pub(super) fn sync_grid(
        &mut self,
        vm: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_history(vm, w, cx);
        if ime::token(vm) != ime::token(&self.vm) {
            self.term.composition.cancel();
        }
        self.term
            .pointer
            .sync(vm.terminal.as_ref().and_then(|t| t.mouse));
        if let (Some(old), Some(new)) = (&self.vm.terminal, &vm.terminal) {
            if old.cols != new.cols
                || old.rows != new.rows
                || (self.term.selection.active() || self.term.selection.dragging)
                    && old.lines != new.lines
            {
                self.term.selection = Default::default();
            }
            if old.cursor_x != new.cursor_x || old.cursor_y != new.cursor_y {
                self.term.show_cursor = true
            }
        }
    }
    pub(super) fn cursor_timer(&mut self, w: &Window, cx: &mut Context<Self>) {
        let active = w.is_window_active()
            && self.fault.is_none()
            && self.vm.terminal.as_ref().is_some_and(|v| {
                !v.ended && !v.cursor_hidden && v.theme.as_ref().is_some_and(|t| t.cursor_blink)
            })
            && (matches!(self.vm.screen(), Screen::Terminal | Screen::Terminals)
                || self.vm.screen() == Screen::Chat
                    && self
                        .vm
                        .chat
                        .as_ref()
                        .and_then(|v| v.terminal.as_ref())
                        .is_some_and(|v| v.attached));
        if !active {
            self.term.stop_blink();
        } else if self.term.blink.is_none() {
            self.term.blink = Some(cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(550))
                        .await;
                    if weak
                        .update(cx, |d, cx| {
                            d.term.show_cursor = !d.term.show_cursor;
                            cx.notify()
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }
    fn type_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(token) = ime::token(&self.vm) else {
            return;
        };
        let field = self.term.input.read(cx);
        if field.is_composing() || field.value().is_empty() {
            return;
        }
        let text = field.value().to_string();
        self.dispatch(It::TerminalCommit(app::TerminalCommit { token, text }), cx);
        self.term.input.update(cx, |v, cx| v.set_value("", w, cx));
    }
    fn direct(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.term.focus.is_focused(window)
            || self
                .vm
                .terminal
                .as_ref()
                .is_none_or(|t| t.history.is_some() || t.paste_review.is_some())
        {
            return;
        }
        let k = &event.keystroke;
        if self.term.composition.active() || event.prefer_character_input {
            return;
        }
        let shortcut = k.modifiers.platform || k.modifiers.control && k.modifiers.shift;
        if k.key == "c" && shortcut {
            self.copy_cells(cx)
        } else if self.vm.terminal.as_ref().is_some_and(|v| v.ended) {
            return;
        } else if k.key == "v" && shortcut {
            self.paste_terminal(cx);
        } else if let Some(it) = keystroke(k) {
            self.dispatch(it, cx);
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }
    fn shell_actions(&self, v: &app::SessionTerminalView, cx: &Context<Self>) -> Div {
        let mut buttons = row()
            .flex_wrap()
            .child(action(
                "detach",
                t("Back to chat", "返回会话"),
                managed(Action::Detach),
                cx,
            ))
            .child(subtle(v.cwd.clone()).min_w_0().flex_1().truncate());
        for (kind, available, button, label) in [
            (
                Action::Restart,
                v.can_restart,
                "restart-shell",
                t("Restart…", "重启…"),
            ),
            (Action::End, v.can_end, "end-shell", t("End…", "结束…")),
        ] {
            if available {
                buttons = buttons.child(
                    Button::new(button)
                        .label(label)
                        .small()
                        .disabled(v.busy)
                        .on_click(cx.listener(move |d, _, _, cx| {
                            d.term.confirm = Some(kind);
                            cx.notify();
                        })),
                );
            }
        }
        let mut actions = col().gap_1().flex_none().child(buttons);
        if !v.error.is_empty() {
            actions = actions.child(subtle(v.error.clone()));
        }
        if let Some(kind) = self.term.confirm
            && ((kind == Action::End && v.can_end) || (kind == Action::Restart && v.can_restart))
        {
            actions = actions.child(
                row()
                    .flex_wrap()
                    .child(subtle(t(
                        "This will stop running processes in this shell.",
                        "这会停止此终端内正在运行的进程。",
                    )))
                    .child(
                        Button::new("cancel-shell")
                            .small()
                            .label(t("Cancel", "取消"))
                            .on_click(cx.listener(|d, _, _, cx| {
                                d.term.confirm = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-shell")
                            .small()
                            .disabled(v.busy)
                            .label(if kind == Action::End {
                                t("End terminal", "结束终端")
                            } else {
                                t("Restart terminal", "重启终端")
                            })
                            .on_click(cx.listener(move |d, _, _, cx| {
                                if d.term.confirm.take() == Some(kind) {
                                    d.dispatch(managed(kind), cx);
                                }
                            })),
                    ),
            );
        }
        actions
    }
    pub(super) fn terminal_body(
        &self,
        managed_view: Option<&app::SessionTerminalView>,
        cx: &Context<Self>,
    ) -> Div {
        let mut body = col().h_full().flex_1().min_w_0().p_3().gap_2();
        let Some(term) = &self.vm.terminal else {
            return body
                .justify_center()
                .items_center()
                .child(subtle(t("Choose a terminal", "选择终端")));
        };
        if let Some(view) = &term.history {
            return self.history_panel(term.history_token, view, cx);
        }
        if let Some(review) = &term.paste_review {
            return paste::panel(term, review, cx);
        }
        if let Some(v) = managed_view {
            body = body.child(self.shell_actions(v, cx));
        }
        let mut controls = row()
            .flex_wrap()
            .flex_none()
            .child(title(format!(
                "{}   {} × {}",
                term.source, term.cols, term.rows
            )))
            .child(subtle(term.status.clone()).min_w_0().truncate().flex_1());
        if let Some(modes) = term.input_modes {
            if modes.application_cursor_keys {
                controls = controls.child(subtle(t("Application keys", "应用方向键")));
            }
            if modes.bracketed_paste {
                controls = controls.child(subtle(t("Bracketed paste", "括号粘贴")));
            }
        }
        if let Some(m) = term.mouse {
            controls = controls.child(mouse::toggle(m, cx));
        }
        if term.history_token != 0 {
            controls = controls.child(history::open(term.history_token, cx));
        }
        controls = controls.child(
            Button::new("copy-terminal-selection")
                .label(t("Copy", "复制"))
                .small()
                .disabled(!self.term.selection.active())
                .on_click(cx.listener(|d, _, _, cx| d.copy_cells(cx))),
        );
        if !term.ended && term.resizable {
            controls = controls.child(
                Button::new("fit-terminal")
                    .label(t("Fit window", "适应窗口"))
                    .small()
                    .on_click(cx.listener(|d, _, _, cx| {
                        let (cols, rows) = d.term.surface.fit.get();
                        if cols > 0
                            && rows > 0
                            && d.vm
                                .terminal
                                .as_ref()
                                .is_some_and(|v| v.resizable && !v.ended)
                        {
                            d.dispatch(It::TerminalResize(app::TerminalResize { cols, rows }), cx);
                        }
                    })),
            );
        }
        if managed_view.is_none() {
            controls = controls.child(action(
                "detach",
                t("Disconnect", "断开"),
                It::CloseTerminal(Default::default()),
                cx,
            ));
        }
        body = body.child(controls);
        let mut commands = row().flex_wrap();
        let mut offered = false;
        for (id, caption, value) in [
            (
                "copy-shell",
                t("Copy attach command", "复制连接命令"),
                &term.desktop_attach_command,
            ),
            (
                "copy-iterm",
                t("Copy iTerm2 command", "复制 iTerm2 命令"),
                &term.iterm2_attach_command,
            ),
        ] {
            if !value.is_empty() {
                offered = true;
                let text = value.clone();
                commands = commands.child(Button::new(id).small().label(caption).on_click(
                    move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())),
                ));
            }
        }
        if !term.ended {
            for (i, s) in term.native_sources.iter().enumerate() {
                offered = true;
                commands = commands.child(
                    action(
                        ("attach", i),
                        s.label.clone(),
                        It::TerminalCreate(app::TerminalCreate {
                            source: s.source.clone(),
                            attach_managed: true,
                            ..Default::default()
                        }),
                        cx,
                    )
                    .disabled(self.vm.busy),
                );
            }
        }
        if offered {
            body = body.child(commands);
        }
        let vm = self.vm.clone();
        let output = self.term.surface.clone();
        let selected = self.term.selection;
        let cursor = self.term.show_cursor && !self.term.composition.active();
        let handler = ime::token(&self.vm).map(|token| {
            self.term
                .composition
                .handler(token, self.term.focus.clone(), cx.weak_entity())
        });
        let surface = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                if let Some(term) = &vm.terminal {
                    let caret = grid::paint(term, bounds, &output, selected, cursor, window, cx);
                    if let Some(handler) = handler {
                        handler.paint(bounds, caret, window, cx);
                    }
                }
            },
        )
        .size_full();
        body = body.child(
            div()
                .id("terminal-output")
                .min_h_0()
                .flex_1()
                .overflow_hidden()
                .child(surface)
                .track_focus(&self.term.focus)
                .focus(|s| s.border_1().border_color(rgb(ACCENT)))
                .cursor_text()
                .map(|mut grid| {
                    for button in [MouseButton::Left, MouseButton::Middle, MouseButton::Right] {
                        grid = grid
                            .on_mouse_down(button, cx.listener(Self::pointer_down))
                            .on_mouse_up(button, cx.listener(Self::pointer_up))
                            .on_mouse_up_out(button, cx.listener(Self::pointer_up));
                    }
                    grid
                })
                .on_mouse_move(cx.listener(Self::pointer_move))
                .on_scroll(cx.listener(Self::pointer_scroll))
                .on_key_down(cx.listener(Self::direct))
                .test_support(),
        );
        if !term.ended {
            let mut keys = row().flex_wrap().flex_none().child(subtle(
                if term.mouse.is_some_and(|m| m.sending) {
                    t("Shift+drag to select", "按住 Shift 拖动选取")
                } else {
                    t("Click the grid to type", "点击终端直接输入")
                },
            ));
            for (name, label) in [
                ("escape", "Esc"),
                ("tab", "Tab"),
                ("up", "↑"),
                ("down", "↓"),
                ("left", "←"),
                ("right", "→"),
                ("ctrl-c", "Ctrl+C"),
                ("enter", "Enter"),
            ] {
                keys = keys.child(action(name, label, key(name), cx));
            }
            body = body.child(keys).child(
                row()
                    .flex_none()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.term.input)))
                    .child(
                        Button::new("type")
                            .label(t("Type", "输入"))
                            .small()
                            .on_click(cx.listener(|d, _, w, cx| d.type_text(w, cx))),
                    )
                    .when(term.can_paste && term.history_token != 0, |r| {
                        r.child(
                            Button::new("terminal-paste")
                                .label(t("Paste", "粘贴"))
                                .small()
                                .on_click(cx.listener(|d, _, _, cx| d.paste_terminal(cx))),
                        )
                    }),
            );
        }
        body
    }
}
