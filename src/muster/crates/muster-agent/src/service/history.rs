//! Opening a session's viewer and paging its history.

use crate::*;

impl AgentService {
    /// Opens (parses) a session if needed.
    pub(crate) async fn ensure_open(&self, id: &str) -> Result<(), Error> {
        let opening = {
            let mut locks = self.open_locks.lock().unwrap();
            if locks.len() > 128 {
                locks.retain(|_, lock| lock.strong_count() > 0);
            }
            if let Some(lock) = locks.get(id).and_then(std::sync::Weak::upgrade) {
                lock
            } else {
                let lock = Arc::new(tokio::sync::Mutex::new(()));
                locks.insert(id.into(), Arc::downgrade(&lock));
                lock
            }
        };
        let _opening = opening.lock().await;
        let (discovered, rpc) = {
            let mut inner = self.inner.lock().unwrap();
            let remote = inner.rpc.contains_key(id);
            if remote
                && !inner.watching.contains_key(id)
                && inner
                    .open
                    .get(id)
                    .is_some_and(|o| o.last_used.elapsed() > Duration::from_secs(2))
            {
                inner.open.remove(id);
            }
            if let Some(open) = inner.open.get_mut(id) {
                open.last_used = Instant::now();
                drop(inner);
                if !remote {
                    self.poll_transcripts(vec![id.to_owned()]);
                }
                return Ok(());
            }
            match inner.catalog.get(id) {
                Some(d) => (d.clone(), inner.rpc.get(id).cloned()),
                None => {
                    return Err(Error::NotFound(crate::display!(
                        daemon_errors::SESSION_MISSING,
                        session = id
                    )));
                }
            }
        };
        let source = discovered.clone();
        let uploads = self.config.attachment_root.clone();
        let history_cache = self
            .config
            .history_cache
            .as_ref()
            .map(|root| root.join(discovered.provider.as_str()));
        let parsed = tokio::task::spawn_blocking(move || {
            let session_id = discovered.id.clone();
            let indexed_source =
                (discovered.path.extension().is_some_and(|e| e == "jsonl")).then(|| {
                    (
                        discovered.path.clone(),
                        discovered.id.clone(),
                        history_store::stamp(&discovered.path),
                    )
                });
            // A store of the app's own shape is read by its driver's
            // viewer; a JSONL source by the engine over its grammar and
            // hooks.
            let mut viewer: Box<dyn Viewer> = if let Some(reader) = rpc {
                app_rpc::viewer(discovered, reader)
            } else if codex_history::is(&discovered) {
                Box::new(codex_history::History::new(discovered).with_cache(history_cache.clone()))
            } else if let Some(viewer) = discovered.provider.driver().viewer(&discovered) {
                viewer
            } else if let Some((records, hooks)) = discovered.provider.jsonl() {
                Box::new(jsonl::JsonlViewer::open(&discovered, records, hooks))
            } else {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::NO_HISTORY_READER,
                    provider = discovered.provider.as_str()
                )));
            };
            let stat = viewer.stamp().map_err(|e| Error::Io(e.to_string()))?;
            let mut polled = viewer.poll().map_err(|e| Error::Io(e.to_string()))?;
            attachments::project(uploads.as_deref(), &session_id, &mut polled.messages);
            if let (Some(root), Some((path, id, Some(stamp)))) = (history_cache, indexed_source) {
                let _ = history_store::write(&root, &id, &path, &stamp, &polled.messages);
            }
            Ok::<_, Error>(Open {
                history_index: Default::default(),
                outline: Default::default(),
                meta: viewer.meta().clone(),
                custom_title: viewer.custom_title(),
                notice: viewer.transcript_notice().to_owned(),
                progress: viewer.progress(),
                generation: Arc::new(()),
                viewer: Some(viewer),
                messages: polled.messages,
                last_used: Instant::now(),
                stat,
            })
        })
        .await
        .map_err(|e| Error::Io(e.to_string()))??;
        let mut inner = self.inner.lock().unwrap();
        if !inner
            .catalog
            .get(id)
            .is_some_and(|d| d.path == source.path && d.provider == source.provider)
        {
            return Err(Error::Conflict(crate::display!(
                agent_errors::SESSION_SOURCE_CHANGED_WHILE_OPENING_HISTORY
            )));
        }
        let open = inner.open.entry(id.to_string()).or_insert(parsed);
        // The whole file was read: its newest title outlives the viewer.
        let (title, custom) = (open.meta.title.clone(), open.custom_title);
        if let Some(d) = inner.catalog.get_mut(id) {
            Self::refine_catalog_title(d, title, custom);
        }
        let session = Self::project_locked(&inner, id);
        drop(inner);
        // Initial watch state precedes parsing. Publish parsed availability too.
        if let Some(session) = session {
            let _ = self.events.send(Event::State(Box::new(session)));
        }
        Ok(())
    }

    /// Uses the same session authorization as history. No path from the peer
    /// participates in resolving the selected original.
    pub async fn transcript_image(
        &self,
        id: &str,
        image: &muster_proto::v1::TranscriptImage,
    ) -> Result<muster_proto::v1::FileContent, Error> {
        use muster_proto::attachments::{IMAGE_CHUNK, IMAGE_LIMIT};
        let missing = || Error::NotFound(inline_image::UNAVAILABLE.into());
        let offset = image.offset as usize;
        if image.sha256.len() != 32
            || image.message_id.is_empty()
            || offset >= IMAGE_LIMIT
            || offset % IMAGE_CHUNK != 0
        {
            return Err(missing());
        }
        let (preview, source) = match Domain::of(id) {
            Domain::Cli => (
                self.cli_source()?
                    .image_preview(id, image)
                    .await?
                    .ok_or_else(missing)?,
                None,
            ),
            Domain::App => {
                self.ensure_open(id).await?;
                let inner = self.inner.lock().unwrap();
                let source = inner.catalog.get(id).ok_or_else(missing)?;
                let open = inner.open.get(id).ok_or_else(missing)?;
                let preview = open
                    .messages
                    .iter()
                    .find(|m| m.id == image.message_id)
                    .and_then(|m| m.preview_jpegs.get(image.index as usize))
                    .ok_or_else(missing)?;
                (preview.clone(), Some(source.clone()))
            }
            _ => return Err(missing()),
        };
        if preview.sha256.as_slice() != image.sha256 {
            return Err(missing());
        }
        let bytes = if let Some(data) = inline_image::original(&preview) {
            data
        } else {
            let source = source.ok_or_else(missing)?;
            let uploads = self.config.attachment_root.clone();
            tokio::task::spawn_blocking(move || {
                let mut viewer: Box<dyn Viewer> = if codex_history::is(&source) {
                    Box::new(codex_history::History::new(source.clone()))
                } else if let Some((records, hooks)) = source.provider.jsonl() {
                    Box::new(jsonl::JsonlViewer::open(&source, records, hooks))
                } else {
                    return None;
                };
                inline_image::recover(preview, || {
                    if let Ok(mut read) = viewer.poll() {
                        attachments::project(uploads.as_deref(), &source.id, &mut read.messages);
                    }
                })
            })
            .await
            .map_err(|e| Error::Io(e.to_string()))?
            .ok_or_else(missing)?
        };
        if offset >= bytes.len() {
            return Err(missing());
        }
        let end = (offset + IMAGE_CHUNK).min(bytes.len());
        Ok(muster_proto::v1::FileContent {
            path: String::new(),
            content: bytes[offset..end].to_vec(),
            truncated: end < bytes.len(),
        })
    }

    /// Read-only first display for a cold, paginated Codex viewer. Recheck
    /// the source after I/O. Only history_page installs a viewer or proves a cursor.
    pub async fn history_preview(
        &self,
        request: &muster_proto::v1::AgentMessagesRequest,
    ) -> Option<muster_proto::v1::AgentMessagePage> {
        if !request.allow_preview
            || request.turns == 0
            || !request.before_id.is_empty()
            || !request.work_id.is_empty()
            || request.image.is_some()
        {
            return None;
        }
        let source = {
            let inner = self.inner.lock().unwrap();
            if inner.open.contains_key(&request.session) || inner.rpc.contains_key(&request.session)
            {
                return None;
            }
            inner
                .catalog
                .get(&request.session)
                .filter(|s| codex_history::is(s))?
                .clone()
        };
        let path = source.path.clone();
        let turns = request.turns;
        let root = self.config.attachment_root.clone();
        let page = tokio::task::spawn_blocking(move || {
            codex_history::preview(&source, turns, root.as_deref())
        })
        .await
        .ok()??;
        let inner = self.inner.lock().unwrap();
        let current = inner.catalog.get(&request.session)?;
        (current.path == path
            && codex_history::is(current)
            && !inner.rpc.contains_key(&request.session))
        .then_some(page)
    }

    pub async fn history_page(
        self: &Arc<Self>,
        request: &muster_proto::v1::AgentMessagesRequest,
    ) -> Result<muster_proto::v1::AgentMessagePage, Error> {
        if Domain::of(&request.session) == Domain::SideChat {
            return self
                .inner
                .lock()
                .unwrap()
                .sides
                .as_ref()
                .ok_or_else(|| {
                    Error::Unavailable(crate::display!(agent_errors::SIDE_HISTORY_UNAVAILABLE))
                })?
                .history(request);
        }
        if Domain::of(&request.session) == Domain::Cli {
            return self.cli_source()?.history(request).await;
        }
        if Domain::of(&request.session) == Domain::Cloud {
            self.ensure_cloud_open(&request.session).await?;
        } else if Domain::of(&request.session) != Domain::Chat {
            let source = {
                let inner = self.inner.lock().unwrap();
                (!inner.open.contains_key(&request.session))
                    .then(|| inner.catalog.get(&request.session).cloned())
                    .flatten()
            };
            if let (Some(root), Some(source)) = (&self.config.history_cache, source)
                && source.path.extension().is_some_and(|e| e == "jsonl")
            {
                let (root, path, query) = (
                    root.join(source.provider.as_str()),
                    source.path.clone(),
                    request.clone(),
                );
                if let Ok(Some((page, stamp))) =
                    tokio::task::spawn_blocking(move || history_store::read(&root, &path, &query))
                        .await
                {
                    if !self
                        .inner
                        .lock()
                        .unwrap()
                        .catalog
                        .get(&request.session)
                        .is_some_and(|current| {
                            current.path == source.path && current.provider == source.provider
                        })
                    {
                        return Err(Error::Conflict(crate::display!(
                            agent_errors::SESSION_SOURCE_CHANGED_WHILE_READING_INDEXED
                        )));
                    }
                    let service = self.clone();
                    let session = request.session.clone();
                    if self.history_warming.lock().unwrap().insert(session.clone()) {
                        tokio::spawn(async move {
                            let opened = service.ensure_open(&session).await;
                            let still_same = service
                                .inner
                                .lock()
                                .unwrap()
                                .catalog
                                .get(&session)
                                .is_some_and(|current| {
                                    current.path == source.path
                                        && current.provider == source.provider
                                });
                            if opened.is_err()
                                || !still_same
                                || history_store::stamp(&source.path).as_deref() != Some(&stamp)
                            {
                                // Initial parsing does not emit replayed messages. A source
                                // change during that gap must force a fresh history read.
                                let _ = service.events.send(Event::Reset {
                                    session: session.clone(),
                                });
                            }
                            service.history_warming.lock().unwrap().remove(&session);
                        });
                    }
                    return Ok(page);
                }
            }
            self.ensure_open(&request.session).await?;
        }
        let outline = request.turns > 0 || !request.work_id.is_empty();
        let mut inner = self.inner.lock().unwrap();
        if let Some(open) = inner.open.get_mut(&request.session) {
            return Ok(if outline {
                open.outline
                    .page(&open.messages, request, Message::to_proto)
            } else {
                open.history_index.page_from(
                    &open.messages,
                    request,
                    |message| &message.id,
                    Message::to_proto,
                )
            });
        }
        let messages = if Domain::of(&request.session) == Domain::Cloud {
            inner
                .cloud
                .get(&request.session)
                .map(|entry| &entry.messages)
        } else if Domain::of(&request.session) == Domain::Chat {
            let all = Self::observed_chat(&inner, &request.session)?
                .map(|entry| {
                    entry
                        .transcript
                        .lines
                        .iter()
                        .enumerate()
                        .map(|(i, (line, seen))| AgentMessage {
                            id: entry.transcript.message_id(i),
                            role: line.role.as_str().into(),
                            text: line.text.clone(),
                            ts_unix: *seen,
                            kind: model::MessageKind::Text.as_str().into(),
                            ..Default::default()
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            return Ok(if outline {
                muster_proto::outline::Outline::default().page(&all, request, Clone::clone)
            } else {
                muster_proto::history::page(&all, request)
            });
        } else {
            inner.open.get(&request.session).map(|open| &open.messages)
        };
        let messages = messages.map(Vec::as_slice).unwrap_or_default();
        Ok(if outline {
            muster_proto::outline::Outline::default().page(messages, request, Message::to_proto)
        } else {
            muster_proto::history::page_from(
                messages,
                request,
                |message| &message.id,
                Message::to_proto,
            )
        })
    }

    /// The last `tail` messages before `before` (a message id), oldest first.
    pub async fn messages(
        &self,
        id: &str,
        tail: usize,
        before: Option<&str>,
    ) -> Result<(Vec<AgentMessage>, bool), Error> {
        if Domain::of(id) == Domain::Chat {
            return self.chat_messages(id, tail, before);
        }
        if Domain::of(id) == Domain::Cloud {
            self.ensure_cloud_open(id).await?;
        } else {
            self.ensure_open(id).await?;
        }
        let inner = self.inner.lock().unwrap();
        let messages = match inner.open.get(id) {
            Some(open) => &open.messages,
            None => match inner.cloud.get(id) {
                Some(entry) => &entry.messages,
                None => return Ok((Vec::new(), false)),
            },
        };
        let tail = if tail == 0 { 50 } else { tail.min(2000) };
        let end = match before {
            Some(b) => messages
                .iter()
                .position(|m| m.id == b)
                .unwrap_or(messages.len()),
            None => messages.len(),
        };
        let start = end.saturating_sub(tail);
        Ok((
            messages[start..end].iter().map(Message::to_proto).collect(),
            start > 0,
        ))
    }
}
