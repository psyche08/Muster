//! Map screen pixels to desktop points only. Shared Rust snaps and validates.
use super::*;
use app::{DeskDraftView as Draft, DeskTileView as Tile, Tone};
use gpui_kit::component::ActiveTheme;
use muster_proto::v1::DeskRect;
use std::cell::Cell;

#[derive(Clone, Copy)]
struct Transform {
    origin: Point<Pixels>,
    scale: f64,
}
impl Transform {
    fn fit(bounds: Bounds<Pixels>, extent: &DeskRect) -> Option<Self> {
        let width = f64::from(f32::from(bounds.size.width));
        let height = f64::from(f32::from(bounds.size.height));
        if extent.width <= 0. || extent.height <= 0. || width <= 32. || height <= 32. {
            return None;
        }
        let scale = ((width - 32.) / extent.width).min((height - 32.) / extent.height);
        if !scale.is_finite() || scale <= 0. {
            return None;
        }
        let dx = (width - extent.width * scale) * 0.5 - extent.x * scale;
        let dy = (height - extent.height * scale) * 0.5 - extent.y * scale;
        Some(Self {
            origin: bounds.origin + point(px(dx as f32), px(dy as f32)),
            scale,
        })
    }
    fn at(self, x: f64, y: f64) -> Point<Pixels> {
        self.origin + point(px((x * self.scale) as f32), px((y * self.scale) as f32))
    }
    fn tile(self, r: &DeskRect) -> Bounds<Pixels> {
        Bounds::new(
            self.at(r.x, r.y),
            size(
                px((r.width * self.scale) as f32),
                px((r.height * self.scale) as f32),
            ),
        )
    }
}
#[derive(Default)]
pub(super) struct Surface {
    frame: Rc<Cell<Option<Transform>>>,
    drag: Option<Drag>,
}

struct Drag {
    frame: Transform,
    start: Point<Pixels>,
    key: String,
    device: String,
    uuid: String,
    x: f64,
    y: f64,
    moved: bool,
}
impl Drag {
    fn current(&self, d: &Draft) -> bool {
        d.tiles
            .iter()
            .any(|r| r.key == self.key && r.device_id == self.device && r.uuid == self.uuid)
    }
    fn update(&mut self, p: Point<Pixels>, end: bool) -> Option<Op> {
        let delta = p - self.start;
        self.moved |= delta.x.abs().max(delta.y.abs()) >= px(2.);
        self.moved.then(|| {
            Op::DragTile(app::DragTile {
                key: self.key.clone(),
                x: self.x + f64::from(f32::from(delta.x)) / self.frame.scale,
                y: self.y + f64::from(f32::from(delta.y)) / self.frame.scale,
                canvas_scale: self.frame.scale,
                end,
            })
        })
    }
}
impl Surface {
    pub(super) fn reconcile(&mut self, draft: Option<&Draft>) {
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| draft.is_none_or(|d| !drag.current(d)))
        {
            self.drag = None;
        }
    }
    pub(super) fn dragging(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.moved)
    }
}

fn ink(tile: &Tile) -> u32 {
    const SLOTS: [u32; 6] = [0x146c61, 0x416eaa, 0x7e5396, 0x916324, 0x326982, 0x9c5364];
    SLOTS[tile.color_slot as usize % SLOTS.len()]
}
fn outline(tile: &Tile, draft: Option<&Draft>) -> u32 {
    let Some(d) = draft else { return ink(tile) };
    let mut color = ink(tile);
    for issue in d.issues.iter().filter(|i| i.tile_keys.contains(&tile.key)) {
        match issue.tone() {
            Tone::Failed => return 0xbb352d,
            Tone::Attention => color = 0xc07720,
            _ => {}
        }
    }
    color
}

fn caption(rect: Bounds<Pixels>, value: &str, fg: u32, w: &mut Window, cx: &mut App) {
    if rect.size.height < px(17.) || rect.size.width < px(18.) || value.is_empty() {
        return;
    }
    let font = font(cx.theme().font_family.clone());
    let max_chars = (f32::from(rect.size.width) / 6.) as usize;
    let mut text: String = value.chars().take(max_chars).collect();
    let mut clipped = text.len() < value.len();
    while !text.is_empty() {
        let s = if clipped {
            format!("{text}…")
        } else {
            text.clone()
        };
        let run = TextRun {
            len: s.len(),
            font: font.clone(),
            color: rgb(fg).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = w.text_system().shape_line(s.into(), px(12.), &[run], None);
        if shaped.width() + px(8.) < rect.size.width {
            let pos = rect.origin
                + point(
                    (rect.size.width - shaped.width()) * 0.5,
                    (rect.size.height - px(16.)) * 0.5,
                );
            let _ = shaped.paint(pos, px(16.), TextAlign::Left, None, w, cx);
            return;
        }
        text.pop();
        clipped = true;
    }
}

fn paint_tile(
    tile: &Tile,
    b: Bounds<Pixels>,
    selected: bool,
    draft: Option<&Draft>,
    w: &mut Window,
    cx: &mut App,
) {
    let faded = tile.state() != app::TileState::Online;
    let shade = if faded { MUTED } else { ink(tile) };
    let bg = rgba((shade << 8) | if selected { 0x39 } else { 0x14 });
    let mut quad = fill(b, bg)
        .corner_radii(px(5.))
        .border_color(rgb(outline(tile, draft)))
        .border_widths(px(if selected { 3. } else { 1. }));
    if faded {
        quad.border_style = BorderStyle::Dashed
    }
    w.paint_quad(quad);
    if tile.state() == app::TileState::Offline {
        let mut x = px(6.);
        while x + px(4.) < b.size.width && b.size.height > px(12.) {
            w.paint_quad(fill(
                Bounds::new(
                    b.origin + point(x, px(4.)),
                    size(px(2.), b.size.height - px(8.)),
                ),
                rgba(0x57647b14),
            ));
            x += px(7.);
        }
    }
    let name = if tile.mac_label.is_empty() {
        &tile.title
    } else {
        &tile.mac_label
    };
    let label = if tile.pointer_here {
        format!("●  {name}")
    } else {
        name.clone()
    };
    let mut main = b;
    if b.size.height >= px(53.) && !tile.mac_label.is_empty() && !tile.title.is_empty() {
        main.origin.y -= px(9.);
        let mut line = b;
        line.origin.y += px(10.);
        caption(line, &tile.title, MUTED, w, cx)
    }
    caption(main, &label, shade, w, cx);
}

fn connection(
    arrow: &app::DeskArrow,
    tiles: &[Tile],
    frame: Transform,
    w: &mut Window,
    cx: &mut App,
) {
    let center = |key: &str| {
        let r = tiles.iter().find(|t| t.key == key)?.rect.as_ref()?;
        Some(frame.at(r.x + r.width * 0.5, r.y + r.height * 0.5))
    };
    if let (Some(a), Some(b)) = (center(&arrow.from_tile), center(&arrow.to_tile)) {
        let delta = b - a;
        let glyph = if delta.x.abs() > delta.y.abs() {
            if delta.x > px(0.) { "→" } else { "←" }
        } else if delta.y > px(0.) {
            "↓"
        } else {
            "↑"
        };
        let area = Bounds::new(
            a + delta * 0.5 - point(px(14.), px(11.)),
            size(px(28.), px(22.)),
        );
        w.paint_quad(fill(area, rgb(ACCENT)).corner_radii(px(8.)));
        caption(area, glyph, 0xffffff, w, cx);
    }
}

impl Desktop {
    pub(super) fn desk_map(&self, editing: bool, cx: &Context<Self>) -> impl IntoElement {
        let vm = self.vm.clone();
        let frame = self.desk.map.frame.clone();
        let frozen = self.desk.map.drag.as_ref().map(|d| d.frame);
        let inspected = self.desk.inspected.clone();
        let sheet = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                frame.set(None);
                let Some(d) = view(&vm) else { return };
                let draft = d.draft.as_ref();
                let (tiles, extent, selected) = if let Some(d) = draft {
                    (&d.tiles, d.extent.as_ref(), Some(&d.selected))
                } else if let Some(l) = &d.layout {
                    (&l.tiles, l.extent.as_ref(), inspected.as_ref())
                } else {
                    return;
                };
                let Some(fit) = frozen.or_else(|| extent.and_then(|e| Transform::fit(bounds, e)))
                else {
                    return;
                };
                frame.set(Some(fit));
                for item in tiles {
                    if let Some(rect) = &item.rect {
                        paint_tile(
                            item,
                            fit.tile(rect),
                            selected == Some(&item.key),
                            draft,
                            w,
                            cx,
                        );
                    }
                }
                if let Some(d) = draft.filter(|_| frozen.is_some()) {
                    for guide in &d.guides {
                        let from = guide.from.min(guide.to);
                        let len = px(((guide.to - guide.from).abs() * fit.scale) as f32);
                        let rect = if guide.vertical {
                            Bounds::new(fit.at(guide.at, from), size(px(1.5), len))
                        } else {
                            Bounds::new(fit.at(from, guide.at), size(len, px(1.5)))
                        };
                        w.paint_quad(fill(rect, rgb(0xe58240)));
                    }
                } else if !editing && let Some(a) = d.layout.as_ref().and_then(|l| l.arrow.as_ref())
                {
                    connection(a, tiles, fit, w, cx);
                }
            },
        )
        .size_full();
        div()
            .id("desk-map")
            .w_full()
            .h(px(if editing { 242. } else { 158. }))
            .rounded_lg()
            .bg(rgb(0xf0f6f5))
            .overflow_hidden()
            .flex_none()
            .cursor_pointer()
            .track_focus(&self.desk.focus)
            .on_key_down(cx.listener(Self::map_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::map_down))
            .on_mouse_move(cx.listener(|d, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    d.map_move(e.position, false, cx)
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::map_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::map_up))
            .child(sheet)
            .test_support()
    }

    fn map_down(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(frame), Some(d)) = (self.desk.map.frame.get(), view(&self.vm)) else {
            return;
        };
        self.desk.focus.focus(w, cx);
        let hit = |t: &&Tile| {
            t.rect
                .as_ref()
                .is_some_and(|r| frame.tile(r).contains(&e.position))
        };
        if let Some(draft) = &d.draft {
            let tile = draft.tiles.iter().rev().find(hit);
            self.desk.map.drag = tile.and_then(|t| {
                let rect = t.rect.as_ref()?;
                Some(Drag {
                    frame,
                    start: e.position,
                    key: t.key.clone(),
                    device: t.device_id.clone(),
                    uuid: t.uuid.clone(),
                    x: rect.x,
                    y: rect.y,
                    moved: false,
                })
            });
            let key = tile.map(|t| t.key.clone()).unwrap_or_default();
            self.dispatch(intent(Op::SelectTile(key)), cx);
        } else if let Some(layout) = &d.layout {
            self.desk.inspected = layout.tiles.iter().rev().find(hit).map(|t| t.key.clone());
            cx.notify();
        }
    }
    // A mouse-up can go to another window. Keep the last projected draft
    // position, without inventing a final pointer location or applying it.
    pub(in crate::live) fn interrupt_desk_drag(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.desk.map.drag.take().is_some() {
            let vm = self.vm.clone();
            if let Some(d) = view(&vm) {
                self.sync_arrangement(d, w, cx);
            }
        }
    }

    fn map_move(&mut self, pos: Point<Pixels>, end: bool, cx: &mut Context<Self>) {
        let Some(drag) = &mut self.desk.map.drag else {
            return;
        };
        let op = drag.update(pos, end);
        if end {
            self.desk.map.drag = None;
            cx.notify();
        }
        if let Some(op) = op {
            self.dispatch(intent(op), cx)
        }
    }
    fn map_up(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.desk.map.drag.is_some() {
            self.map_move(e.position, true, cx);
            let vm = self.vm.clone();
            if let Some(d) = view(&vm) {
                self.sync_arrangement(d, w, cx)
            }
        }
    }
}
