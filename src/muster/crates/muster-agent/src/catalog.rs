//! Native group identity, Claude family boundaries and bounded catalog pages.
//! Labels aggregate presentation only; mutations retain device/provider/UUID.
use crate::Error;
use muster_proto::v1::{AgentCatalogGroup, AgentSection, AgentSession, AgentSessionPage};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const PAGE_SIZE: usize = 10;
pub const CODEX_PINNED_SECTION: &str = "01984de2-8f74-7c91-a3b2-5c5e937cf318";

pub(crate) fn merge_bound_transcripts(
    rows: &mut Vec<AgentSession>,
    bindings: &HashMap<String, String>,
) -> HashMap<String, String> {
    let sdk: HashSet<_> = rows
        .iter()
        .filter(|s| s.provider == "claude" && s.launch == "sdk")
        .map(|s| (&s.device_id, &s.id))
        .collect();
    let mut aliases = HashMap::new();
    let mut hidden = HashSet::new();
    for row in rows
        .iter()
        .filter(|s| s.provider == "claude-cli" && !s.read_only)
    {
        if let Some(id) = bindings.get(&row.id)
            && sdk.contains(&(&row.device_id, id))
        {
            aliases.insert(row.id.clone(), id.clone());
            hidden.insert((row.device_id.clone(), id.clone()));
        }
    }
    rows.retain(|s| {
        !(s.provider == "claude"
            && s.launch == "sdk"
            && hidden.contains(&(s.device_id.clone(), s.id.clone())))
    });
    aliases
}

pub fn session_key(s: &AgentSession) -> String {
    serde_json::to_string(&(&s.device_id, &s.provider, &s.id)).unwrap()
}

pub fn group(s: &AgentSession, sections: &[AgentSection]) -> AgentCatalogGroup {
    let native = sections
        .iter()
        .find(|g| g.device_id == s.device_id && g.provider == s.provider && g.id == s.section_id);
    let kind = native.map(|g| g.kind.as_str()).unwrap_or("");
    let legacy_claude = s.provider == "claude" && kind.is_empty();
    let pinned = s.pinned || kind == "pin" || (legacy_claude && s.section_id.ends_with(":pinned"));
    let (kind, title) = if pinned {
        ("pin", "Pin")
    } else {
        ("recent", "Recent")
    };
    AgentCatalogGroup {
        key: kind.into(),
        kind: kind.into(),
        title: title.into(),
        device_id: s.device_id.clone(),
        ..Default::default()
    }
}

/// Older peers still send native Section/Project groups. Aggregate their display
/// while retaining their original keys/cursors for source paging requests.
pub fn display_key(group: &AgentCatalogGroup) -> String {
    if group.kind == "pin" {
        "catalog:pin"
    } else {
        "catalog:recent"
    }
    .into()
}

/// Side chats live under their parent's sub-sessions, never in the catalog,
/// its continuation pages or search (ADR 0383): neither Muster's journal
/// children nor provider threads a parent attached as a side chat.
pub fn listed(s: &AgentSession) -> bool {
    !s.archived && s.relationship != "sidechat" && !crate::side_chat::is_child(&s.id)
}

pub fn family_link(s: &AgentSession) -> bool {
    s.provider == "claude" && matches!(s.relationship.as_str(), "subsession" | "fork")
}

/// Orphans are independent roots; cycles never hide conversations. Cross-device
/// or cross-provider parent IDs cannot join a family.
pub fn family_roots(sessions: &[AgentSession]) -> HashMap<String, String> {
    let all: HashMap<_, _> = sessions.iter().map(|s| (session_key(s), s)).collect();
    sessions
        .iter()
        .map(|s| {
            let own = session_key(s);
            let mut at = s;
            let mut seen = HashSet::from([own.clone()]);
            let root = loop {
                if !family_link(at) {
                    break session_key(at);
                }
                let parent =
                    serde_json::to_string(&(&at.device_id, &at.provider, &at.parent_session_id))
                        .unwrap();
                let Some(next) = all.get(&parent) else {
                    break session_key(at);
                };
                if !seen.insert(parent) || seen.len() > 32 {
                    break own.clone();
                }
                at = next;
            };
            (own, root)
        })
        .collect()
}

type Cursor = (String, u64, String, String);
fn boundary(s: &AgentSession) -> (std::cmp::Reverse<u64>, &str, &str) {
    (std::cmp::Reverse(s.updated_unix), &s.provider, &s.id)
}
fn cursor(key: &str, s: &AgentSession) -> String {
    serde_json::to_string(&(key, s.updated_unix, &s.provider, &s.id)).unwrap()
}

/// The caller must filter sessions and sections using current read grants.
/// Initial/stream pages return ten roots per group plus explicitly visible
/// families. A continuation returns only the next ten roots and their children.
pub fn page(
    sessions: Vec<AgentSession>,
    sections: Vec<AgentSection>,
    requested: &str,
    after: &str,
    visible: &[String],
) -> Result<AgentSessionPage, Error> {
    page_impl(sessions, sections, requested, after, visible, false)
}

pub fn provider_page(
    sessions: Vec<AgentSession>,
    sections: Vec<AgentSection>,
    requested: &str,
    after: &str,
    visible: &[String],
) -> Result<AgentSessionPage, Error> {
    page_impl(sessions, sections, requested, after, visible, true)
}
fn page_impl(
    sessions: Vec<AgentSession>,
    sections: Vec<AgentSection>,
    requested: &str,
    after: &str,
    visible: &[String],
    per_provider: bool,
) -> Result<AgentSessionPage, Error> {
    if after.len() > 2048 || visible.len() > 2000 {
        return Err(Error::Invalid(crate::display!(
            agent_errors::CATALOG_REQUEST_TOO_LARGE
        )));
    }
    let boundary_cursor: Option<Cursor> = if after.is_empty() {
        None
    } else {
        let parsed: Cursor = serde_json::from_str(after)
            .map_err(|_| Error::Invalid(crate::display!(agent_errors::INVALID_CATALOG_CURSOR)))?;
        if parsed.0 != requested {
            return Err(Error::Invalid(crate::display!(
                agent_errors::CATALOG_CURSOR_BELONGS_ANOTHER_GROUP
            )));
        }
        Some(parsed)
    };
    let sessions: Vec<_> = sessions.into_iter().filter(listed).collect();
    let roots = family_roots(&sessions);
    let mut families: HashMap<String, Vec<&AgentSession>> = HashMap::new();
    for s in &sessions {
        families
            .entry(roots[&session_key(s)].clone())
            .or_default()
            .push(s);
    }
    let mut groups: BTreeMap<String, (AgentCatalogGroup, Vec<&AgentSession>)> = BTreeMap::new();
    for (key, title) in [("pin", "Pin"), ("recent", "Recent")]
        .into_iter()
        .filter(|_| !per_provider)
    {
        groups.insert(
            key.into(),
            (
                AgentCatalogGroup {
                    key: key.into(),
                    kind: key.into(),
                    title: title.into(),
                    ..Default::default()
                },
                vec![],
            ),
        );
    }
    for s in &sessions {
        if roots[&session_key(s)] != session_key(s) {
            continue;
        }
        let g = if per_provider {
            AgentCatalogGroup {
                key: format!("provider:{}", s.provider),
                kind: "provider".into(),
                provider: s.provider.clone(),
                title: s.provider.clone(),
                ..Default::default()
            }
        } else {
            group(s, &sections)
        };
        groups.entry(g.key.clone()).or_insert((g, vec![])).1.push(s);
    }
    if !requested.is_empty() && !groups.contains_key(requested) {
        return Err(Error::NotFound(crate::display!(
            agent_errors::NATIVE_GROUP_NO_LONGER_AVAILABLE
        )));
    }
    let visible: HashSet<_> = visible.iter().map(String::as_str).collect();
    let mut out = AgentSessionPage {
        sections: sections.clone(),
        ..Default::default()
    };
    for (key, (mut group, mut rows)) in groups {
        if !requested.is_empty() && key != requested {
            continue;
        }
        rows.sort_by_key(|s| boundary(s));
        group.count = rows.len() as u32;
        if per_provider {
            group.pinned_count = rows
                .iter()
                .filter(|s| crate::catalog::group(s, &sections).kind == "pin")
                .count() as u32;
        }
        let eligible: Vec<_> = rows
            .iter()
            .copied()
            .filter(|s| {
                boundary_cursor.as_ref().is_none_or(|(_, ts, p, id)| {
                    boundary(s) > (std::cmp::Reverse(*ts), p.as_str(), id.as_str())
                })
            })
            .collect();
        let mut selected: HashSet<_> = eligible
            .iter()
            .take(PAGE_SIZE)
            .map(|s| session_key(s))
            .collect();
        if requested.is_empty() {
            for s in &rows {
                if families[&session_key(s)]
                    .iter()
                    .any(|s| visible.contains(s.id.as_str()))
                {
                    selected.insert(session_key(s));
                }
            }
        }
        let contiguous = eligible
            .iter()
            .take_while(|s| selected.contains(&session_key(s)))
            .count();
        if contiguous < eligible.len() && contiguous > 0 {
            group.next_cursor = cursor(&key, eligible[contiguous - 1]);
        }
        // Return a bounded set of live families beyond the contiguous page
        // to a newly connected viewer. They never move its cursor (ADR 0475).
        if per_provider && requested.is_empty() {
            for state in ["waiting_approval", "running"] {
                let extra: Vec<_> = rows
                    .iter()
                    .filter(|s| {
                        let key = session_key(s);
                        !selected.contains(&key) && families[&key].iter().any(|r| r.state == state)
                    })
                    .take(PAGE_SIZE)
                    .map(|s| session_key(s))
                    .collect();
                selected.extend(extra);
            }
        }
        for s in rows
            .into_iter()
            .filter(|s| selected.contains(&session_key(s)))
        {
            out.sessions
                .extend(families[&session_key(s)].iter().map(|s| (*s).clone()));
        }
        out.groups.push(group);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_pending_and_running_rows_do_not_consume_a_provider_page() {
        let sessions: Vec<_> = (0..30)
            .map(|n| AgentSession {
                provider: "codex-cli".into(),
                id: format!("id{n}"),
                updated_unix: 100 - n,
                state: match n {
                    10 => "running",
                    25 => "waiting_approval",
                    _ => "idle",
                }
                .into(),
                ..Default::default()
            })
            .collect();
        let first = provider_page(sessions.clone(), vec![], "", "", &[]).unwrap();
        assert_eq!(first.sessions.len(), PAGE_SIZE + 2);
        assert!(first.sessions.iter().any(|r| r.id == "id25"));
        let group = &first.groups[0];
        let next = provider_page(sessions, vec![], &group.key, &group.next_cursor, &[]).unwrap();
        assert_eq!(next.sessions.len(), PAGE_SIZE);
        assert_eq!(next.sessions[0].id, "id10");
    }

    #[test]
    fn only_visible_bound_sdk_rows_merge_before_paging() {
        let row = |host: &str, provider: &str, id: &str, launch: &str| AgentSession {
            id: id.into(),
            device_id: host.into(),
            provider: provider.into(),
            launch: launch.into(),
            title: "Shared title".into(),
            cwd: "/project".into(),
            ..Default::default()
        };
        let sdk = row("one", "claude", "bound", "sdk");
        let cli = row("one", "claude-cli", "owner", "muster");
        let independent = row("one", "claude", "other", "sdk");
        let peer = row("two", "claude", "bound", "sdk");
        let bindings = HashMap::from([("owner".into(), "bound".into())]);
        let mut rows = vec![sdk.clone(), cli.clone(), independent.clone(), peer.clone()];
        assert_eq!(merge_bound_transcripts(&mut rows, &bindings), bindings);
        assert_eq!(rows, [cli.clone(), independent, peer]);
        let mut readonly = cli;
        readonly.read_only = true;
        let mut restricted = vec![sdk.clone(), readonly];
        assert!(merge_bound_transcripts(&mut restricted, &bindings).is_empty());
        assert_eq!(restricted[0], sdk);
    }

    #[test]
    fn provider_pages_share_pin_budget_and_continue_without_duplicates() {
        let all: Vec<_> = ["claude", "codex"]
            .into_iter()
            .flat_map(|provider| {
                (0..23).map(move |i| AgentSession {
                    id: format!("{provider}-{i:02}"),
                    provider: provider.into(),
                    updated_unix: 100 - i,
                    pinned: i % 2 == 0,
                    ..Default::default()
                })
            })
            .collect();
        let first = provider_page(all.clone(), vec![], "", "", &[]).unwrap();
        assert_eq!(first.sessions.len(), 20);
        assert_eq!(first.groups.len(), 2);
        for g in &first.groups {
            assert_eq!(g.count, 23);
            assert_eq!(g.pinned_count, 12);
            assert_eq!(
                first
                    .sessions
                    .iter()
                    .filter(|s| s.provider == g.provider)
                    .count(),
                10
            );
            let second = provider_page(all.clone(), vec![], &g.key, &g.next_cursor, &[]).unwrap();
            assert_eq!(second.sessions.len(), 10);
            assert!(
                second
                    .sessions
                    .iter()
                    .all(|s| !first.sessions.iter().any(|f| f.id == s.id))
            );
            let third = provider_page(
                all.clone(),
                vec![],
                &g.key,
                &second.groups[0].next_cursor,
                &[],
            )
            .unwrap();
            assert_eq!(third.sessions.len(), 3);
            assert!(third.groups[0].next_cursor.is_empty());
            let visible: Vec<_> = first
                .sessions
                .iter()
                .chain(&second.sessions)
                .map(|s| s.id.clone())
                .collect();
            let refreshed = provider_page(all.clone(), vec![], "", "", &visible).unwrap();
            assert_eq!(
                refreshed
                    .sessions
                    .iter()
                    .filter(|s| s.provider == g.provider)
                    .count(),
                20
            );
        }
        assert!(
            provider_page(
                all,
                vec![],
                "provider:codex",
                &first.groups[0].next_cursor,
                &[]
            )
            .is_err()
        );
    }
    fn fixtures() -> Vec<AgentSession> {
        let mut all = Vec::new();
        for i in 0..23 {
            let id = format!("root-{i:02}");
            all.push(AgentSession {
                id: id.clone(),
                provider: "claude".into(),
                updated_unix: 100 - i,
                ..Default::default()
            });
            for j in 0..4 {
                all.push(AgentSession {
                    id: format!("child-{i}-{j}"),
                    provider: "claude".into(),
                    parent_session_id: id.clone(),
                    relationship: "subsession".into(),
                    updated_unix: 200,
                    ..Default::default()
                });
            }
        }
        all
    }
    #[test]
    fn pages_count_roots_and_include_descendants_without_using_page_slots() {
        let first = page(fixtures(), vec![], "", "", &[]).unwrap();
        let group = first.groups.iter().find(|g| g.key == "recent").unwrap();
        assert_eq!(group.count, 23);
        assert_eq!(first.sessions.len(), 50);
        let second = page(fixtures(), vec![], "recent", &group.next_cursor, &[]).unwrap();
        assert_eq!(second.sessions.len(), 50);
        assert!(
            second
                .sessions
                .iter()
                .all(|s| !first.sessions.iter().any(|old| old.id == s.id))
        );
        let last = page(
            fixtures(),
            vec![],
            "recent",
            &second.groups[0].next_cursor,
            &[],
        )
        .unwrap();
        assert_eq!(last.sessions.len(), 15);
        assert!(last.groups[0].next_cursor.is_empty());
        assert!(page(fixtures(), vec![], "pin", &group.next_cursor, &[]).is_err());
    }
    #[test]
    fn watch_refreshes_loaded_families_but_never_reads_hidden_history() {
        let visible = (0..20).map(|i| format!("root-{i:02}")).collect::<Vec<_>>();
        let p = page(fixtures(), vec![], "", "", &visible).unwrap();
        assert_eq!(p.sessions.len(), 100);
        let next = page(
            fixtures(),
            vec![],
            "recent",
            &p.groups
                .iter()
                .find(|g| g.key == "recent")
                .unwrap()
                .next_cursor,
            &[],
        )
        .unwrap();
        assert_eq!(next.sessions.len(), 15);
    }
    #[test]
    fn native_membership_never_splits_recent_pages_or_hides_pins() {
        let mut sessions = fixtures();
        for (i, s) in sessions.iter_mut().enumerate() {
            s.section_id = if i % 2 == 0 { "project:work" } else { "custom" }.into();
            s.pinned = s.id == "root-00";
        }
        let sections = vec![
            AgentSection {
                id: "custom".into(),
                provider: "claude".into(),
                title: "Work".into(),
                kind: "section".into(),
                ..Default::default()
            },
            AgentSection {
                id: "project:work".into(),
                provider: "claude".into(),
                title: "Work".into(),
                kind: "project".into(),
                ..Default::default()
            },
        ];
        let first = page(sessions.clone(), sections.clone(), "", "", &[]).unwrap();
        assert_eq!(
            first
                .groups
                .iter()
                .map(|g| g.kind.as_str())
                .collect::<Vec<_>>(),
            ["pin", "recent"]
        );
        assert_eq!(first.groups[0].count, 1);
        assert_eq!(first.groups[1].count, 22);
        assert_eq!(first.sessions.len(), 55); // 11 roots plus all four children each.
        let second = page(
            sessions.clone(),
            sections.clone(),
            "recent",
            &first.groups[1].next_cursor,
            &[],
        )
        .unwrap();
        assert_eq!(second.sessions.len(), 50);
        assert!(
            second
                .sessions
                .iter()
                .all(|s| !first.sessions.iter().any(|old| old.id == s.id))
        );
        let last = page(
            sessions,
            sections,
            "recent",
            &second.groups[0].next_cursor,
            &[],
        )
        .unwrap();
        assert_eq!(last.sessions.len(), 10);
        assert!(last.groups[0].next_cursor.is_empty());
    }

    #[test]
    fn side_chats_stay_out_of_every_page_and_count() {
        const PARENT: &str = "11111111-1111-4111-8111-111111111111";
        let row = |id: &str, provider: &str, relationship: &str, parent: &str| AgentSession {
            id: id.into(),
            provider: provider.into(),
            relationship: relationship.into(),
            parent_session_id: parent.into(),
            updated_unix: 50,
            ..Default::default()
        };
        let sessions = vec![
            row(PARENT, "claude", "", ""),
            // Muster's journal child, also when its parent is not listed.
            row(
                &format!("btw:{PARENT}:{:032x}", 1),
                "claude",
                "sidechat",
                PARENT,
            ),
            row(
                &format!("btw:missing:{:032x}", 2),
                "codex",
                "sidechat",
                "missing",
            ),
            // A provider thread its parent attached as a side chat.
            row(
                "22222222-2222-4222-8222-222222222222",
                "codex",
                "sidechat",
                "33333333-3333-4333-8333-333333333333",
            ),
            row(
                "44444444-4444-4444-8444-444444444444",
                "claude",
                "subsession",
                PARENT,
            ),
        ];
        for paginate in [page, provider_page] {
            let out = paginate(sessions.clone(), vec![], "", "", &[]).unwrap();
            let ids: Vec<_> = out.sessions.iter().map(|s| s.id.as_str()).collect();
            assert_eq!(ids, [PARENT, "44444444-4444-4444-8444-444444444444"]);
            assert_eq!(out.groups.iter().map(|g| g.count).sum::<u32>(), 1);
        }
    }

    #[test]
    fn cycles_and_missing_parents_remain_visible() {
        let mut s = fixtures();
        s[0].parent_session_id = s[1].id.clone();
        s[0].relationship = "subsession".into();
        let roots = family_roots(&s);
        assert_eq!(roots[&session_key(&s[0])], session_key(&s[0]));
        let orphan = AgentSession {
            id: "orphan".into(),
            provider: "claude".into(),
            parent_session_id: "missing".into(),
            relationship: "subsession".into(),
            ..Default::default()
        };
        assert_eq!(
            family_roots(std::slice::from_ref(&orphan))[&session_key(&orphan)],
            session_key(&orphan)
        );
    }
}
