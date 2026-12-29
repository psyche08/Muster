//! Catalog and transcript snapshots owned by a verified desktop application.
use crate::{
    AgentService, Event,
    model::{Message, Provider, SessionMeta, SessionState},
    viewer::{Discovered, Polled, Viewer},
};
use std::{
    collections::HashMap,
    io,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) type Reader = Arc<dyn Fn(&str) -> io::Result<Vec<Message>> + Send + Sync>;

pub(crate) fn is(row: &Discovered) -> bool {
    row.entrypoint.as_deref() == Some("app-rpc")
}

pub(crate) fn row(
    provider: Provider,
    id: String,
    launch: &str,
    meta: SessionMeta,
    ms: u64,
) -> Discovered {
    use sha2::{Digest, Sha256};
    // Opaque source key. Never interpret an app-supplied identifier as a path.
    let key = hex::encode(Sha256::digest(launch.as_bytes()));
    Discovered {
        id,
        provider,
        path: format!("app-rpc/{}/{key}", provider.as_str()).into(),
        modified: UNIX_EPOCH
            .checked_add(Duration::from_millis(ms))
            .unwrap_or(UNIX_EPOCH),
        size: 0,
        archived: meta.archived,
        hidden: false,
        parent_id: None,
        relation: "",
        meta,
        custom_title: false,
        entrypoint: Some("app-rpc".into()),
        launch: "",
        muster_archivable: false,
    }
}

impl AgentService {
    pub(crate) fn publish_app(
        &self,
        provider: Provider,
        rows: Vec<Discovered>,
        reader: Reader,
        workspace: Option<crate::sections::Catalog>,
    ) {
        let mut next = HashMap::new();
        for mut row in rows {
            if row.provider != provider || !is(&row) {
                continue;
            }
            if row.muster_archivable && self.archive.hides(&row.id, row.modified_unix()) {
                row.archived = true;
                row.meta.archived = true;
            }
            if next.insert(row.id.clone(), row).is_some() {
                next.clear();
                break;
            }
        }
        let mut inner = self.inner.lock().unwrap();
        let removed: Vec<_> = inner
            .rpc
            .keys()
            .filter(|id| {
                inner.catalog.get(*id).is_some_and(|old| {
                    old.provider == provider && next.get(*id).is_none_or(|new| old.path != new.path)
                })
            })
            .cloned()
            .collect();
        for id in &removed {
            inner.catalog.remove(id);
            inner.rpc.remove(id);
            inner.open.remove(id);
            inner.queued.remove(id);
            inner.controllers.remove(id);
            inner.interactions.retain(|_, owner| owner != id);
            inner.runtime.remove(id);
        }
        let mut changed = !removed.is_empty();
        if provider == crate::deepseek::PROVIDER
            && (workspace.is_some()
                || inner
                    .sections
                    .sections
                    .iter()
                    .any(|s| s.provider == "deepseek")
                || inner.sections.members.keys().any(|(p, _)| p == "deepseek")
                || inner.sections.pinned.iter().any(|(p, _)| p == "deepseek"))
        {
            let mut next_sections = inner.sections.clone();
            next_sections.replace_workspace(&workspace.unwrap_or_default());
            changed |= next_sections != inner.sections;
            inner.sections = next_sections;
        }
        for (id, mut row) in next {
            if let Some(old) = inner.catalog.get(&id) {
                if !is(old) || old.provider != provider {
                    continue;
                }
                if row.meta.title.starts_with("session ") {
                    row.meta.title = old.meta.title.clone();
                }
                changed |= old.meta.title != row.meta.title
                    || old.modified != row.modified
                    || old.meta.state != row.meta.state
                    || old.archived != row.archived
                    || old.meta.cwd != row.meta.cwd
                    || old.parent_id != row.parent_id
                    || old.hidden != row.hidden;
            } else {
                changed = true;
            }
            inner.rpc.insert(id.clone(), reader.clone());
            inner.catalog.insert(id, row);
        }
        drop(inner);
        for session in removed {
            let _ = self.events.send(Event::Reset { session });
        }
        if changed {
            let _ = self.events.send(Event::ListChanged);
        }
    }
}

struct Remote {
    row: Discovered,
    read: Reader,
    previous: Vec<[u8; 32]>,
}
pub(crate) fn viewer(row: Discovered, read: Reader) -> Box<dyn Viewer> {
    Box::new(Remote {
        row,
        read,
        previous: vec![],
    })
}
impl Viewer for Remote {
    fn provider(&self) -> Provider {
        self.row.provider
    }
    fn meta(&self) -> &SessionMeta {
        &self.row.meta
    }
    fn state(&self) -> SessionState {
        self.row.meta.state
    }
    fn path(&self) -> &Path {
        &self.row.path
    }
    fn stamp(&self) -> io::Result<(SystemTime, u64)> {
        Ok((SystemTime::now(), 0))
    }
    fn changed_stamp(&self, prior: (SystemTime, u64)) -> io::Result<Option<(SystemTime, u64)>> {
        if prior.0.elapsed().is_ok_and(|d| d < Duration::from_secs(2)) {
            Ok(None)
        } else {
            self.stamp().map(Some)
        }
    }
    fn poll(&mut self) -> io::Result<Polled> {
        let messages = (self.read)(&self.row.id)?;
        // Compare stable content, including in-place edits, without keeping
        // a second transcript (and all of its media) in memory.
        use muster_proto::Message as _;
        use sha2::{Digest, Sha256};
        let digests: Vec<[u8; 32]> = messages
            .iter()
            .map(|m| Sha256::digest(m.to_proto().encode_to_vec()).into())
            .collect();
        let reset = !digests.starts_with(&self.previous);
        let from = if reset { 0 } else { self.previous.len() };
        let result = Polled {
            messages: messages.into_iter().skip(from).collect(),
            reset,
            ..Default::default()
        };
        self.previous = digests;
        Ok(result)
    }
}
