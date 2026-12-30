//! The core retains the draft until it accepts an Apply or a Cancel.
//! Place is an immediate operation. Its availability is projected by Rust.
use super::*;
use app::{DeskDraftView as Draft, DeskTileView as Tile};
use muster_proto::v1;
use network::input;

pub(super) struct Coords {
    key: String,
    start: (f64, f64),
    pub(super) x: Entity<InputState>,
    y: Entity<InputState>,
}

fn move_to(key: &str, x: f64, y: f64) -> It {
    intent(Op::MoveTile(app::MoveTile {
        key: key.into(),
        x,
        y,
    }))
}

impl Coords {
    fn read(&self, cx: &App) -> Option<(f64, f64)> {
        let parsed = |field: &Entity<InputState>| {
            let editor = field.read(cx);
            if editor.is_composing() {
                return None;
            }
            editor
                .value()
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|p| p.is_finite())
        };
        Some((parsed(&self.x)?, parsed(&self.y)?))
    }
    fn render(&self, cx: &Context<Desktop>) -> Div {
        let expected = self.x.entity_id();
        let mut line = row().flex_wrap();
        for (label, field) in [("X", &self.x), ("Y", &self.y)] {
            line = line
                .child(subtle(label))
                .child(div().w(px(109.)).child(Input::new(field).small()))
        }
        line.child(
            Button::new("desk-move")
                .small()
                .label(t("Move in draft", "移动到此处"))
                .disabled(self.read(cx).is_none_or(|value| value == self.start))
                .on_click(cx.listener(move |d, _, w, cx| {
                    let Some(coords) = d
                        .desk
                        .coords
                        .as_ref()
                        .filter(|c| c.x.entity_id() == expected)
                    else {
                        return;
                    };
                    let Some((x, y)) = coords.read(cx) else {
                        return;
                    };
                    if (x, y) != coords.start {
                        d.desk.focus.focus(w, cx);
                        d.dispatch(move_to(&coords.key, x, y), cx);
                    }
                })),
        )
    }
}

fn place_options(tile: &Tile, cx: &Context<Desktop>) -> Div {
    let mut content = col().gap_1();
    if tile.places.is_empty() {
        return content;
    }
    let mut choices = row().flex_wrap();
    for (i, place) in tile.places.iter().enumerate() {
        let device = tile.device_id.clone();
        let key = tile.key.clone();
        let place = place.clone();
        choices = choices.child(
            Button::new(("desk-place", i))
                .small()
                .label(place.label.clone())
                .disabled(!place.enabled)
                .when(!place.disabled_reason.is_empty(), |b| {
                    b.tooltip(place.disabled_reason.clone())
                })
                .on_click(cx.listener(move |d, _, _, cx| {
                    let Some(v) = view(&d.vm) else { return };
                    let tile = if let Some(draft) = &v.draft {
                        draft
                            .tiles
                            .iter()
                            .find(|t| t.key == key && t.key == draft.selected)
                    } else {
                        v.layout.as_ref().and_then(|l| {
                            l.tiles
                                .iter()
                                .find(|t| t.key == key && d.desk.inspected.as_ref() == Some(&key))
                        })
                    };
                    if !place.enabled
                        || !tile.is_some_and(|t| t.device_id == device && t.places.contains(&place))
                    {
                        return;
                    }
                    d.dispatch(
                        intent(Op::Place(v1::DeskPlace {
                            device_id: device.clone(),
                            of: place.of.clone(),
                            side: place.side,
                        })),
                        cx,
                    )
                })),
        );
    }
    content = content
        .child(subtle(t("Place Mac now", "立即调整 Mac 的位置")))
        .child(choices);
    if let Some(reason) = tile
        .places
        .iter()
        .find(|o| !o.enabled && !o.disabled_reason.is_empty())
    {
        content = content.child(subtle(reason.disabled_reason.clone()));
    }
    content
}

impl Desktop {
    pub(super) fn sync_arrangement(
        &mut self,
        d: &DeskView,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.desk.map.reconcile(d.draft.as_ref());
        let Some(draft) = &d.draft else {
            self.desk.coords = None;
            return;
        };
        if view(&self.vm).is_none_or(|v| v.draft.is_none()) {
            self.desk.focus.focus(w, cx);
        }
        let position = (draft.selected_x, draft.selected_y);
        if draft.selected.is_empty() || self.desk.map.dragging() {
            self.desk.coords = None;
        } else if self
            .desk
            .coords
            .as_ref()
            .is_none_or(|c| c.key != draft.selected || c.start != position)
        {
            self.desk.coords = Some(Coords {
                key: draft.selected.clone(),
                start: position,
                x: input(&position.0.to_string(), "X", false, w, cx),
                y: input(&position.1.to_string(), "Y", false, w, cx),
            });
        }
    }

    fn select_tile(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = view(&self.vm) else { return };
        self.desk.focus.focus(w, cx);
        if let Some(draft) = &d.draft {
            if draft.tiles.iter().any(|r| r.key == key) {
                self.dispatch(intent(Op::SelectTile(key.into())), cx);
            }
        } else if d
            .layout
            .as_ref()
            .is_some_and(|l| l.tiles.iter().any(|r| r.key == key))
        {
            self.desk.inspected = Some(key.to_owned());
            cx.notify();
        }
    }

    fn tile_picker(&self, tiles: &[Tile], selected: Option<&str>, cx: &Context<Self>) -> Div {
        let mut buttons = row().flex_wrap();
        for (idx, tile) in tiles.iter().enumerate() {
            let label = if tile.mac_label.is_empty() {
                &tile.title
            } else {
                &tile.mac_label
            };
            let key = tile.key.clone();
            let hint = [&tile.a11y_value, &tile.a11y_position]
                .into_iter()
                .filter(|v| !v.is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("  ");
            buttons = buttons.child(
                Button::new(("desk-tile", idx))
                    .small()
                    .label(label.clone())
                    .when(!hint.is_empty(), |b| b.tooltip(hint))
                    .when(selected == Some(key.as_str()), |b| {
                        b.bg(rgb(0xdcefe9)).text_color(rgb(ACCENT))
                    })
                    .on_click(cx.listener(move |d, _, w, cx| d.select_tile(&key, w, cx))),
            );
        }
        buttons
    }

    pub(super) fn layout_preview(&self, layout: &app::DeskLayoutView, cx: &Context<Self>) -> Div {
        let header = row()
            .child(title(t("Screen arrangement", "屏幕排列")).flex_1())
            .when_some(layout.arrange.as_ref(), |r, a| {
                r.child(Offer::new(&layout.key, "", a).button("desk-arrange", cx))
            });
        let mut panel = card().py_3().gap_2().child(header);
        if layout.tiles.is_empty() {
            return panel;
        }
        panel = panel
            .child(self.desk_map(false, cx))
            .child(self.tile_picker(&layout.tiles, self.desk.inspected.as_deref(), cx));
        if let Some(tile) = layout
            .tiles
            .iter()
            .find(|t| self.desk.inspected.as_ref() == Some(&t.key))
        {
            panel = panel
                .child(subtle(tile.a11y_position.clone()))
                .child(place_options(tile, cx));
            let mut tools = row().flex_wrap();
            for (i, a) in tile.actions.iter().enumerate() {
                tools = tools.child(
                    Offer::new(&tile.key, &tile.device_id, a).button(("desk-tile-action", i), cx),
                );
            }
            panel = panel.child(tools);
        }
        panel
    }

    pub(super) fn arrangement(&self, draft: &Draft, notice: &str, cx: &Context<Self>) -> Div {
        let mut body = col().gap_3();
        let mut bar = row()
            .flex_wrap()
            .child(title(t("Arrange displays", "排列显示器")).flex_1());
        for (id, action) in [
            ("desk-auto", &draft.auto_arrange),
            ("desk-revert", &draft.revert),
            ("desk-close", &draft.cancel),
            ("desk-apply", &draft.apply),
        ] {
            if let Some(a) = action {
                bar = bar.child(Offer::new(&draft.key, "", a).button(id, cx))
            }
        }
        body = body.child(bar);
        if !notice.is_empty() {
            body = body.child(subtle(notice.to_owned()))
        }
        if !draft.conflict.is_empty() {
            let mut conflict = row()
                .flex_wrap()
                .child(div().flex_1().child(draft.conflict.clone()));
            for (id, action) in [
                ("desk-load", &draft.load_theirs),
                ("desk-mine", &draft.apply_mine),
            ] {
                if let Some(a) = action {
                    conflict = conflict.child(Offer::new(&draft.key, "", a).button(id, cx));
                }
            }
            body = body.child(card().bg(rgb(0xfff5df)).child(conflict));
        }
        let mut editor = card()
            .py_3()
            .gap_2()
            .child(self.desk_map(true, cx))
            .child(self.tile_picker(&draft.tiles, Some(&draft.selected), cx))
            .child(subtle(t(
                "Drag a display or use the arrow keys. Hold Shift to move by 10 points.",
                "拖动显示器或按方向键微调。按住 Shift 每次移动 10 点。",
            )));
        for issue in &draft.issues {
            editor = editor.child(detail(&issue.text, issue.tone))
        }
        if let Some(a) = &draft.apply
            && !a.enabled
            && !a.disabled_reason.is_empty()
            && a.disabled_reason != draft.conflict
        {
            editor = editor.child(subtle(a.disabled_reason.clone()));
        }
        body = body.child(editor);
        if let Some(tile) = draft.tiles.iter().find(|t| t.key == draft.selected) {
            let mut inspector = card()
                .py_3()
                .gap_2()
                .child(title(draft.selected_detail.clone()));
            if let Some(coords) = &self.desk.coords {
                inspector = inspector.child(coords.render(cx))
            }
            body = body.child(inspector.child(place_options(tile, cx)));
        } else {
            body = body.child(subtle(draft.select_hint.clone()))
        }
        body
    }

    pub(super) fn map_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !self.desk.focus.is_focused(w) || self.desk.review.is_some() || self.desk.map.dragging()
        {
            return;
        }
        let vm = self.vm.clone();
        let Some(d) = view(&vm).and_then(|v| v.draft.as_ref()) else {
            return;
        };
        let key = &e.keystroke;
        if key.modifiers.platform || key.modifiers.control || key.modifiers.alt {
            return;
        }
        let step = if key.modifiers.shift { 10. } else { 1. };
        let (x, y) = (d.selected_x, d.selected_y);
        let choice = match key.key.as_str() {
            "escape" => d.cancel.as_ref(),
            "enter" if !e.is_held => d.apply.as_ref(),
            "left" | "right" | "up" | "down" if !d.selected.is_empty() => {
                let (dx, dy) = match key.key.as_str() {
                    "left" => (-step, 0.),
                    "right" => (step, 0.),
                    "up" => (0., -step),
                    _ => (0., step),
                };
                self.dispatch(move_to(&d.selected, x + dx, y + dy), cx);
                None
            }
            _ => return,
        };
        if let Some(a) = choice {
            let offer = Offer::new(&d.key, "", a);
            self.desk_action(&offer, w, cx);
        }
        w.prevent_default();
        cx.stop_propagation();
    }
}
