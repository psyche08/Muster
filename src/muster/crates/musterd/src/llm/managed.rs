//! Host-only CLI leases. Handles never identify a provider credential.
use super::*;
use muster_agent::cli::runtime::gateway::{Binding, Broker, Launch};
use muster_llm::wire::Protocol;
use muster_proto::v1::{GatewayOption, GatewayOptions, LlmRoute};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{Mutex, Weak},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

struct Offer {
    issued: Instant,
    binding: Binding,
    agent: String,
}
#[derive(Default)]
pub(crate) struct Host {
    #[cfg(test)]
    synthetic: Mutex<Option<String>>,
    offers: Mutex<HashMap<String, Offer>>,
    leases: Mutex<Vec<(String, Binding, CancellationToken)>>,
    pub(super) gateway: Arc<crate::ax_gateway::Gateway>,
}

fn enabled(route: &LlmRoute, agent: &str, caller: &str) -> bool {
    let cli = match agent {
        "codex" => route.codex,
        "claude" => route.claude,
        _ => false,
    };
    cli && match caller {
        "local" => true,
        "multica" => route.multica,
        _ => route.remote_cli,
    }
}

// Ordered members include the real model, wire protocol and capabilities.
// Provider identity includes the target device/network or URL, never its key.
fn version(c: &LlmConfig, r: &LlmRoute) -> Option<String> {
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&(&r.members, r.allow_external, r.first_content_seconds)).ok()?);
    for m in &r.members {
        let g = c.gateways.iter().find(|g| g.id == m.gateway)?;
        if super::retired(&g.base_url) || !m.tools {
            return None;
        }
        if !g.adapter.is_empty() || g.disabled {
            hash.update(serde_json::to_vec(&(&g.adapter, g.disabled)).ok()?);
        }
        hash.update(
            serde_json::to_vec(&(&g.device, &g.base_url, g.api_key_header, g.keyless)).ok()?,
        );
    }
    Some(format!("{}.{}", r.id, hex::encode(hash.finalize())))
}
fn permitted(c: &LlmConfig, agent: &str, b: &Binding) -> bool {
    plan::selected(c, b.alias()).is_some_and(|r| {
        enabled(r, agent, &b.caller) && !r.paused && version(c, r).as_ref() == Some(&b.version)
    })
}

// Preserve an old order when the owner expands or reorders a route. Removing
// a member or capability, narrowing scope or replacing an endpoint revokes
// any snapshot that could still depend on it.
fn compatible(c: &LlmConfig, old: &LlmRoute, key: &str) -> bool {
    plan::selected(c, &old.id).is_some_and(|now| {
        (now.codex || now.claude)
            && (!old.allow_external || now.allow_external)
            && old.members.iter().all(|m| now.members.contains(m))
            && version(c, old).as_deref() == Some(key)
    })
}
pub(super) fn validate_prior(s: &Settings) -> Result<(), Error> {
    if s.prior.len() > 128
        || s.prior.iter().any(|(key, r)| {
            r.members.is_empty() || r.members.len() > 16 || !compatible(&s.config, r, key)
        })
    {
        return Err(invalid());
    }
    Ok(())
}
pub(super) fn preserve(
    current: &Settings,
    c: &LlmConfig,
) -> Result<HashMap<String, LlmRoute>, Error> {
    let mut prior = current.prior.clone();
    for r in &current.config.routes {
        if (r.codex || r.claude)
            && let Some(key) = version(&current.config, r)
        {
            prior.insert(key, r.clone());
        }
    }
    prior.retain(|key, r| {
        compatible(c, r, key)
            && plan::selected(c, &r.id)
                .and_then(|now| version(c, now))
                .as_ref()
                != Some(key)
    });
    if prior.len() > 128 {
        return Err(invalid());
    }
    Ok(prior)
}
fn pinned<'a>(s: &'a Settings, agent: &str, b: &Binding) -> Option<&'a LlmRoute> {
    let current = plan::selected(&s.config, b.alias())?;
    if !enabled(current, agent, &b.caller) {
        return None;
    }
    if version(&s.config, current).as_ref() == Some(&b.version) {
        return Some(current);
    }
    s.prior
        .get(&b.version)
        .filter(|old| enabled(old, agent, &b.caller) && compatible(&s.config, old, &b.version))
}

impl Host {
    fn choices(&self, c: &LlmConfig, agent: &str, caller: &str) -> Vec<GatewayOption> {
        let mut offers = self.offers.lock().unwrap();
        offers.retain(|_, o| o.issued.elapsed() < Duration::from_secs(600));
        c.routes
            .iter()
            .filter(|r| enabled(r, agent, caller) && !r.paused && !r.id.starts_with('-'))
            .filter_map(|r| {
                let version = version(c, r)?;
                let mut handle = String::new();
                if caller != "multica" {
                    if offers.len() >= 512 {
                        let oldest = offers.iter().min_by_key(|(_, o)| o.issued)?.0.clone();
                        offers.remove(&oldest);
                    }
                    handle = hex::encode(rand::random::<[u8; 32]>());
                    offers.insert(
                        handle.clone(),
                        Offer {
                            issued: Instant::now(),
                            agent: agent.into(),
                            binding: Binding {
                                version: version.clone(),
                                caller: caller.into(),
                            },
                        },
                    );
                }
                Some(GatewayOption {
                    handle,
                    name: r.name.clone(),
                    version,
                    external: r.allow_external,
                    images: r.members.iter().all(|m| m.images),
                })
            })
            .collect()
    }

    fn resolve(
        &self,
        c: &LlmConfig,
        agent: &str,
        caller: &str,
        handle: &str,
        version: &str,
    ) -> Result<Binding, Error> {
        let offers = self.offers.lock().unwrap();
        let o = offers.get(handle).ok_or_else(changed)?;
        if o.issued.elapsed() >= Duration::from_secs(600)
            || o.agent != agent
            || o.binding.caller != caller
            || o.binding.version != version
            || !permitted(c, agent, &o.binding)
        {
            return Err(changed());
        }
        Ok(o.binding.clone())
    }

    pub(crate) fn shutdown(&self) {
        self.gateway.end_all();
        self.offers.lock().unwrap().clear();
    }

    pub(super) fn update(&self, s: &Settings, rotated: &[String]) {
        self.offers.lock().unwrap().clear();
        self.leases.lock().unwrap().retain(|(agent, b, cancel)| {
            if pinned(s, agent, b)
                .is_none_or(|r| r.members.iter().any(|m| rotated.contains(&m.gateway)))
            {
                cancel.cancel();
            }
            !cancel.is_cancelled()
        });
    }
}
async fn settings(d: &Daemon) -> Result<Settings, Error> {
    #[cfg(test)]
    if let Some(raw) = d.cli_gateway.synthetic.lock().unwrap().as_ref() {
        return Settings::decode(raw);
    }
    read(&d.config.dir).await
}

pub(crate) async fn remote_control(d: &Daemon, agent: &str, mut b: Binding, caller: &str) -> bool {
    let _lock = d.ax_agent.settings.lock().await;
    b.caller = caller.into();
    settings(d)
        .await
        .is_ok_and(|s| pinned(&s, agent, &b).is_some())
}

pub(crate) async fn options(
    d: &Daemon,
    agent: &str,
    caller: &str,
) -> Result<GatewayOptions, Error> {
    let _lock = d.ax_agent.settings.lock().await;
    let settings = settings(d).await?;
    Ok(GatewayOptions {
        choices: d.cli_gateway.choices(&settings.config, agent, caller),
    })
}
pub(crate) async fn bind(
    d: &Daemon,
    agent: &str,
    caller: &str,
    handle: &str,
    version: &str,
) -> Result<Binding, Error> {
    let _lock = d.ax_agent.settings.lock().await;
    let settings = settings(d).await?;
    d.cli_gateway
        .resolve(&settings.config, agent, caller, handle, version)
}

#[derive(Clone, Default)]
pub(crate) struct Issuer(pub Weak<Daemon>);
fn refused() -> muster_agent::Error {
    muster_agent::Error::Unavailable(display!(daemon_errors::GATEWAY_SETTINGS))
}
#[async_trait::async_trait]
impl Broker for Issuer {
    async fn acquire(
        &self,
        agent: &str,
        b: &Binding,
        home: PathBuf,
    ) -> Result<Launch, muster_agent::Error> {
        let d = self.0.upgrade().ok_or_else(refused)?;
        let _lock = d.ax_agent.settings.lock().await;
        if d.closing.load(std::sync::atomic::Ordering::Acquire) {
            return Err(refused());
        }
        let mut settings = settings(&d).await.map_err(|_| refused())?;
        let route = pinned(&settings, agent, b).ok_or_else(refused)?.clone();
        settings.config.routes = vec![route];
        let settings = Arc::new(settings);
        if !crate::handler::gateway_authorized(&d, agent, &b.caller) {
            return Err(refused());
        }
        let protocol = match agent {
            "codex" => Protocol::Responses,
            "claude" => Protocol::Messages,
            _ => return Err(refused()),
        };
        let mut session = d
            .model_gateway
            .session(settings, network(&d), b.alias(), b.alias())
            .map_err(|_| refused())?
            .for_cli(self.0.clone(), agent.into(), b.caller.clone());
        let identity = serde_json::to_vec(&(
            agent,
            &b.version,
            &b.caller,
            home.file_name()
                .and_then(|s| s.to_str())
                .ok_or_else(refused)?,
        ))
        .map_err(|_| refused())?;
        let key = hex::encode(Sha256::digest(identity));
        let db = d.config.dir.join("gateway-state.db");
        let state = tokio::task::spawn_blocking(move || Affinity::open(&db, key))
            .await
            .map_err(|_| refused())?
            .map_err(|_| refused())?;
        session.restore(state).map_err(|_| refused())?;
        let cancel = session.expiration();
        let gateway = d.cli_gateway.gateway.clone();
        let (base, token, _) = gateway
            .open(crate::ax_gateway::Destination::Managed(session, protocol))
            .await
            .map_err(|_| refused())?;
        {
            let mut leases = d.cli_gateway.leases.lock().unwrap();
            leases.retain(|(_, _, c)| !c.is_cancelled());
            leases.push((agent.into(), b.clone(), cancel.clone()));
        }
        Launch::new(home, b.alias().into(), base, token, cancel, move |key| {
            gateway.end(key);
        })
    }
}

// A restarted CLI may immediately replay a tool result. Record the last
// committed member before returning content. No prompt or secret is stored.
#[derive(Clone)]
pub(super) struct Affinity {
    db: Arc<Mutex<rusqlite::Connection>>,
    key: String,
}
impl Affinity {
    fn open(path: &Path, key: String) -> rusqlite::Result<Self> {
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::default() | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS members (profile TEXT PRIMARY KEY, idx INTEGER NOT NULL)",
        )?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
            key,
        })
    }
    pub(super) fn load(&self) -> Result<Option<usize>, Error> {
        use rusqlite::OptionalExtension;
        self.db
            .lock()
            .unwrap()
            .query_row(
                "SELECT idx FROM members WHERE profile=?",
                [&self.key],
                |r| r.get::<_, u16>(0).map(usize::from),
            )
            .optional()
            .map_err(|_| storage())
    }
    pub(super) async fn remember(&self, index: usize) -> Result<(), Error> {
        let record = self.clone();
        tokio::task::spawn_blocking(move || {
            record.db.lock().unwrap().execute(
                "INSERT OR REPLACE INTO members VALUES (?,?)",
                rusqlite::params![record.key, index as i64],
            )
        })
        .await
        .map_err(|_| storage())?
        .map_err(|_| storage())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_proto::v1::{
        self, LlmGateway, LlmMember, op_result::Status, request::Req, response::Resp,
    };

    fn fixture() -> Settings {
        let mut c = LlmConfig::default();
        let mut r = LlmRoute {
            id: "fixture".into(),
            name: "Selected group".into(),
            codex: true,
            claude: true,
            ..Default::default()
        };
        for port in [4100, 4200] {
            let id = format!("private-{port}");
            c.gateways.push(LlmGateway {
                id: id.clone(),
                name: id.clone(),
                base_url: format!("http://127.0.0.1:{port}"),
                keyless: true,
                ..Default::default()
            });
            r.members.push(LlmMember {
                gateway: id,
                protocol: "chat".into(),
                tools: true,
                model: "private-model".into(),
                ..Default::default()
            });
        }
        c.routes.push(r);
        Settings::default().updated(c, &HashMap::new()).unwrap()
    }

    #[test]
    fn caller_agent_expiry_and_prior_scope_are_enforced() {
        let host = Host::default();
        let mut s = fixture();
        assert!(host.choices(&s.config, "codex", "peer").is_empty());
        assert!(host.choices(&s.config, "claude", "multica").is_empty());
        s.config.routes[0].remote_cli = true;
        s.config.routes[0].multica = true;
        let o = host.choices(&s.config, "codex", "peer").pop().unwrap();
        let resolve = |agent, caller| host.resolve(&s.config, agent, caller, &o.handle, &o.version);
        assert!(resolve("claude", "peer").is_err());
        assert!(resolve("codex", "other").is_err());
        let binding = resolve("codex", "peer").unwrap();
        host.offers
            .lock()
            .unwrap()
            .get_mut(&o.handle)
            .unwrap()
            .issued -= Duration::from_secs(601);
        assert!(resolve("codex", "peer").is_err());
        let mut expanded = s.config.clone();
        expanded.routes[0].members.reverse();
        expanded.routes[0].allow_external = true;
        expanded.routes[0].paused = true;
        assert!(
            replacement(
                &s,
                LlmRequest {
                    action: Action::SaveRoutes as i32,
                    config: Some(Box::new(expanded.clone())),
                    ..Default::default()
                }
            )
            .is_err()
        );
        let next = s.updated(expanded, &HashMap::new()).unwrap();
        let next = Settings::decode(&next.encode().unwrap()).unwrap();
        assert!(host.choices(&next.config, "codex", "peer").is_empty());
        assert_eq!(
            pinned(&next, "codex", &binding).unwrap(),
            &s.config.routes[0]
        );
        let mut removed = next.config.clone();
        removed.routes[0].members.pop();
        let revoked = next.updated(removed, &HashMap::new()).unwrap();
        assert!(pinned(&revoked, "codex", &binding).is_none());
        let mut moved = next.config.clone();
        moved.gateways[0].base_url = "http://127.0.0.1:5100".into();
        assert!(
            pinned(
                &next.updated(moved, &HashMap::new()).unwrap(),
                "codex",
                &binding
            )
            .is_none()
        );
        let mut denied = next.config.clone();
        denied.routes[0].remote_cli = false;
        assert!(
            pinned(
                &next.updated(denied, &HashMap::new()).unwrap(),
                "codex",
                &binding
            )
            .is_none()
        );
    }

    #[tokio::test]
    async fn tool_history_reopens_only_on_the_committed_member() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().canonicalize().unwrap().join("affinity.db");
        let store = Affinity::open(&path, "one".into()).unwrap();
        assert_eq!(store.load().unwrap(), None);
        store.remember(1).await.unwrap();
        drop(store);
        assert_eq!(
            Affinity::open(&path, "one".into()).unwrap().load().unwrap(),
            Some(1)
        );
        assert_eq!(
            Affinity::open(&path, "two".into()).unwrap().load().unwrap(),
            None
        );
    }
    #[test]
    fn retired_addresses_are_visible_for_repair_but_never_offered() {
        for addr in [
            "http://localhost:3425",
            "http://127.0.0.1:3425/v1",
            "http://[::1]:3425",
        ] {
            assert!(retired(addr))
        }
        let mut s = fixture();
        s.config.gateways[0].base_url = "http://127.0.0.1:3425".into();
        s.config.gateways[0].keyless = false;
        s.keys
            .insert(s.config.gateways[0].id.clone(), "fixture".into());
        let old = Settings::decode(&s.encode().unwrap()).unwrap();
        assert!(old.route(&s.config.gateways[0].id).is_err());
        assert!(
            Host::default()
                .choices(&old.config, "codex", "local")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn isolated_rpc_creation_replay_reissue_and_revocation() {
        use muster_agent::cli::runtime::NativeRuntime;
        use muster_rpc::{Client, Principal, serve};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let mut config = crate::DaemonConfig::new(root.join("state"));
        config.listen = false;
        config.cloud = false;
        config.terminal = None;
        config.bind = "127.0.0.1:0".parse().unwrap();
        let runtime = NativeRuntime::with_programs(
            &root.join("cli"),
            [("codex".into(), std::env::current_exe().unwrap())].into(),
        )
        .unwrap();
        config.agent = Some(muster_agent::AgentConfig {
            cli_runtime: Some(runtime.clone()),
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            ..Default::default()
        });
        let d = Daemon::start_with(
            config,
            Arc::new(crate::DefaultPlatform),
            Some(Arc::new(muster_core::SoftSigner::generate())),
        )
        .await
        .unwrap();
        *d.cli_gateway.synthetic.lock().unwrap() = Some(fixture().encode().unwrap());
        let (a, b) = tokio::io::duplex(65536);
        let server = tokio::spawn(serve(
            b,
            Principal::Local,
            Arc::new(crate::handler::MusterHandler::new(Arc::downgrade(&d))),
        ));
        let client = Client::new(a);
        let Resp::GatewayOptions(list) = client
            .call(Req::GatewayOptions(v1::GatewayOptionsRequest {
                agent: "codex".into(),
            }))
            .await
            .unwrap()
        else {
            panic!("missing options")
        };
        assert_eq!(list.choices.len(), 1);
        let o = &list.choices[0];
        assert!(!format!("{o:?}").contains("private"));
        let mut create = v1::GatewayCliCreateRequest {
            directory: root.to_str().unwrap().into(),
            agent: "codex".into(),
            handle: o.handle.clone(),
            version: o.version.clone(),
            op_id: "test-create".into(),
            ..Default::default()
        };
        let mut id = String::new();
        for expected in [Status::Applied, Status::Duplicate, Status::Rejected] {
            let Resp::OpResult(op) = client
                .call(Req::GatewayCliCreate(create.clone()))
                .await
                .unwrap()
            else {
                panic!("missing receipt")
            };
            assert_eq!(op.status(), expected, "{}", op.message);
            if expected == Status::Applied {
                id = op.result_id.clone()
            }
            if expected == Status::Duplicate {
                assert_eq!(id, op.result_id);
                create.version.push('x');
            }
        }
        assert_eq!(runtime.route_counts(), (0, 1));
        let (_, binding) = d
            .agent()
            .unwrap()
            .cli_source()
            .unwrap()
            .managed_binding(&id)
            .unwrap();
        let broker = runtime.broker.get().unwrap();
        let home = root.join("synthetic");
        let token = |lease: &Launch| {
            let mut cmd = tokio::process::Command::new("unused");
            lease.configure(&mut cmd, false);
            let (_, Some(v)) = cmd
                .as_std()
                .get_envs()
                .find(|(k, _)| *k == "MUSTER_GATEWAY_TOKEN")
                .unwrap()
            else {
                panic!()
            };
            v.to_owned()
        };
        let first = broker
            .acquire("codex", &binding, home.clone())
            .await
            .unwrap();
        let old = token(&first);
        drop(first);
        let second = broker.acquire("codex", &binding, home).await.unwrap();
        assert!(token(&second) != old);
        d.cli_gateway.update(&Settings::default(), &[]);
        tokio::time::timeout(Duration::from_secs(1), second.revoked())
            .await
            .unwrap();
        drop(second);
        let legacy = Req::OrcaCreate(v1::OrcaCreateRequest {
            agent: "codex".into(),
            directory: root.to_str().unwrap().into(),
            op_id: "legacy".into(),
            retired_model: "old".into(),
            ..Default::default()
        });
        assert!(
            !matches!(client.call(legacy).await,Ok(Resp::OpResult(op)) if op.status()==Status::Applied)
        );
        server.abort();
        d.shutdown().await;
    }
}
