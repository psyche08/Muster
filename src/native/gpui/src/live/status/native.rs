//! Narrow main-thread bridge. Native callbacks only enqueue events, never
//! reenter the view or retain pointers into a changing ViewModel.
use super::*;
use std::ffi::{CString, c_char, c_void};
use std::ptr::NonNull;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Event {
    pub command: i32,
    display: u32,
    x: f64,
    y: f64,
    height: f64,
    pub revision: u64,
}
impl Event {
    pub(super) fn options(self) -> WindowOptions {
        WindowOptions {
            kind: WindowKind::PopUp,
            titlebar: None,
            display_id: Some((self.display as u64).into()),
            is_movable: false,
            is_resizable: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(self.x as f32), px(self.y as f32)),
                size(px(360.), px(self.height as f32)),
            ))),
            ..Default::default()
        }
    }
}

#[repr(C)]
struct Glyph {
    bytes: *const u8,
    len: usize,
}
fn glyph(bytes: &'static [u8]) -> Glyph {
    Glyph {
        bytes: bytes.as_ptr(),
        len: bytes.len(),
    }
}
macro_rules! pdf {
    ($name:literal) => {
        glyph(include_bytes!(concat!(
            "../../../../apple/MusterApp/Sources/MusterUI/Resources/StatusGlyphs/status-",
            $name,
            ".pdf"
        )))
    };
}
fn layers(mode: app::MenuBarMode, badge: app::MenuBarBadge) -> [Glyph; 5] {
    use app::{MenuBarBadge as B, MenuBarMode as M};
    let [m1, m2] = match mode {
        M::Idle => [glyph(&[]), glyph(&[])],
        M::Sending => [pdf!("mode-sending-knockout"), pdf!("mode-sending")],
        M::Receiving => [pdf!("mode-receiving-knockout"), pdf!("mode-receiving")],
    };
    let [b1, b2] = match badge {
        B::None => [glyph(&[]), glyph(&[])],
        B::Working => [pdf!("badge-working-knockout"), pdf!("badge-working")],
        B::NeedsYou => [pdf!("badge-needs-you-knockout"), pdf!("badge-needs-you")],
        B::Problem => [pdf!("badge-problem-knockout"), pdf!("badge-problem")],
    };
    [pdf!("mark"), m1, m2, b1, b2]
}

unsafe extern "C" {
    fn muster_status_create(
        context: *const c_void,
        send: extern "C" fn(*const c_void, Event),
    ) -> *mut c_void;
    fn muster_status_destroy(handle: *mut c_void);
    fn muster_status_press(handle: *mut c_void);
    fn muster_status_icon(handle: *mut c_void, glyphs: *const Glyph);
    fn muster_status_update(
        handle: *mut c_void,
        label: *const c_char,
        open: *const c_char,
        settings: *const c_char,
        sharing: *const c_char,
        quit: *const c_char,
        revision: u64,
    );
}
type Sender = async_channel::Sender<Event>;
extern "C" fn enqueue(context: *const c_void, event: Event) {
    // SAFETY: Item pins the sender until destroy removes the target and
    // clears the context. AppKit delivers both clicks and teardown on main.
    let tx = unsafe { &*context.cast::<Sender>() };
    let _ = tx.try_send(event);
}
fn text(value: &str) -> CString {
    CString::new(value.replace('\0', "�")).unwrap_or_default()
}

pub(super) struct Item {
    handle: NonNull<c_void>,
    _sender: Box<Sender>,
    icon: Option<(app::MenuBarMode, app::MenuBarBadge)>,
    label: String,
    pub switch: Option<Offer>,
    pub revision: u64,
}
impl Item {
    pub fn press(&self) {
        // SAFETY: a live item, called on the main GPUI thread.
        unsafe { muster_status_press(self.handle.as_ptr()) }
    }
    pub fn new() -> Option<(Self, async_channel::Receiver<Event>)> {
        let (tx, rx) = async_channel::bounded(10);
        let tx = Box::new(tx);
        // SAFETY: GPUI's window owns this non-Send item on the main thread.
        let handle = NonNull::new(unsafe {
            muster_status_create(std::ptr::from_ref(tx.as_ref()).cast(), enqueue)
        })?;
        Some((
            Self {
                handle,
                _sender: tx,
                icon: None,
                label: String::new(),
                switch: None,
                revision: 0,
            },
            rx,
        ))
    }
    pub fn refresh(&mut self, menu: &app::MenuBarView, switch: Option<Offer>) {
        let icon = (menu.mode(), menu.badge());
        if self.icon != Some(icon) {
            // SAFETY: AppKit copies the five embedded layers synchronously.
            unsafe { muster_status_icon(self.handle.as_ptr(), layers(icon.0, icon.1).as_ptr()) };
            self.icon = Some(icon);
        }
        if self.revision != 0 && self.label == menu.icon_label && self.switch == switch {
            return;
        }
        self.label = menu.icon_label.clone();
        self.switch = switch;
        self.revision = self.revision.wrapping_add(1);
        let share = self.switch.as_ref().map_or("", |a| a.action.label.as_str());
        // SAFETY: AppKit copies the C strings before returning.
        unsafe {
            muster_status_update(
                self.handle.as_ptr(),
                text(&self.label).as_ptr(),
                text(t("Open Muster", "打开 Muster")).as_ptr(),
                text(t("Settings…", "设置…")).as_ptr(),
                text(share).as_ptr(),
                text(t("Quit Muster GPUI", "退出 Muster GPUI")).as_ptr(),
                self.revision,
            )
        }
    }
}
impl Drop for Item {
    fn drop(&mut self) {
        // SAFETY: balance create exactly once, before dropping _sender.
        unsafe { muster_status_destroy(self.handle.as_ptr()) }
    }
}
