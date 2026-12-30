//! Render bounded bytes already supplied by AppCore. There is no URL,
//! filesystem or shell fallback in the image path.
use super::*;
use gpui_kit::component::{ActiveTheme, label::Label};
use image::{ImageDecoder, ImageFormat as Format, ImageReader};
use muster_proto::v1::{AgentMessage, TranscriptImage};
use std::{io::Cursor, sync::Arc};

fn thumbnail(bytes: &[u8]) -> Option<ImageSource> {
    if bytes.len() > 16 * 1024 || image::guess_format(bytes).ok()? != Format::Jpeg {
        return None;
    }
    let (w, h) = ImageReader::with_format(Cursor::new(bytes), Format::Jpeg)
        .into_dimensions()
        .ok()?;
    if w.min(h) == 0 || w.max(h) > 480 {
        return None;
    }
    Some(ImageSource::Image(Arc::new(Image::from_bytes(
        ImageFormat::Jpeg,
        bytes.to_vec(),
    ))))
}

impl Desktop {
    pub(in crate::live) fn previews(&self, message: &AgentMessage, cx: &Context<Self>) -> Div {
        let mut panel = row().flex_wrap();
        for (i, preview) in message.preview_jpegs.iter().take(8).enumerate() {
            let Some(image) = thumbnail(preview) else {
                panel = panel.child(subtle(t("Image unavailable", "图片不可用")));
                continue;
            };
            let request = app::OpenFile {
                image: Some(TranscriptImage {
                    message_id: message.id.clone(),
                    index: i as u32,
                    sha256: message.image_sha256.get(i).cloned().unwrap_or_default(),
                    offset: 0,
                }),
                preview: preview.clone(),
                ..Default::default()
            };
            panel = panel.child(
                div()
                    .id(format!("thumbnail-{}-{i}", message.id))
                    .w(px(164.))
                    .h(px(115.))
                    .cursor_pointer()
                    .rounded_md()
                    .bg(rgb(0xf0f4f4))
                    .overflow_hidden()
                    .child(img(image).size_full().object_fit(ObjectFit::Contain))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch(It::OpenFile(request.clone()), cx)
                    }))
                    .test_support(),
            );
        }
        panel
    }
}

pub(in crate::live) struct Picture {
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    scale: Option<u32>,
}

fn decode(bytes: &[u8], fmt: Format) -> Option<Picture> {
    if bytes.len() > muster_proto::attachments::IMAGE_LIMIT {
        return None;
    }
    // First frame only. Check dimensions before allocating a full bitmap.
    let mut input = ImageReader::with_format(Cursor::new(bytes), fmt);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 << 20);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    input.limits(limits);
    let mut decoder = input.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w.min(h) == 0 || u64::from(w) * u64::from(h) > 24_000_000 {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = image::DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let mut pixels = image.into_rgba8();
    let (width, height) = pixels.dimensions();
    // GPUI's native image uploads take BGRA.
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2)
    }
    Some(Picture {
        image: Arc::new(RenderImage::new([image::Frame::new(pixels)])),
        width,
        height,
        scale: None,
    })
}

pub(in crate::live) struct Source {
    lines: Rc<Vec<SharedString>>,
    widest: Option<usize>,
    query: Entity<InputState>,
    number: Entity<InputState>,
    scroll: UniformListScrollHandle,
    hits: Vec<usize>,
    active: Option<usize>,
    invalid: bool,
    diff: bool,
}
impl Source {
    fn new(text: &str, diff: bool, w: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let query = network::input("", t("Find text", "查找文本"), false, w, cx);
        let number = network::input("", t("Line", "行号"), false, w, cx);
        cx.subscribe(&query, |this, field, e: &InputEvent, cx| {
            if let Some(Reader::Text(s)) = &mut this.reader
                && s.query == field
                && !field.read(cx).is_composing()
            {
                if matches!(e, InputEvent::Change) {
                    let needle = field.read(cx).value().to_lowercase();
                    s.invalid = false;
                    s.hits.clear();
                    if !needle.is_empty() {
                        s.hits.extend(
                            s.lines
                                .iter()
                                .enumerate()
                                .filter(|(_, l)| l.to_lowercase().contains(&needle))
                                .map(|(i, _)| i),
                        );
                    }
                    s.focus(s.hits.first().copied());
                } else if let InputEvent::PressEnter { shift, .. } = e {
                    s.jump(*shift)
                }
                cx.notify()
            }
        })
        .detach();
        cx.subscribe(&number, |this, field, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. })
                && let Some(Reader::Text(s)) = &mut this.reader
                && s.number == field
            {
                s.go(cx);
                cx.notify()
            }
        })
        .detach();
        let lines: Vec<SharedString> = text.lines().map(|line| line.to_owned().into()).collect();
        let widest = lines
            .iter()
            .enumerate()
            .max_by_key(|(_, s)| s.len())
            .map(|(i, _)| i);
        Self {
            lines: Rc::new(lines),
            widest,
            query,
            number,
            scroll: UniformListScrollHandle::default(),
            hits: vec![],
            active: None,
            invalid: false,
            diff,
        }
    }
    fn go(&mut self, cx: &App) {
        if self.number.read(cx).is_composing() {
            return;
        }
        let line = self
            .number
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|i| (1..=self.lines.len()).contains(i));
        self.invalid = line.is_none();
        if let Some(line) = line {
            self.focus(Some(line - 1))
        }
    }
    fn focus(&mut self, index: Option<usize>) {
        self.active = index;
        if let Some(i) = index {
            self.scroll.scroll_to_item(i, ScrollStrategy::Center)
        }
    }
    fn jump(&mut self, previous: bool) {
        if self.hits.is_empty() {
            return;
        }
        let idx = match self.active {
            Some(i) if previous => {
                (self.hits.partition_point(|&n| n < i) + self.hits.len() - 1) % self.hits.len()
            }
            Some(i) => self.hits.partition_point(|&n| n <= i) % self.hits.len(),
            None => 0,
        };
        self.focus(Some(self.hits[idx]));
    }
    fn show(&self, cx: &Context<Desktop>) -> Div {
        let mut buttons = row()
            .flex_wrap()
            .flex_none()
            .child(div().w(px(190.)).child(Input::new(&self.query).small()))
            .child(subtle(format!(
                "{} / {}",
                self.active
                    .and_then(|i| self.hits.binary_search(&i).ok())
                    .map_or(0, |n| n + 1),
                self.hits.len()
            )));
        for (id, label, prev) in [("prev-hit", "↑", true), ("next-hit", "↓", false)] {
            buttons = buttons.child(
                Button::new(id)
                    .small()
                    .label(label)
                    .disabled(self.hits.is_empty())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(Reader::Text(s)) = &mut d.reader {
                            s.jump(prev);
                            cx.notify()
                        }
                    })),
            )
        }
        buttons = buttons
            .child(div().w(px(76.)).child(Input::new(&self.number).small()))
            .child(
                Button::new("go-line")
                    .small()
                    .label(t("Go", "跳转"))
                    .on_click(cx.listener(|d, _, _, cx| {
                        if let Some(Reader::Text(s)) = &mut d.reader {
                            s.go(cx);
                            cx.notify()
                        }
                    })),
            )
            .child(subtle(format!("{} {}", self.lines.len(), t("lines", "行"))))
            .when(self.invalid, |d| {
                d.child(subtle(t("Invalid line", "行号无效")).text_color(rgb(0xae4932)))
            });
        let lines = self.lines.clone();
        let diff = self.diff;
        let active = self.active;
        let mono = cx.theme().mono_font_family.clone();
        let source = uniform_list("source", lines.len(), move |range, _, _| {
            range
                .filter_map(|i| {
                    lines.get(i).map(|line| {
                        let (color, background) = if diff && line.starts_with('+') {
                            (0x146743, Some(0xe8f7ef))
                        } else if diff && line.starts_with('-') {
                            (0xa23431, Some(0xffefed))
                        } else {
                            (INK, None)
                        };
                        row()
                            .h(px(22.))
                            .text_xs()
                            .when_some(background, |d, bg| d.bg(rgb(bg)))
                            .when(Some(i) == active, |d| d.bg(rgb(0xffefbd)))
                            .child(subtle((i + 1).to_string()).w(px(54.)).flex_none())
                            .child(
                                div().whitespace_nowrap().child(
                                    Label::new(line.clone())
                                        .id(("source-line", i))
                                        .font_family(mono.clone())
                                        .text_color(rgb(color))
                                        .selectable(true),
                                ),
                            )
                    })
                })
                .collect::<Vec<_>>()
        })
        .with_width_from_item(self.widest)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        col()
            .gap_2()
            .flex_1()
            .min_h_0()
            .child(buttons)
            .child(source)
    }
}

pub(in crate::live) enum Reader {
    Loading(uuid::Uuid),
    Picture(Picture),
    Text(Source),
    Unsupported,
}

impl Desktop {
    pub(in crate::live) fn close_reader(&mut self, w: &mut Window) {
        if let Some(Reader::Picture(pic)) = self.reader.take() {
            let _ = w.drop_image(pic.image);
        }
    }

    pub(in crate::live) fn sync_reader(
        &mut self,
        vm: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if vm.screen() == self.vm.screen()
            && match vm.screen() {
                Screen::File => vm.file == self.vm.file,
                Screen::Git => vm.git == self.vm.git,
                _ => self.reader.is_none(),
            }
        {
            return;
        }
        self.close_reader(w);
        if vm.screen() == Screen::Git
            && let Some(g) = &vm.git
            && !g.loading
            && !g.diff_commit.is_empty()
        {
            self.reader = Some(Reader::Text(Source::new(&g.diff, true, w, cx)));
            return;
        }
        let Some(file) = vm
            .file
            .as_ref()
            .filter(|f| vm.screen() == Screen::File && !f.loading && f.error.is_empty())
        else {
            return;
        };
        if let Ok(fmt @ (Format::Jpeg | Format::Png | Format::Gif | Format::WebP)) =
            image::guess_format(&file.content)
        {
            let id = uuid::Uuid::new_v4();
            self.reader = Some(Reader::Loading(id));
            let data = file.content.clone();
            let task = cx
                .background_executor()
                .spawn(async move { decode(&data, fmt) });
            cx.spawn(async move |weak, cx| {
                let picture = task.await;
                let _ = weak.update(cx, |d, cx| {
                    if matches!(d.reader,Some(Reader::Loading(wanted)) if wanted==id) {
                        d.reader =
                            Some(picture.map(Reader::Picture).unwrap_or(Reader::Unsupported));
                        cx.notify();
                    }
                });
            })
            .detach();
        } else if let Ok(text) = std::str::from_utf8(&file.content)
            && !text.contains('\0')
        {
            self.reader = Some(Reader::Text(Source::new(text, file.is_diff, w, cx)));
        } else {
            self.reader = Some(Reader::Unsupported)
        }
    }
    pub(super) fn inspect(&self, cx: &Context<Self>) -> Div {
        let Some(Reader::Picture(pic)) = &self.reader else {
            return match &self.reader {
                Some(Reader::Text(source)) => source.show(cx),
                Some(Reader::Loading(_)) => subtle(t("Loading…", "正在加载…")),
                _ => subtle(t("Preview unavailable.", "无法预览此文件。")),
            };
        };
        let mut controls = row().child(subtle(format!("{} × {}", pic.width, pic.height)).flex_1());
        for (label, scale) in [
            (t("Fit", "适应窗口"), None),
            ("50%", Some(50)),
            ("100%", Some(100)),
            ("200%", Some(200)),
        ] {
            controls = controls.child(
                Button::new(("image-scale", scale.unwrap_or_default() as usize))
                    .small()
                    .label(label)
                    .when(pic.scale == scale, |b| b.primary())
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if let Some(Reader::Picture(pic)) = &mut d.reader {
                            pic.scale = scale;
                            cx.notify()
                        }
                    })),
            )
        }
        let image = img(ImageSource::Render(pic.image.clone()))
            .object_fit(ObjectFit::Contain)
            .m_auto()
            .flex_none();
        let canvas = div()
            .id(("file-image", pic.scale.unwrap_or_default() as usize))
            .rounded_md()
            .bg(rgb(0xf1f5f5))
            .flex()
            .min_h_0()
            .flex_1()
            .overflow_scroll();
        let canvas = if let Some(scale) = pic.scale {
            let ratio = scale as f32 / 100.;
            canvas.child(
                image
                    .w(px(pic.width as f32 * ratio))
                    .h(px(pic.height as f32 * ratio)),
            )
        } else {
            canvas.child(image.size_full())
        };
        col()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(controls)
            .child(canvas)
    }
}

#[cfg(test)]
mod tests {
    use super::{Format, Reader, decode, thumbnail};
    use crate::live::{Desktop, It, Screen, app};
    use gpui_kit::{
        App, AppContext, ElementId, TestAppContext, base, px, size, test::TestWindowExt,
    };
    use std::io::Cursor;
    fn encoded(w: u32, h: u32, fmt: Format) -> Vec<u8> {
        let image = image::RgbImage::from_pixel(w, h, image::Rgb([210, 110, 20]));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, fmt).unwrap();
        out.into_inner()
    }

    #[test]
    fn thumbnails_and_files_are_bounded_and_native() {
        let data = encoded(24, 18, Format::Png);
        let picture = decode(&data, Format::Png).unwrap();
        assert_eq!((picture.width, picture.height), (24, 18));
        assert_eq!(
            &picture.image.as_bytes(0).unwrap()[..4],
            &[20, 110, 210, 255]
        );
        assert!(thumbnail(&data).is_none());
        assert!(thumbnail(&encoded(481, 20, Format::Jpeg)).is_none());
        assert!(decode(&encoded(16385, 1, Format::Png), Format::Png).is_none());
        assert!(decode(b"invalid", Format::Jpeg).is_none());
    }

    #[gpui_kit::test]
    fn find_and_line_navigation_follow_the_open_file(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut handle = None;
        let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            handle = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let d = handle.unwrap();
        let state = |cx: &App| {
            let Some(Reader::Text(s)) = &d.read(cx).reader else {
                panic!()
            };
            (
                s.active,
                s.invalid,
                s.query.entity_id(),
                s.number.entity_id(),
            )
        };
        cx.update_window(window.into(), |_, w, cx| {
            let vm = app::ViewModel {
                screen: Screen::File as i32,
                file: Some(app::FileView {
                    path: "sample.txt".into(),
                    content: "title\nNeedle\n中文\nneedle two".as_bytes().to_vec(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            d.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            w.render_frame(cx);
            w.click(ElementId::from(("input", state(cx).2)), cx);
            w.input("needle", cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window.into(), |_, w, cx| {
            let mut vm = d.read(cx).vm.as_ref().clone();
            w.render_frame(cx);
            assert_eq!(state(cx).0, Some(1));
            w.click("next-hit", cx);
            assert_eq!(state(cx).0, Some(3));
            w.click("next-hit", cx);
            assert_eq!(state(cx).0, Some(1));
            w.click("prev-hit", cx);
            assert_eq!(state(cx).0, Some(3));
            w.click(ElementId::from(("input", state(cx).3)), cx);
            w.input("3", cx);
            w.click("go-line", cx);
            assert_eq!(state(cx).0, Some(2));
            d.update(cx, |d, cx| d.apply(vm.clone(), w, cx));
            assert_eq!(state(cx).0, Some(2));
            let f = vm.file.as_mut().unwrap();
            f.path = "next.txt".into();
            f.content = b"sample".to_vec();
            d.update(cx, |d, cx| d.apply(vm, w, cx));
            assert_eq!(state(cx).0, None);
            assert!(d.read(cx).sent.is_empty());
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn thumbnail_opens_only_the_owning_message_and_index(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let mut handle = None;
        let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
            let d = cx.new(|cx| Desktop::empty(w, cx));
            handle = Some(d.clone());
            base::Root::new(d, w, cx)
        });
        let d = handle.unwrap();
        cx.update_window(window.into(), |_, w, cx| {
            let mut row = app::ChatBlock {
                id: "photo".into(),
                ..Default::default()
            };
            let m = row.message.get_or_insert_with(Default::default);
            m.id = "owner".into();
            m.kind = "text".into();
            m.role = "assistant".into();
            m.preview_jpegs = vec![b"broken".to_vec(), encoded(32, 24, Format::Jpeg)];
            m.image_sha256 = vec![vec![], vec![7; 32]];
            let vm = app::ViewModel {
                screen: Screen::Chat as i32,
                chat: Some(app::ChatView {
                    timeline: vec![row],
                    ..Default::default()
                }),
                ..Default::default()
            };
            d.update(cx, |d, cx| d.apply(vm, w, cx));
            w.render_frame(cx);
            assert!(w.try_find("thumbnail-owner-0").is_none());
            assert!(d.read(cx).sent.is_empty());
            w.click("thumbnail-owner-1", cx);
            let Some(It::OpenFile(f)) = &d.read(cx).sent[0].it else {
                panic!()
            };
            let image = f.image.as_ref().unwrap();
            assert_eq!(image.message_id, "owner");
            assert_eq!(image.index, 1);
            assert_eq!(image.sha256, vec![7; 32]);
            assert!(f.path.is_empty());
            assert!(thumbnail(&f.preview).is_some());
        })
        .unwrap()
    }
}
