//! Offline transcript fixtures for renderers. No backend, persistent cache,
//! callbacks or intent dispatcher. Only the regular history and view code runs.
use crate::app::{ChatView, Screen};
use crate::state::{Chat, State};
use muster_proto::v1::{AgentMessage, AgentSession};

pub struct Preview(Box<State>);

#[derive(Clone, Copy)]
pub enum Page {
    First,
    Earlier,
    Newer,
    Latest,
}

impl Preview {
    pub fn samples() -> [Self; 3] {
        let reading = [
            (
                "How should the reader behave when a reply grows?",
                "Keep the **first visible message** in place. If the reader is following the conversation, stay at the latest reply.",
            ),
            (
                "What happens when I switch sessions?",
                "Each session keeps its own reading position and local draft while the preview is open.\n\n\
                 - Scroll up in the history sample.\n- Type a draft, switch sessions and return.",
            ),
            (
                "Show me the check for a stable anchor.",
                "Compare the same message before and after layout.\n\n\
                 ```rust\nassert_eq!(before.id, after.id);\nassert!((before.y - after.y).abs() < 1.0);\n```",
            ),
        ];
        let language = [
            (
                "检查中文和英文混排。",
                "切换到 **Muster** 后，输入法应保留候选词，确认候选词时不发送消息。",
            ),
            (
                "如何验证换行？",
                "缩小窗口，检查中文标点、English words 和行内代码 `ScrollOffset` 的换行。\n\n\
                 在下方输入两段文字，切换会话后再回来查看。",
            ),
        ];
        let history = (1..=5000).map(|i| {
            let paragraph = "Variable height text for the scrolling check. ".repeat(i % 5 + 1);
            (
                format!("Inspect sample {i}"),
                format!("**Record pair {i}**\n\n{paragraph}"),
            )
        });
        [
            Self::new("reading", "Reading position", "codex", reading),
            Self::new("language", "多语言排版", "claude", language),
            Self::new("history", "Long history", "codex", history),
        ]
    }

    fn new<T: Into<String>>(
        id: &str,
        title: &str,
        provider: &str,
        turns: impl IntoIterator<Item = (T, T)>,
    ) -> Self {
        let mut state = State::new(false, Some("preview".into()));
        state.screen = Screen::Chat;
        let messages = turns
            .into_iter()
            .enumerate()
            .flat_map(|(i, (prompt, reply))| {
                [("user", prompt), ("assistant", reply)].map(|(role, text)| AgentMessage {
                    id: format!("{id}-{i}-{role}"),
                    role: role.into(),
                    kind: "text".into(),
                    text: text.into(),
                    ..Default::default()
                })
            })
            .collect();
        state.chat = Some(Chat {
            device: "preview".into(),
            session: AgentSession {
                id: id.into(),
                title: title.into(),
                provider: provider.into(),
                mode: "cli".into(),
                state: "idle".into(),
                read_only: true,
                ..Default::default()
            },
            messages,
            ..Default::default()
        });
        Self(Box::new(state))
    }

    pub fn view(&self) -> ChatView {
        crate::render::view_model(&self.0)
            .chat
            .expect("preview has a conversation")
    }

    pub fn page(&mut self, page: Page) -> ChatView {
        let chat = self.0.chat.as_mut().expect("preview has a conversation");
        match page {
            Page::First | Page::Earlier => {
                chat.reveal_history(matches!(page, Page::First));
            }
            Page::Newer | Page::Latest => chat.advance_history(matches!(page, Page::Latest)),
        }
        self.view()
    }
}
