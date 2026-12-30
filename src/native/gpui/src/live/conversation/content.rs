//! Transcript navigation never opens a URL in the shell. AppCore resolves
//! original file links against the owning workspace. Translations are inert.
use super::*;
use gpui_kit::component::label::Label;
use muster_proto::v1::{AgentMessage, TurnUsage};

#[derive(Clone, PartialEq)]
pub(super) struct Scope(String, String);

impl Scope {
    pub(super) fn of(vm: &app::ViewModel) -> Option<Self> {
        let chat = vm.chat.as_ref()?;
        Some(Self(
            chat.device_id.clone(),
            chat.session.as_ref()?.id.clone(),
        ))
    }
}

fn markdown(
    id: String,
    text: String,
    scope: Option<Scope>,
    cx: &Context<Desktop>,
) -> impl IntoElement {
    let source = scope.is_some();
    let weak = cx.weak_entity();
    TextView::markdown(id, text)
        .selectable(true)
        .scrollable(false)
        .link(move |link, _| source.then(|| link.clone()))
        .on_link_click(move |url, _, _, cx| {
            let Some(scope) = &scope else { return };
            let _ = weak.update(cx, |d, cx| d.workspace_link(scope, url.as_ref(), cx));
        })
        .image_source(|_| ImageSource::Custom(std::sync::Arc::new(|_, _| None)))
}

fn usage_line(usage: &TurnUsage) -> String {
    let mut fields = vec![];
    if !usage.model.is_empty() {
        fields.push(usage.model.clone())
    }
    if usage.tokens_known {
        fields.push(format!(
            "{} {}  ·  {} {} tokens",
            t("In", "输入"),
            usage.input_tokens,
            t("Out", "输出"),
            usage.output_tokens
        ))
    }
    if usage.cache_hit_known {
        fields.push(format!(
            "{} {:.1}%",
            t("Cache hit", "缓存命中"),
            usage.cache_hit_percent
        ));
    }
    if usage.cost_known {
        let prefix = if usage.cost_source == "estimated" {
            "≈ "
        } else {
            ""
        };
        fields.push(format!("{prefix}${:.4}", usage.cost_usd))
    }
    fields.join("  ·  ")
}

fn summary_name(block: &app::ChatBlock) -> String {
    let Some(u) = block.message.as_ref().and_then(|m| m.usage.as_ref()) else {
        return String::new();
    };
    let mut fields = vec![];
    if !block.changes_only {
        let usage = usage_line(u);
        if !usage.is_empty() {
            fields.push(usage)
        }
    }
    if !u.changes.is_empty() {
        fields.push(format!("{} {}", t("Changes", "变更"), u.changes.len()));
    }
    fields.join("  ·  ")
}

pub(super) fn heading(block: &app::ChatBlock) -> String {
    if !block.title.is_empty() {
        return block.title.clone();
    }
    if block.kind == "message" {
        return if block.message.as_ref().is_some_and(|m| m.role == "user") {
            labels().you
        } else {
            t("Assistant reply", "助手回复")
        }
        .into();
    }
    if block.kind == "summary" {
        let label = summary_name(block);
        if !label.is_empty() {
            return label;
        }
        return t("Turn summary", "本轮摘要").into();
    }
    t("Details", "详细信息").into()
}

impl Desktop {
    fn workspace_link(&mut self, scope: &Scope, url: &str, cx: &mut Context<Self>) {
        if self.vm.screen() == Screen::Chat
            && self.inspection.conversation()
            && self.vm.chat.as_ref().is_some_and(|c| c.can_browse_files)
            && Scope::of(&self.vm).as_ref() == Some(scope)
        {
            self.dispatch(It::OpenFileLink(app::OpenFileLink { url: url.into() }), cx);
        }
    }

    pub(super) fn message_parts(
        &self,
        block: &app::ChatBlock,
        m: &AgentMessage,
        cx: &Context<Self>,
    ) -> Div {
        let mut content = col().w_full().gap_2();
        if block.kind == "summary"
            && let Some(u) = &m.usage
        {
            if !block.changes_only && !block.title.is_empty() {
                content = content.child(subtle(usage_line(u)));
            }
            for (i, change) in u.changes.iter().enumerate() {
                let path = if change.previous_path.is_empty() {
                    change.path.clone()
                } else {
                    format!("{} → {}", change.previous_path, change.path)
                };
                content = content.child(
                    row()
                        .px_2()
                        .py_1()
                        .bg(rgb(0xf5f8f7))
                        .rounded_md()
                        .child(div().min_w_0().flex_1().truncate().child(path))
                        .when(change.counts_known, |r| {
                            r.child(subtle(format!(
                                "+{}  −{}",
                                change.additions, change.deletions
                            )))
                        })
                        .child(action(
                            format!("open-change-{}-{i}", block.id),
                            t("View changes", "查看变更"),
                            It::OpenChange(app::OpenChange {
                                summary_id: m.id.clone(),
                                path: change.path.clone(),
                            }),
                            cx,
                        )),
                );
            }
            if u.changes_incomplete {
                content = content.child(subtle(t(
                    "Some changes are unavailable.",
                    "部分变更未能获取。",
                )))
            }
        }
        if self.raw_messages {
            if !m.text.is_empty() {
                content = content.child(
                    Label::new(m.text.clone())
                        .id(format!("raw-{}", block.id))
                        .selectable(true),
                )
            }
            if let Some(p) = block
                .parts
                .first()
                .filter(|p| !p.raw_translation.is_empty())
            {
                content = content.child(
                    Label::new(p.raw_translation.clone())
                        .id(format!("raw-translation-{}", block.id))
                        .selectable(true),
                );
            }
            return content;
        }
        let scope = self
            .vm
            .chat
            .as_ref()
            .filter(|c| c.can_browse_files)
            .and_then(|_| Scope::of(&self.vm));
        if block.parts.is_empty() {
            if !m.text.is_empty() {
                content = content.child(markdown(block.id.clone(), m.text.clone(), scope, cx))
            }
            return content;
        }
        for (i, part) in block.parts.iter().enumerate() {
            let key = format!("{}-{i}", block.id);
            if !part.translation_only || part.chinese.is_empty() {
                content = if part.kind == "markdown" {
                    content.child(markdown(
                        format!("original-{key}"),
                        part.text.clone(),
                        scope.clone(),
                        cx,
                    ))
                } else if part.kind == "code" {
                    content.child(self.code_part(part, key.clone(), cx))
                } else {
                    content.child(
                        div()
                            .font_family("monospace")
                            .bg(rgb(0xf2f5f5))
                            .p_2()
                            .child(
                                Label::new(part.text.clone())
                                    .id(format!("literal-{key}"))
                                    .selectable(true),
                            ),
                    )
                };
            }
            if part.comparison.is_empty() {
                if !part.chinese.is_empty() {
                    content = content.child(markdown(
                        format!("translation-{key}"),
                        part.chinese.clone(),
                        None,
                        cx,
                    ));
                }
            } else {
                let mut table = col().border_1().border_color(rgb(LINE)).rounded_md();
                for (r, entry) in part.comparison.iter().enumerate() {
                    let mut line = div().flex().w_full().when(r == 0, |d| {
                        d.bg(rgb(0xeaf2f1)).font_weight(FontWeight::SEMIBOLD)
                    });
                    for (c, cell) in entry.cells.iter().enumerate() {
                        line = line.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .border_r_1()
                                .border_b_1()
                                .border_color(rgb(LINE))
                                .p_2()
                                .child(markdown(
                                    format!("cell-{key}-{r}-{c}"),
                                    cell.clone(),
                                    None,
                                    cx,
                                )),
                        );
                    }
                    table = table.child(line);
                }
                content = content.child(table);
            }
        }
        content
    }
}

#[cfg(test)]
mod tests {
    use super::{TurnUsage, usage_line};
    #[test]
    fn footer_uses_only_measured_fields_and_distinguishes_estimates() {
        let mut u = TurnUsage {
            input_tokens: 7,
            output_tokens: 19,
            cost_usd: 0.1234,
            cost_source: "estimated".into(),
            ..Default::default()
        };
        assert!(usage_line(&u).is_empty());
        u.cost_known = true;
        assert_eq!(usage_line(&u), "≈ $0.1234");
        u.cost_source = "recorded".into();
        u.tokens_known = true;
        let shown = usage_line(&u);
        assert!(shown.contains("19 tokens") && shown.ends_with("$0.1234") && !shown.contains('≈'));
    }
}
