//! Owns native provider children and their durable CLI session journal.
pub mod gateway;
mod options;
pub(crate) mod process;
pub(crate) mod program;
mod suggestion;
mod translate;
pub(super) use translate::CLAUDE_PENDING;
mod workspace;
use super::{Action, Ended, Error, diagnostic, render, string};
use muster_proto::v1::{AgentSession, QuestionAnswer};
use process::Process;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

struct CatalogEvidence {
    updated: u64,
    pending_generation: Option<String>,
    outcome: Option<String>,
    observed: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    id: String,
    agent: String,
    cwd: String,
    provider_id: String,
    // Existing persisted sessions retain the key used by receipts and callbacks.
    #[serde(default)]
    scoped_session_id: bool,
    #[serde(default)]
    stream_message: String,
    generation: String,
    turn: String,
    state: String,
    #[serde(default)]
    created_at: u64,
    /// Claude's `--permission-mode`; empty is `default`. Kept with the
    /// session so a child started again after a restart runs the same way.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    permission_mode: String,
    /// The worktree name this session was opened in, if any; `cwd` is its path.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    worktree: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[serde(rename = "catboss_model")]
    retired_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    binding: Option<gateway::Binding>,
    /// The model and service tier the provider reported for this session,
    /// used only to price turn usage (ADR 0010). Display only.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    usage_model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    usage_tier: String,
    /// The last cumulative token total Codex reported for this thread, so a
    /// repeated report is not counted as a new request in a later turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    usage_total: Option<u64>,
    /// The model and reasoning effort chosen in Muster (ADR 0010), as the
    /// CLI names them; empty keeps the CLI's own. Kept with the session so a
    /// child started again after a restart runs the same way. Older
    /// journals lack them and read as empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    effort: String,
    /// The CLI's suggested next prompt after the last completed turn, its
    /// `composer_suggestion_state`, and the turn it follows (ADR 0010).
    /// Memory only: never journaled, gone with the child.
    #[serde(skip)]
    suggestion: String,
    #[serde(skip)]
    suggestion_state: String,
    #[serde(skip)]
    suggestion_turn: String,
    /// Codex: a `thread/sample` for this session is in flight; usage it
    /// may report is not the user's turn (ADR 0010).
    #[serde(skip)]
    sampling: bool,
    /// Claude: the content blocks recent messages have shown, by message
    /// id. Claude Code sends one `assistant` frame per block, so a block's
    /// API index is the count of blocks its message showed before it
    /// (ADR 0008). The most recent few messages only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    claude_blocks: Vec<(String, usize)>,
    /// The journal item of a provider retry notice still open; its turn's
    /// end clears it (ADR 0008).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    retry: String,
}
/// What a create may ask for beyond its directory and agent; see
/// `OrcaCreateRequest` fields 5-7. The default is a session in the named
/// directory itself, Claude in its default permission mode, nothing trusted.
#[derive(Clone, Debug, Default)]
pub struct CreateOptions {
    /// `""`/`default`, or `auto` for Claude.
    pub permission_mode: String,
    /// Run in `<main checkout>/.claude/worktrees/<name>` of the directory's
    /// repository, added detached at `HEAD` if it does not exist.
    pub worktree: String,
    /// Record the session directory as trusted in Claude Code's config.
    pub trust: bool,
    /// Empty selects the CLI's ordinary account and configuration.
    pub binding: Option<gateway::Binding>,
    /// The CLI's own model, as it names it; empty keeps its default. Kept
    /// with the session like a model chosen later (ADRs 0010 and 0020).
    pub model: String,
}
impl Session {
    fn fixed(&self) -> &str {
        self.binding
            .as_ref()
            .map_or(&self.retired_model, gateway::Binding::alias)
    }
    fn cli(&self) -> &'static muster_core::apps::NativeCli {
        muster_core::apps::native_cli_for_agent(&self.agent).expect("validated stored CLI agent")
    }
    /// What `composer_suggestion` and its state show: a suggestion follows
    /// a completed turn of a live child, never a running one.
    fn shown_suggestion(&self, live: bool) -> (String, String) {
        if live && matches!(self.state.as_str(), "completed" | "interrupted" | "idle") {
            (self.suggestion.clone(), self.suggestion_state.clone())
        } else {
            Default::default()
        }
    }
    fn clear_suggestion(&mut self) {
        self.suggestion.clear();
        self.suggestion_state.clear();
        self.suggestion_turn.clear();
    }
}
struct Store {
    db: Connection,
    // Owned, exclusive journal. This cache lives only as long as this
    // connection. Process and title projections are always rebuilt.
    evidence: Option<(u64, HashMap<String, CatalogEvidence>)>,
    sessions: HashMap<String, Session>,
}
impl Store {
    fn catalog_evidence(&self) -> Result<HashMap<String, CatalogEvidence>, Error> {
        let mut query = self
            .db
            .prepare(
                "WITH summary AS (
                SELECT session, MAX(observed) AS updated,
                       MAX(CASE WHEN id GLOB 'user:*' OR id GLOB 'turn:*' THEN seq END) AS boundary,
                       MAX(CASE WHEN id GLOB 'prompt:*' THEN
                           CASE WHEN json_extract(body,'$.resolution.state') = 'pending'
                                THEN json_extract(body,'$.generation') END END) AS pending
                FROM items GROUP BY session
            )
            SELECT summary.session, updated, pending,
                   CASE WHEN item.id GLOB 'turn:*' THEN json_extract(item.body,'$.state') END,
                   item.observed
            FROM summary LEFT JOIN items AS item ON item.seq = boundary",
            )
            .map_err(db_error)?;
        query
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    CatalogEvidence {
                        updated: row.get::<_, i64>(1)?.max(0) as u64,
                        pending_generation: row.get(2)?,
                        outcome: row.get(3)?,
                        observed: row.get::<_, Option<i64>>(4)?.map(|n| n.max(0) as u64),
                    },
                ))
            })
            .map_err(db_error)?
            .collect::<Result<_, _>>()
            .map_err(db_error)
    }
}

pub struct NativeRuntime {
    pub broker: std::sync::OnceLock<Arc<dyn gateway::Broker>>,
    store: Mutex<Store>,
    running: tokio::sync::Mutex<HashMap<String, Arc<Process>>>,
    runtime: String,
    mutations: tokio::sync::Mutex<()>,
    stopped: AtomicBool,
    owner: Weak<Self>,
    journal_dir: PathBuf,
    programs: HashMap<String, PathBuf>,
    /// Per-session environment for the provider child, by session id.
    ///
    /// Deliberately not part of `Session`: that is serialized into the
    /// journal, and these values carry a caller's credential. Keeping them
    /// here means a session resumed after a restart starts without them —
    /// the caller supplies them again — instead of launching a provider with
    /// a credential that expired while the daemon was down.
    session_env: Mutex<HashMap<String, Vec<(String, String)>>>,
    /// Sessions a client watches; only these get suggestions (ADR 0010).
    watched: Mutex<HashSet<String>>,
    /// The Claude CLI refused `--prompt-suggestions` once: it is too old.
    no_prompt_suggestions: AtomicBool,
}
impl NativeRuntime {
    pub fn route_counts(&self) -> (u32, u32) {
        let store = self.store.lock().unwrap();
        let count = |managed| {
            store
                .sessions
                .values()
                .filter(|s| {
                    if managed {
                        s.binding.is_some()
                    } else {
                        !s.retired_model.is_empty()
                    }
                })
                .count() as u32
        };
        (count(false), count(true))
    }
    pub fn open(dir: &Path) -> Result<Arc<Self>, Error> {
        Self::with_programs(dir, HashMap::new())
    }
    /// Dependency injection for protocol tests; production resolves trusted absolute CLI paths.
    pub fn with_programs(
        dir: &Path,
        programs: HashMap<String, PathBuf>,
    ) -> Result<Arc<Self>, Error> {
        std::fs::create_dir_all(dir)
            .map_err(|_| unavailable("CLI session directory unavailable"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|_| unavailable("CLI session permissions unavailable"))?;
        }
        let db = Connection::open(dir.join("sessions.db")).map_err(db_error)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA locking_mode=EXCLUSIVE;
            CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS managed_sessions (id TEXT PRIMARY KEY, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS items (session TEXT, id TEXT, seq INTEGER PRIMARY KEY AUTOINCREMENT, revision INTEGER, observed INTEGER, body TEXT, UNIQUE(session,id));
            CREATE TABLE IF NOT EXISTS creates (operation TEXT PRIMARY KEY, directory TEXT, agent TEXT, session TEXT);").map_err(db_error)?;
        db.execute(
            "INSERT OR IGNORE INTO meta VALUES ('runtime', ?)",
            [random()],
        )
        .map_err(db_error)?;
        let runtime = db
            .query_row("SELECT value FROM meta WHERE key='runtime'", [], |r| {
                r.get(0)
            })
            .map_err(db_error)?;
        let sessions = {
            if db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions JOIN managed_sessions USING(id))",
                    [],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(db_error)?
            {
                return Err(unavailable("Duplicate CLI session"));
            }
            let mut query = db.prepare("SELECT data,0,id FROM sessions UNION ALL SELECT data,1,id FROM managed_sessions").map_err(db_error)?;
            query
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, bool>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(db_error)?
                .map(|row| {
                    let (data, managed, key) = row.map_err(db_error)?;
                    let mut s: Session = serde_json::from_str(&data)
                        .map_err(|_| unavailable("CLI session store is corrupt"))?;
                    if s.id != key
                        || managed != s.binding.is_some()
                        || (managed
                            && (!s.retired_model.is_empty()
                                || gateway::model_id(s.fixed()).is_err()))
                        || muster_core::apps::native_cli_for_agent(&s.agent).is_none()
                    {
                        return Err(unavailable("Unknown CLI agent in session store"));
                    }
                    // A persisted state never proves that an old child is alive.
                    s.generation.clear();
                    s.turn.clear();
                    s.state = "unknown".into();
                    Ok((s.id.clone(), s))
                })
                .collect::<Result<HashMap<_, _>, Error>>()?
        };
        let journal_dir = dir
            .canonicalize()
            .map_err(|_| unavailable("CLI journal directory unavailable"))?;
        let runtime = Arc::new_cyclic(|owner| Self {
            broker: Default::default(),
            store: Mutex::new(Store {
                db,
                sessions,
                evidence: None,
            }),
            running: tokio::sync::Mutex::new(HashMap::new()),
            runtime,
            mutations: Default::default(),
            stopped: AtomicBool::new(false),
            owner: owner.clone(),
            programs,
            journal_dir,
            session_env: Mutex::new(HashMap::new()),
            watched: Mutex::new(HashSet::new()),
            no_prompt_suggestions: AtomicBool::new(false),
        });
        // Pending callbacks belonged to the previous process generation.
        let ids: Vec<_> = runtime
            .store
            .lock()
            .unwrap()
            .sessions
            .keys()
            .cloned()
            .collect();
        for id in ids {
            runtime.cancel_prompts(&id)?;
        }
        Ok(runtime)
    }
    fn program(&self, agent: &str) -> Result<PathBuf, Error> {
        if muster_core::apps::native_cli_for_agent(agent).is_none() {
            return Err(Error::Invalid(crate::display!(
                agent_errors::UNSUPPORTED_CLI_AGENT
            )));
        }
        if let Some(path) = self.programs.get(agent) {
            return Ok(path.clone());
        }
        if let Some(path) = program::resolve(agent) {
            return Ok(path);
        }
        Err(unavailable(
            "Install the native Codex or Claude CLI and sign in on this device; Node wrappers are not used",
        ))
    }
    pub(super) fn managed_binding(&self, id: &str) -> Option<(String, gateway::Binding)> {
        let store = self.store.lock().unwrap();
        let s = store.sessions.get(id)?;
        Some((s.agent.clone(), s.binding.clone()?))
    }
    fn session(&self, id: &str) -> Result<Session, Error> {
        self.store
            .lock()
            .unwrap()
            .sessions
            .get(id)
            .cloned()
            .ok_or_else(|| Error::NotFound(crate::display!(agent_errors::CLI_SESSION)))
    }
    fn update(&self, id: &str, change: impl FnOnce(&mut Session)) -> Result<(), Error> {
        let mut store = self.store.lock().unwrap();
        let mut s = store
            .sessions
            .get(id)
            .cloned()
            .ok_or_else(|| Error::NotFound(crate::display!(agent_errors::CLI_SESSION)))?;
        change(&mut s);
        store
            .db
            .execute(
                if s.binding.is_some() {
                    "UPDATE managed_sessions SET data=? WHERE id=?"
                } else {
                    "UPDATE sessions SET data=? WHERE id=?"
                },
                params![serde_json::to_string(&s).map_err(|_| unknown())?, id],
            )
            .map_err(db_error)?;
        store.sessions.insert(id.into(), s);
        Ok(())
    }
    fn item(&self, session: &str, id: &str, body: Value) -> Result<(), Error> {
        let store = self.store.lock().unwrap();
        let data = serde_json::to_string(&body).map_err(|_| unknown())?;
        if data.len() > 4 * 1024 * 1024 {
            return Err(unavailable("CLI journal item exceeds 4 MiB"));
        }
        store.db.execute("INSERT INTO items(session,id,revision,observed,body) VALUES (?,?,1,?,?) ON CONFLICT(session,id) DO UPDATE SET revision=revision+1,observed=excluded.observed,body=excluded.body", params![session,id,now() as i64,data]).map_err(db_error)?;
        Ok(())
    }
    fn items(&self, session: &str) -> Result<Vec<Value>, Error> {
        Self::read_items(&self.store.lock().unwrap(), session)
    }
    /// One journal item's body, without reading the whole session.
    fn item_body(&self, session: &str, id: &str) -> Result<Option<Value>, Error> {
        let store = self.store.lock().unwrap();
        let body: Option<String> = store
            .db
            .query_row(
                "SELECT body FROM items WHERE session=? AND id=?",
                params![session, id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_error)?;
        body.map(|b| serde_json::from_str(&b).map_err(|_| unavailable("CLI journal is corrupt")))
            .transpose()
    }
    fn read_items(store: &Store, session: &str) -> Result<Vec<Value>, Error> {
        let mut q = store.db.prepare("SELECT id,seq,revision,observed,body FROM items WHERE session=? ORDER BY seq LIMIT 10001").map_err(db_error)?;
        let rows = q
            .query_map([session], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(db_error)?;
        let items = rows.map(|row| { let (id,seq,revision,observed,body) = row.map_err(db_error)?;
            let body: Value = serde_json::from_str(&body).map_err(|_| unavailable("CLI journal is corrupt"))?;
            Ok(json!({"itemId":id,"sequence":seq,"revision":revision,"observedAt":observed,"body":body}))
        }).collect::<Result<Vec<_>,Error>>()?;
        if items.len() > 10000 {
            return Err(unavailable("CLI history exceeds the 10000-item limit"));
        }
        Ok(items)
    }
    fn cancel_prompts(&self, id: &str) -> Result<(), Error> {
        self.cancel_request(id, None, None)
    }
    // Recheck under the same lock as a viewer claiming a reply. Cancellation
    // must never overwrite a consumed answer based on an earlier snapshot.
    fn cancel_request(
        &self,
        id: &str,
        key: Option<&str>,
        thread: Option<&str>,
    ) -> Result<(), Error> {
        self.store.lock().unwrap().db.execute(
            "UPDATE items SET body=json_set(body,'$.resolution.state','cancelled'),
               revision=revision+1, observed=?1
             WHERE session=?2 AND (?3 IS NULL OR id=?3)
               AND (?4 IS NULL OR json_extract(body,'$.threadId') IS NULL OR json_extract(body,'$.threadId')=?4)
               AND json_extract(body,'$.resolution.state')='pending'",
            params![now() as i64,id,key,thread],
        ).map_err(db_error)?;
        Ok(())
    }
    pub(super) fn create(
        &self,
        directory: &str,
        agent: &str,
        operation: &str,
        vars: &HashMap<String, String>,
        options: &CreateOptions,
    ) -> Result<String, Error> {
        self.ensure_active()?;
        if operation.is_empty() || operation.len() > 8192 {
            return Err(Error::Invalid(crate::display!(
                agent_errors::INVALID_CLI_CREATION_OPERATION_ID
            )));
        }
        self.program(agent)?;
        if let Some(b) = &options.binding {
            gateway::model_id(b.alias())?;
            gateway::validate(b.alias(), options.trust)?;
            if !vars.is_empty() || b.caller.is_empty() {
                return Err(unavailable("Invalid managed session"));
            }
        }
        if !options.model.is_empty() {
            if !options::valid_value(&options.model) {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::CHOOSE_MODEL_CLI_NAMES
                )));
            }
            if options.binding.is_some() {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::GATEWAY_SESSION_MODEL_GATEWAY_MODEL
                )));
            }
        }
        let env = session_env(vars)?;
        let mode = workspace::permission_mode(agent, &options.permission_mode)?;
        if !options.worktree.is_empty() {
            workspace::check_name(&options.worktree)?;
        }
        if options.trust && agent != "claude" {
            return Err(Error::Invalid(crate::display!(
                agent_errors::FOLDER_TRUST_APPLIES_CLAUDE_SESSIONS_ONLY
            )));
        }
        let path = Path::new(directory);
        if !path.is_absolute() || !path.is_dir() {
            return Err(Error::Invalid(crate::display!(
                agent_errors::CHOOSE_EXISTING_ABSOLUTE_DIRECTORY_TARGET_DEVICE
            )));
        }
        let requested = crate::local_path::canonicalize(path)
            .map_err(|_| unavailable("Directory unavailable"))?
            .to_str()
            .ok_or_else(|| Error::Invalid(crate::display!(agent_errors::DIRECTORY_MUST_UTF_8)))?
            .to_owned();
        let wanted = Wanted {
            operation,
            directory: &requested,
            agent,
            mode: &mode,
            worktree: &options.worktree,
            binding: options.binding.as_ref(),
        };
        let replayed = Self::replayed(&self.store.lock().unwrap(), &wanted)?;
        if let Some(id) = replayed {
            return Ok(self.restore_env(id, env));
        }
        // Prepared outside the store lock: Git and Claude's config lock can
        // each take a moment, and neither needs the journal.
        let cwd = if options.worktree.is_empty() {
            requested.clone()
        } else {
            workspace::worktree(path, &options.worktree)?
                .to_str()
                .ok_or_else(|| {
                    Error::Invalid(crate::display!(agent_errors::WORKTREE_PATH_MUST_UTF_8))
                })?
                .to_owned()
        };
        if options.trust {
            let config =
                workspace::claude_config(vars.get("CLAUDE_CONFIG_DIR").map(String::as_str))?;
            workspace::trust(&config, &cwd)?;
        }
        let mut store = self.store.lock().unwrap();
        // The same operation may have finished on another call meanwhile.
        if let Some(id) = Self::replayed(&store, &wanted)? {
            drop(store);
            return Ok(self.restore_env(id, env));
        }
        let id = random();
        let s = Session {
            id: id.clone(),
            agent: agent.to_owned(),
            cwd,
            provider_id: String::new(),
            scoped_session_id: true,
            stream_message: String::new(),
            generation: String::new(),
            turn: String::new(),
            state: "completed".into(),
            created_at: now(),
            permission_mode: mode,
            worktree: options.worktree.clone(),
            binding: options.binding.clone(),
            retired_model: String::new(),
            usage_model: String::new(),
            usage_tier: String::new(),
            usage_total: None,
            model: options.model.clone(),
            effort: String::new(),
            suggestion: String::new(),
            suggestion_state: String::new(),
            suggestion_turn: String::new(),
            sampling: false,
            claude_blocks: Vec::new(),
            retry: String::new(),
        };
        let tx = store.db.transaction().map_err(db_error)?;
        tx.execute(
            if s.binding.is_some() {
                "INSERT INTO managed_sessions VALUES (?,?)"
            } else {
                "INSERT INTO sessions VALUES (?,?)"
            },
            params![id, serde_json::to_string(&s).map_err(|_| unknown())?],
        )
        .map_err(db_error)?;
        // The requested directory, not the worktree: a replay names that one.
        tx.execute(
            "INSERT INTO creates VALUES (?,?,?,?)",
            params![operation, requested, agent, id],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        store.sessions.insert(id.clone(), s);
        drop(store);
        if !env.is_empty() {
            self.session_env.lock().unwrap().insert(id.clone(), env);
        }
        Ok(id)
    }
    /// The session an earlier create with this operation made, when it asked
    /// for the same thing; a reused operation id asking for anything else is
    /// refused.
    fn replayed(store: &Store, wanted: &Wanted) -> Result<Option<String>, Error> {
        let prior: Option<(String, String, String)> = store
            .db
            .query_row(
                "SELECT directory,agent,session FROM creates WHERE operation=?",
                [wanted.operation],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_error)?;
        let Some((dir, provider, id)) = prior else {
            return Ok(None);
        };
        let same_session = store.sessions.get(&id).is_some_and(|s| {
            s.permission_mode == wanted.mode
                && s.worktree == wanted.worktree
                && s.retired_model.is_empty()
                && s.binding.as_ref() == wanted.binding
        });
        // A create recorded before archived ADR 0443 kept the verbatim spelling.
        let same_dir = crate::local_path::plain_text(&dir) == wanted.directory;
        if same_dir && provider == wanted.agent && same_session {
            Ok(Some(id))
        } else {
            Err(Error::Conflict(crate::display!(
                agent_errors::CREATION_OPERATION_REUSED
            )))
        }
    }
    /// A replayed create answers with the session it already made. Its
    /// environment lives only in memory, so take this call's: after a restart
    /// this is the only chance to restore it, and the ledger has already
    /// refused a replay with a different body.
    fn restore_env(&self, id: String, env: Vec<(String, String)>) -> String {
        if !env.is_empty() {
            self.session_env.lock().unwrap().insert(id.clone(), env);
        }
        id
    }
    async fn process(&self, id: &str) -> Result<Arc<Process>, Error> {
        let mut running = self.running.lock().await;
        if let Some(p) = running.get(id).filter(|p| !p.dead.load(Ordering::Acquire)) {
            return Ok(p.clone());
        }
        if self.stopped.load(Ordering::Acquire) {
            return Err(unavailable("CLI session manager stopped"));
        }
        // Claude: Muster names the conversation before its first child
        // starts and journals the name, so every later child — after an
        // exit, a crash or a restart — resumes it (ADR 0008).
        let s = self.session(id)?;
        let mut fresh = false;
        if s.agent == "claude" && s.provider_id.is_empty() {
            let named = uuid_v4();
            self.update(id, |s| s.provider_id = named)?;
            fresh = true;
        }
        let process = match self.start(id, fresh).await? {
            Some(process) => process,
            // The CLI no longer has a conversation that answered here: its
            // history is gone, and a new one would continue without it.
            None if self.has_conversation(id)? => {
                return Err(unavailable(
                    "Claude Code no longer has this conversation's history, so it cannot be resumed; start a new session",
                ));
            }
            // Named, but no message ever reached the CLI: start it under
            // the same name.
            None => self
                .start(id, true)
                .await?
                .ok_or_else(|| unavailable("Claude Code did not start the conversation"))?,
        };
        running.insert(id.into(), process.clone());
        Ok(process)
    }
    /// One child for the session, initialized. Claude starts its journaled
    /// conversation under that name when `fresh`, and otherwise resumes it;
    /// `None` when the CLI says it has no such conversation to resume.
    async fn start(&self, id: &str, fresh: bool) -> Result<Option<Arc<Process>>, Error> {
        let s = self.session(id)?;
        if !s.retired_model.is_empty() {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::RETIRED_GATEWAY
            )));
        }
        let program = self.program(&s.agent)?;
        let mode = if s.permission_mode.is_empty() {
            "default"
        } else {
            s.permission_mode.as_str()
        };
        let mut args: Vec<String> = if s.agent == "codex" {
            vec!["app-server".into(), "--listen".into(), "stdio://".into()]
        } else {
            [
                "--print",
                "--verbose",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--include-partial-messages",
                "--replay-user-messages",
                "--permission-prompt-tool",
                "stdio",
                "--permission-mode",
                mode,
            ]
            .into_iter()
            .map(str::to_owned)
            .collect()
        };
        let resume = s.agent == "claude" && !fresh;
        if s.agent == "claude" {
            // `--resume` keeps the conversation's ID; `--session-id` refuses
            // one the CLI already has, so it is used only for a new one.
            let flag = if resume { "--resume" } else { "--session-id" };
            args.extend([flag.into(), s.provider_id.clone()]);
        }
        // The journaled choice (ADR 0010); a managed session's gateway names
        // its own model. Values were checked when they were chosen.
        if s.agent == "claude" && s.fixed().is_empty() {
            if options::valid_value(&s.model) {
                args.extend(["--model".into(), s.model.clone()]);
            }
            if options::valid_value(&s.effort) {
                args.extend(["--effort".into(), s.effort.clone()]);
            }
        }
        let env = self
            .session_env
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .unwrap_or_default();
        let path = child_path().await;
        let gateway = if let Some(binding) = &s.binding {
            let broker = self
                .broker
                .get()
                .ok_or_else(|| unavailable("Gateway unavailable"))?;
            Some(Arc::new(
                broker
                    .acquire(
                        &s.agent,
                        binding,
                        self.journal_dir.join("gateway").join(&s.id),
                    )
                    .await?,
            ))
        } else {
            None
        };
        // Claude Code's own next-prompt suggestions (ADR 0010); not on the
        // managed route until it is checked there, and not after the CLI
        // refused the flag.
        let suggest = s.agent == "claude"
            && s.fixed().is_empty()
            && !self.no_prompt_suggestions.load(Ordering::Acquire);
        if suggest {
            args.push("--prompt-suggestions".into());
        }
        let (session, program, path, env, gateway) =
            (&s, &program, path.as_deref(), &env, gateway.as_ref());
        let launch = |args: Vec<String>| async move {
            let process = Process::spawn(
                program,
                &args,
                &session.cwd,
                session.agent == "claude",
                self.owner.clone(),
                id.into(),
                path,
                env,
                gateway,
            )?;
            self.initialize(id, process, resume).await
        };
        let started = match launch(args.clone()).await {
            Err(_) if suggest => {
                // An older CLI exits on an option it does not know.
                args.retain(|a| a != "--prompt-suggestions");
                let started = launch(args).await?;
                self.no_prompt_suggestions.store(true, Ordering::Release);
                started
            }
            result => {
                let started = result?;
                if let Some(process) = &started {
                    process.suggestions.store(suggest, Ordering::Release);
                }
                started
            }
        };
        if let Some(process) = started
            .as_ref()
            .filter(|p| p.suggestions.load(Ordering::Acquire))
        {
            self.pause_unwatched(id, process).await;
        }
        Ok(started)
    }
    /// Initializes a child just started for session `id`; a child that does
    /// not answer is stopped. `None` when a resumed Claude child says it has
    /// no such conversation.
    async fn initialize(
        &self,
        id: &str,
        process: Arc<Process>,
        resume: bool,
    ) -> Result<Option<Arc<Process>>, Error> {
        self.update(id, |s| s.generation = process.generation.clone())?;
        let result = async {
            if !process.claude {
                process
                    .request(
                        "initialize",
                        json!({
                            "clientInfo": {"name":"muster","title":"Muster","version":"0.1.0"},
                            "capabilities": {"experimentalApi":true}
                        }),
                    )
                    .await
                    .inspect(|reply| {
                        *process.version.lock().unwrap() = suggestion::codex_version(
                            reply["userAgent"].as_str().unwrap_or_default(),
                        );
                    })?;
                process
                    .write(json!({"method":"initialized","params":{}}))
                    .await?;
                // The thread waits for the first send (`thread`): reading
                // options needs only an initialized app-server (ADR 0010).
            } else {
                let reply = process
                    .request("initialize", json!({"subtype":"initialize","hooks":{}}))
                    .await?;
                if let Some(models) = reply["models"].as_array() {
                    *process.models.lock().unwrap() = Some(models.clone());
                }
                if let Some(version) = reply["claude_code_version"].as_str() {
                    *process.version.lock().unwrap() = version.to_owned();
                }
            }
            Ok::<_, Error>(())
        }
        .await;
        if let Err(error) = result {
            // A resumed Claude child that finds no conversation reports so
            // and exits; its report is read before its exit is noticed.
            let missing = resume
                && tokio::time::timeout(Duration::from_secs(3), process.ended())
                    .await
                    .is_ok()
                && process.resume_missing.load(Ordering::Acquire);
            process.stop();
            return if missing { Ok(None) } else { Err(error) };
        }
        Ok(Some(process))
    }
    /// Codex: the session's thread on this child, started or resumed once.
    /// Codex saves a thread only with its first turn, so a thread is started
    /// only to send one; reading options never starts one (ADR 0010).
    async fn thread(&self, id: &str, process: &Arc<Process>) -> Result<(), Error> {
        if process.thread.load(Ordering::Acquire) {
            return Ok(());
        }
        let _opening = process.opening.lock().await;
        if process.thread.load(Ordering::Acquire) {
            return Ok(());
        }
        let s = self.session(id)?;
        if let Err(error) = self.open_thread(id, &s, process).await {
            process.stop();
            let mut running = self.running.lock().await;
            if running.get(id).is_some_and(|p| Arc::ptr_eq(p, process)) {
                running.remove(id);
            }
            return Err(error);
        }
        process.thread.store(true, Ordering::Release);
        Ok(())
    }
    async fn open_thread(&self, id: &str, s: &Session, process: &Process) -> Result<(), Error> {
        let mut params = json!({
            "cwd":s.cwd, "approvalPolicy":"on-request", "sandbox":"workspace-write"
        });
        if !s.fixed().is_empty() {
            params["model"] = json!(s.fixed());
            params["modelProvider"] = json!("muster");
        }
        let (reply, resumed) = if s.provider_id.is_empty() {
            (process.request("thread/start", params).await?, false)
        } else {
            let mut resume = params.clone();
            resume["threadId"] = json!(s.provider_id);
            // Muster reads its own journal, not the thread's turns; a long
            // thread's full history in one reply could pass the 8 MiB line
            // bound or the request timeout and fail every resume (ADR 0008).
            resume["excludeTurns"] = json!(true);
            match process.resume(resume, &s.provider_id).await? {
                Some(reply) => (reply, true),
                // A thread that never had a turn was not saved ("no rollout
                // found for thread id"), so it cannot be resumed. With no
                // answer or turn journaled nothing is lost (at most the
                // user's own message of a first turn that never ran): start
                // a new one rather than failing every later send.
                None if !self.has_conversation(id)? => {
                    self.update(id, |s| s.provider_id.clear())?;
                    (process.request("thread/start", params).await?, false)
                }
                None => {
                    return Err(Error::Unavailable(crate::display!(
                        agent_errors::CODEX_HISTORY_MISSING
                    )));
                }
            }
        };
        *process.reported.lock().unwrap() = (
            reply["model"].as_str().unwrap_or_default().to_owned(),
            reply["reasoningEffort"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
        let thread = string(&reply["thread"], "id")?;
        if resumed && thread != s.provider_id {
            return Err(Error::Conflict(crate::display!(
                agent_errors::CODEX_RESUMED_DIFFERENT_THREAD
            )));
        }
        // What the turns of this thread are priced at.
        let (model, tier) = (
            reply["model"].as_str().unwrap_or_default().to_owned(),
            reply["serviceTier"].as_str().unwrap_or_default().to_owned(),
        );
        self.update(id, |s| {
            s.provider_id = thread;
            s.usage_model = model;
            s.usage_tier = tier;
        })?;
        Ok(())
    }
    /// Whether the CLI ever ran a turn of this session: a turn, or any
    /// message but the user's own, which is journaled before the turn is.
    fn has_conversation(&self, id: &str) -> Result<bool, Error> {
        Ok(self.items(id)?.iter().any(|item| {
            let body = &item["body"];
            match body["kind"].as_str() {
                Some("turn") => true,
                Some("message") => body["role"] != "user",
                _ => false,
            }
        }))
    }
    /// Drop every session environment. A session can be prompted again, and
    /// its child respawned, for as long as this runtime lives, so entries are
    /// kept until it shuts down rather than cleared when a child exits.
    fn forget_env(&self) {
        self.session_env.lock().unwrap().clear();
    }
    fn exited(&self, id: &str, generation: &str) {
        if self.session(id).is_ok_and(|s| s.generation == generation) {
            let _ = self.update(id, |s| {
                s.generation.clear();
                s.state = "unknown".into();
                s.turn.clear();
                s.clear_suggestion();
            });
            let _ = self.cancel_prompts(id);
        }
    }
}
use rusqlite::OptionalExtension;
/// One create request, as a replay of it is checked against the journal.
struct Wanted<'a> {
    operation: &'a str,
    directory: &'a str,
    agent: &'a str,
    mode: &'a str,
    worktree: &'a str,
    binding: Option<&'a gateway::Binding>,
}
/// Longest environment this session layer accepts, and the longest value.
/// A provider child needs a handful of task variables; these bound what a
/// caller can push into another process's environment.
const MAX_ENV_ENTRIES: usize = 32;
const MAX_ENV_VALUE: usize = 4096;

/// Validate a session's requested environment.
///
/// Refusals are by name so a caller learns what was wrong. Dynamic-linker
/// variables are refused outright: they change which code *every* binary the
/// child starts will load, which is a different and larger power than running
/// a command inside the session the caller already controls.
/// The PATH a provider child starts with, worked out at each start so a
/// Node switched with nvm since the last one is picked up; see
/// [`program::child_path`]. A session's own `PATH` still replaces it.
#[cfg(unix)]
pub(crate) async fn child_path() -> Option<std::ffi::OsString> {
    let home = std::env::home_dir();
    let nvm = match &home {
        Some(home) => program::nvm_current(home).await,
        None => None,
    };
    program::child_path(
        std::env::var_os("PATH").as_deref(),
        home.as_deref(),
        nvm.as_deref(),
    )
}

#[cfg(not(unix))]
pub(crate) async fn child_path() -> Option<std::ffi::OsString> {
    None
}

fn session_env(map: &HashMap<String, String>) -> Result<Vec<(String, String)>, Error> {
    if map.len() > MAX_ENV_ENTRIES {
        return Err(Error::Invalid(crate::display!(
            agent_errors::ENV_TOO_MANY_ENTRIES,
            max = MAX_ENV_ENTRIES
        )));
    }
    let mut env = Vec::with_capacity(map.len());
    for (name, value) in map {
        let valid_name = !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid_name {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ENV_NAME_PATTERN,
                name = format!("{:?}", name)
            )));
        }
        if name.starts_with("DYLD_") || name.starts_with("LD_") {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ENV_NAME_REDIRECTS_LINKING,
                name = format!("{:?}", name)
            )));
        }
        let text = value;
        if text.len() > MAX_ENV_VALUE {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ENV_VALUE_TOO_LONG,
                name = format!("{:?}", name),
                max = MAX_ENV_VALUE
            )));
        }
        if text.contains('\0') {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ENV_VALUE_HAS_NUL,
                name = format!("{:?}", name)
            )));
        }
        env.push((name.clone(), text.to_owned()));
    }
    // One order, so a replay and a restart build the same child environment.
    env.sort();
    Ok(env)
}

#[cfg(test)]
mod env_tests {
    use super::*;
    fn env(value: Value) -> HashMap<String, String> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn an_empty_environment_is_valid() {
        assert_eq!(session_env(&env(json!({}))).unwrap(), Vec::new());
    }

    #[test]
    fn entries_are_returned_in_one_order() {
        // A replay and a restart must build the same child environment.
        let env =
            session_env(&env(json!({"MULTICA_TOKEN": "t", "MULTICA_AGENT_ID": "a"}))).unwrap();
        assert_eq!(
            env,
            vec![
                ("MULTICA_AGENT_ID".to_owned(), "a".to_owned()),
                ("MULTICA_TOKEN".to_owned(), "t".to_owned()),
            ]
        );
    }

    #[test]
    fn dynamic_linker_names_are_refused_by_name() {
        // These change what every binary the child starts will load, which is
        // a larger power than running a command in the caller's own session.
        for name in ["DYLD_INSERT_LIBRARIES", "LD_PRELOAD", "LD_LIBRARY_PATH"] {
            let error = session_env(&env(json!({name: "/tmp/x"}))).unwrap_err();
            assert!(
                format!("{error:?}").contains("dynamic linking"),
                "{name} should be refused for redirecting dynamic linking, got {error:?}"
            );
        }
        // PATH is allowed: a caller's own session command has to be findable.
        assert!(session_env(&env(json!({"PATH": "/usr/bin"}))).is_ok());
    }

    #[test]
    fn malformed_names_and_values_are_refused() {
        assert!(session_env(&env(json!({"": "v"}))).is_err());
        assert!(session_env(&env(json!({"2COOL": "v"}))).is_err());
        assert!(session_env(&env(json!({"HAS-DASH": "v"}))).is_err());
        assert!(session_env(&env(json!({"OK": "a\0b"}))).is_err());
    }

    #[test]
    fn the_map_and_its_values_are_bounded() {
        let mut many = serde_json::Map::new();
        for index in 0..=MAX_ENV_ENTRIES {
            many.insert(format!("V{index}"), json!("x"));
        }
        assert!(session_env(&env(Value::Object(many))).is_err());
        let long = "x".repeat(MAX_ENV_VALUE + 1);
        assert!(session_env(&env(json!({"OK": long}))).is_err());
    }
}

fn random() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}
/// A random (version 4) UUID, the form Claude Code takes as a session ID.
pub(crate) fn uuid_v4() -> String {
    let mut bytes = rand::random::<[u8; 16]>();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let h = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn unavailable(message: &str) -> Error {
    Error::Unavailable(message.into())
}
fn unknown() -> Error {
    Error::UnknownOutcome(crate::display!(
        agent_errors::CLI_OPERATION_HAS_NO_VERIFIED_RECEIPT
    ))
}
fn db_error(_: rusqlite::Error) -> Error {
    unavailable("CLI session store unavailable")
}
/// How long End process waits for a stopped child to be reaped (ADR 0008):
/// past the 3 seconds the reader gives it before SIGKILL, with margin.
const END_WAIT: Duration = Duration::from_secs(8);

impl NativeRuntime {
    /// Sessions whose live child is in the middle of a turn. A daemon
    /// restart would stop those children (ADR 0021 defers updates for them).
    pub fn running_turns(&self) -> usize {
        self.store
            .lock()
            .unwrap()
            .sessions
            .values()
            .filter(|s| s.state == "running" && !s.generation.is_empty())
            .count()
    }
    pub fn shutdown(&self) {
        self.stopped.store(true, Ordering::Release);
        // Nothing will be spawned again, so the callers' credentials have no
        // further use here.
        self.forget_env();
        if let Some(owner) = self.owner.upgrade() {
            tokio::spawn(async move {
                for (_, p) in owner.running.lock().await.drain() {
                    p.stop();
                }
            });
        }
    }
    fn ensure_active(&self) -> Result<(), Error> {
        if self.stopped.load(Ordering::Acquire) {
            return Err(unavailable("CLI runtime has stopped"));
        }
        Ok(())
    }
    pub(super) fn session_key(&self, id: &str) -> Result<String, Error> {
        Ok(self.key(&self.session(id)?))
    }
    fn key(&self, session: &Session) -> String {
        let namespace = if session.scoped_session_id {
            session.cli().provider
        } else {
            "orca"
        };
        format!(
            "{namespace}:{}:{}",
            hex::encode(&self.runtime),
            hex::encode(&session.id)
        )
    }
    pub(super) fn claude_bindings(&self) -> HashMap<String, String> {
        self.store
            .lock()
            .unwrap()
            .sessions
            .values()
            .filter(|s| s.agent == "claude" && !s.provider_id.is_empty())
            .map(|s| (self.key(s), s.provider_id.clone()))
            .collect()
    }

    pub(super) fn catalog(
        &self,
        claude_titles: Option<&HashMap<String, String>>,
    ) -> Result<Vec<(String, AgentSession)>, Error> {
        self.ensure_active()?;
        let mut store = self.store.lock().unwrap();
        let generation = store.db.total_changes();
        if store
            .evidence
            .as_ref()
            .is_none_or(|(at, _)| *at != generation)
        {
            store.evidence = Some((generation, store.catalog_evidence()?));
        }
        let evidence = &store.evidence.as_ref().unwrap().1;
        Ok(store
            .sessions
            .values()
            .map(|s| {
                let evidence = evidence.get(&s.id);
                let live = !s.generation.is_empty();
                let pending = live
                    && evidence.and_then(|e| e.pending_generation.as_ref()) == Some(&s.generation);
                // What End process checks (ADR 0008): a live child, no turn
                // running and no prompt of any child waiting.
                let endable = live
                    && s.state != "running"
                    && evidence.is_none_or(|e| e.pending_generation.is_none());
                let outcome = evidence
                    .and_then(|e| e.outcome.as_deref())
                    .unwrap_or_default();
                let custom = claude_titles
                    .filter(|_| s.agent == "claude" && !s.provider_id.is_empty())
                    .and_then(|titles| titles.get(&s.provider_id));
                let title = custom.cloned().unwrap_or_else(|| {
                    let directory = Path::new(&s.cwd)
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("CLI session");
                    if !s.retired_model.is_empty() {
                        format!(
                            "{} · {} · {directory} · {}",
                            s.cli().label,
                            s.fixed(),
                            crate::display!(agent_errors::RETIRED_GATEWAY).english
                        )
                    } else if s.fixed().is_empty() {
                        format!("{} · {directory}", s.cli().label)
                    } else {
                        format!("{} · {} · {directory}", s.cli().label, s.fixed())
                    }
                });
                (
                    s.id.clone(),
                    AgentSession {
                        id: self.key(s),
                        title,
                        // Sessions created before archived ADR 0443 kept the verbatim spelling.
                        cwd: crate::local_path::plain_text(&s.cwd),
                        updated_unix: evidence.map_or(s.created_at, |e| e.updated) / 1000,
                        last_turn_outcome: outcome.to_owned(),
                        last_turn_unix: evidence
                            .filter(|_| !outcome.is_empty())
                            .and_then(|e| e.observed)
                            .unwrap_or(0)
                            / 1000,
                        provider: s.cli().provider.into(),
                        mode: "cli".into(),
                        controller: s.cli().provider.into(),
                        process_state: if live { "running" } else { "unknown" }.into(),
                        state: if pending {
                            "waiting_approval"
                        } else if live && s.state == "running" {
                            "running"
                        } else if live
                            && matches!(s.state.as_str(), "completed" | "interrupted" | "idle")
                        {
                            "idle"
                        } else {
                            "unknown"
                        }
                        .into(),
                        launch: crate::launch::MUSTER.into(),
                        // Muster owns this store; archiving never touches it.
                        muster_archivable: true,
                        composer_suggestion: s.shown_suggestion(live).0,
                        composer_suggestion_state: s.shown_suggestion(live).1,
                        process_endable: endable,
                        ..Default::default()
                    },
                )
            })
            .collect())
    }
    /// The suggestion a client may show for session `id` and its state
    /// (ADR 0010); empty while a turn runs or no child is live.
    pub(super) fn suggestion(&self, id: &str) -> (String, String) {
        self.store
            .lock()
            .unwrap()
            .sessions
            .get(id)
            .map(|s| s.shown_suggestion(!s.generation.is_empty()))
            .unwrap_or_default()
    }
    pub(super) fn snapshot(&self, id: &str) -> Result<(String, Vec<Value>), Error> {
        self.ensure_active()?;
        let store = self.store.lock().unwrap();
        let state = store
            .sessions
            .get(id)
            .ok_or_else(|| Error::NotFound(crate::display!(agent_errors::CLI_SESSION)))?
            .state
            .clone();
        Ok((state, Self::read_items(&store, id)?))
    }
    /// Applies one operation under `mutations`. Only End process has an
    /// outcome beyond success: whether it stopped a process (ADR 0008).
    pub(super) async fn apply(
        &self,
        id: &str,
        operation: &str,
        action: Action,
    ) -> Result<Option<Ended>, Error> {
        let _guard = self.mutations.lock().await;
        self.ensure_active()?;
        match action {
            Action::Send(text) => self.send(id, operation, &text).await.map(|()| None),
            Action::Interrupt => self.interrupt(id).await.map(|()| None),
            Action::Respond {
                interaction,
                option,
            } => self
                .respond(id, &interaction, PromptReply::Approval(&option))
                .await
                .map(|()| None),
            Action::Answers {
                interaction,
                answers,
            } => self
                .respond(id, &interaction, PromptReply::Answers(&answers))
                .await
                .map(|()| None),
            Action::EndProcess => self.end_locked(id).await.map(Some),
        }
    }
    /// A turn is running or a prompt waits for an answer: neither a new
    /// message nor End process may act now.
    fn busy(&self, s: &Session) -> Result<bool, Error> {
        Ok(s.state == "running"
            || self
                .items(&s.id)?
                .iter()
                .any(|i| i["body"]["resolution"]["state"] == "pending"))
    }
    /// Ends the child serving session `id`, with `mutations` held, so no
    /// send, answer or options read races it (ADR 0008). Refuses while a
    /// turn runs or a prompt waits, never interrupts and never starts a
    /// child. The conversation stays journaled: the next message resumes
    /// it (ADR 0008).
    async fn end_locked(&self, id: &str) -> Result<Ended, Error> {
        let s = self.session(id)?;
        if self.busy(&s)? {
            return Err(Error::Conflict(crate::display!(
                agent_errors::END_PROCESS_FINISH_TURN_FIRST
            )));
        }
        // The entry leaves `running` before anything is awaited, so the next
        // send starts a new child rather than reusing this one.
        let removed = self.running.lock().await.remove(id);
        let Some(process) = removed.filter(|p| !p.dead.load(Ordering::Acquire)) else {
            // No child can be starting while `mutations` is held, so a
            // generation still journaled names a child that is gone; clear
            // it, or the catalog keeps offering End for nothing.
            if !s.generation.is_empty() {
                self.exited(id, &s.generation);
            }
            return Ok(Ended::NotRunning);
        };
        // `mutations` stays held until the child is reaped, so no send
        // starts a second child for this conversation while it exits. The
        // reader task clears the session's generation before `reaped` fires.
        process.end(END_WAIT).await?;
        Ok(Ended::Stopped)
    }
    /// Ends session `id`'s idle child before Muster archives the session
    /// (ADR 0008, amending archived ADR 0212). A busy session keeps its child and
    /// gets Conflict; a session with no child gets `NotRunning`.
    pub(super) async fn release(&self, id: &str) -> Result<Ended, Error> {
        // A session that journals no generation has no live child:
        // `initialize` records one before a child serves anything, and only
        // the child's exit clears it. Its archive takes no lock, so it never
        // waits for another session's send or model read. A send starting a
        // child for it right now keeps that child, as a busy session's
        // archive does. The `running` map would not do: `process` holds it
        // while any session's child starts, for as long as `initialize`
        // takes.
        if self.session(id)?.generation.is_empty() {
            return Ok(Ended::NotRunning);
        }
        let _guard = self.mutations.lock().await;
        self.ensure_active()?;
        self.end_locked(id).await
    }
    async fn send(&self, id: &str, operation: &str, text: &str) -> Result<(), Error> {
        if text.trim().is_empty() || text.len() > 256 * 1024 {
            return Err(Error::Invalid(crate::display!(
                agent_errors::CLI_MESSAGES_MUST_CONTAIN_TEXT_FIT
            )));
        }
        if self.busy(&self.session(id)?)? {
            return Err(Error::Conflict(crate::display!(
                agent_errors::WAIT_CURRENT_TURN_ANSWER_PROMPT_INTERRUPT
            )));
        }
        let process = self.process(id).await?;
        if self.session(id)?.agent == "codex" {
            self.thread(id, &process).await?;
        }
        let s = self.session(id)?;
        self.item(
            id,
            &format!("user:{operation}"),
            json!({"kind":"message","role":"user","blocks":[{"type":"text","text":text}]}),
        )?;
        self.update(id, |s| {
            s.state = "running".into();
            s.clear_suggestion();
        })?;
        let sent = if s.agent == "codex" {
            let mut params =
                json!({"threadId":s.provider_id,"input":[{"type":"text","text":text}]});
            // Codex keeps a turn's model and effort for later turns too;
            // sending the journaled choice each time also covers a thread
            // resumed after a restart (ADR 0010).
            if s.fixed().is_empty() {
                if !s.model.is_empty() {
                    params["model"] = json!(s.model);
                    // Price this turn at the model it runs on (ADR 0010).
                    let model = s.model.clone();
                    self.update(id, |s| s.usage_model = model)?;
                }
                if !s.effort.is_empty() {
                    params["effort"] = json!(s.effort);
                }
            }
            process
                .request("turn/start", params)
                .await
                .map(|r| r["turn"]["id"].as_str().is_some())
        } else {
            let uuid = uuid_v4();
            process.exchange(format!("echo:{uuid}"), json!({"type":"user","uuid":uuid,"session_id":s.provider_id,"message":{"role":"user","content":[{"type":"text","text":text}]},"parent_tool_use_id":null})).await.map(|_| true)
        };
        if !matches!(sent, Ok(true)) {
            process.stop();
            self.update(id, |s| s.state = "unknown".into())?;
            return match sent {
                Err(Error::Conflict(e)) => Err(Error::Conflict(e)),
                _ => Err(unknown()),
            };
        }
        Ok(())
    }
    /// The session's model and effort choices, after choosing `set` (a model
    /// and/or an effort by name; empty keeps it). Starts the child when it
    /// is not running, since the catalog is the CLI's own, but never a Codex
    /// thread. A managed session's model is fixed and refuses a choice.
    pub(super) async fn options(
        &self,
        id: &str,
        key: &str,
        set: Option<(&str, &str)>,
    ) -> Result<muster_proto::v1::AgentChatOptions, Error> {
        let _guard = self.mutations.lock().await;
        self.ensure_active()?;
        let s = self.session(id)?;
        if !s.fixed().is_empty() {
            if set.is_some_and(|(model, effort)| !model.is_empty() || !effort.is_empty()) {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::GATEWAY_SESSION_KEEPS_MODEL_CHOSEN_WHEN
                )));
            }
            return Ok(options::fixed(key, s.fixed()));
        }
        let process = self.process(id).await?;
        let mut models = self.model_catalog(&s, &process).await?;
        let (reported_model, reported_effort) = self.reported(&s, &process).await?;
        let catalog = models.len();
        options::include_running(&mut models, &s.model, &reported_model);
        let mut model = options::selected(&models, &s.model, &reported_model);
        let mut effort = if s.effort.is_empty() {
            reported_effort
        } else {
            s.effort.clone()
        };
        if let Some((model_name, effort_name)) = set {
            // Every name is checked before anything is written.
            let picked = if model_name.is_empty() {
                None
            } else {
                Some(options::pick(&models, model_name)?)
            };
            let target = picked.or(model);
            let effort_value = if effort_name.is_empty() {
                None
            } else {
                let current = target.ok_or_else(|| {
                    Error::Invalid(crate::display!(agent_errors::CHOOSE_MODEL_BEFORE_EFFORT))
                })?;
                Some(options::pick_effort(current, effort_name)?)
            };
            if let Some(picked) = picked {
                // The effort carries over where the new model offers it.
                // Otherwise it is replaced in the journal and in the CLI
                // alike, since both CLIs keep an effort across a model
                // change, so the next turn runs the effort that is shown.
                let carried = options::carried_effort(picked, &effort);
                let replaced = carried != effort;
                if s.agent == "claude" {
                    process
                        .request(
                            "set_model",
                            json!({"subtype":"set_model","model":picked.value}),
                        )
                        .await?;
                    if replaced && effort_value.is_none() && !carried.is_empty() {
                        process
                            .request(
                                "apply_flag_settings",
                                json!({"subtype":"apply_flag_settings","settings":{"effortLevel":carried}}),
                            )
                            .await?;
                    }
                }
                self.update(id, |s| {
                    s.model = picked.value.clone();
                    if replaced {
                        s.effort = carried.clone();
                    }
                })?;
                effort = carried;
                model = Some(picked);
            }
            if let Some(value) = effort_value {
                if s.agent == "claude" {
                    process
                        .request(
                            "apply_flag_settings",
                            json!({"subtype":"apply_flag_settings","settings":{"effortLevel":value}}),
                        )
                        .await?;
                }
                self.update(id, |s| s.effort = value.clone())?;
                effort = value;
            }
        }
        // A row listed only for the model the session ran (`include_running`)
        // goes once another is chosen: it could no longer be picked.
        let value = model.map(|m| m.value.clone());
        if models.len() > catalog && value.as_deref() != Some(models[catalog].value.as_str()) {
            models.truncate(catalog);
        }
        let model = value.and_then(|v| models.iter().find(|m| m.value == v));
        Ok(options::shown(key, &models, model, &effort))
    }
    /// The model and effort the CLI says it runs: Claude's applied settings;
    /// Codex's thread, or, before the first send starts one, the
    /// configuration a thread would start with.
    async fn reported(&self, s: &Session, process: &Process) -> Result<(String, String), Error> {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        if s.agent == "claude" {
            let reply = process
                .request("get_settings", json!({"subtype":"get_settings"}))
                .await?;
            return Ok((
                text(&reply["applied"]["model"]),
                text(&reply["applied"]["effort"]),
            ));
        }
        if process.thread.load(Ordering::Acquire) {
            return Ok(process.reported.lock().unwrap().clone());
        }
        // An app-server without `config/read` leaves the CLI's default row.
        let config = process
            .request("config/read", json!({"cwd": s.cwd}))
            .await
            .map(|reply| reply["config"].clone())
            .unwrap_or(Value::Null);
        Ok((
            text(&config["model"]),
            text(&config["model_reasoning_effort"]),
        ))
    }
    /// The CLI's model catalog, read once per child.
    async fn model_catalog(
        &self,
        s: &Session,
        process: &Process,
    ) -> Result<Vec<options::Model>, Error> {
        let known = process.models.lock().unwrap().clone();
        let raw = match known {
            Some(raw) => raw,
            None if s.agent == "codex" => {
                let mut data = Vec::new();
                let mut cursor = Value::Null;
                // A handful of pages; the catalog is a picker, not an archive.
                for _ in 0..8 {
                    let reply = process
                        .request("model/list", json!({"cursor":cursor,"includeHidden":false}))
                        .await?;
                    data.extend(reply["data"].as_array().cloned().unwrap_or_default());
                    cursor = reply["nextCursor"].clone();
                    if !cursor.is_string() {
                        break;
                    }
                }
                *process.models.lock().unwrap() = Some(data.clone());
                data
            }
            None => {
                return Err(unavailable(
                    "This Claude Code CLI did not list its models; update it",
                ));
            }
        };
        let models = if s.agent == "codex" {
            options::codex_models(&raw)
        } else {
            options::claude_models(&raw)
        };
        if models.is_empty() {
            return Err(unavailable("The CLI offered no models"));
        }
        Ok(models)
    }
    async fn interrupt(&self, id: &str) -> Result<(), Error> {
        let process = self
            .running
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| unavailable("No live CLI turn"))?;
        let s = self.session(id)?;
        if s.agent == "codex" {
            if s.turn.is_empty() {
                return Err(unavailable("The CLI has not identified an active turn"));
            }
            process
                .request(
                    "turn/interrupt",
                    json!({"threadId":s.provider_id,"turnId":s.turn}),
                )
                .await?;
        } else {
            process
                .request("interrupt", json!({"subtype":"interrupt"}))
                .await?;
        }
        Ok(())
    }
    async fn respond(
        &self,
        id: &str,
        interaction: &str,
        reply: PromptReply<'_>,
    ) -> Result<(), Error> {
        let item = self
            .items(id)?
            .into_iter()
            .find(|item| render::interaction_id(item) == interaction)
            .ok_or_else(|| {
                Error::Conflict(crate::display!(
                    agent_errors::PROMPT_CHANGED_ALREADY_ANSWERED
                ))
            })?;
        let item_id = string(&item, "itemId")?;
        let (_, prompts) = render::project(&self.session_key(id)?, std::slice::from_ref(&item))?;
        let prompt = prompts.first().ok_or_else(|| {
            Error::Conflict(crate::display!(agent_errors::PROMPT_NO_LONGER_ACTIONABLE))
        })?;
        let option = match reply {
            PromptReply::Approval(label) if prompt.kind == "approval" => {
                let options = item["body"]["options"]
                    .as_array()
                    .ok_or_else(super::invalid)?;
                let mut matches = options
                    .iter()
                    .filter(|o| o["label"].as_str() == Some(label));
                let choice = matches
                    .next()
                    .filter(|_| matches.next().is_none())
                    .ok_or_else(|| {
                        Error::Invalid(crate::display!(
                            agent_errors::CHOOSE_ONE_OFFERED_APPROVAL_OPTIONS
                        ))
                    })?;
                Some(string(choice, "id")?)
            }
            PromptReply::Answers(_) if prompt.kind == "question" => None,
            _ => {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::REPLY_DOES_NOT_MATCH_PROMPT
                )));
            }
        };
        let mut body = item["body"].clone();
        if body["async"] == true {
            return self.answer_async(id, &item, reply).await;
        }
        let s = self.session(id)?;
        if body["resolution"]["state"] != "pending" || body["generation"] != s.generation {
            return Err(Error::Conflict(crate::display!(
                agent_errors::PROMPT_CHANGED_PROCESS_ENDED
            )));
        }
        let process = self
            .running
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| unavailable("Prompt process exited"))?;
        if s.generation.is_empty()
            || process.generation != s.generation
            || process.dead.load(Ordering::Acquire)
        {
            return Err(Error::Conflict(crate::display!(
                agent_errors::PROMPT_PROCESS_CHANGED
            )));
        }
        let result = translate::response(&s, &body, option.as_deref(), reply)?;
        // Consume the callback before writing; an ambiguous write cannot enable a second answer.
        body["resolution"]["state"] = json!("resolved");
        body["resolution"]["selectedOptionId"] = json!(option);
        {
            let store = self.store.lock().unwrap();
            let changed = store.db.execute(
                "UPDATE items SET body=?, revision=revision+1, observed=? WHERE session=? AND id=? AND revision=? AND json_extract(body, '$.resolution.state')='pending'",
                params![body.to_string(),now() as i64,id,item_id,item["revision"].as_i64().ok_or_else(unknown)?]
            ).map_err(db_error)?;
            if changed != 1 {
                return Err(Error::Conflict(crate::display!(
                    agent_errors::PROMPT_RESOLVED_CONCURRENTLY
                )));
            }
        }
        process.write(result).await.map_err(|_| unknown())?;
        Ok(())
    }
    /// Answers questions an agent asked without waiting (`delivery:
    /// async`): the answer is the next message of the conversation, so it
    /// needs no waiting child, only an idle session (ADR 0008).
    async fn answer_async(
        &self,
        id: &str,
        item: &Value,
        reply: PromptReply<'_>,
    ) -> Result<(), Error> {
        let item_id = string(item, "itemId")?;
        let mut body = item["body"].clone();
        let later = self.items(id)?.iter().any(|i| {
            i["sequence"].as_i64() > item["sequence"].as_i64()
                && i["itemId"].as_str().is_some_and(|k| k.starts_with("user:"))
        });
        if body["resolution"]["state"] != "open" || later {
            return Err(Error::Conflict(crate::display!(
                agent_errors::QUESTIONS_WERE_ALREADY_ANSWERED
            )));
        }
        let text = translate::async_answer(&body, reply)?;
        self.send(id, &format!("answer:{}", hex::encode(&item_id)), &text)
            .await?;
        body["resolution"]["state"] = json!("resolved");
        self.item(id, &item_id, body)
    }
    /// Journals one provider frame. `Some` is a reply the child needs at
    /// once: an answer to a request Muster cannot put to the person
    /// (ADR 0008).
    fn event(&self, id: &str, generation: &str, frame: &Value) -> Result<Option<Value>, Error> {
        let s = self.session(id)?;
        if s.generation != generation {
            return Ok(None);
        }
        translate::event(self, &s, frame)
    }
}
impl process::Owner for NativeRuntime {
    fn event(&self, id: &str, generation: &str, frame: &Value) -> Result<Option<Value>, Error> {
        NativeRuntime::event(self, id, generation, frame)
    }
    fn exited(&self, id: &str, generation: &str) {
        NativeRuntime::exited(self, id, generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR 0010: a Codex thread journaled without a turn (as an options read
    /// once left one) was never saved, so Codex cannot resume it. With no
    /// conversation journaled the next send starts a new thread; once the
    /// session has one, a refused resume is still an error.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_unsaved_codex_thread_is_replaced_only_before_a_conversation() {
        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cli.py");
        for conversation in [false, true] {
            let journal = tempfile::tempdir().unwrap();
            let cwd = tempfile::tempdir().unwrap();
            let programs = HashMap::from([("codex".into(), fixture.clone())]);
            let runtime = NativeRuntime::with_programs(journal.path(), programs).unwrap();
            let id = runtime
                .create(
                    cwd.path().to_str().unwrap(),
                    "codex",
                    "create",
                    &HashMap::new(),
                    &CreateOptions::default(),
                )
                .unwrap();
            runtime
                .update(&id, |s| s.provider_id = "thread-1".into())
                .unwrap();
            // The user's own message of a first turn that never ran is not
            // a conversation; an answer is.
            runtime
                .item(
                    &id,
                    "user:earlier",
                    json!({"kind":"message","role":"user","blocks":[]}),
                )
                .unwrap();
            if conversation {
                runtime
                    .item(
                        &id,
                        "earlier",
                        json!({"kind":"message","role":"assistant","blocks":[]}),
                    )
                    .unwrap();
            }
            let sent = runtime
                .apply(&id, "send", Action::Send("hello".into()))
                .await;
            let methods: Vec<String> =
                std::fs::read_to_string(cwd.path().join("provider-requests.jsonl"))
                    .unwrap()
                    .lines()
                    .filter_map(|line| {
                        serde_json::from_str::<Value>(line).unwrap()["method"]
                            .as_str()
                            .map(str::to_owned)
                    })
                    .filter(|m| m.starts_with("thread/") || m == "turn/start")
                    .collect();
            if conversation {
                // ADR 0008: said plainly, not as an unknown outcome.
                assert!(
                    matches!(&sent, Err(Error::Unavailable(m)) if m.contains("could not resume")),
                    "{sent:?}"
                );
                assert_eq!(methods, ["thread/resume"]);
                assert_eq!(runtime.session(&id).unwrap().provider_id, "thread-1");
            } else {
                sent.unwrap();
                assert_eq!(methods, ["thread/resume", "thread/start", "turn/start"]);
            }
            // ADR 0008: a resume never asks for the thread's whole history.
            let resume = provider_frames(cwd.path())
                .into_iter()
                .find(|f| f["method"] == "thread/resume")
                .unwrap();
            assert_eq!(resume["params"]["excludeTurns"], true);
            assert_eq!(resume["params"]["threadId"], "thread-1");
            drop(runtime);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_writer_or_ambiguous_refusal_never_replaces_an_empty_thread() {
        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cli.py");
        for (code, message, shown) in [
            (
                -32600,
                "thread thread-1 already has an active writer",
                "Another Codex instance",
            ),
            (
                -32600,
                "no rollout found for thread id thread-11",
                "original session",
            ),
            (
                -32603,
                "no rollout found for thread id thread-1",
                "original session",
            ),
            (-32600, "unexpected private detail", "original session"),
        ] {
            let journal = tempfile::tempdir().unwrap();
            let cwd = tempfile::tempdir().unwrap();
            std::fs::write(
                cwd.path().join("resume-refusal.json"),
                json!({"code":code,"message":message}).to_string(),
            )
            .unwrap();
            let runtime = NativeRuntime::with_programs(
                journal.path(),
                HashMap::from([("codex".into(), fixture.clone())]),
            )
            .unwrap();
            let id = runtime
                .create(
                    cwd.path().to_str().unwrap(),
                    "codex",
                    "create",
                    &HashMap::new(),
                    &CreateOptions::default(),
                )
                .unwrap();
            runtime
                .update(&id, |s| s.provider_id = "thread-1".into())
                .unwrap();
            let sent = runtime.apply(&id, "op", Action::Send("hello".into())).await;
            assert!(
                matches!(&sent, Err(Error::Conflict(m)) if m.contains(shown) && !m.contains(message)),
                "{sent:?}"
            );
            assert_eq!(runtime.session(&id).unwrap().provider_id, "thread-1");
            assert!(runtime.items(&id).unwrap().is_empty());
            assert!(
                !provider_frames(cwd.path())
                    .iter()
                    .any(|f| f["method"] == "turn/start" || f["method"] == "thread/start")
            );
            runtime.shutdown();
        }
    }

    #[cfg(unix)]
    fn provider_frames(cwd: &Path) -> Vec<Value> {
        std::fs::read_to_string(cwd.join("provider-requests.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// The `--session-id`/`--resume` pair each Claude child was started with.
    #[cfg(unix)]
    fn claude_children(cwd: &Path) -> Vec<(String, String)> {
        provider_frames(cwd)
            .iter()
            .filter_map(|f| f["argv"].as_array())
            .map(|argv| {
                let argv: Vec<&str> = argv.iter().filter_map(Value::as_str).collect();
                let pair = argv
                    .windows(2)
                    .find(|p| p[0] == "--session-id" || p[0] == "--resume")
                    .expect("every Claude child names its conversation");
                (pair[0].to_owned(), pair[1].to_owned())
            })
            .collect()
    }

    #[cfg(unix)]
    fn claude_runtime(journal: &Path) -> Arc<NativeRuntime> {
        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cli.py");
        NativeRuntime::with_programs(journal, HashMap::from([("claude".into(), fixture)])).unwrap()
    }

    fn failed_turns(runtime: &NativeRuntime, id: &str) -> usize {
        runtime
            .items(id)
            .unwrap()
            .iter()
            .filter(|i| i["body"]["kind"] == "turn" && i["body"]["state"] == "failed")
            .count()
    }

    /// ADR 0008: a Claude session is named, and the name journaled, when
    /// its first child starts. A child that never got a message left no
    /// conversation, so the CLI cannot resume it: the next child starts it
    /// under the same name, and the CLI's report is not journaled as a turn.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_claude_conversation_that_never_got_a_message_starts_under_its_name() {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = claude_runtime(journal.path());
        let id = runtime
            .create(
                cwd.path().to_str().unwrap(),
                "claude",
                "create",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        // Reading options starts a child and sends it nothing.
        let first = runtime.process(&id).await.unwrap();
        let named = runtime.session(&id).unwrap().provider_id;
        assert_eq!(named.len(), 36);
        assert_eq!(&named[14..15], "4", "a version 4 UUID: {named}");
        first.stop();
        first.ended().await;
        runtime
            .apply(&id, "send", Action::Send("hello".into()))
            .await
            .unwrap();
        let flag = |f: &str| (f.to_owned(), named.clone());
        assert_eq!(
            claude_children(cwd.path()),
            [flag("--session-id"), flag("--resume"), flag("--session-id")]
        );
        assert_eq!(runtime.session(&id).unwrap().provider_id, named);
        assert_eq!(failed_turns(&runtime, &id), 0);
        drop(runtime);
    }

    /// ADR 0008: once Claude has answered in a session, a conversation the
    /// CLI no longer has (its transcript was removed) is not silently
    /// replaced by a new one: the send is refused, saying why, and nothing
    /// is journaled.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_claude_conversation_whose_history_is_gone_is_not_replaced() {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = claude_runtime(journal.path());
        let id = runtime
            .create(
                cwd.path().to_str().unwrap(),
                "claude",
                "create",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        let named = "3f0c3a6e-1111-4222-8333-444455556666";
        runtime
            .update(&id, |s| s.provider_id = named.into())
            .unwrap();
        runtime
            .item(
                &id,
                "earlier",
                json!({"kind":"message","role":"assistant","blocks":[]}),
            )
            .unwrap();
        let before = runtime.items(&id).unwrap().len();
        let sent = runtime
            .apply(&id, "send", Action::Send("hello".into()))
            .await;
        assert!(
            matches!(&sent, Err(Error::Unavailable(m)) if m.contains("no longer has")),
            "{sent:?}"
        );
        assert_eq!(
            claude_children(cwd.path()),
            [("--resume".to_owned(), named.to_owned())]
        );
        assert_eq!(runtime.session(&id).unwrap().provider_id, named);
        assert_eq!(runtime.items(&id).unwrap().len(), before);
        drop(runtime);
    }

    /// ADR 0010: a Codex turn run on a chosen model is priced
    /// at that model, not at the one the thread reported when it opened.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_codex_turn_is_priced_at_its_chosen_model() {
        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cli.py");
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let programs = HashMap::from([("codex".into(), fixture)]);
        let runtime = NativeRuntime::with_programs(journal.path(), programs).unwrap();
        let id = runtime
            .create(
                cwd.path().to_str().unwrap(),
                "codex",
                "create",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        runtime.update(&id, |s| s.model = "model-b".into()).unwrap();
        runtime
            .apply(&id, "send", Action::Send("hello".into()))
            .await
            .unwrap();
        assert_eq!(runtime.session(&id).unwrap().usage_model, "model-b");
        drop(runtime);
    }

    /// ADR 0010: a choice the catalog dropped is listed while it is the
    /// session's model, and no longer once another is chosen.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_dropped_choice_is_listed_until_another_is_chosen() {
        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cli.py");
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let programs = HashMap::from([("codex".into(), fixture)]);
        let runtime = NativeRuntime::with_programs(journal.path(), programs).unwrap();
        let id = runtime
            .create(
                cwd.path().to_str().unwrap(),
                "codex",
                "create",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        runtime.update(&id, |s| s.model = "model-x".into()).unwrap();
        let names = |shown: &muster_proto::v1::AgentChatOptions| {
            shown
                .models
                .iter()
                .map(|m| (m.name.clone(), m.selected))
                .collect::<Vec<_>>()
        };
        let shown = runtime.options(&id, "k", None).await.unwrap();
        assert_eq!(
            names(&shown),
            [
                ("Model A".to_string(), false),
                ("Model B".to_string(), false),
                ("model-x".to_string(), true)
            ]
        );
        let chosen = runtime
            .options(&id, "k", Some(("Model A", "")))
            .await
            .unwrap();
        assert_eq!(
            names(&chosen),
            [
                ("Model A".to_string(), true),
                ("Model B".to_string(), false)
            ]
        );
        drop(runtime);
    }

    /// The pid each fixture child logged as it started, oldest first.
    #[cfg(unix)]
    fn child_pids(cwd: &Path) -> Vec<i32> {
        provider_frames(cwd)
            .iter()
            .filter_map(|f| f["pid"].as_i64())
            .map(|pid| pid as i32)
            .collect()
    }

    /// Whether a process this test started is still there. Only the
    /// fixture's own children are ever asked about.
    #[cfg(unix)]
    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// Whether a child this test started is gone within moments of End.
    #[cfg(unix)]
    async fn gone(pid: i32) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while alive(pid) {
            if std::time::Instant::now() > deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    }

    /// Whether the catalog offers End process for session `id`.
    #[cfg(unix)]
    fn endable(runtime: &NativeRuntime, id: &str) -> bool {
        runtime
            .catalog(None)
            .unwrap()
            .into_iter()
            .find(|(remote, _)| remote == id)
            .unwrap()
            .1
            .process_endable
    }

    /// Refreshes session `key` until it waits on a prompt.
    #[cfg(unix)]
    async fn waiting_prompt(
        source: &crate::cli::Source,
        key: &str,
    ) -> muster_proto::v1::PendingInteraction {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            source.refresh(key).await.unwrap();
            if let Some(prompt) = source.pending(key).first() {
                return prompt.clone();
            }
            assert!(std::time::Instant::now() < deadline, "no prompt arrived");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until the journal shows session `id`'s turn completed.
    #[cfg(unix)]
    async fn completed(runtime: &NativeRuntime, id: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while runtime.session(id).unwrap().state != "completed" {
            assert!(
                std::time::Instant::now() < deadline,
                "the turn never completed"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// ADR 0008: End process stops an idle child Muster owns, and only an
    /// idle one: a waiting prompt refuses it and leaves the child alone.
    /// The conversation stays journaled, a second End finds nothing to
    /// stop and starts nothing, and the next message resumes the
    /// conversation in a new child (ADR 0008).
    #[cfg(unix)]
    #[tokio::test]
    async fn end_process_stops_an_idle_child_and_the_next_message_resumes_it() {
        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cli.py");
        for agent in ["codex", "claude"] {
            let journal = tempfile::tempdir().unwrap();
            let cwd = tempfile::tempdir().unwrap();
            let programs = HashMap::from([(agent.to_owned(), fixture.clone())]);
            let runtime = NativeRuntime::with_programs(journal.path(), programs).unwrap();
            let (events, _) = tokio::sync::broadcast::channel(64);
            let source = crate::cli::Source::new(runtime.clone(), events);
            let key = source
                .create(
                    cwd.path().to_str().unwrap(),
                    agent,
                    "create",
                    &HashMap::new(),
                )
                .await
                .unwrap();
            let id = source.entry(&key).unwrap().remote;
            source
                .operation(&key, "send", Action::Send("hello".into()))
                .await
                .unwrap();
            let prompt = waiting_prompt(&source, &key).await;
            let [first] = child_pids(cwd.path())[..] else {
                panic!("{agent}: one child serves the turn");
            };
            source.discover().await.unwrap();
            assert!(!source.session(&key).unwrap().process_endable, "{agent}");
            let refused = source
                .operation(&key, "end-waiting", Action::EndProcess)
                .await;
            assert!(
                matches!(&refused, Err(Error::Conflict(m)) if m.contains("answer its prompt")),
                "{agent}: {refused:?}"
            );
            assert!(alive(first), "{agent}");
            source
                .operation(
                    &key,
                    "approve",
                    Action::Respond {
                        interaction: prompt.id,
                        option: "Allow once".into(),
                    },
                )
                .await
                .unwrap();
            completed(&runtime, &id).await;
            source.discover().await.unwrap();
            let row = source.session(&key).unwrap();
            assert_eq!(
                (row.state.as_str(), row.process_endable),
                ("idle", true),
                "{agent}"
            );
            // A refresh that sees a turn withdraws the offer before the
            // next discovery does.
            runtime.update(&id, |s| s.state = "running".into()).unwrap();
            source.refresh(&key).await.unwrap();
            assert!(!source.session(&key).unwrap().process_endable, "{agent}");
            runtime
                .update(&id, |s| s.state = "completed".into())
                .unwrap();
            source.discover().await.unwrap();
            assert!(source.session(&key).unwrap().process_endable, "{agent}");
            // One that cannot tell the last turn's state, as after a
            // restart, leaves the offer to discovery.
            runtime.update(&id, |s| s.state = "unknown".into()).unwrap();
            source.refresh(&key).await.unwrap();
            assert!(source.session(&key).unwrap().process_endable, "{agent}");
            runtime
                .update(&id, |s| s.state = "completed".into())
                .unwrap();

            assert_eq!(
                source
                    .operation(&key, "end", Action::EndProcess)
                    .await
                    .unwrap(),
                "stopped",
                "{agent}"
            );
            assert!(gone(first).await, "{agent}: the child outlived End");
            assert!(runtime.session(&id).unwrap().generation.is_empty());
            assert!(!runtime.running.lock().await.contains_key(&id));
            let row = source.session(&key).unwrap();
            assert!(!row.process_endable, "{agent}");
            assert_eq!(row.process_state, "unknown", "{agent}");
            assert_eq!(
                source
                    .operation(&key, "end-again", Action::EndProcess)
                    .await
                    .unwrap(),
                "not_running",
                "{agent}"
            );
            assert_eq!(
                child_pids(cwd.path()),
                [first],
                "{agent}: End started a child"
            );

            source
                .operation(&key, "send-again", Action::Send("again".into()))
                .await
                .unwrap();
            waiting_prompt(&source, &key).await;
            let pids = child_pids(cwd.path());
            assert_eq!(pids.len(), 2, "{agent}");
            assert!(alive(pids[1]), "{agent}");
            if agent == "codex" {
                let threads: Vec<String> = provider_frames(cwd.path())
                    .iter()
                    .filter_map(|f| f["method"].as_str())
                    .filter(|m| m.starts_with("thread/"))
                    .map(str::to_owned)
                    .collect();
                assert_eq!(threads, ["thread/start", "thread/resume"]);
            } else {
                let named = runtime.session(&id).unwrap().provider_id;
                assert_eq!(
                    claude_children(cwd.path()),
                    [
                        ("--session-id".to_owned(), named.clone()),
                        ("--resume".to_owned(), named)
                    ]
                );
            }
            drop(source);
            drop(runtime);
        }
    }

    /// ADR 0008: End never starts a child and never interrupts a running
    /// turn. A child that only read the model catalog runs no turn, so it
    /// may be ended, also when the journal no longer knows the last turn's
    /// state, as after a restart.
    #[cfg(unix)]
    #[tokio::test]
    async fn end_process_never_starts_a_child_and_waits_for_a_running_turn() {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = claude_runtime(journal.path());
        let id = runtime
            .create(
                cwd.path().to_str().unwrap(),
                "claude",
                "create",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        assert_eq!(
            runtime
                .apply(&id, "end-none", Action::EndProcess)
                .await
                .unwrap(),
            Some(Ended::NotRunning)
        );
        assert!(claude_children(cwd.path()).is_empty());
        assert!(runtime.running.lock().await.is_empty());
        assert!(!endable(&runtime, &id));

        runtime.update(&id, |s| s.state = "unknown".into()).unwrap();
        runtime.options(&id, "key", None).await.unwrap();
        let [pid] = child_pids(cwd.path())[..] else {
            panic!("the model read starts one child");
        };
        assert!(endable(&runtime, &id));

        runtime.update(&id, |s| s.state = "running".into()).unwrap();
        assert!(!endable(&runtime, &id));
        let refused = runtime.apply(&id, "end-running", Action::EndProcess).await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
        assert!(alive(pid));
        assert!(!runtime.session(&id).unwrap().generation.is_empty());

        runtime
            .update(&id, |s| s.state = "completed".into())
            .unwrap();
        assert_eq!(
            runtime.apply(&id, "end", Action::EndProcess).await.unwrap(),
            Some(Ended::Stopped)
        );
        assert!(gone(pid).await);
        assert!(!endable(&runtime, &id));
        assert_eq!(child_pids(cwd.path()), [pid]);
        drop(runtime);
    }

    /// ADR 0008: End takes the same lock as a send or a model read, so it
    /// waits for one in progress, and a send and an End never act on one
    /// child at once: whichever goes second sees what the first left, and
    /// the child serving the turn is alive either way.
    #[cfg(unix)]
    #[tokio::test]
    async fn end_process_and_a_send_take_turns() {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = claude_runtime(journal.path());
        let id = runtime
            .create(
                cwd.path().to_str().unwrap(),
                "claude",
                "create",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        runtime.options(&id, "key", None).await.unwrap();
        let [pid] = child_pids(cwd.path())[..] else {
            panic!("the model read starts one child");
        };
        {
            let held = runtime.mutations.lock().await;
            let ending = runtime.apply(&id, "end", Action::EndProcess);
            tokio::pin!(ending);
            assert!(
                tokio::time::timeout(Duration::from_millis(200), &mut ending)
                    .await
                    .is_err()
            );
            assert!(alive(pid));
            drop(held);
            assert_eq!(ending.await.unwrap(), Some(Ended::Stopped));
        }
        assert!(gone(pid).await);
        drop(runtime);

        for end_first in [false, true] {
            let journal = tempfile::tempdir().unwrap();
            let cwd = tempfile::tempdir().unwrap();
            let runtime = claude_runtime(journal.path());
            let id = runtime
                .create(
                    cwd.path().to_str().unwrap(),
                    "claude",
                    "create",
                    &HashMap::new(),
                    &CreateOptions::default(),
                )
                .unwrap();
            runtime.options(&id, "key", None).await.unwrap();
            let send = runtime.apply(&id, "send", Action::Send("hello".into()));
            let end = runtime.apply(&id, "end", Action::EndProcess);
            let (sent, ended) = if end_first {
                let (ended, sent) = tokio::join!(end, send);
                (sent, ended)
            } else {
                tokio::join!(send, end)
            };
            assert_eq!(sent.unwrap(), None);
            let named = runtime.session(&id).unwrap().provider_id;
            let flag = |f: &str| (f.to_owned(), named.clone());
            if end_first {
                assert_eq!(ended.unwrap(), Some(Ended::Stopped));
                // The send started the conversation in a new child.
                assert_eq!(
                    claude_children(cwd.path()),
                    [flag("--session-id"), flag("--resume"), flag("--session-id")]
                );
            } else {
                assert!(matches!(ended, Err(Error::Conflict(_))), "{ended:?}");
                assert_eq!(claude_children(cwd.path()), [flag("--session-id")]);
            }
            let process = runtime.running.lock().await.get(&id).cloned().unwrap();
            assert!(!process.dead.load(Ordering::Acquire));
            assert_eq!(runtime.session(&id).unwrap().generation, process.generation);
            assert!(alive(*child_pids(cwd.path()).last().unwrap()));
            drop(process);
            drop(runtime);
        }
    }

    /// ADR 0008: a child whose last handle goes before its reader task
    /// runs, as when a failed send stops the child it just started and
    /// drops it, still clears the session's generation, so the catalog
    /// offers no End for a child that is gone. On this single-threaded
    /// runtime nothing else runs between the stop and the drop.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_child_dropped_before_its_reader_runs_is_not_offered_to_end() {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = claude_runtime(journal.path());
        let id = runtime
            .create(
                cwd.path().to_str().unwrap(),
                "claude",
                "create",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        let process = runtime.process(&id).await.unwrap();
        let [pid] = child_pids(cwd.path())[..] else {
            panic!("one child starts");
        };
        assert!(endable(&runtime, &id));
        let entry = runtime.running.lock().await.remove(&id).unwrap();
        drop(entry);
        process.stop();
        drop(process);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !runtime.session(&id).unwrap().generation.is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "the generation of a dropped child stayed"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!endable(&runtime, &id));
        assert!(gone(pid).await, "the dropped child outlived it");
        assert_eq!(
            runtime.apply(&id, "end", Action::EndProcess).await.unwrap(),
            Some(Ended::NotRunning)
        );
        assert_eq!(child_pids(cwd.path()), [pid]);
        drop(runtime);
    }

    /// ADR 0008: End finding no child clears a generation journaled for
    /// one that is gone, so the catalog stops offering End; it signals and
    /// starts nothing.
    #[cfg(unix)]
    #[tokio::test]
    async fn end_process_clears_the_generation_of_a_child_that_is_gone() {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = claude_runtime(journal.path());
        let id = runtime
            .create(
                cwd.path().to_str().unwrap(),
                "claude",
                "create",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        runtime
            .update(&id, |s| {
                s.generation = "gone".into();
                s.state = "completed".into();
            })
            .unwrap();
        assert!(endable(&runtime, &id));
        assert_eq!(
            runtime.apply(&id, "end", Action::EndProcess).await.unwrap(),
            Some(Ended::NotRunning)
        );
        assert!(runtime.session(&id).unwrap().generation.is_empty());
        assert!(!endable(&runtime, &id));
        assert!(child_pids(cwd.path()).is_empty());
        assert!(runtime.running.lock().await.is_empty());
        drop(runtime);
    }

    /// ADR 0008: Muster's archive of a session with no child takes no lock,
    /// so it never waits for another session's send or model read. One
    /// with a live child waits its turn and ends it.
    #[cfg(unix)]
    #[tokio::test]
    async fn releasing_a_session_with_no_child_waits_for_nothing() {
        let journal = tempfile::tempdir().unwrap();
        let (none_cwd, live_cwd) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let runtime = claude_runtime(journal.path());
        let create = |cwd: &Path, op: &str| {
            runtime
                .create(
                    cwd.to_str().unwrap(),
                    "claude",
                    op,
                    &HashMap::new(),
                    &CreateOptions::default(),
                )
                .unwrap()
        };
        let none = create(none_cwd.path(), "create-none");
        let live = create(live_cwd.path(), "create-live");
        runtime.options(&live, "key", None).await.unwrap();
        let [pid] = child_pids(live_cwd.path())[..] else {
            panic!("the model read starts one child");
        };
        let held = runtime.mutations.lock().await;
        let released = tokio::time::timeout(Duration::from_millis(500), runtime.release(&none))
            .await
            .expect("a session with no child waited for the lock");
        assert_eq!(released.unwrap(), Ended::NotRunning);
        let ending = runtime.release(&live);
        tokio::pin!(ending);
        assert!(
            tokio::time::timeout(Duration::from_millis(200), &mut ending)
                .await
                .is_err()
        );
        assert!(alive(pid));
        drop(held);
        assert_eq!(ending.await.unwrap(), Ended::Stopped);
        assert!(gone(pid).await);
        assert!(child_pids(none_cwd.path()).is_empty());
    }

    #[test]
    fn one_owner_per_store() {
        let dir = tempfile::tempdir().unwrap();
        let first = NativeRuntime::open(dir.path()).unwrap();
        assert!(NativeRuntime::open(dir.path()).is_err());
        drop(first);
        assert!(NativeRuntime::open(dir.path()).is_ok());
    }
    #[tokio::test]
    async fn catalog_uses_bound_claude_titles_across_refresh_and_reopen() {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let programs = HashMap::from([("claude".into(), std::env::current_exe().unwrap())]);
        let runtime = NativeRuntime::with_programs(journal.path(), programs).unwrap();
        let create = |operation| {
            runtime
                .create(
                    cwd.path().to_str().unwrap(),
                    "claude",
                    operation,
                    &HashMap::new(),
                    &CreateOptions::default(),
                )
                .unwrap()
        };
        let first = create("first");
        let second = create("second");
        let unbound = create("unbound");
        runtime
            .update(&first, |s| {
                s.provider_id = "provider-a".into();
                s.scoped_session_id = false;
            })
            .unwrap();
        runtime
            .update(&second, |s| s.provider_id = "provider-b".into())
            .unwrap();
        runtime
            .item(
                &first,
                "turn:old",
                json!({"kind":"turn","state":"completed"}),
            )
            .unwrap();
        runtime
            .item(
                &second,
                "turn:old",
                json!({"kind":"turn","state":"completed"}),
            )
            .unwrap();
        runtime
            .item(&second, "user:new", json!({"kind":"message","role":"user"}))
            .unwrap();
        let keys = [&first, &second, &unbound].map(|id| runtime.session_key(id).unwrap());
        drop(runtime);

        let runtime = NativeRuntime::open(journal.path()).unwrap();
        let (events, mut rx) = tokio::sync::broadcast::channel(8);
        let source = crate::cli::Source::new(runtime.clone(), events);
        let fallback = format!(
            "Claude Code CLI · {}",
            cwd.path().file_name().unwrap().to_str().unwrap()
        );
        let mut titles = HashMap::from([
            ("provider-a".into(), "First review".into()),
            ("provider-b".into(), "Second review".into()),
        ]);
        source.discover_with_titles(Some(&titles)).await.unwrap();
        assert!(matches!(rx.try_recv(), Ok(crate::Event::ListChanged)));
        source.discover_with_titles(Some(&titles)).await.unwrap();
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        let completed = source.session(&keys[0]).unwrap();
        assert_eq!(completed.last_turn_outcome, "completed");
        assert!(completed.last_turn_unix > 0);
        assert_eq!(completed.process_state, "unknown");
        assert!(
            source
                .session(&keys[1])
                .unwrap()
                .last_turn_outcome
                .is_empty()
        );
        let names = || keys.clone().map(|key| source.session(&key).unwrap().title);
        assert_eq!(names(), ["First review", "Second review", &fallback]);
        titles.insert("provider-a".into(), "Renamed review".into());
        titles.remove("provider-b");
        source.discover_with_titles(Some(&titles)).await.unwrap();
        source.discover().await.unwrap();
        assert_eq!(names(), ["Renamed review", &fallback, &fallback]);
        assert!(matches!(rx.try_recv(), Ok(crate::Event::ListChanged)));
        assert!(rx.try_recv().is_err());
        runtime
            .item(
                &first,
                "turn:old",
                json!({"kind":"turn","state":"interrupted"}),
            )
            .unwrap();
        source.discover_with_titles(Some(&titles)).await.unwrap();
        assert_eq!(
            source.session(&keys[0]).unwrap().last_turn_outcome,
            "interrupted"
        );
        assert!(matches!(rx.try_recv(), Ok(crate::Event::ListChanged)));
        runtime
            .update(&unbound, |s| s.provider_id = "new-binding".into())
            .unwrap();
        source.discover_with_titles(Some(&titles)).await.unwrap();
        assert!(matches!(rx.try_recv(), Ok(crate::Event::ListChanged)));
    }
    #[tokio::test]
    #[ignore = "requires installed native Codex and Claude CLIs"]
    async fn installed_native_cli_handshakes_without_inference() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let rt = NativeRuntime::open(dir.path()).unwrap();
        for agent in ["codex", "claude"] {
            let home = tempfile::tempdir().unwrap();
            let variable = if agent == "codex" {
                "CODEX_HOME"
            } else {
                "CLAUDE_CONFIG_DIR"
            };
            let vars = HashMap::from([(
                variable.to_owned(),
                home.path().to_str().unwrap().to_owned(),
            )]);
            let id = rt
                .create(
                    cwd.path().to_str().unwrap(),
                    agent,
                    agent,
                    &vars,
                    &CreateOptions::default(),
                )
                .unwrap();
            let p = rt
                .process(&id)
                .await
                .unwrap_or_else(|e| panic!("{agent} handshake: {e}"));
            assert!(!p.dead.load(Ordering::Acquire));
            p.stop();
        }
        rt.shutdown();
    }
    /// ADR 0008 against the installed Claude Code, without inference: a
    /// conversation named by a child that got no message is not on disk, so
    /// the CLI refuses `--resume` and the runtime starts it under its name;
    /// once the session has an answer, the same refusal is reported instead.
    #[tokio::test]
    #[ignore = "requires an installed native Claude CLI"]
    async fn installed_claude_resume_refusal_is_recognized_without_inference() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let rt = NativeRuntime::open(dir.path()).unwrap();
        let vars = HashMap::from([(
            "CLAUDE_CONFIG_DIR".to_owned(),
            home.path().to_str().unwrap().to_owned(),
        )]);
        let id = rt
            .create(
                cwd.path().to_str().unwrap(),
                "claude",
                "claude",
                &vars,
                &CreateOptions::default(),
            )
            .unwrap();
        let first = rt.process(&id).await.unwrap();
        let named = rt.session(&id).unwrap().provider_id;
        first.stop();
        first.ended().await;
        let second = rt
            .process(&id)
            .await
            .unwrap_or_else(|e| panic!("start under the same name: {e}"));
        assert!(!second.dead.load(Ordering::Acquire));
        assert_eq!(rt.session(&id).unwrap().provider_id, named);
        second.stop();
        second.ended().await;
        rt.item(
            &id,
            "earlier",
            json!({"kind":"message","role":"assistant","blocks":[]}),
        )
        .unwrap();
        match rt.process(&id).await {
            Err(Error::Unavailable(m)) if m.contains("no longer has") => {}
            other => panic!("expected the lost-history refusal, got {:?}", other.err()),
        }
        assert_eq!(failed_turns(&rt, &id), 0);
        rt.shutdown();
    }
}

#[derive(Clone, Copy)]
enum PromptReply<'a> {
    Approval(&'a str),
    Answers(&'a [QuestionAnswer]),
}
