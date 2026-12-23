//! Folder names for choosing where a new agent session runs (ADR 0020).
use crate::Error;
use muster_proto::v1;

pub async fn list(r: v1::DirectoryListRequest) -> Result<v1::DirectoryList, Error> {
    tokio::task::spawn_blocking(move || {
        if !r.places_provider.is_empty() {
            if !r.places
                || !r.path.is_empty()
                || !matches!(r.places_provider.as_str(), "codex" | "claude")
            {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::INVALID_PLACES_REQUEST
                )));
            }
            return Ok(v1::DirectoryList {
                places: muster_agent::places::known(&r.places_provider),
                creation_models: muster_agent::places::creation_models(&r.places_provider),
                ..Default::default()
            });
        }
        let home = home();
        let mut list = muster_agent::places::list(&r.path, home.as_deref())
            .map_err(|e| Error::Invalid(e.into()))?;
        if r.places {
            list.places = muster_agent::places::known("");
        }
        Ok(list)
    })
    .await
    .map_err(|e| Error::Unavailable(e.to_string().into()))?
}

fn home() -> Option<std::path::PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn directory_list_rejects_invalid_registration_queries() {
        for (provider, path, places) in [
            ("unused", "", true),
            ("codex", "/", true),
            ("claude", "", false),
        ] {
            let request = v1::DirectoryListRequest {
                places_provider: provider.into(),
                path: path.into(),
                places,
            };
            assert!(matches!(list(request).await, Err(Error::Invalid(_))));
        }
    }
}
