//! The only on-disk representation is a sealed SQLite image. Ordinary
//! SQLite journals, temporary tables and indexes never see a disk path.
use super::{Action, Error, LlmReply, LlmRequest, MAX_TEXT};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use rusqlite::{Connection, MAIN_DB, OptionalExtension};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const DOMAIN: &[u8] = b"muster.translation.sqlite.v1";
const LIMIT: usize = 8 * 1024 * 1024;
type Key = [u8; 32];

pub(super) fn eligible(r: &LlmRequest) -> bool {
    matches!(
        r.action(),
        Action::TranslateDraft
            | Action::TranslateToChinese
            | Action::TranslateDraftToChinese
            | Action::TranslateToEnglish
    ) && !r.text.trim().is_empty()
        && r.text.len() <= MAX_TEXT
        && r.source_digest.len() == 32
        && !r.provider.is_empty()
        && r.translation_scope.len() <= 128
        && r.translation_session.len() <= 512
        && (!r.translation_session.is_empty()
            || (matches!(
                r.action(),
                Action::TranslateDraft | Action::TranslateDraftToChinese
            ) && !r.translation_scope.is_empty()))
}

// History is a sliding window, including the pair just translated. It must
// not invalidate a retry. Explicit terminology changes get a new scope.
pub(super) fn identity(r: &LlmRequest, caller: &str, source: &Path) -> Key {
    let mut hash = Sha256::new();
    for part in [
        DOMAIN,
        caller.as_bytes(),
        source.as_os_str().as_encoded_bytes(),
        r.provider.as_bytes(),
        r.translation_session.as_bytes(),
        r.translation_scope.as_bytes(),
        r.revision.as_bytes(),
        &r.action.to_le_bytes(),
        &r.source_digest,
        r.text.as_bytes(),
    ] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    hash.finalize().into()
}

#[derive(Default)]
pub(crate) struct Cache {
    db: Arc<Mutex<Option<(Key, Connection)>>>,
    // Coalesce concurrent identical requests without holding the SQLite
    // lock over a gateway call or growing a map with every partial reply.
    lanes: [tokio::sync::Mutex<()>; 32],
}

impl Cache {
    pub(super) async fn translate(
        &self,
        path: PathBuf,
        secret: Key,
        key: Key,
        fresh: bool,
        translate: impl Future<Output = Result<LlmReply, Error>>,
    ) -> Result<LlmReply, Error> {
        let _guard = self.lanes[key[0] as usize % self.lanes.len()].lock().await;
        if !fresh && let Some(text) = self.access(path.clone(), secret, key, None).await {
            return Ok(LlmReply {
                text,
                ..Default::default()
            });
        }
        let reply = translate.await?;
        if !reply.text.trim().is_empty() && reply.text.len() <= MAX_TEXT {
            self.access(path, secret, key, Some(reply.text.clone()))
                .await;
        }
        Ok(reply)
    }

    async fn access(
        &self,
        path: PathBuf,
        secret: Key,
        key: Key,
        value: Option<String>,
    ) -> Option<String> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = db.lock().ok()?;
            if guard.as_ref().is_none_or(|(saved, _)| *saved != secret) {
                *guard = Some((secret, open(&path, &secret).ok()?));
            }
            let (_, conn) = guard.as_mut()?;
            if let Some(text) = value {
                let tx = conn.transaction().ok()?;
                tx.execute(
                    "INSERT OR REPLACE INTO pairs (id, text) VALUES (?1, ?2)",
                    rusqlite::params![key, text],
                )
                .ok()?;
                tx.execute_batch(
                    "DELETE FROM pairs WHERE rowid NOT IN
                    (SELECT rowid FROM pairs ORDER BY rowid DESC LIMIT 2048);
                    DELETE FROM pairs WHERE rowid IN
                    (SELECT rowid FROM (SELECT rowid, sum(length(cast(text AS blob))) OVER
                    (ORDER BY rowid DESC) AS total FROM pairs) WHERE total > 4194304);",
                )
                .ok()?;
                tx.commit().ok()?;
                if persist(conn, &path, &secret).is_none() {
                    log::warn!("Translation cache could not persist encrypted image");
                }
                None
            } else {
                conn.query_row("SELECT text FROM pairs WHERE id=?1", [key], |row| {
                    row.get(0)
                })
                .optional()
                .ok()
                .flatten()
            }
        })
        .await
        .ok()
        .flatten()
    }
}

fn cipher(secret: &Key) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, secret).expect("32 byte key"))
}

fn load(path: &Path, secret: &Key) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > LIMIT || bytes.len() < 28 {
        return None;
    }
    let nonce = Nonce::try_assume_unique_for_key(&bytes[..12]).ok()?;
    let image = cipher(secret)
        .open_in_place(nonce, Aad::from(DOMAIN), &mut bytes[12..])
        .ok()?;
    Some(image.to_vec())
}

fn open(path: &Path, secret: &Key) -> rusqlite::Result<Connection> {
    let mut db = Connection::open_in_memory()?;
    if let Some(bytes) = load(path, secret) {
        db.deserialize_read_exact(MAIN_DB, &bytes[..], bytes.len(), false)?;
    }
    db.execute_batch(
        "PRAGMA temp_store=MEMORY; PRAGMA journal_mode=MEMORY;
        CREATE TABLE IF NOT EXISTS pairs(id BLOB UNIQUE NOT NULL, text TEXT NOT NULL);",
    )?;
    Ok(db)
}

fn persist(db: &Connection, path: &Path, secret: &Key) -> Option<()> {
    use std::io::Write;
    let mut bytes = db.serialize(MAIN_DB).ok()?.to_vec();
    if bytes.len() + 28 > LIMIT {
        return None;
    }
    let nonce = rand::random::<[u8; 12]>();
    cipher(secret)
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(DOMAIN),
            &mut bytes,
        )
        .ok()?;
    let tmp = path.with_extension(hex::encode(nonce));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&tmp).ok()?;
    let result = file.write_all(&nonce).and_then(|_| file.write_all(&bytes));
    drop(file);
    if result.and_then(|_| std::fs::rename(&tmp, path)).is_err() {
        let _ = std::fs::remove_file(tmp);
        return None;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_tracks_file_original_route_direction_and_owner() {
        let r = LlmRequest {
            provider: "codex".into(),
            translation_session: "a".into(),
            source_digest: vec![1; 32],
            text: "Source".into(),
            revision: "1".into(),
            action: Action::TranslateDraft as i32,
            ..Default::default()
        };
        assert!(eligible(&r));
        let key = |r: &LlmRequest| identity(r, "owner", Path::new("a.jsonl"));
        let mut keys = std::collections::HashSet::new();
        for action in [
            Action::TranslateDraft,
            Action::TranslateDraftToChinese,
            Action::TranslateToChinese,
            Action::TranslateToEnglish,
        ] {
            let request = LlmRequest {
                action: action as i32,
                ..r.clone()
            };
            assert!(eligible(&request));
            assert!(keys.insert(key(&request)));
        }
        assert_ne!(key(&r), identity(&r, "peer", Path::new("a.jsonl")));
        assert_ne!(key(&r), identity(&r, "owner", Path::new("b.jsonl")));
        for next in [
            LlmRequest {
                revision: "2".into(),
                ..r.clone()
            },
            LlmRequest {
                translation_scope: "term".into(),
                ..r.clone()
            },
            LlmRequest {
                translation_session: "b".into(),
                ..r.clone()
            },
            LlmRequest {
                action: Action::TranslateToChinese as i32,
                ..r.clone()
            },
            LlmRequest {
                source_digest: vec![2; 32],
                ..r.clone()
            },
            LlmRequest {
                text: "Changed".into(),
                ..r.clone()
            },
        ] {
            assert_ne!(key(&r), key(&next));
        }
    }

    #[tokio::test]
    async fn retry_after_failed_delivery_survives_restart_without_plaintext_or_replay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache");
        let cache = Cache::default();
        let answer = |s: &'static str| async move {
            Ok(LlmReply {
                text: s.into(),
                ..Default::default()
            })
        };
        assert!(
            cache
                .translate(path.clone(), [1; 32], [2; 32], false, async {
                    Err(super::super::failed())
                })
                .await
                .is_err()
        );
        assert!(!path.exists());
        let result = cache
            .translate(
                path.clone(),
                [1; 32],
                [2; 32],
                false,
                answer("Reviewed text"),
            )
            .await
            .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"SQLite" || w == b"Review"));
        assert!(load(&path, &[3; 32]).is_none());
        assert!(
            load(&path, &[1; 32])
                .unwrap()
                .starts_with(b"SQLite format 3")
        );
        let cache = Cache::default();
        assert_eq!(
            cache
                .translate(path.clone(), [1; 32], [2; 32], false, async {
                    panic!("second gateway call")
                })
                .await
                .unwrap(),
            result
        );
        assert_eq!(
            cache
                .translate(path.clone(), [1; 32], [2; 32], true, answer("Fresh"))
                .await
                .unwrap()
                .text,
            "Fresh"
        );
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[25] ^= 1;
        std::fs::write(&path, bytes).unwrap();
        assert!(load(&path, &[1; 32]).is_none());
    }
}
