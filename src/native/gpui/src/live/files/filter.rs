//! Local filtering of an already loaded list. Keep the indices in AppCore's
//! original order so filtering cannot retarget a row or change its identity.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Listing<'a> {
    Folder(&'a app::FilesView),
    History(&'a app::GitView),
}

impl<'a> Listing<'a> {
    fn current(vm: &'a app::ViewModel) -> Option<Self> {
        match vm.screen() {
            Screen::Files => vm.files.as_ref().map(Self::Folder),
            Screen::File => {
                // Keep the filter and scroll position for Back from a preview.
                let file = vm.file.as_ref()?;
                vm.files
                    .as_ref()
                    .filter(|dir| dir.device_id == file.device_id && dir.session == file.session)
                    .map(Self::Folder)
            }
            Screen::Git => vm.git.as_ref().map(Self::History),
            _ => None,
        }
    }

    fn same_list(self, other: Self) -> bool {
        match (self, other) {
            (Self::Folder(a), Self::Folder(b)) => {
                (a.device_id.as_str(), a.session.as_str(), a.path.as_str())
                    == (b.device_id.as_str(), b.session.as_str(), b.path.as_str())
            }
            (Self::History(a), Self::History(b)) => {
                a.device_id == b.device_id && a.session == b.session
            }
            _ => false,
        }
    }

    fn matching(self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let contains = |text: &str| query.is_empty() || text.to_lowercase().contains(&query);
        match self {
            Self::Folder(dir) => dir
                .entries
                .iter()
                .enumerate()
                .filter_map(|(i, e)| contains(&e.name).then_some(i))
                .collect(),
            Self::History(git) => git
                .commits
                .iter()
                .enumerate()
                .filter_map(|(i, c)| {
                    (contains(&c.hash) || contains(&c.subject) || contains(&c.author)).then_some(i)
                })
                .collect(),
        }
    }
}

pub(in crate::live) struct Filter {
    pub(in crate::live) query: Entity<InputState>,
    pub(super) rows: Vec<usize>,
    pub(super) scroll: UniformListScrollHandle,
}

impl Filter {
    fn new(list: Listing<'_>, w: &mut Window, cx: &mut Context<Desktop>) -> Self {
        let placeholder = match list {
            Listing::Folder(_) => t("Filter by name", "筛选文件或文件夹名称"),
            Listing::History(_) => t(
                "Filter by commit, author or hash",
                "筛选提交标题、作者或哈希",
            ),
        };
        let query = cx.new(|cx| InputState::new(w, cx).placeholder(placeholder));
        cx.subscribe(&query, |this, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(filter) = &mut this.workspace_filter
                && filter.query == field
                && let Some(list) = Listing::current(&this.vm)
                && !field.read(cx).is_composing()
            {
                filter.rows = list.matching(&field.read(cx).value());
                filter.scroll = UniformListScrollHandle::default();
                cx.notify();
            }
        })
        .detach();
        Self {
            query,
            rows: list.matching(""),
            scroll: Default::default(),
        }
    }

    pub(super) fn bar(&self, count: usize) -> Div {
        row()
            .flex_none()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(420.))
                    .child(Input::new(&self.query).small().cleanable(true)),
            )
            .child(subtle(format!("{} / {count}", self.rows.len())))
    }

    pub(super) fn empty(&self, list_is_empty: bool) -> Div {
        subtle(if list_is_empty {
            t("No items to display", "暂无可显示的内容")
        } else {
            t("No matches", "没有匹配项")
        })
        .py_4()
    }
}

impl Desktop {
    pub(in crate::live) fn sync_workspace_filter(
        &mut self,
        vm: &app::ViewModel,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(list) = Listing::current(vm) else {
            self.workspace_filter = None;
            return;
        };
        if let Some(filter) = &mut self.workspace_filter
            && let Some(old) = Listing::current(&self.vm)
            && old.same_list(list)
        {
            if old != list {
                filter.rows = list.matching(&filter.query.read(cx).value());
            }
        } else {
            self.workspace_filter = Some(Filter::new(list, w, cx));
        }
    }
}
