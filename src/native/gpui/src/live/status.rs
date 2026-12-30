//! Optional macOS menu bar host. The main window owns one core and stays
//! alive when hidden. The popup observes it without owning another socket.
use super::*;
mod native;
mod panel;
use panel::{Offer, Panel};
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Bar {
    shortcut: Option<Subscription>,
    item: Option<native::Item>,
    popup: Option<AnyWindowHandle>,
    opening: Option<Task<()>>,
    pub(super) hiding: bool,
    quitting: Option<u64>,
}
impl Bar {
    pub(super) fn invalidate(&mut self, cx: &mut Context<Desktop>) {
        self.item = None;
        self.opening = None;
        if let Some(handle) = self.popup.take() {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, w, _| w.remove_window());
            });
        }
        // Losing the status item must not strand a hidden fault screen.
        if self.hiding {
            self.hiding = false;
            cx.activate(false);
        }
    }
}
fn menu(vm: &app::ViewModel) -> Option<&app::MenuBarView> {
    vm.menu_bar.as_ref().filter(|m| m.supported)
}
fn switch(vm: &app::ViewModel) -> Option<Offer> {
    let d = vm.desk.as_deref().filter(|d| d.supported && !d.loading)?;
    let a = d
        .switch_action
        .as_ref()
        .filter(|a| a.enabled && a.confirm.is_none())?;
    Some(Offer::new(&d.key, "", a))
}
fn panel_event(open: bool, shown: bool) -> It {
    It::MenuPanel(app::MenuPanel {
        open,
        status_item_shown: shown,
    })
}
impl Desktop {
    pub(super) fn enable_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // Moving between pages can retire the focused input. Keep this
        // shortcut local to the main window, independent of that input.
        let main = w.window_handle();
        let owner = cx.weak_entity();
        self.status.shortcut = Some(cx.intercept_keystrokes(move |event, w, cx| {
            let key = &event.keystroke;
            if main == w.window_handle()
                && key.modifiers.platform
                && key.modifiers.shift
                && !key.modifiers.alt
                && !key.modifiers.control
                && key.key.eq_ignore_ascii_case("m")
                && let Some(owner) = owner.upgrade()
                && let Some(item) = &owner.read(cx).status.item
            {
                item.press();
                w.prevent_default();
                cx.stop_propagation();
            }
        }));
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |d, cx| {
                if d.status.item.is_none() {
                    return true;
                }
                d.status.hiding = true;
                cx.hide();
                false
            })
            .unwrap_or(true)
        });
    }
    fn panel_event(&mut self, open: bool, cx: &mut Context<Self>) {
        self.post(app::Intent {
            it: Some(panel_event(open, self.status.item.is_some())),
        });
        cx.notify();
    }
    pub(super) fn update_status(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.status.shortcut.is_none() || self.fault.is_some() {
            return;
        }
        if let Some(id) = self.status.quitting
            && self
                .vm
                .desk
                .as_ref()
                .is_some_and(|d| d.paused_for_quit == id)
        {
            cx.quit();
            return;
        }
        let Some(m) = menu(&self.vm) else {
            if self.status.item.is_some() {
                self.status.invalidate(cx);
                self.panel_event(false, cx);
            }
            return;
        };
        let first = self.status.item.is_none();
        if first {
            let Some((item, events)) = native::Item::new() else {
                return;
            };
            self.status.item = Some(item);
            cx.spawn_in(w, async move |weak, cx| {
                while let Ok(event) = events.recv().await {
                    if events.is_closed()
                        || !Self::in_main(&weak, cx, |d, w, cx| d.status_press(event, w, cx))
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if let Some(item) = self.status.item.as_mut() {
            item.refresh(m, switch(&self.vm));
        }
        if first {
            self.panel_event(false, cx);
        }
    }

    fn status_press(&mut self, event: native::Event, w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = &self.status.item else {
            return;
        };
        if self.fault.is_some() || !self.ready {
            return;
        }
        if event.command != 0 {
            if event.revision != item.revision {
                return;
            }
            match event.command {
                1 | 2 => {
                    if event.command == 2 {
                        self.dispatch(setting(Section::General), cx)
                    }
                    self.status.hiding = false;
                    cx.activate(true);
                    w.activate_window();
                }
                3 => {
                    if let Some(offer) =
                        switch(&self.vm).filter(|a| Some(a) == item.switch.as_ref())
                    {
                        self.dispatch(offer.intent(), cx)
                    }
                }
                4 => cx.quit(),
                _ => {}
            }
            return;
        }
        if let Some(handle) = self.status.popup {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, w, _| w.remove_window());
            });
            return;
        }
        if self.status.opening.is_some() {
            return;
        }
        let main = w.window_handle();
        let owner = cx.entity();
        let popup = gpui_kit::open_window(event.options(), cx, move |w, cx| {
            cx.new(|cx| Panel::new(owner, main, w, cx))
        });
        self.status.opening = Some(cx.spawn(async move |weak, cx| {
            let result = popup.await;
            let _ = weak.update(cx, |d, cx| {
                d.status.opening = None;
                if let Ok((handle, _)) = result {
                    if d.status.item.is_some() && d.fault.is_none() {
                        d.status.popup = Some(handle);
                        d.panel_event(true, cx);
                    } else {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    }
                }
            });
        }));
    }
    fn pause_and_quit(&mut self, cx: &mut Context<Self>) {
        if self.status.quitting.is_some()
            || menu(&self.vm).is_none_or(|m| m.pause_and_quit_label.is_empty())
        {
            return;
        }
        let id = self
            .vm
            .desk
            .as_ref()
            .map_or(1, |d| d.paused_for_quit.wrapping_add(1).max(1));
        self.status.quitting = Some(id);
        self.post(app::Intent {
            it: Some(It::Desk(app::DeskIntent {
                op: Some(app::desk_intent::Op::PauseForQuit(id)),
            })),
        });
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = weak.update(cx, |d, cx| {
                if d.status.quitting == Some(id) {
                    cx.quit()
                }
            });
        })
        .detach();
    }
}
