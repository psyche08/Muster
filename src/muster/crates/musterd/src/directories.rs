//! Folder names for choosing where a new agent session runs (ADR 0389).
use crate::Error;
use muster_proto::v1;

pub async fn list(r: v1::DirectoryListRequest) -> Result<v1::DirectoryList, Error> {
    tokio::task::spawn_blocking(move || {
        let home = home();
        let mut list = muster_agent::places::list(&r.path, home.as_deref())
            .map_err(|e| Error::Invalid(e.into()))?;
        if r.places {
            list.places = muster_agent::places::known();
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
