//! All service data comes from the core. GPUI retains editor, focus and layout state.
mod access;
mod ax;
mod browser;
mod conversation;
mod create;
mod desk;
#[cfg(target_os = "macos")]
mod device_translation;
mod directory;
mod displays;
mod files;
mod gateway;
mod interactions;
#[cfg(any(target_os = "macos", windows))]
mod locked_use;
mod multica;
mod network;
mod notifications;
#[cfg(all(test, unix))]
mod paired;
pub(crate) mod presence;
mod protection;
mod receiver;
mod remote;
mod report;
mod settings;
#[cfg(target_os = "macos")]
mod status;
mod terminal;
#[cfg(test)]
mod tests;
mod updates;
mod voice;
use super::{
    ACCENT, INK, LINE, MUTED,
    bridge::{Connection, Event, Fault},
    labels,
};
use conversation::Composer;
use directory::Entry;
use gpui_kit::{
    component::{
        Disableable, Sizable,
        button::*,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        text::TextView,
    },
    prelude::*,
    *,
};
use muster_app_core::app::{self, Screen, SettingsSection as Section, intent::It};
use std::{rc::Rc, time::Duration};

fn t(en: &'static str, zh: &'static str) -> &'static str {
    match muster_i18n::locale() {
        muster_i18n::Locale::ZhHans => zh,
        _ => en,
    }
}
fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn subtle(text: impl Into<SharedString>) -> Div {
    div().text_xs().text_color(rgb(MUTED)).child(text.into())
}
fn title(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(text.into())
}
fn action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    it: It,
    cx: &Context<Desktop>,
) -> Button {
    Button::new(id)
        .label(label)
        .small()
        .on_click(cx.listener(move |this, _, _, cx| this.dispatch(it.clone(), cx)))
}
fn setting(section: Section) -> It {
    It::OpenSettings(app::OpenSettings {
        section: section as i32,
    })
}
fn agents(id: &str) -> It {
    It::OpenAgents(app::OpenAgents {
        device_id: id.into(),
    })
}
fn terminals(id: &str) -> It {
    It::OpenTerminals(app::OpenTerminals {
        device_id: id.into(),
    })
}

pub struct Desktop {
    #[cfg(test)]
    sent: Vec<app::Intent>,
    connection: Option<Connection>,
    ready: bool,
    fault: Option<Fault>,
    // Dropping this task cancels the previous connection's receiver on retry.
    listener: Option<Task<()>>,
    #[cfg(any(target_os = "macos", windows))]
    verification: Option<Task<()>>,
    vm: Rc<app::ViewModel>,
    catalog: Rc<Vec<Entry>>,
    session_menu: Option<directory::Menu>,
    inspection: conversation::Inspection,
    raw_messages: bool,
    translation: conversation::TranslationUi,
    #[cfg(target_os = "macos")]
    translations: device_translation::Jobs,
    translation_settings: bool,
    search: Entity<InputState>,
    settings_search: Entity<InputState>,
    navigation: settings::Navigation,
    work: settings::work::Panel,
    transcript: ListState,
    voice: voice::State,
    reader: Option<files::Reader>,
    workspace_filter: Option<files::Filter>,
    composer: Option<Composer>,
    cards: interactions::Cards,
    recovered: Option<Composer>,
    form: Option<create::Form>,
    network: network::NetworkUi,
    report: Option<report::Form>,
    browser: Option<browser::Panel>,
    model_editor: Option<settings::ModelEditor>,
    gateway_editor: Option<gateway::Editor>,
    ax_panel: Option<ax::Panel>,
    protection: protection::Ui,
    displays: displays::Displays,
    desk: desk::Ui,
    #[cfg(target_os = "macos")]
    status: status::Bar,
    review_focus: FocusHandle,
    disclosures: std::collections::HashMap<String, bool>,
    show_runs: bool,
    open_run: Option<String>,
    submitted_preview: Option<String>,
    term: terminal::Panel,
    tasks: multica::Panel,
    remote: remote::Ui,
    picking: bool,
    notice: Option<String>,
    alerts: notifications::Banners,
    presence: presence::Panel,
}

impl Desktop {
    fn empty(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("Search sessions", "搜索会话")));
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.search_sessions(cx)
            }
        })
        .detach();
        let settings_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("Find settings", "搜索设置")));
        cx.subscribe_in(
            &settings_search,
            window,
            |d, field, event: &InputEvent, w, cx| match event {
                InputEvent::Change => {
                    d.navigation.reset_results();
                    cx.notify();
                }
                InputEvent::PressEnter { shift: false, .. } if !field.read(cx).is_composing() => {
                    d.open_settings_match(w, cx)
                }
                _ => {}
            },
        )
        .detach();
        Self {
            #[cfg(test)]
            sent: vec![],
            connection: None,
            ready: false,
            fault: None,
            listener: None,
            #[cfg(any(target_os = "macos", windows))]
            verification: None,
            vm: Rc::default(),
            catalog: Rc::default(),
            session_menu: None,
            inspection: Default::default(),
            raw_messages: false,
            translation: Default::default(),
            #[cfg(target_os = "macos")]
            translations: Default::default(),
            translation_settings: false,
            search,
            settings_search,
            navigation: Default::default(),
            work: Default::default(),
            term: terminal::Panel::new(window, cx),
            tasks: Default::default(),
            remote: Default::default(),
            transcript: ListState::new(0, ListAlignment::Top, px(260.)),
            voice: Default::default(),
            reader: None,
            workspace_filter: None,
            composer: None,
            cards: Default::default(),
            recovered: None,
            network: Default::default(),
            report: None,
            browser: None,
            model_editor: None,
            gateway_editor: None,
            ax_panel: None,
            protection: Default::default(),
            displays: Default::default(),
            desk: desk::Ui::new(cx),
            #[cfg(target_os = "macos")]
            status: Default::default(),
            review_focus: cx.focus_handle(),
            form: None,
            disclosures: Default::default(),
            show_runs: false,
            open_run: None,
            submitted_preview: None,
            picking: false,
            notice: None,
            alerts: Default::default(),
            presence: Default::default(),
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::empty(window, cx);
        cx.on_release(|d, cx| d.alerts.clear(cx)).detach();
        cx.observe_window_activation(window, |d, w, cx| {
            d.cursor_timer(w, cx);
            if w.is_window_active() {
                d.alerts.clear(cx);
                if d.vm.terminal.is_some() {
                    cx.notify();
                }
            } else {
                #[cfg(target_os = "linux")]
                d.release_remote();
                d.voice.blur();
                d.term.composition.cancel();
                d.blur_presence();
                d.cancel_local_review();
                d.interrupt_desk_drag(w, cx);
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_visibility(window, |d, visible, _, cx| {
            if !visible.is_visible() {
                d.term.composition.cancel();
                #[cfg(target_os = "linux")]
                d.release_remote();
                d.stop_verification();
                d.voice.hide();
                cx.notify();
            }
            if let Some(c) = &d.connection {
                c.core().lifecycle(if visible.is_visible() {
                    app::Lifecycle::Foreground
                } else {
                    app::Lifecycle::Background
                });
            }
        })
        .detach();
        this.connect(window, cx);
        #[cfg(target_os = "macos")]
        if std::env::args_os().any(|arg| arg == "--menu-bar") {
            this.enable_status(window, cx);
        }
        this
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_connection(window, cx);
        let pending = cx.background_executor().spawn(async { Connection::open() });
        self.listen(window, cx, pending);
        cx.notify();
    }

    fn reset_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.alerts.clear(cx);
        #[cfg(target_os = "macos")]
        self.status.invalidate(cx);
        self.close_reader(window);
        self.workspace_filter = None;
        #[cfg(target_os = "linux")]
        self.drop_remote(window);
        self.remote = Default::default();
        self.listener = None;
        self.stop_verification();
        self.presence = Default::default();
        self.voice = Default::default();
        self.ready = false;
        self.cards = Default::default();
        self.model_editor = None;
        self.work = Default::default();
        self.gateway_editor = None;
        self.ax_panel = None;
        self.protection = Default::default();
        self.displays = Default::default();
        self.desk = desk::Ui::new(cx);
        self.network = Default::default();
        self.report = None;
        self.browser = None;
        self.tasks = Default::default();
        self.form = None;
        if self.composer.is_some() {
            self.recovered = self.composer.take();
            if let Some(editor) = &mut self.recovered {
                editor.importing = None
            }
        }
        self.vm = Rc::default();
        self.catalog = Rc::default();
        self.session_menu = None;
        self.inspection = Default::default();
        self.translation = Default::default();
        self.reset_device_translations();
        self.translation_settings = false;
        self.navigation = Default::default();
        self.term = terminal::Panel::new(window, cx);
        self.connection = None;
        self.fault = None;
        self.notice = None;
        self.picking = false;
        self.search.update(cx, |i, cx| i.set_value("", window, cx));
        self.settings_search
            .update(cx, |i, cx| i.set_value("", window, cx));
    }

    fn reset_device_translations(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.translations = Default::default();
        }
    }

    // GPUI's last window to render an entity can be a transient popup.
    // Keep the daemon and status item bound to the original main window
    // across opening and closing the panel.
    fn in_main(
        owner: &WeakEntity<Self>,
        window: &mut AsyncWindowContext,
        apply: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) -> bool {
        matches!(
            window.update(|w, cx| owner.update(cx, |d, cx| apply(d, w, cx))),
            Ok(Ok(()))
        )
    }

    fn listen(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        pending: Task<Result<(Connection, async_channel::Receiver<Event>), Fault>>,
    ) {
        self.listener = Some(cx.spawn_in(window, async move |weak, cx| {
            let (connection, rx) = match pending.await {
                Ok(pair) => pair,
                Err(e) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.fault = Some(e);
                        cx.notify()
                    });
                    return;
                }
            };
            if !Self::in_main(&weak, cx, |this, w, cx| {
                this.connection = Some(connection);
                this.apply_language(w, cx);
                cx.notify();
            }) {
                return;
            }
            // Only the socket lifetime is polled. Content is entirely push-driven.
            let monitor = weak.clone();
            let _watch = cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    if monitor
                        .update(cx, |this, cx| {
                            if this.connection.as_ref().is_some_and(Connection::closed) {
                                this.fault = Some(Fault::Daemon);
                                this.alerts.clear(cx);
                                this.stop_verification();
                                #[cfg(target_os = "macos")]
                                this.status.invalidate(cx);
                                this.term.stop_blink();
                                this.remote = Default::default();
                                this.voice = Default::default();
                                this.reset_device_translations();
                                cx.notify();
                                return false;
                            }
                            true
                        })
                        .ok()
                        != Some(true)
                    {
                        break;
                    }
                }
            });
            while let Ok(event) = rx.recv().await {
                if !Self::in_main(&weak, cx, |d, w, cx| d.receive(event, w, cx)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn receive(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.connection.as_ref() else {
            return;
        };
        match event {
            Event::Alert(event) => {
                let enabled = client.alerts.enabled() && self.fault.is_none() && !client.closed();
                self.desktop_alert(event, enabled, window, cx);
                return;
            }
            Event::View => {
                if let Some(vm) = client.take_view() {
                    self.apply(*vm, window, cx);
                }
                #[cfg(target_os = "linux")]
                self.present_remote(window);
            }
            Event::Invalid => {
                self.alerts.clear(cx);
                self.stop_verification();
                #[cfg(target_os = "linux")]
                self.drop_remote(window);
                self.remote = Default::default();
                #[cfg(target_os = "macos")]
                self.status.invalidate(cx);
                self.voice = Default::default();
                self.reset_device_translations();
                self.term.stop_blink();
                self.fault = Some(Fault::Protocol)
            }
            Event::Effect(id, effect) => {
                use app::effect::Ef;
                match effect.ef {
                    Some(Ef::PrepareDesktopUpdate(_)) => {
                        // The viewer owns no daemon. Preserve unsaved local
                        // input and tell AppCore whether to reopen hidden.
                        client
                            .core()
                            .effect_result(id, self.prepare_update(window.is_window_active(), cx));
                    }
                    Some(Ef::FinishDesktopUpdate(finish)) => {
                        client.answer(id, None);
                        if finish.exit {
                            cx.quit();
                        }
                    }
                    Some(Ef::TranscribeSpeech(request)) => self.speech_effect(id, request, cx),
                    #[cfg(target_os = "macos")]
                    Some(Ef::TranslateOnDevice(request)) => {
                        self.translate_on_device(id, request, window, cx)
                    }
                    #[cfg(target_os = "macos")]
                    Some(Ef::CancelTranslation(cancelled)) => {
                        self.translations.cancel(cancelled);
                        client.answer(id, None);
                    }
                    Some(Ef::Authenticate(auth)) => self.authenticate(id, auth, window, cx),
                    #[cfg(any(target_os = "macos", windows))]
                    Some(Ef::LocalAuth(auth)) => self.verify_owner(id, auth.reason, window, cx),
                    Some(ef @ (Ef::SpeakOnDevice(_) | Ef::PlaySpeech(_))) => {
                        self.playback_effect(id, ef, cx)
                    }
                    Some(Ef::CopyText(copy)) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.text));
                        client.answer(id, None);
                    }
                    #[cfg(target_os = "macos")]
                    Some(Ef::OpenUrl(open))
                        if open.url.starts_with("x-apple.systempreferences:")
                            || muster_app_core::is_policy_export_folder(&open.url) =>
                    {
                        cx.open_url(&open.url);
                        client.answer(id, None);
                    }
                    _ => {
                        let reason = t(
                            "This operation needs a system integration not available in the GPUI build.",
                            "此操作需要系统集成，GPUI 实验版暂不支持。",
                        );
                        client.answer(id, Some(reason));
                        self.notice = Some(reason.to_string());
                    }
                }
            }
        }
        cx.notify();
    }

    fn apply(&mut self, vm: app::ViewModel, window: &mut Window, cx: &mut Context<Self>) {
        self.ready = true;
        // Route the first Find shortcut through the settings root. Refreshes
        // on the same screen must leave focus in the user's current field.
        if vm.screen() != self.vm.screen()
            && matches!(vm.screen(), Screen::Settings | Screen::Device)
        {
            self.review_focus.focus(window, cx);
        }
        if self.vm.screen() == Screen::Settings && vm.screen() != Screen::Settings {
            self.settings_search
                .update(cx, |i, cx| i.set_value("", window, cx));
        }
        if self
            .session_menu
            .as_ref()
            .is_some_and(|m| !m.persists(&self.vm, &vm))
        {
            self.session_menu = None;
        }
        if vm.agents != self.vm.agents {
            self.catalog = Rc::new(directory::entries(vm.agents.as_ref()));
        }
        if self
            .vm
            .terminal
            .as_ref()
            .map(|v| (&v.device_id, &v.session))
            != vm.terminal.as_ref().map(|v| (&v.device_id, &v.session))
        {
            self.term = terminal::Panel::new(window, cx);
        }
        self.sync_reader(&vm, window, cx);
        self.sync_workspace_filter(&vm, window, cx);
        self.sync_grid(&vm, window, cx);
        self.sync_network(&vm, window, cx);
        self.sync_presence(&vm, cx);
        self.sync_report(vm.report.as_ref(), window, cx);
        self.sync_browser(&vm, window, cx);
        self.sync_gateway(&vm);
        self.sync_ax(&vm);
        self.sync_displays(&vm, window, cx);
        self.sync_desk(&vm, window, cx);
        self.sync_remote(&vm, window, cx);
        self.update_form(&vm, window, cx);
        self.sync_settings_navigation(&vm);
        self.sync_work_display(&vm);
        self.update_chat(&vm, window, cx);
        self.tasks.sync(&vm);
        let protection = |v: &app::ViewModel| {
            v.screen() == Screen::Settings
                && v.settings_section
                    .as_ref()
                    .is_some_and(|s| s.section() == Section::FileProtection)
                && v.file_guard.as_ref().is_some_and(|g| g.visible)
        };
        let check = protection(&vm) && !protection(&self.vm);
        self.protection.sync(&vm, &self.vm, window, cx);
        self.vm = Rc::new(vm);
        #[cfg(target_os = "macos")]
        self.update_status(window, cx);
        self.cursor_timer(window, cx);
        self.sync_voice(window, cx);
        if check {
            self.dispatch(
                It::FileGuard(app::FileGuardAction {
                    action: app::file_guard_action::Action::Refresh as i32,
                    ..Default::default()
                }),
                cx,
            );
        }
    }

    fn stop_verification(&mut self) {
        self.cancel_presence();
        #[cfg(any(target_os = "macos", windows))]
        {
            self.verification = None;
        }
    }

    fn cancel_local_review(&mut self) -> bool {
        #[cfg(target_os = "macos")]
        if matches!(
            self.network.review,
            Some(access::Review::OrcaHistory { .. })
        ) {
            self.network.review = None;
            return true;
        }
        #[cfg(any(target_os = "macos", windows))]
        if matches!(self.network.review, Some(access::Review::LockedUse(_))) {
            self.network.review = None;
            return true;
        }
        false
    }

    fn dispatch(&mut self, it: It, cx: &mut Context<Self>) {
        if !self.ready
            || self.fault.is_some()
            || self.connection.as_ref().is_some_and(Connection::closed)
        {
            return;
        }
        let mut intent = app::Intent { it: Some(it) };
        if let Some(composer) = &mut self.composer {
            if composer.input.read(cx).is_composing() {
                return;
            }
            intent = composer.with_draft(intent, cx);
        }
        self.picking = false;
        self.session_menu = None;
        self.cancel_local_review();
        self.displays.review = None;
        self.desk.review = None;
        self.notice = None;
        self.post(intent);
        cx.notify();
    }

    fn post(&mut self, intent: app::Intent) {
        if let Some(client) = &self.connection {
            client.core().intent(intent);
        } else {
            #[cfg(test)]
            self.sent.push(intent);
        }
    }

    fn rendering_toggle(&self, cx: &Context<Self>) -> Button {
        Button::new("raw-messages")
            .small()
            .ghost()
            .label(t("Source", "原文源码"))
            .when(self.raw_messages, |b| b.primary())
            .on_click(cx.listener(|d, _, _, cx| {
                d.raw_messages = !d.raw_messages;
                d.transcript.remeasure();
                cx.notify()
            }))
    }
    fn toolbar(&self, cx: &Context<Self>) -> Div {
        let vm = &self.vm;
        let current = vm.workspace();
        let mut bar = row()
            .px_4()
            .h(px(58.))
            .flex_none()
            .bg(rgb(0xf4f8f7))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(ACCENT))
                    .mr_4()
                    .child("Muster"),
            );
        if matches!(vm.screen(), Screen::Onboarding | Screen::Join) {
            return bar
                .child(div().flex_1())
                .when(vm.can_go_back, |r| {
                    r.child(action(
                        "back",
                        t("Back", "返回"),
                        It::Navigate(app::Navigate {
                            back: true,
                            ..Default::default()
                        }),
                        cx,
                    ))
                })
                .child(
                    action(
                        "refresh",
                        t("Refresh", "刷新"),
                        It::Refresh(Default::default()),
                        cx,
                    )
                    .ghost(),
                );
        }
        let agent_device = vm
            .agents
            .as_ref()
            .map(|a| a.device_id.as_str())
            .filter(|d| !d.is_empty())
            .unwrap_or("*");
        let term_device = vm
            .terminals
            .as_ref()
            .map(|a| a.device_id.as_str())
            .filter(|d| !d.is_empty())
            .unwrap_or("*");
        for (id, label, screen, it) in [
            (
                "agents",
                t("Agents", "智能体"),
                Screen::Agents,
                agents(term_device),
            ),
            (
                "chats",
                t("Chats", "聊天"),
                Screen::DesktopChats,
                It::OpenDesktopChats(Default::default()),
            ),
            (
                "terminals",
                t("Terminals", "Terminal"),
                Screen::Terminals,
                terminals(agent_device),
            ),
            (
                "remote",
                t("Remote", "远程桌面"),
                Screen::Remote,
                remote::open(""),
            ),
        ] {
            bar = bar.child(
                action(id, label, it, cx)
                    .when(current == screen && vm.screen() != Screen::Settings, |b| {
                        b.primary()
                    }),
            );
        }
        if vm.multica_workspace.as_ref().is_some_and(|m| m.visible) {
            bar = bar.child(
                action(
                    "multica",
                    "Multica",
                    It::Navigate(app::Navigate {
                        screen: Screen::Multica as i32,
                        ..Default::default()
                    }),
                    cx,
                )
                .when(vm.screen() == Screen::Multica, |b| b.primary()),
            );
        }
        bar.child(div().flex_1())
            .when(vm.can_invite && !vm.pending.is_empty(), |r| {
                r.child(action(
                    "pending-joins",
                    format!("{} ({})", t("Requests", "待审批"), vm.pending.len()),
                    setting(Section::Members),
                    cx,
                ))
            })
            .when(vm.can_go_back, |d| {
                d.child(action(
                    "back",
                    t("Back", "返回"),
                    It::Navigate(app::Navigate {
                        back: true,
                        ..Default::default()
                    }),
                    cx,
                ))
            })
            .child(
                action(
                    "refresh",
                    t("Refresh", "刷新"),
                    It::Refresh(Default::default()),
                    cx,
                )
                .ghost(),
            )
            .child(
                action(
                    "settings",
                    t("Settings", "设置"),
                    setting(Section::General),
                    cx,
                )
                .when(vm.screen() == Screen::Settings, |b| b.primary()),
            )
    }

    fn status(&self, cx: &Context<Self>) -> Div {
        let mut bar = col().flex_none();
        if let Some(text) = &self.notice {
            bar = bar.child(
                row().p_2().bg(rgb(0xfff5e1)).child(text.clone()).child(
                    Button::new("dismiss-notice")
                        .label("×")
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify()
                        })),
                ),
            );
        }
        if let Some(toast) = self.vm.toasts.last() {
            bar = bar.child(
                row()
                    .px_4()
                    .py_1()
                    .bg(rgb(if toast.error { 0xffeae4 } else { 0xe7f5ed }))
                    .child(div().flex_1().child(toast.text.clone()))
                    .child(
                        action(
                            "dismiss",
                            t("Dismiss", "关闭"),
                            It::Dismiss(app::Dismiss {
                                toast_id: toast.id.clone(),
                            }),
                            cx,
                        )
                        .ghost(),
                    ),
            );
        }
        bar
    }
}

impl Render for Desktop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = col()
            .track_focus(&self.review_focus)
            .size_full()
            .bg(rgb(0xffffff))
            .text_sm()
            .text_color(rgb(INK));
        if !self.ready || self.fault.is_some() {
            let text = match self.fault {
                None => t("Connecting to musterd…", "正在连接 musterd…"),
                Some(Fault::Daemon) => t(
                    "Cannot reach musterd. Check the local Muster service.",
                    "无法连接 musterd，请检查本机 Muster 服务。",
                ),
                Some(Fault::Directory) => t(
                    "Cannot open the private GPUI cache.",
                    "无法打开 GPUI 私有缓存目录。",
                ),
                Some(Fault::InUse) => t(
                    "Another GPUI window is using this profile.",
                    "另一个 GPUI 窗口正在使用此配置。",
                ),
                Some(Fault::Protocol) => t(
                    "Cannot decode the core response.",
                    "无法解析核心返回的数据。",
                ),
            };
            return root
                .justify_center()
                .items_center()
                .gap_4()
                .child(title("Muster"))
                .child(text)
                .when(self.fault.is_some(), |d| {
                    d.child(
                        Button::new("retry")
                            .primary()
                            .label(t("Reconnect", "重新连接"))
                            .on_click(cx.listener(|this, _, w, cx| this.connect(w, cx))),
                    )
                });
        }
        if let Some(review) = self.presence_review(cx) {
            return review
                .track_focus(&self.review_focus)
                .text_sm()
                .text_color(rgb(INK));
        }
        let vm = &self.vm;
        if let (Some(v), Some(form)) = (&vm.report, &self.report) {
            return root.child(form.render(v, cx));
        }
        let body = match vm.screen() {
            Screen::Multica => self.multica(cx).into_any_element(),
            Screen::Files | Screen::File | Screen::Git => self.files(cx).into_any_element(),
            Screen::Settings | Screen::Device => self.settings(cx).into_any_element(),
            Screen::Browser => self.browser_panel(cx).into_any_element(),
            Screen::Remote => self.remote_panel(cx).into_any_element(),
            Screen::Terminals | Screen::Terminal => self.terminals(cx).into_any_element(),
            Screen::Onboarding | Screen::Invite | Screen::Join => {
                self.network_screen(cx).into_any_element()
            }
            _ => {
                let right = match (
                    &self.form,
                    vm.agents.as_ref().and_then(|a| a.new_session.as_ref()),
                ) {
                    (Some(form), Some(new)) => self.create_session(form, new, cx),
                    _ => self.conversation(cx),
                };
                row()
                    .size_full()
                    .gap_0()
                    .child(self.directory(cx))
                    .child(right)
                    .into_any_element()
            }
        };
        root.child(self.toolbar(cx))
            .child(self.status(cx))
            .when_some(self.session_menu.as_ref(), |root, m| {
                root.child(m.panel(cx))
            })
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let ax_confirm = matches!(this.ax_panel, Some(ax::Panel::Confirm(..)));
                if matches!(event.keystroke.key.as_str(), "escape" | "enter")
                    && (this.cancel_local_review()
                        || this.session_menu.is_some()
                        || this.displays.review.is_some()
                        || this.desk.review.is_some()
                        || ax_confirm)
                {
                    this.session_menu = None;
                    this.displays.review = None;
                    this.desk.review = None;
                    if ax_confirm {
                        this.ax_panel = None;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                } else {
                    this.settings_key(event, window, cx);
                }
            }))
            .child(div().flex_1().min_h_0().overflow_hidden().child(body))
    }
}
