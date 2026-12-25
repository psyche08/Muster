//! The `ChatBlock` kinds a conversation's timeline carries (ADR 0009).
//!
//! Every shell draws each listed kind on purpose: Apple in
//! `ConversationBlock` and `WorkingGroup`, and Android
//! (`BlockPresentationTest`), HarmonyOS (`tests/block-presentation.test.cjs`)
//! and Windows (`TranscriptStepsTests`) mirror these lists in their tests.
//! The test projects a synthetic corpus that spans every record kind, role,
//! phase, tool name, session state and work state the projection branches
//! on, so a projection that starts emitting another kind fails here until the
//! kind is listed and the shells draw it. A new branch on another input adds
//! that input to the corpus.

use std::collections::BTreeSet;

use muster_proto::{
    app::ChatBlock,
    outline,
    v1::{AgentMessage, AgentSession, AgentWorkSpan},
};

use crate::state::{AdmittedSend, Chat, Work};

/// Every kind of a top-level timeline block.
const CHAT_BLOCK_KINDS: &[&str] = &[
    "message",
    "working",
    "activity",
    "reasoning",
    "diff",
    "notice",
    "summary",
    "compact_context",
    "provider_card",
    "admitted_send",
];

/// Every kind of a `working` block's children. No other block has children.
const WORKING_CHILD_KINDS: &[&str] = &["message", "reasoning", "activity", "notice"];

const RECORD_KINDS: &[&str] = &[
    "text",
    "tool_call",
    "tool_result",
    "turn_status",
    "turn_summary",
    "provider_card",
    "compact_context",
    outline::KIND,
    "question",
    "image",
];
const ROLES: &[&str] = &["user", "assistant", "system", "tool"];
const PHASES: &[&str] = &["", "reasoning", "summary", "final_answer", "commentary"];
const TOOLS: &[&str] = &["", "diff", "shell", muster_agent::claude_cards::PLAN];
const PATCH: &str = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n";

fn record(id: &str, role: &str, kind: &str) -> AgentMessage {
    AgentMessage {
        id: id.into(),
        role: role.into(),
        kind: kind.into(),
        text: PATCH.into(),
        ..Default::default()
    }
}

/// One candidate record per combination, plus the legacy compaction preamble.
fn candidates() -> Vec<AgentMessage> {
    let mut out = Vec::new();
    for kind in RECORD_KINDS {
        for role in ROLES {
            for phase in PHASES {
                for tool in TOOLS {
                    out.push(AgentMessage {
                        phase: (*phase).into(),
                        tool_name: (*tool).into(),
                        tool_call_id: "call".into(),
                        work: (*kind == outline::KIND).then(|| AgentWorkSpan {
                            first_id: "loaded-first".into(),
                            last_id: "loaded-last".into(),
                            count: 4,
                            ..Default::default()
                        }),
                        ..record("candidate", role, kind)
                    });
                }
            }
        }
    }
    out.push(AgentMessage {
        text: "This session is being continued from a previous conversation that ran out of context.\nSummary".into(), // i18n: synthetic corpus
        ..record("candidate", "user", "text")
    });
    out
}

/// What a collapsed turn's work record holds, in each state the client keeps.
fn work_states() -> Vec<Option<Work>> {
    let mut reasoning = record("loaded-first", "assistant", "text");
    reasoning.phase = "reasoning".into();
    vec![
        None,
        Some(Work::Loading),
        Some(Work::Failed("offline".into())),
        Some(Work::Loaded {
            records: vec![
                reasoning,
                record("loaded-call", "assistant", "tool_call"),
                record("loaded-interim", "assistant", "text"),
                record("loaded-last", "tool", "tool_result"),
            ],
            omitted: 1,
        }),
    ]
}

/// Each way a send this client made can stand.
fn admitted() -> Vec<AdmittedSend> {
    let send = |op: &str| AdmittedSend {
        user_confirmed: false,
        op_id: op.into(),
        text: "Synthetic prompt".into(), // i18n: synthetic corpus
        prior_messages: 0,
        turn_anchor: None,
        prior_queued: 0,
        sending: false,
        queued: false,
        unknown: false,
        error: String::new(),
    };
    vec![
        AdmittedSend {
            unknown: true,
            ..send("unknown")
        },
        AdmittedSend {
            user_confirmed: true,
            ..send("confirmed")
        },
        AdmittedSend {
            error: "Synthetic refusal".into(), // i18n: synthetic corpus
            ..send("refused")
        },
        AdmittedSend {
            sending: true,
            ..send("sending")
        },
        AdmittedSend {
            queued: true,
            ..send("queued")
        },
        send("submitted"),
    ]
}

#[test]
fn every_emitted_block_kind_is_listed_for_the_shells() {
    let mut top = BTreeSet::new();
    let mut children = BTreeSet::new();
    let mut collect = |blocks: &[ChatBlock]| {
        for block in blocks {
            top.insert(block.kind.clone());
            assert!(
                block.children.is_empty() || block.kind == "working",
                "{} has children",
                block.kind
            );
            for child in &block.children {
                assert!(child.children.is_empty(), "nested {}", child.kind);
                children.insert(child.kind.clone());
            }
        }
    };
    let sends = admitted();
    for candidate in candidates() {
        let turns = [
            vec![
                record("prompt", "user", "text"),
                candidate.clone(),
                record("answer", "assistant", "text"),
                record("usage", "system", "turn_summary"),
            ],
            vec![record("prompt", "user", "text"), candidate.clone()],
        ];
        for messages in turns {
            for mode in ["cli", ""] {
                for (state, descendants) in [
                    ("idle", ""),
                    ("running", ""),
                    ("waiting_approval", ""),
                    ("idle", "running"),
                    ("idle", "waiting_approval"),
                ] {
                    let works = if candidate.kind == outline::KIND {
                        work_states()
                    } else {
                        vec![None]
                    };
                    for work in works {
                        let chat = Chat {
                            session: AgentSession {
                                id: "synthetic".into(),
                                mode: mode.into(),
                                state: state.into(),
                                descendant_activity: descendants.into(),
                                ..Default::default()
                            },
                            messages: messages.clone(),
                            work: work
                                .into_iter()
                                .map(|w| (candidate.id.clone(), w))
                                .collect(),
                            ..Default::default()
                        };
                        collect(&super::session_timeline(&chat, &sends, Default::default()));
                    }
                }
            }
        }
    }
    let listed = |kinds: &[&str]| kinds.iter().map(|k| k.to_string()).collect::<BTreeSet<_>>();
    assert_eq!(
        top,
        listed(CHAT_BLOCK_KINDS),
        "update CHAT_BLOCK_KINDS and every shell's dispatch and tests"
    );
    assert_eq!(
        children,
        listed(WORKING_CHILD_KINDS),
        "update WORKING_CHILD_KINDS and every shell's working group and tests"
    );
}
