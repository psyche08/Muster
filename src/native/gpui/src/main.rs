//! Native desktop client. Synthetic data is opt-in and has no daemon connection.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod bridge;
mod live;
mod strings;
use gpui_kit::component::{
    Sizable, Theme, ThemeMode,
    button::*,
    input::{Textarea, TextareaState},
    text::TextView,
};
use gpui_kit::{prelude::*, *};
use muster_app_core::{
    app::ChatView,
    preview::{Page, Preview},
};
use std::rc::Rc;
use strings::labels;

const INK: u32 = 0x182d32;
const MUTED: u32 = 0x576b72;
const ACCENT: u32 = 0x096958;
const LINE: u32 = 0xe0e7e7;

struct Tab {
    sample: Preview,
    view: Rc<ChatView>,
    list: ListState,
    // Each sample retains its own unsent editor state across tab changes.
    draft: Entity<TextareaState>,
}

impl Tab {
    fn title(&self) -> &str {
        &self.view.session.as_ref().expect("sample session").title
    }

    fn navigate(&mut self, page: Page) {
        let next = self.sample.page(page);
        self.list.reset(next.timeline.len());
        match page {
            Page::First | Page::Earlier => self.list.scroll_to(ListOffset::default()),
            Page::Latest | Page::Newer => self.list.scroll_to_end(),
        }
        self.view = Rc::new(next);
    }

    fn transcript(&self) -> impl IntoElement {
        let view = self.view.clone();
        list(self.list.clone(), move |index, _, _| {
            let block = &view.timeline[index];
            let mut row = div().w_full().flex().justify_center().px_6().py_2();
            if let Some(msg) = &block.message {
                let user = msg.role == "user";
                let body = TextView::markdown(block.id.clone(), msg.text.clone())
                    .selectable(true)
                    .scrollable(false);
                row = row.child(
                    div()
                        .w_full()
                        .max_w(px(740.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .px_4()
                        .py_3()
                        .when(user, |d| d.bg(rgb(0xeaf5f1)).rounded_lg())
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if user { ACCENT } else { MUTED }))
                                .child(if user {
                                    labels().you.to_string()
                                } else {
                                    view.provider_label.clone()
                                }),
                        )
                        .child(body),
                );
            }
            row.into_any_element()
        })
        .flex_1()
        .w_full()
    }
}

struct Workspace {
    tabs: [Tab; 3],
    active: usize,
}

impl Workspace {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tabs = Preview::samples().map(|sample| {
            let view = Rc::new(sample.view());
            let list = ListState::new(view.timeline.len(), ListAlignment::Top, px(300.));
            list.scroll_to_end();
            let draft = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(3)
                    .placeholder(labels().placeholder)
            });
            Tab {
                sample,
                view,
                list,
                draft,
            }
        });
        Self { tabs, active: 0 }
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut bar = div()
            .w(px(238.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .bg(rgb(0x14292f))
            .text_color(rgb(0xf3faf8))
            .px_3()
            .py_5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .child(
                        div()
                            .size(px(30.))
                            .rounded_lg()
                            .bg(rgb(0x8de3c5))
                            .text_color(rgb(INK))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_weight(FontWeight::BOLD)
                            .child("M"),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Muster"),
                    ),
            )
            .child(
                div()
                    .mt_6()
                    .px_2()
                    .text_xs()
                    .text_color(rgb(0xa4c2c6))
                    .child(labels().samples),
            );
        for (index, tab) in self.tabs.iter().enumerate() {
            let selected = self.active == index;
            bar = bar.child(
                div()
                    .id(format!("session-{index}"))
                    .role(Role::Button)
                    .aria_label(tab.title().to_owned())
                    .tab_stop(true)
                    .cursor_pointer()
                    .rounded_lg()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_3()
                    .when(selected, |d| d.bg(rgb(0x26524e)))
                    .when(!selected, |d| d.hover(|d| d.bg(rgb(0x203c42))))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(tab.title().to_owned()),
                    )
                    .child(div().text_xs().text_color(rgb(0xb6d3d1)).child(format!(
                        "{}  ·  {}{}",
                        tab.view.provider_label,
                        tab.view.message_count,
                        labels().messages
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active = index;
                        cx.notify();
                    }))
                    .test_support(),
            );
        }
        bar.child(div().flex_1()).child(
            div()
                .px_2()
                .text_xs()
                .text_color(rgb(0x8de3c5))
                .child(labels().offline),
        )
    }

    fn navigation(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = &self.tabs[self.active];
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(62.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(LINE))
            .px_5()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tab.title().to_owned()),
            );
        for (id, label, page, visible) in [
            ("first", labels().first, Page::First, tab.view.has_earlier),
            (
                "earlier",
                labels().earlier,
                Page::Earlier,
                tab.view.has_earlier,
            ),
            ("newer", labels().newer, Page::Newer, tab.view.has_newer),
            ("latest", labels().latest, Page::Latest, true),
        ] {
            if visible {
                header = header.child(Button::new(id).small().label(label).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.tabs[this.active].navigate(page);
                        cx.notify();
                    },
                )));
            }
        }
        header
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = &self.tabs[self.active];
        div()
            .size_full()
            .flex()
            .bg(rgb(0xffffff))
            .text_color(rgb(INK))
            .text_sm()
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(self.navigation(cx))
                    .child(
                        div()
                            .id("transcript")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .child(tab.transcript())
                            .test_support(),
                    )
                    .child(
                        div()
                            .flex_none()
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                Textarea::new(&tab.draft)
                                    .accessibility_id("draft")
                                    .aria_label(labels().draft)
                                    .h(px(82.)),
                            )
                            .child(div().text_xs().text_color(rgb(MUTED)).child(labels().hint)),
                    ),
            )
    }
}

fn init(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::change(ThemeMode::Light, None, cx);
    Theme::update(cx, |theme| {
        theme.colors.primary = rgb(ACCENT).into();
        theme.colors.primary_hover = rgb(0x08594b).into();
        theme.colors.primary_active = rgb(0x06483d).into();
    });
}

fn main() {
    #[cfg(windows)]
    live::presence::windows::worker();
    #[cfg(any(target_os = "macos", windows))]
    muster_app_core::desktop_update::startup_gpui();
    let tag = sys_locale::get_locale().unwrap_or_default();
    muster_i18n::set_locale(muster_i18n::Locale::from_tag(&tag));
    let background =
        cfg!(target_os = "macos") && std::env::args_os().any(|arg| arg == "--muster-background");
    let main_window = Rc::new(std::cell::Cell::new(None::<AnyWindowHandle>));
    let application = gpui_kit::application()
        .with_assets(assets::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    if background {
        let main_window = main_window.clone();
        application.on_reopen(move |cx| {
            if let Some(handle) = main_window.get() {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            }
        });
    }
    application.run(move |cx| {
        cx.set_app_identity("dev.linsheng.muster.gpui", "Muster GPUI");
        init(cx);
        let samples = std::env::args_os().any(|arg| arg == "--samples");
        let bounds = Bounds::centered(None, size(px(1080.), px(760.)), cx);
        let options = WindowOptions {
            focus: !background,
            show: !background,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(820.), px(480.))),
            titlebar: Some(TitlebarOptions {
                title: Some(
                    if samples {
                        labels().window
                    } else {
                        "Muster · GPUI"
                    }
                    .into(),
                ),
                ..Default::default()
            }),
            ..Default::default()
        };
        if samples {
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Workspace::new(window, cx))
            })
            .detach_and_log_err(cx);
        } else {
            gpui_kit::open_window(options, cx, move |window, cx| {
                main_window.set(Some(window.window_handle()));
                cx.new(|cx| live::Desktop::new(window, cx))
            })
            .detach_and_log_err(cx);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Page, Preview, Workspace, init};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{
        App, AppContext, ElementId, ScrollDelta, TestAppContext, base, point, px, size,
    };

    #[test]
    fn projected_pages_are_bounded_and_reversible() {
        let [_, _, mut history] = Preview::samples();
        let tail = history.view();
        assert_eq!(tail.message_count, 10_000);
        assert_eq!(tail.timeline.len(), 20);
        assert!(tail.has_earlier && !tail.has_newer);
        let older = history.page(Page::Earlier);
        assert_eq!(older.timeline.len(), 40);
        assert_eq!(older.timeline[20..], tail.timeline);
        let first = history.page(Page::First);
        assert_eq!(first.timeline.len(), 1000);
        assert!(!first.has_earlier && first.has_newer);
        let newer = history.page(Page::Newer);
        assert_eq!(newer.timeline.len(), 1000);
        assert_eq!(newer.timeline[..980], first.timeline[20..]);
        assert_eq!(history.page(Page::Latest).timeline, tail.timeline);
    }

    #[gpui_kit::test]
    fn draft_and_history_survive_switching_samples(cx: &mut TestAppContext) {
        cx.update(init);
        let mut workspace = None;
        let window = cx.open_window(size(px(960.), px(640.)), |window, cx| {
            let view = cx.new(|cx| Workspace::new(window, cx));
            workspace = Some(view.clone());
            base::Root::new(view, window, cx)
        });
        let workspace = workspace.unwrap();
        cx.update_window(window.into(), |_, window, cx| {
            window.render_frame(cx);
            let input = |index: usize, cx: &App| {
                ElementId::from(("input", workspace.read(cx).tabs[index].draft.entity_id()))
            };
            window.click(input(0, cx), cx);
            window.input("保留草稿", cx);
            window.press("enter", cx);
            window.input("second line", cx);
            window.click("session-2", cx);
            assert_eq!(workspace.read(cx).active, 2);
            assert_eq!(window.find(input(2, cx)).value(), Some(""));
            window.click("first", cx);
            assert!(window.find("newer").visible());
            let position = |cx: &App| workspace.read(cx).tabs[2].list.logical_scroll_top();
            let before = position(cx);
            window.scroll(
                "transcript",
                ScrollDelta::Pixels(point(px(0.), px(-360.))),
                cx,
            );
            let anchor = position(cx);
            assert_ne!(before, anchor);
            window.click("session-0", cx);
            assert_eq!(
                window.find(input(0, cx)).value(),
                Some("保留草稿\nsecond line")
            );
            window.click("session-2", cx);
            assert_eq!(position(cx), anchor);
            window.click("latest", cx);
            assert!(window.try_find("newer").is_none());
            assert_eq!(workspace.read(cx).tabs[2].view.timeline.len(), 20);
        })
        .unwrap();
    }
}
