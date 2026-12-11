//! A session's working tree: files and Git.

use crate::*;

impl AgentService {
    pub(crate) fn cwd_of(&self, id: &str) -> Result<PathBuf, Error> {
        if Domain::of(id) == Domain::Cli {
            let session = self.session(id).ok_or_else(|| {
                Error::NotFound(crate::display!(
                    daemon_errors::SESSION_MISSING,
                    session = id
                ))
            })?;
            let cwd = PathBuf::from(session.cwd);
            if !cwd.is_absolute() {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::SESSION_HAS_NO_WORKING_DIRECTORY
                )));
            }
            return Ok(cwd);
        }
        if Domain::of(id) == Domain::Chat {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::DESKTOP_CHAT_CONVERSATIONS_HAVE_NO_WORKING
            )));
        }
        if Domain::of(id) == Domain::Cloud {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::CLOUD_SESSION_FILES_NOT_BROWSABLE_FROM
            )));
        }
        let inner = self.inner.lock().unwrap();
        let cwd = inner
            .open
            .get(id)
            .map(|o| o.meta.cwd.clone())
            .filter(|cwd| !cwd.as_os_str().is_empty())
            .or_else(|| inner.catalog.get(id).map(|d| d.meta.cwd.clone()))
            .ok_or_else(|| {
                Error::NotFound(crate::display!(
                    daemon_errors::SESSION_MISSING,
                    session = id
                ))
            })?;
        if cwd.as_os_str().is_empty() {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::SESSION_HAS_NO_WORKING_DIRECTORY
            )));
        }
        Ok(cwd)
    }

    pub async fn files(&self, id: &str, path: &str) -> Result<muster_proto::v1::FileList, Error> {
        files::list(&self.cwd_of(id)?, path).await
    }

    pub async fn file(
        &self,
        id: &str,
        path: &str,
        max_bytes: u64,
    ) -> Result<muster_proto::v1::FileContent, Error> {
        if path.starts_with("muster-delivered:") {
            let record = self.inner.lock().unwrap().catalog.get(id).cloned();
            let delivered = record
                .and_then(|d| d.provider.driver().delivered_file(&d.path, path))
                .ok_or_else(|| {
                    Error::NotFound(crate::display!(agent_errors::CLAUDE_SESSION_NOT_FOUND))
                })??;
            let parent = delivered.parent().ok_or_else(|| {
                Error::Invalid(crate::display!(agent_errors::INVALID_ATTACHMENT_PATH))
            })?;
            let name = delivered
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| {
                    Error::Invalid(crate::display!(agent_errors::INVALID_ATTACHMENT_NAME))
                })?;
            return files::read(parent, name, max_bytes).await;
        }
        files::read(&self.cwd_of(id)?, path, max_bytes).await
    }

    pub async fn git(
        &self,
        id: &str,
        limit: u32,
        diff_commit: &str,
    ) -> Result<muster_proto::v1::GitLog, Error> {
        files::git(&self.cwd_of(id)?, limit, diff_commit).await
    }
}
