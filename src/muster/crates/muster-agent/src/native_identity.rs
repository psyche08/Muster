//! Provider facts for ownership checks; no task or permission decisions here.
use crate::{AgentService, Error};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeIdentity {
    pub provider: String,
    pub store: String,
    pub session: String,
}

impl AgentService {
    pub fn deepseek_task_store(&self) -> Result<String, Error> {
        self.config
            .deepseek_home
            .as_ref()
            .and_then(|p| p.canonicalize().ok())
            .and_then(|p| p.to_str().map(str::to_owned))
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::ORIGINAL_DSH_APP_STORE_UNAVAILABLE
                ))
            })
    }

    /// Exact configured native store plus provider-declared parent identities.
    /// A missing parent transcript does not erase the declared parent identity.
    pub fn native_lineage(&self, id: &str) -> Result<Vec<NativeIdentity>, Error> {
        let inner = self.inner.lock().unwrap();
        let Some(found) = inner.catalog.get(id) else {
            return Ok(Vec::new()); // independent/cloud sources have no local store
        };
        let root = self
            .config
            .home(found.provider)
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::NATIVE_PROVIDER_STORE_UNAVAILABLE
                ))
            })?
            .canonicalize()
            .map_err(|_| {
                Error::Unavailable(crate::display!(
                    agent_errors::NATIVE_PROVIDER_STORE_UNAVAILABLE
                ))
            })?;
        let store = root
            .to_str()
            .ok_or_else(|| {
                Error::Unavailable(crate::display!(
                    agent_errors::NATIVE_PROVIDER_STORE_NOT_UTF_8
                ))
            })?
            .to_owned();
        let provider = found.provider;
        let mut next = Some(id.to_owned());
        let mut result: Vec<NativeIdentity> = Vec::new();
        while let Some(session) = next.take() {
            if result.len() == 64 || result.iter().any(|i| i.session == session) {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::NATIVE_PARENT_IDENTITY_CYCLIC_TOO_DEEP
                )));
            }
            next = match inner.catalog.get(&session) {
                Some(row) if row.provider == provider => row.parent_id.clone(),
                Some(_) => {
                    return Err(Error::Unavailable(crate::display!(
                        agent_errors::NATIVE_PARENT_PROVIDER_DIFFERS
                    )));
                }
                None => None,
            };
            result.push(NativeIdentity {
                provider: provider.as_str().into(),
                store: store.clone(),
                session,
            });
        }
        Ok(result)
    }
}
