//! The C ABI of the macOS Endpoint Security extension (ADR 0023), declared
//! in `include/muster_fileguard.h`.
//!
//! The extension is a separate root process launched by the system, not an
//! app shell, so it does not use muster-ffi's message ABI. It links this
//! static library and keeps only what the operating system alone can do:
//! the Endpoint Security client, its XPC listener, the caller's signature
//! and account. Everything else is here: reading and atomically replacing
//! the stored rule set in the extension's root-owned directory, who may
//! change it, compiling it, the decision for every event, the watch list,
//! recent deny/audit records and the status the app shows.
//!
//! Every exported function catches panics; a decision that cannot be made
//! is [`Verdict::FAIL_OPEN`].

use std::collections::VecDeque;
use std::ffi::{CStr, c_char};
use std::fs::{self, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use muster_fileguard::{
    Ancestry, Caller, ClientState, Compiled, Decision, DroppedRule, Event, EventKind, EventRecord,
    ExtensionStatus, Identity, Lineage, MAX_DEPTH, MAX_EVENTS, Mode, Operation, Owner,
    POLICY_FILE_NAME, Pid, Process, Role, Rule, RuleSet, Scope, Stats, Target, TargetList, Verdict,
    within,
};

mod plist;

/// The stored rule set inside the extension's directory.
pub const RULES_FILE: &str = "rules.json";
/// The account that manages the rules (`muster_fileguard::Owner`), next to
/// them.
pub const OWNER_FILE: &str = "owner.json";
/// Present while a configuration profile forces the rules (ADR 0023): the
/// stored rules are the profile's, and go with it. Empty while the profile
/// carries them itself; the policy file's path while it names one.
pub const MANAGED_FILE: &str = "managed";
/// The largest policy file read.
const MAX_POLICY_FILE: u64 = 4 << 20;
/// The most files one event names (rename, link, clone, copy, exchange: 2).
const MAX_TARGETS: usize = 4;
/// How long `apply` and `check_roots` wait for the scan of process roots,
/// which can hang on a process whose directory is on a dead network volume.
const ROOT_SCAN_WAIT: Duration = Duration::from_secs(2);

/// Every process whose root directory is not `/`. May block: it runs on a
/// thread of its own, and keeps the pid whose root it is reading in the cell
/// it is given, so that a scan that hangs can name it.
pub type ReadRoots = dyn Fn(&AtomicI32) -> Vec<ProcessRoot> + Send + Sync;
/// The file systems mounted now, as the system last recorded them: never
/// waits for one (`getfsstat` with `MNT_NOWAIT`).
pub type ReadMounts = dyn Fn() -> Vec<Mount> + Send + Sync;
/// Every running process the process table shows, for the process tree.
pub type ReadProcesses = dyn Fn() -> Vec<Running> + Send + Sync;

/// What the engine asks the system, replaced in tests.
pub struct System {
    /// The startup disk's Data volume device, read once at start.
    pub startup: Vec<Vec<u8>>,
    pub roots: Arc<ReadRoots>,
    pub mounts: Box<ReadMounts>,
    pub processes: Box<ReadProcesses>,
}

impl System {
    /// This Mac.
    pub fn host() -> System {
        System {
            startup: startup_volumes(),
            roots: Arc::new(process_roots),
            mounts: Box::new(system_mounts),
            processes: Box::new(running_processes),
        }
    }
}

/// A process running when the process tree started (ADR 0023).
#[derive(Clone, Debug)]
pub struct Running {
    pub pid: i32,
    pub parent: i32,
    /// When it started, in microseconds: a parent starts before its child.
    pub started: u64,
    pub identity: Identity,
}

/// One mounted file system.
#[derive(Clone, Debug)]
pub struct Mount {
    pub point: Vec<u8>,
    /// What it shows: a device, a directory (nullfs), a server's share.
    pub from: Vec<u8>,
    /// `MOUNT_*` bits, as a mount event carries them.
    pub detail: i32,
    /// A file system on another machine, which can stop answering.
    pub network: bool,
}

/// A process that changed its root directory.
#[derive(Clone, Debug)]
pub struct ProcessRoot {
    pub pid: i32,
    pub path: Vec<u8>,
}

/// The extension's state: one per process.
pub struct Engine {
    dir: PathBuf,
    system: System,
    active: RwLock<Active>,
    /// Applies run one at a time; evaluation never waits for their I/O.
    applying: Mutex<()>,
    /// Taken after `active` whenever both are held.
    events: Arc<Mutex<Records>>,
    /// The recorder thread's queue (ADR 0023): a denial or an audit is
    /// handed to it, so that deciding never formats a record or waits for
    /// `events`. `None` when the thread could not start, and records are
    /// then made where the decision is.
    recorder: Option<mpsc::SyncSender<Job>>,
    /// Set while a scan of process roots runs. A scan that never returns
    /// keeps it set, and no other scan starts.
    scanning: Arc<AtomicBool>,
    /// The process whose root the running scan is reading; 0 when none.
    reading: Arc<AtomicI32>,
    /// What the last look at process roots found (`ExtensionStatus`).
    roots_notice: Mutex<String>,
    /// Why the policy a profile forces is not in force (`ExtensionStatus`).
    policy_error: Mutex<String>,
    /// Who started whom, for rules with `tree:` entries (ADR 0023). Never
    /// held while another lock is taken.
    tree: Mutex<Lineage>,
    denied: AtomicU64,
    audited: AtomicU64,
    deadline_allows: AtomicU64,
    errors: AtomicU64,
}

struct Active {
    set: RuleSet,
    compiled: Arc<Compiled>,
    load_error: String,
    /// The stored rules left out when they were loaded (`ExtensionStatus`).
    dropped: Vec<DroppedRule>,
    owner: Option<Owner>,
    /// Whether a configuration profile forces these rules, and how.
    managed: Managed,
    /// Which manager's records decisions under these rules make.
    era: u64,
}

/// Where the rules in force come from (ADR 0023).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Managed {
    /// The app's applies.
    #[default]
    No,
    /// A profile of an earlier build, which carries them itself.
    Inline,
    /// The policy file a profile names. The extension's own
    /// ([`POLICY_FILE_NAME`] in its directory) is written by the app's
    /// applies; any other is only read.
    File(PathBuf),
}

/// What the `managed` marker records. A marker that cannot be read is
/// taken as a profile's: stricter, not weaker.
fn read_managed(dir: &Path) -> Managed {
    match fs::read(dir.join(MANAGED_FILE)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Managed::No,
        Ok(path) if !path.is_empty() => {
            Managed::File(PathBuf::from(std::ffi::OsStr::from_bytes(&path)))
        }
        _ => Managed::Inline,
    }
}

fn write_managed(dir: &Path, managed: &Managed) -> io::Result<()> {
    match managed {
        Managed::No => match fs::remove_file(dir.join(MANAGED_FILE)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => fs::File::open(dir)?.sync_all(),
        },
        Managed::Inline => persist(dir, MANAGED_FILE, b""),
        Managed::File(path) => persist(dir, MANAGED_FILE, path.as_os_str().as_bytes()),
    }
}

/// Recent denials and audits, all made under one manager's rules.
struct Records {
    era: u64,
    ring: VecDeque<EventRecord>,
}

impl Records {
    /// Keeps `record` unless the rules it was decided under belonged to a
    /// previous manager.
    fn keep(&mut self, era: u64, record: EventRecord) {
        if self.era != era {
            return;
        }
        if self.ring.len() == MAX_EVENTS {
            self.ring.pop_front();
        }
        self.ring.push_back(record);
    }
}

/// Notes waiting for the recorder thread. A flood beyond this many leaves
/// the newest out of the records; the counters still count them.
const RECORDER_QUEUE: usize = 1024;

/// What the recorder thread is handed.
enum Job {
    Note(Note),
    /// Answered once every note sent before it is in the records.
    Flush(mpsc::SyncSender<()>),
}

/// A denial or an audit as it was decided, with the bytes the event lent
/// copied into one buffer: the target's path and name, and the process's
/// executable, signing identifier and team, one after another.
struct Note {
    era: u64,
    unix_ms: u64,
    decision: Decision,
    operation: Operation,
    pid: i32,
    rule: Option<(Arc<Compiled>, usize)>,
    bytes: Vec<u8>,
    ends: [usize; 5],
}

impl Note {
    fn new(compiled: &Arc<Compiled>, era: u64, event: &Event, pid: i32, verdict: Verdict) -> Note {
        let target = event.targets.get(verdict.target);
        let parts = [
            target.map(|t| t.path).unwrap_or_default(),
            target.map(|t| t.name).unwrap_or_default(),
            event.process.executable,
            event.process.signing_id,
            event.process.team_id,
        ];
        let mut bytes = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
        let mut ends = [0; 5];
        for (end, part) in ends.iter_mut().zip(parts) {
            bytes.extend_from_slice(part);
            *end = bytes.len();
        }
        Note {
            era,
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or_default(),
            decision: verdict.decision,
            operation: verdict.operation.unwrap_or(Operation::Write),
            pid,
            rule: verdict.rule.map(|r| (compiled.clone(), r)),
            bytes,
            ends,
        }
    }

    fn part(&self, index: usize) -> &[u8] {
        let start = index.checked_sub(1).map_or(0, |i| self.ends[i]);
        &self.bytes[start..self.ends[index]]
    }

    fn record(&self) -> EventRecord {
        let mut path = lossy(self.part(0));
        let name = self.part(1);
        if !name.is_empty() {
            if !path.ends_with('/') {
                path.push('/');
            }
            path.push_str(&lossy(name));
        }
        EventRecord {
            unix_ms: self.unix_ms,
            decision: self.decision,
            operation: self.operation,
            path,
            process: lossy(self.part(2)),
            signing_id: lossy(self.part(3)),
            team_id: lossy(self.part(4)),
            pid: self.pid,
            rule: self
                .rule
                .as_ref()
                .map(|(compiled, r)| compiled.rule_id(*r).to_string())
                .unwrap_or_default(),
        }
    }
}

/// Starts the thread that turns notes into records; `None` when it
/// cannot start.
fn start_recorder(events: &Arc<Mutex<Records>>) -> Option<mpsc::SyncSender<Job>> {
    let (send, jobs) = mpsc::sync_channel::<Job>(RECORDER_QUEUE);
    let events = events.clone();
    std::thread::Builder::new()
        .name("fileguard-records".into())
        .spawn(move || {
            // Ends when the engine, and with it the sender, is gone.
            for job in jobs {
                match job {
                    Job::Note(note) => {
                        let record = note.record();
                        events
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .keep(note.era, record);
                    }
                    Job::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        })
        .ok()?;
    Some(send)
}

impl Engine {
    /// Loads the stored set from `dir`, creating the directory (0700) when
    /// it is missing. A stored rule this build refuses is left out and
    /// reported, and the others stay in force. A set that cannot be read at
    /// all is reported, and nothing is enforced beyond the directory's own
    /// protection until a valid set is applied.
    pub fn open(dir: &Path) -> Engine {
        Engine::open_with(dir, System::host())
    }

    pub fn open_with(dir: &Path, system: System) -> Engine {
        let mut load_error = String::new();
        let mut dropped = Vec::new();
        if let Err(e) = ensure_dir(dir) {
            load_error = format!("cannot create {}: {e}", dir.display());
        }
        let set = match fs::read(dir.join(RULES_FILE)) {
            Ok(bytes) => match RuleSet::parse_stored(&bytes) {
                Ok((set, left_out)) => {
                    dropped = left_out;
                    set
                }
                Err(e) => {
                    load_error = format!("stored rules unreadable: {e}");
                    RuleSet::default()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => RuleSet::default(),
            Err(e) => {
                load_error = format!("cannot read stored rules: {e}");
                RuleSet::default()
            }
        };
        let compiled = Arc::new(compile(dir, &set, &system.startup));
        let events = Arc::new(Mutex::new(Records {
            era: 0,
            ring: VecDeque::with_capacity(MAX_EVENTS),
        }));
        let recorder = start_recorder(&events);
        Engine {
            dir: dir.to_path_buf(),
            system,
            active: RwLock::new(Active {
                set,
                compiled,
                load_error,
                dropped,
                owner: read_owner(dir),
                managed: read_managed(dir),
                era: 0,
            }),
            applying: Mutex::new(()),
            events,
            recorder,
            scanning: Arc::new(AtomicBool::new(false)),
            reading: Arc::new(AtomicI32::new(0)),
            roots_notice: Mutex::new(String::new()),
            policy_error: Mutex::new(String::new()),
            tree: Mutex::new(Lineage::default()),
            denied: AtomicU64::new(0),
            audited: AtomicU64::new(0),
            deadline_allows: AtomicU64::new(0),
            errors: AtomicU64::new(0),
        }
    }

    /// Validates `bytes` as a rule set, checks that `caller` may replace
    /// the rules, stores the set (and who now manages it) atomically, then
    /// makes it active. A block rule that protects something the rules in
    /// force do not block ([`newly_blocked`]) is refused while a nullfs
    /// mount already shows its files elsewhere: that mount was never judged
    /// against it. A set with a block rule at a path or scope the rules in
    /// force do not block ([`blocks_more`]) is refused while a process's
    /// root directory is there, inside it or above it, and while the
    /// process roots cannot be read. Whether a block rule refuses a root
    /// depends on its path and scope alone, so any other set (one that
    /// removes or relaxes protection, changes exceptions or operations, or
    /// blocks only where the rules in force already block) refuses no root
    /// they allow and never waits for the scan. A set refused at any step
    /// changes nothing.
    ///
    /// While a profile names the extension's own policy file, the set is
    /// written there too, before anything else is stored: the file is
    /// what the rules come from. While a profile carries the rules itself
    /// or names another file, nobody changes them from the app.
    pub fn apply(&self, bytes: &[u8], caller: Caller) -> Result<(), String> {
        let _one = self.applying.lock().unwrap_or_else(|e| e.into_inner());
        let (owner, current, managed) = {
            let active = self.read();
            (active.owner, active.set.clone(), active.managed.clone())
        };
        match &managed {
            Managed::Inline => {
                return Err(
                    "这些规则由已安装的旧版描述文件直接设定；请在 Muster 中点“更新描述文件”换成指向策略文件的描述文件，或先在“系统设置 › 设备管理”中移除它"
                        .into(),
                );
            }
            Managed::File(path) if *path != self.own_policy_file() => {
                return Err(format!(
                    "这些规则来自描述文件指定的策略文件 {}；请修改该文件，或先在“系统设置 › 设备管理”中移除描述文件",
                    path.display()
                ));
            }
            _ => {}
        }
        if !caller.may_manage(owner) {
            return Err(caller.refusal(owner));
        }
        let set = RuleSet::parse(bytes).map_err(|e| e.to_string())?;
        self.admit(&current, &set)?;
        let next_owner = caller.next_owner(owner, &set);
        let store_error =
            |e: io::Error| format!("cannot store rules in {}: {e}", self.dir.display());
        // Taking the rules over is stored before them and giving them up
        // after them, so a failure in between never leaves stored rules
        // that nobody manages.
        if next_owner.is_some() && next_owner != owner {
            write_owner(&self.dir, next_owner).map_err(store_error)?;
        }
        if matches!(managed, Managed::File(_)) {
            persist(&self.dir, POLICY_FILE_NAME, &policy_plist(&set)?).map_err(store_error)?;
        }
        persist(&self.dir, RULES_FILE, &set.to_json()).map_err(store_error)?;
        if next_owner.is_none() && owner.is_some() && write_owner(&self.dir, None).is_err() {
            // The previous manager stays recorded: stricter, not weaker.
            self.count_error();
        }
        self.activate(set, owner, next_owner, managed);
        Ok(())
    }

    /// The policy file the extension writes: [`POLICY_FILE_NAME`] in its
    /// directory.
    fn own_policy_file(&self) -> PathBuf {
        self.dir.join(POLICY_FILE_NAME)
    }

    /// Refuses `set` in place of `current` while a mount or a process root
    /// would escape it ([`Engine::apply`]).
    fn admit(&self, current: &RuleSet, set: &RuleSet) -> Result<(), String> {
        let newly = newly_blocked(current, set);
        if !newly.is_empty() {
            if let Some(found) = mount_showing(&newly, &(self.system.mounts)()) {
                return Err(found);
            }
        }
        if blocks_more(current, set) {
            let roots = self.scan_roots().map_err(|why| {
                format!("{why}。无法确认没有进程把根目录设在新规则保护的位置或其上层，规则没有改变")
            })?;
            if let Some(found) = root_under_rule(set, &roots) {
                return Err(format!(
                    "{found}；这个进程装载的宗卷无法与规则比对，请先结束它再保存"
                ));
            }
        }
        Ok(())
    }

    /// Makes `set`, already stored, the rules in force.
    fn activate(
        &self,
        set: RuleSet,
        owner: Option<Owner>,
        next_owner: Option<Owner>,
        managed: Managed,
    ) {
        let compiled = Arc::new(compile(&self.dir, &set, &self.system.startup));
        let mut active = self.write();
        let mut era = active.era;
        if next_owner != owner || managed != active.managed {
            // Records made under the previous manager's rules are theirs,
            // including one a decision under those rules adds later.
            let mut records = self.events();
            records.era += 1;
            records.ring.clear();
            era = records.era;
        }
        *active = Active {
            set,
            compiled,
            load_error: String::new(),
            dropped: Vec::new(),
            owner: next_owner,
            managed,
            era,
        };
    }

    /// The policy a configuration profile of an earlier build forces
    /// (ADR 0023): `Some` with its rule set while one does, `None` once no
    /// profile forces a policy. A forced policy replaces the rules in
    /// force, whoever manages them, and nobody can change it from the app;
    /// when its profile is removed its rules go with it and any
    /// administrator may set rules again. A policy that is not valid, or
    /// that a mount or a process root would escape, changes nothing and is
    /// reported in the status. True when the rules in force changed.
    pub fn apply_managed(&self, policy: Option<&[u8]>) -> Result<bool, String> {
        let _one = self.applying.lock().unwrap_or_else(|e| e.into_inner());
        let (owner, current, managed) = {
            let active = self.read();
            (active.owner, active.set.clone(), active.managed.clone())
        };
        let result = match policy {
            None if managed == Managed::No => Ok(false),
            None => self.release_managed(owner).map(|()| true),
            Some(bytes) => self.force(owner, &current, &managed, bytes),
        };
        self.report_policy(&result);
        result
    }

    /// The policy file a configuration profile names (ADR 0023), read
    /// again on every call. Its rule set replaces the rules in force as
    /// [`Engine::apply_managed`]'s does; the extension's own file is also
    /// written by the app's applies, and while it does not exist yet the
    /// rules in force become its content, so that installing the profile
    /// changes no rule. Another file must be root's and writable by
    /// nobody else, and while it names one nobody changes the rules from
    /// the app. A file that cannot be read or is not valid changes no rule
    /// and is reported in the status. True when the rules in force
    /// changed.
    pub fn apply_policy_file(&self, path: &Path) -> Result<bool, String> {
        let _one = self.applying.lock().unwrap_or_else(|e| e.into_inner());
        let (owner, current, managed) = {
            let active = self.read();
            (active.owner, active.set.clone(), active.managed.clone())
        };
        let result = self.follow(path, owner, &current, &managed);
        self.report_policy(&result);
        result
    }

    fn report_policy(&self, result: &Result<bool, String>) {
        *self.policy_error.lock().unwrap_or_else(|e| e.into_inner()) =
            result.as_ref().err().cloned().unwrap_or_default();
    }

    fn follow(
        &self,
        path: &Path,
        owner: Option<Owner>,
        current: &RuleSet,
        managed: &Managed,
    ) -> Result<bool, String> {
        if !path.is_absolute() {
            return Err(format!(
                "描述文件指定的策略文件必须是绝对路径：“{}”",
                path.display()
            ));
        }
        let own = path == self.own_policy_file();
        let source = Managed::File(path.to_path_buf());
        let store_error =
            |e: io::Error| format!("cannot store rules in {}: {e}", self.dir.display());
        let read = read_policy_file(path, &self.dir).and_then(|bytes| match bytes {
            Some(bytes) => policy_from_plist(path, &bytes).map(Some),
            None => Ok(None),
        });
        match read {
            Ok(Some(set)) => {
                if *managed == source && set == *current {
                    return Ok(false);
                }
                self.admit(current, &set)?;
                // The extension's own file is written by whoever manages
                // the rules; another file by whoever writes it.
                let next_owner = if own { owner } else { None };
                // Marked before the rules are stored, as for a profile that
                // carries them.
                write_managed(&self.dir, &source).map_err(store_error)?;
                persist(&self.dir, RULES_FILE, &set.to_json()).map_err(store_error)?;
                if next_owner.is_none() && owner.is_some() && write_owner(&self.dir, None).is_err()
                {
                    self.count_error();
                }
                let changed = set != *current;
                self.activate(set, owner, next_owner, source);
                Ok(changed)
            }
            Ok(None) if own => {
                persist(&self.dir, POLICY_FILE_NAME, &policy_plist(current)?)
                    .map_err(store_error)?;
                self.adopt(current, owner, managed, source)
                    .map_err(store_error)?;
                Ok(false)
            }
            Ok(None) => Err(format!("找不到描述文件指定的策略文件 {}", path.display())),
            Err(why) => {
                // The next apply from the app replaces a file of its own
                // the extension cannot read.
                if own && self.adopt(current, owner, managed, source).is_err() {
                    self.count_error();
                }
                Err(why)
            }
        }
    }

    /// The rules in force, unchanged, now come from `source`.
    fn adopt(
        &self,
        current: &RuleSet,
        owner: Option<Owner>,
        managed: &Managed,
        source: Managed,
    ) -> io::Result<()> {
        if *managed == source {
            return Ok(());
        }
        write_managed(&self.dir, &source)?;
        self.activate(current.clone(), owner, owner, source);
        Ok(())
    }

    fn force(
        &self,
        owner: Option<Owner>,
        current: &RuleSet,
        managed: &Managed,
        bytes: &[u8],
    ) -> Result<bool, String> {
        let set = RuleSet::parse(bytes).map_err(|e| format!("描述文件中的规则无效：{e}"))?;
        if *managed == Managed::Inline && set == *current {
            return Ok(false);
        }
        self.admit(current, &set)?;
        let store_error =
            |e: io::Error| format!("cannot store rules in {}: {e}", self.dir.display());
        // Marked managed before the rules are stored: a failure in between
        // leaves rules nobody can change from the app, never a profile's
        // rules an account can.
        write_managed(&self.dir, &Managed::Inline).map_err(store_error)?;
        persist(&self.dir, RULES_FILE, &set.to_json()).map_err(store_error)?;
        if owner.is_some() && write_owner(&self.dir, None).is_err() {
            self.count_error();
        }
        self.activate(set, owner, None, Managed::Inline);
        Ok(true)
    }

    /// The profile is gone: so are its rules. A policy file stays where
    /// it is, for a profile that names it again.
    fn release_managed(&self, owner: Option<Owner>) -> Result<(), String> {
        let set = RuleSet::default();
        let store_error =
            |e: io::Error| format!("cannot store rules in {}: {e}", self.dir.display());
        persist(&self.dir, RULES_FILE, &set.to_json()).map_err(store_error)?;
        write_managed(&self.dir, &Managed::No).map_err(store_error)?;
        self.activate(set, owner, None, Managed::No);
        Ok(())
    }

    /// Looks again at every process's root directory under the rules now
    /// in force: a process that took a root inside or above a block rule's
    /// path while the kernel did not deliver its chroot (before the
    /// extension started, or before the rule was applied) is put in the
    /// status. True when something is reported.
    pub fn check_roots(&self) -> bool {
        let set = self.read().set.clone();
        let notice = if !set
            .rules
            .iter()
            .any(|rule| rule.mode == Mode::Block && !rule.inert())
        {
            String::new()
        } else {
            match self.scan_roots() {
                Ok(roots) => root_under_rule(&set, &roots)
                    .map(|found| format!("{found}；它装载的宗卷不会按规则检查，请结束它"))
                    .unwrap_or_default(),
                Err(why) => {
                    format!("{why}。这次没有检查是否有进程把根目录设在受保护的位置或其上层")
                }
            }
        };
        let reported = !notice.is_empty();
        self.set_roots_notice(notice);
        reported
    }

    /// Every process's root directory, read on a thread of its own and
    /// waited for at most `ROOT_SCAN_WAIT`. When it does not finish in
    /// time, or an earlier scan never finished, says why ([`unread`]).
    fn scan_roots(&self) -> Result<Vec<ProcessRoot>, String> {
        let unread = || unread(self.reading.load(Ordering::SeqCst), &(self.system.mounts)());
        if self.scanning.swap(true, Ordering::SeqCst) {
            return Err(unread());
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let scanning = self.scanning.clone();
        let reading = self.reading.clone();
        let roots = self.system.roots.clone();
        let started = std::thread::Builder::new()
            .name("fileguard-roots".into())
            .spawn(move || {
                let found = roots(&reading);
                reading.store(0, Ordering::SeqCst);
                scanning.store(false, Ordering::SeqCst);
                let _ = sender.send(found);
            });
        if started.is_err() {
            self.scanning.store(false, Ordering::SeqCst);
            return Err("没能开始读取各进程的根目录".into());
        }
        receiver.recv_timeout(ROOT_SCAN_WAIT).map_err(|_| unread())
    }

    fn set_roots_notice(&self, notice: String) {
        *self.roots_notice.lock().unwrap_or_else(|e| e.into_inner()) = notice;
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Active> {
        self.active.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Active> {
        self.active.write().unwrap_or_else(|e| e.into_inner())
    }

    /// Decides one event and records a denial or an audit. Takes no lock an
    /// apply holds while it waits or writes.
    pub fn evaluate(&self, event: &Event, pid: i32) -> Verdict {
        let (compiled, era) = self.compiled();
        let verdict = compiled.evaluate(event);
        self.note(&compiled, era, event, pid, verdict);
        verdict
    }

    /// Decides one event of the process `actor`, whose parent the event
    /// names as `parent`. When a rule in force has `tree:` entries, the
    /// event carries the process's ancestors from the process tree, or none
    /// when the tree holds neither (ADR 0023).
    pub fn judge(&self, event: &Event, actor: Pid, parent: Pid) -> Verdict {
        let (compiled, era) = self.compiled();
        let verdict = if compiled.uses_ancestry() {
            let tree = self.tree.lock().unwrap_or_else(|e| e.into_inner());
            let mut ancestors = [Process::default(); MAX_DEPTH];
            let ancestry = match tree.ancestors(actor, parent, &mut ancestors) {
                Some(count) => Ancestry::Known(&ancestors[..count]),
                None => Ancestry::Unknown,
            };
            compiled.evaluate(&Event { ancestry, ..*event })
        } else {
            compiled.evaluate(event)
        };
        self.note(&compiled, era, event, actor.pid, verdict);
        verdict
    }

    fn compiled(&self) -> (Arc<Compiled>, u64) {
        let active = self.read();
        (active.compiled.clone(), active.era)
    }

    /// Whether a rule in force has `tree:` entries, and so needs the
    /// process tree.
    pub fn uses_ancestry(&self) -> bool {
        self.read().compiled.uses_ancestry()
    }

    fn lineage(&self) -> std::sync::MutexGuard<'_, Lineage> {
        self.tree.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `child` forked from `parent`.
    pub fn fork(&self, child: Pid, parent: Pid) {
        self.lineage().fork(child, parent);
    }

    /// The process `old` ran a new executable and is now `new`.
    pub fn exec(&self, old: Pid, new: Pid, parent: Pid, identity: Identity) {
        self.lineage().exec(old, new, parent, identity);
    }

    pub fn exit(&self, pid: Pid) {
        self.lineage().exit(pid);
    }

    /// Fills the process tree with the processes running now, parents
    /// first, and returns how many processes it holds. Run it once the
    /// fork, exec and exit notifications arrive, so that none is missed.
    pub fn backfill(&self) -> usize {
        let mut running = (self.system.processes)();
        running.sort_by_key(|p| (p.started, p.pid));
        let mut tree = self.lineage();
        for process in running {
            tree.backfill(process.pid, process.parent, process.identity);
        }
        tree.len()
    }

    /// Counts a denial or an audit, and hands it to the recorder thread
    /// (ADR 0023).
    fn note(&self, compiled: &Arc<Compiled>, era: u64, event: &Event, pid: i32, verdict: Verdict) {
        let counter = match verdict.decision {
            Decision::Allow => return,
            Decision::Deny => &self.denied,
            Decision::Audit => &self.audited,
        };
        counter.fetch_add(1, Ordering::Relaxed);
        let note = Note::new(compiled, era, event, pid, verdict);
        match &self.recorder {
            // A full queue leaves this one out of the records.
            Some(recorder) => {
                let _ = recorder.try_send(Job::Note(note));
            }
            None => self.events().keep(note.era, note.record()),
        }
    }

    fn events(&self) -> std::sync::MutexGuard<'_, Records> {
        self.events.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits, at most half a second, until every denial and audit decided
    /// so far is in the records.
    fn flush_records(&self) {
        let Some(recorder) = &self.recorder else {
            return;
        };
        let (done, wait) = mpsc::sync_channel(1);
        if recorder.send(Job::Flush(done)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_millis(500));
        }
    }

    /// The status as `caller` may see it: the rules and counters for
    /// anyone; the records and the notices, which name paths and
    /// processes, only for an account that may manage the rules.
    pub fn status(
        &self,
        client: ClientState,
        detail: &str,
        caller: Caller,
        cache_pending: bool,
    ) -> ExtensionStatus {
        let active = self.read();
        let mut status = ExtensionStatus::new(client, active.set.clone());
        status.client_detail = detail.to_string();
        status.load_error = active.load_error.clone();
        status.owner = active.owner.map(|owner| owner.uid);
        status.editable = caller.may_manage(active.owner);
        status.managed = match &active.managed {
            Managed::No => false,
            Managed::Inline => true,
            Managed::File(path) => *path != self.own_policy_file(),
        };
        if let Managed::File(path) = &active.managed {
            status.policy_file = path.display().to_string();
        }
        status.policy_error = self
            .policy_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        status.cache_pending = cache_pending;
        status.stats = Stats {
            denied: self.denied.load(Ordering::Relaxed),
            audited: self.audited.load(Ordering::Relaxed),
            deadline_allows: self.deadline_allows.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
        };
        if status.editable {
            status.dropped_rules = active.dropped.clone();
            status.roots_notice = self
                .roots_notice
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            // The records include every decision made before this call.
            self.flush_records();
            status.events = self.events().ring.iter().cloned().collect();
        }
        status
    }

    pub fn targets(&self) -> TargetList {
        let compiled = self.read().compiled.clone();
        TargetList {
            revision: compiled.revision(),
            targets: compiled.targets().to_vec(),
        }
    }

    pub fn count_deadline_allow(&self) {
        self.deadline_allows.fetch_add(1, Ordering::Relaxed);
    }

    pub fn count_error(&self) {
        self.errors.fetch_add(1, Ordering::Relaxed);
    }
}

/// Why the process roots could not be read in time, for the managing
/// account. The scan reads each process's current and root directory
/// (`proc_pidinfo`), which waits on the file system they are on; the
/// directory itself cannot be named, because the kernel asks for its
/// attributes before it looks up its path. So it names the process the
/// scan hangs on and the network volumes mounted now, and says what
/// helps: ending that process does not, as the scan keeps waiting on the
/// directory.
fn unread(pid: i32, mounts: &[Mount]) -> String {
    let process = if pid > 0 {
        format!("读取进程 {pid} 的当前目录或根目录")
    } else {
        "读取各进程的当前目录和根目录".into()
    };
    let network: Vec<String> = mounts
        .iter()
        .filter(|mount| mount.network)
        .map(|mount| format!("{}（{}）", lossy(&mount.point), lossy(&mount.from)))
        .collect();
    let volumes = if network.is_empty() {
        "目前没有装载网络宗卷".into()
    } else {
        format!("目前装载的网络宗卷：{}", network.join("、"))
    };
    format!(
        "扩展{process}时 2 秒内没有回应，这个目录可能在一个无响应的网络宗卷上（{volumes}）。结束这个进程无济于事：请断开或强制卸载没有回应的宗卷，或重新启动扩展（例如重启 Mac）"
    )
}

/// Whether `old` blocks everywhere `new` names: at the same path or above
/// it. A subtree rule covers everything below its path, an exact rule only
/// an exact rule at its path.
fn covers(old: &Rule, new: &Rule) -> bool {
    old.mode == Mode::Block
        && !old.inert()
        && match old.scope {
            Scope::Subtree => within(&new.path, &old.path),
            Scope::Exact => {
                new.scope == Scope::Exact
                    && within(&new.path, &old.path)
                    && within(&old.path, &new.path)
            }
        }
}

/// Whether `next` blocks somewhere `current` does not: one of its block
/// rules is not covered by a block rule in force. Only then can `next`
/// refuse a root directory that the rules in force allow: whether a block
/// rule refuses one depends on its path and scope alone.
fn blocks_more(current: &RuleSet, next: &RuleSet) -> bool {
    next.rules
        .iter()
        .filter(|rule| rule.mode == Mode::Block && !rule.inert())
        .any(|rule| !current.rules.iter().any(|old| covers(old, rule)))
}

/// The block rules of `next` cut down to the operations that no block rule
/// in force covering them protects: what the set newly blocks. Empty when
/// it blocks nothing new.
fn newly_blocked(current: &RuleSet, next: &RuleSet) -> Vec<Rule> {
    next.rules
        .iter()
        .filter(|rule| rule.mode == Mode::Block && !rule.inert())
        .filter_map(|rule| {
            let operations: Vec<Operation> = rule
                .operations
                .iter()
                .copied()
                .filter(|operation| {
                    !current
                        .rules
                        .iter()
                        .any(|old| covers(old, rule) && old.operations.contains(operation))
                })
                .collect();
            (!operations.is_empty()).then(|| Rule {
                operations,
                ..rule.clone()
            })
        })
        .collect()
}

/// A nullfs mount made before `rules` that shows what they protect at its
/// mount point, where no rule names the files, described for the owner.
/// The kernel judged it when it was made, against the rules then: these
/// rules would have refused it. A read-only one (as macOS mounts an app it
/// runs from quarantine) shows the files for reading, a writable one for
/// everything. Snapshots are not looked at: one mounted before a rule shows
/// the files as they were before it.
fn mount_showing(rules: &[Rule], mounts: &[Mount]) -> Option<String> {
    let set = RuleSet::new(0, rules.to_vec());
    let compiled = Compiled::new(&set, &[]);
    mounts
        .iter()
        .filter(|mount| mount.detail & muster_fileguard::MOUNT_NULLFS != 0)
        .find_map(|mount| {
            let targets = [Target::file(&mount.from, Role::Mounted)];
            let verdict = compiled.evaluate(&Event {
                kind: EventKind::Mount,
                detail: mount.detail,
                process: Process::default(),
                ancestry: Ancestry::Unknown,
                targets: &targets,
            });
            (verdict.decision == Decision::Deny).then(|| {
                let rule = verdict
                    .rule
                    .map(|r| compiled.rule_id(r).to_string())
                    .unwrap_or_default();
                let (point, from) = (lossy(&mount.point), lossy(&mount.from));
                if verdict.operation == Some(Operation::Read) {
                    format!(
                        "{point} 装载着 {from}，在规则 {rule} 看不到的位置显示了它要阻止读取的文件。这通常是 macOS 隔离启动的应用（带隔离属性的应用会先装载到临时目录再打开）：请先退出这个应用及它启动的辅助程序，再应用规则；如果装载仍在，注销或重启 Mac 会解除它。去掉应用的 com.apple.quarantine 属性只能让它下次打开时不再被隔离启动。这个装载解除之前不能应用这条规则"
                    )
                } else {
                    format!(
                        "{point} 以可写方式装载着 {from}，在规则 {rule} 看不到的位置显示了它要保护的文件；请先卸载它再应用这条规则"
                    )
                }
            })
        })
}

/// A process whose root directory is a block rule's path, inside it or
/// above it (`/` excepted), described for the owner. Only the set's own
/// rules count, so the rules can always be removed.
fn root_under_rule(set: &RuleSet, roots: &[ProcessRoot]) -> Option<String> {
    let compiled = Compiled::new(set, &[]);
    roots.iter().find_map(|root| {
        let targets = [Target::file(&root.path, Role::Source)];
        let verdict = compiled.evaluate(&Event {
            kind: EventKind::Chroot,
            detail: 0,
            process: Process::default(),
            ancestry: Ancestry::Unknown,
            targets: &targets,
        });
        (verdict.decision == Decision::Deny).then(|| {
            let rule = verdict
                .rule
                .map(|r| compiled.rule_id(r).to_string())
                .unwrap_or_default();
            format!(
                "进程 {} 的根目录是 {}，在规则 {rule} 保护的位置或其上层",
                root.pid,
                lossy(&root.path)
            )
        })
    })
}

fn compile(dir: &Path, set: &RuleSet, startup: &[Vec<u8>]) -> Compiled {
    let reserved = dir.to_string_lossy();
    Compiled::new(set, &[reserved.as_ref()]).with_startup_volumes(startup)
}

/// The device of the startup disk's Data volume (`/dev/diskNsM`), whose
/// snapshots show every rule's files; none when the system will not say.
#[cfg(target_os = "macos")]
fn startup_volumes() -> Vec<Vec<u8>> {
    let mut fs = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: a valid C string and a buffer for one statfs.
    let done = unsafe { libc::statfs(c"/System/Volumes/Data".as_ptr(), fs.as_mut_ptr()) };
    if done != 0 {
        return Vec::new();
    }
    // SAFETY: statfs filled it in.
    let fs = unsafe { fs.assume_init() };
    let name: Vec<u8> = fs.f_mntfromname.iter().map(|c| *c as u8).collect();
    let Ok(name) = CStr::from_bytes_until_nul(&name) else {
        return Vec::new();
    };
    vec![name.to_bytes().to_vec()]
}

#[cfg(not(target_os = "macos"))]
fn startup_volumes() -> Vec<Vec<u8>> {
    Vec::new()
}

/// A fixed-size C string field up to its NUL.
#[cfg(target_os = "macos")]
fn field(chars: &[libc::c_char]) -> Vec<u8> {
    chars
        .iter()
        .map(|c| *c as u8)
        .take_while(|b| *b != 0)
        .collect()
}

/// Every process whose root directory is not `/`, as root may see them
/// (`proc_pidinfo` `PROC_PIDVNODEPATHINFO`, which can hang on a directory
/// on a dead network volume: the pid being read is kept in `reading`); a
/// process it cannot read is left out.
#[cfg(target_os = "macos")]
fn process_roots(reading: &AtomicI32) -> Vec<ProcessRoot> {
    // SAFETY: with a null buffer proc_listallpids only counts.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    let room = count + 64;
    let mut pids = vec![0 as libc::pid_t; room];
    let Ok(bytes) = i32::try_from(room * std::mem::size_of::<libc::pid_t>()) else {
        return Vec::new();
    };
    // SAFETY: the buffer has room for `bytes` bytes.
    let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let filled = usize::try_from(filled).unwrap_or_default().min(room);
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    let roots = pids[..filled]
        .iter()
        .filter(|pid| **pid > 0)
        .filter_map(|pid| {
            reading.store(*pid, Ordering::SeqCst);
            let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
            // SAFETY: a buffer of `size` bytes for one proc_vnodepathinfo.
            let got = unsafe {
                libc::proc_pidinfo(
                    *pid,
                    libc::PROC_PIDVNODEPATHINFO,
                    0,
                    info.as_mut_ptr().cast(),
                    size,
                )
            };
            if got != size {
                return None;
            }
            // SAFETY: proc_pidinfo filled it in (zeroed before).
            let info = unsafe { info.assume_init() };
            let path = field(info.pvi_rdir.vip_path.as_flattened());
            (!path.is_empty() && path != b"/").then_some(ProcessRoot { pid: *pid, path })
        })
        .collect();
    reading.store(0, Ordering::SeqCst);
    roots
}

#[cfg(not(target_os = "macos"))]
fn process_roots(_reading: &AtomicI32) -> Vec<ProcessRoot> {
    Vec::new()
}

#[cfg(target_os = "macos")]
fn all_pids() -> Vec<libc::pid_t> {
    // SAFETY: with a null buffer proc_listallpids only counts.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    let room = count + 64;
    let mut pids = vec![0 as libc::pid_t; room];
    let Ok(bytes) = i32::try_from(room * std::mem::size_of::<libc::pid_t>()) else {
        return Vec::new();
    };
    // SAFETY: the buffer has room for `bytes` bytes.
    let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(usize::try_from(filled).unwrap_or_default().min(room));
    pids.retain(|pid| *pid > 0);
    pids
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    /// `<sys/codesign.h>`; not in the libc crate.
    fn csops(
        pid: libc::pid_t,
        ops: libc::c_uint,
        useraddr: *mut libc::c_void,
        usersize: libc::size_t,
    ) -> libc::c_int;
}

#[cfg(target_os = "macos")]
mod cs {
    pub const OPS_STATUS: libc::c_uint = 0;
    pub const OPS_CDHASH: libc::c_uint = 5;
    pub const OPS_IDENTITY: libc::c_uint = 11;
    pub const OPS_TEAMID: libc::c_uint = 14;
    pub const PLATFORM_BINARY: u32 = 0x0400_0000;
}

/// A signing identifier or team as `csops` returns it: a blob header of
/// eight bytes (magic and length), then a NUL-terminated string. Empty when
/// the process has none.
#[cfg(target_os = "macos")]
fn signing_string(pid: libc::pid_t, op: libc::c_uint) -> Box<[u8]> {
    let mut blob = [0u8; 8 + 256];
    // SAFETY: a buffer of blob.len() bytes.
    let got = unsafe { csops(pid, op, blob.as_mut_ptr().cast(), blob.len()) };
    if got != 0 {
        return Box::default();
    }
    blob[8..].iter().copied().take_while(|b| *b != 0).collect()
}

/// Who `pid` is, as far as the process table and its code signature say.
#[cfg(target_os = "macos")]
fn running(pid: libc::pid_t) -> Option<Running> {
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    // SAFETY: a buffer of `size` bytes for one proc_bsdinfo.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if got != size {
        return None;
    }
    // SAFETY: proc_pidinfo filled it in (zeroed before).
    let info = unsafe { info.assume_init() };
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: a buffer of path.len() bytes.
    let len = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    let executable: Box<[u8]> = match usize::try_from(len) {
        Ok(len) if len > 0 => path[..len.min(path.len())].into(),
        _ => return None,
    };
    let mut flags = 0u32;
    // SAFETY: four bytes for the status flags.
    let status = unsafe { csops(pid, cs::OPS_STATUS, (&raw mut flags).cast(), 4) };
    if status != 0 {
        flags = 0;
    }
    let mut cdhash = [0u8; 20];
    // SAFETY: twenty bytes for the code directory hash.
    let hashed = unsafe { csops(pid, cs::OPS_CDHASH, cdhash.as_mut_ptr().cast(), 20) } == 0;
    Some(Running {
        pid,
        parent: i32::try_from(info.pbi_ppid).unwrap_or(0),
        started: info.pbi_start_tvsec.saturating_mul(1_000_000) + info.pbi_start_tvusec,
        identity: Identity {
            executable,
            signing_id: signing_string(pid, cs::OPS_IDENTITY),
            team_id: signing_string(pid, cs::OPS_TEAMID),
            cdhash: (hashed && cdhash != [0; 20]).then_some(cdhash),
            codesigning_flags: flags,
            platform_binary: flags & cs::PLATFORM_BINARY != 0,
        },
    })
}

/// Every process the process table shows, as root sees them; one that
/// exits while it is read is left out.
#[cfg(target_os = "macos")]
fn running_processes() -> Vec<Running> {
    all_pids().into_iter().filter_map(running).collect()
}

#[cfg(not(target_os = "macos"))]
fn running_processes() -> Vec<Running> {
    Vec::new()
}

/// Every mounted file system, as the kernel last recorded them: with
/// `MNT_NOWAIT` `getfsstat` asks none of them, so a dead network volume
/// cannot hold it up. Empty when the system will not say.
#[cfg(target_os = "macos")]
fn system_mounts() -> Vec<Mount> {
    // SAFETY: with a null buffer getfsstat only counts the mounts.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    let room = count + 16;
    let mut buffer: Vec<libc::statfs> = Vec::with_capacity(room);
    let Ok(bytes) = i32::try_from(room * std::mem::size_of::<libc::statfs>()) else {
        return Vec::new();
    };
    // SAFETY: the buffer has room for `bytes` bytes; getfsstat writes whole
    // statfs records and returns how many.
    let filled = unsafe { libc::getfsstat(buffer.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    let filled = usize::try_from(filled).unwrap_or_default().min(room);
    // SAFETY: getfsstat initialized the first `filled` records.
    unsafe { buffer.set_len(filled) };
    buffer
        .iter()
        .map(|fs| {
            let kind = field(&fs.f_fstypename);
            let mut detail = 0;
            if fs.f_flags & libc::MNT_RDONLY as u32 != 0 {
                detail |= muster_fileguard::MOUNT_READ_ONLY;
            }
            if kind == b"nullfs" {
                detail |= muster_fileguard::MOUNT_NULLFS;
            }
            if kind == b"apfs" {
                detail |= muster_fileguard::MOUNT_APFS;
            }
            Mount {
                point: field(&fs.f_mntonname),
                from: field(&fs.f_mntfromname),
                detail,
                // The automounter's own maps are not local either; what
                // they mount is.
                network: fs.f_flags & libc::MNT_LOCAL as u32 == 0 && kind != b"autofs",
            }
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn system_mounts() -> Vec<Mount> {
    Vec::new()
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// The recorded managing account. A missing or unreadable record means
/// nobody manages the rules yet: the directory is root's and no other
/// process may write it, so damage is a disk fault, and locking every
/// account out of rules nobody can then remove would be worse.
fn read_owner(dir: &Path) -> Option<Owner> {
    Owner::parse(&fs::read(dir.join(OWNER_FILE)).ok()?)
}

fn write_owner(dir: &Path, owner: Option<Owner>) -> io::Result<()> {
    match owner {
        Some(owner) => persist(dir, OWNER_FILE, &owner.to_json()),
        None => match fs::remove_file(dir.join(OWNER_FILE)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => fs::File::open(dir)?.sync_all(),
        },
    }
}

/// The policy file at `path`, unless there is none. It must be a regular
/// file of root's (or of the account that owns the extension's directory:
/// root, except in tests) that no other account may write, and is opened
/// without following a symbolic link.
fn read_policy_file(path: &Path, dir: &Path) -> Result<Option<Vec<u8>>, String> {
    let shown = path.display();
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "macos")]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("无法读取策略文件 {shown}：{e}")),
    };
    let meta = file
        .metadata()
        .map_err(|e| format!("无法读取策略文件 {shown}：{e}"))?;
    if !meta.is_file() {
        return Err(format!("策略文件 {shown} 不是普通文件"));
    }
    let trusted = fs::metadata(dir).map(|d| d.uid()).unwrap_or(0);
    if (meta.uid() != 0 && meta.uid() != trusted) || meta.mode() & 0o022 != 0 {
        return Err(format!(
            "策略文件 {shown} 必须属于 root，且不允许其他账户写入"
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_POLICY_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("无法读取策略文件 {shown}：{e}"))?;
    if bytes.len() as u64 > MAX_POLICY_FILE {
        return Err(format!("策略文件 {shown} 超过 {MAX_POLICY_FILE} 字节"));
    }
    Ok(Some(bytes))
}

/// The rule set a policy file holds.
fn policy_from_plist(path: &Path, bytes: &[u8]) -> Result<RuleSet, String> {
    let shown = path.display();
    let value = plist::decode(bytes).map_err(|e| format!("无法读取策略文件 {shown}：{e}"))?;
    let json = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
    RuleSet::parse(&json).map_err(|e| format!("策略文件 {shown} 中的规则无效：{e}"))
}

/// `set` as a policy file.
fn policy_plist(set: &RuleSet) -> Result<Vec<u8>, String> {
    serde_json::to_value(set)
        .map_err(|e| e.to_string())
        .and_then(|value| plist::encode(&value))
        .map_err(|e| format!("无法写入策略文件：{e}"))
}

/// Write to a temporary file, flush it, rename it over the stored file and
/// flush the directory: a crash leaves the old content or the new one.
fn persist(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    ensure_dir(dir)?;
    let temporary = dir.join(format!(".{name}.tmp"));
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temporary, dir.join(name))?;
    fs::File::open(dir)?.sync_all()
}

// ------------------------------------------------------------------ C ABI

/// Borrowed bytes; a null pointer is the empty string.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MfgBytes {
    pub ptr: *const u8,
    pub len: usize,
}

impl MfgBytes {
    /// # Safety
    /// `ptr` must be null or point to `len` readable bytes that outlive `'a`.
    unsafe fn slice<'a>(self) -> &'a [u8] {
        if self.ptr.is_null() || self.len == 0 {
            &[]
        } else {
            // SAFETY: the caller's contract above.
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }
    }
}

/// Bytes Rust allocated; release with `muster_fileguard_buffer_free`.
#[repr(C)]
#[derive(Debug)]
pub struct MfgBuffer {
    pub ptr: *mut u8,
    pub len: usize,
}

impl MfgBuffer {
    const EMPTY: MfgBuffer = MfgBuffer {
        ptr: std::ptr::null_mut(),
        len: 0,
    };

    fn new(bytes: Vec<u8>) -> MfgBuffer {
        let bytes = bytes.into_boxed_slice();
        let len = bytes.len();
        MfgBuffer {
            ptr: Box::into_raw(bytes).cast(),
            len,
        }
    }
}

/// The process of an event (`es_process_t`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MfgProcess {
    pub executable: MfgBytes,
    pub signing_id: MfgBytes,
    pub team_id: MfgBytes,
    /// 20 bytes, or null.
    pub cdhash: *const u8,
    pub codesigning_flags: u32,
    pub pid: i32,
    pub platform_binary: bool,
    /// The audit token's pid version, which every exec changes.
    pub pidversion: u32,
    /// The parent's pid and pid version (`parent_audit_token`), for a
    /// process the process tree does not hold yet.
    pub parent_pid: i32,
    pub parent_pidversion: u32,
}

impl MfgProcess {
    fn actor(&self) -> Pid {
        Pid::new(self.pid, self.pidversion)
    }

    fn parent(&self) -> Pid {
        Pid::new(self.parent_pid, self.parent_pidversion)
    }

    /// Who it is, for the process tree.
    ///
    /// # Safety
    /// The byte slices and `cdhash` must be valid for the call.
    unsafe fn identity(&self) -> Identity {
        // SAFETY: the caller's contract above.
        let process = unsafe { self.process() };
        Identity::of(&process)
    }

    /// # Safety
    /// The byte slices and `cdhash` must be valid for the borrow.
    unsafe fn process(&self) -> Process<'_> {
        let cdhash = if self.cdhash.is_null() {
            None
        } else {
            // SAFETY: a non-null cdhash points to 20 bytes.
            Some(unsafe { &*self.cdhash.cast::<[u8; 20]>() })
        };
        // SAFETY: the byte slices live for the borrow.
        unsafe {
            Process {
                executable: self.executable.slice(),
                signing_id: self.signing_id.slice(),
                team_id: self.team_id.slice(),
                cdhash,
                codesigning_flags: self.codesigning_flags,
                platform_binary: self.platform_binary,
            }
        }
    }
}

/// One file of an event: `path` alone for an existing file, `path` (its
/// directory) and `name` for a name that does not exist yet.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MfgTarget {
    pub path: MfgBytes,
    pub name: MfgBytes,
    /// 0 source, 1 destination.
    pub role: u32,
    pub truncated: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MfgVerdict {
    /// 0 allow, 1 deny, 2 audit (allowed and recorded).
    pub decision: u32,
    /// For an open: what `es_respond_flags_result` may grant.
    pub authorized_flags: u32,
    /// The objected operation's bit, 0 when none.
    pub operation: u32,
    /// The kernel may cache the answer.
    pub cache: bool,
}

/// The account asking over XPC: the peer's effective uid, its GeneratedUID
/// (all zero when unknown) and whether it is a member of the `admin` group.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MfgCaller {
    pub uid: u32,
    pub guid: [u8; 16],
    pub admin: bool,
}

impl From<MfgCaller> for Caller {
    fn from(caller: MfgCaller) -> Caller {
        Caller {
            uid: caller.uid,
            guid: (caller.guid != [0; 16]).then_some(caller.guid),
            admin: caller.admin,
        }
    }
}

/// `muster_fileguard_status` flag: the kernel's cache of earlier answers
/// has not been cleared since the rules changed.
pub const MFG_STATUS_CACHE_PENDING: u32 = 1;

impl From<Verdict> for MfgVerdict {
    fn from(verdict: Verdict) -> MfgVerdict {
        MfgVerdict {
            decision: match verdict.decision {
                Decision::Allow => 0,
                Decision::Deny => 1,
                Decision::Audit => 2,
            },
            authorized_flags: verdict.authorized_flags,
            operation: verdict.operation.map(|op| u32::from(op.bit())).unwrap_or(0),
            cache: verdict.cache,
        }
    }
}

/// Opens the engine over `state_dir` (a NUL-terminated UTF-8 path). Null
/// only for a null or non-UTF-8 argument.
///
/// # Safety
/// `state_dir` must be null or a valid C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_open(state_dir: *const c_char) -> *mut Engine {
    if state_dir.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: checked non-null; the caller passes a C string.
    let Ok(dir) = unsafe { CStr::from_ptr(state_dir) }.to_str() else {
        return std::ptr::null_mut();
    };
    catch_unwind(|| Box::into_raw(Box::new(Engine::open(Path::new(dir)))))
        .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `engine` must come from `muster_fileguard_open` and not be used after.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_close(engine: *mut Engine) {
    if !engine.is_null() {
        // SAFETY: the caller hands back ownership.
        drop(unsafe { Box::from_raw(engine) });
    }
}

/// Reads one event from the C ABI and hands it to `then`. None for a
/// call it cannot read.
///
/// # Safety
/// `process` must point to a valid `MfgProcess` and `targets` to `count`
/// valid `MfgTarget`s, all borrowed for the call.
unsafe fn with_event<R>(
    event: u32,
    detail: i32,
    process: *const MfgProcess,
    targets: *const MfgTarget,
    count: usize,
    then: impl FnOnce(&Event, &MfgProcess) -> R,
) -> Option<R> {
    let kind = EventKind::from_raw(event)?;
    if process.is_null() || targets.is_null() || count == 0 || count > MAX_TARGETS {
        return None;
    }
    // SAFETY: checked non-null; valid for the call per the contract.
    let raw = unsafe { &*process };
    // SAFETY: the byte slices live for the call.
    let process = unsafe { raw.process() };
    let mut files = [Target::file(b"", Role::Source); MAX_TARGETS];
    // SAFETY: `count` targets, checked above.
    let raw_targets = unsafe { std::slice::from_raw_parts(targets, count) };
    for (file, raw) in files.iter_mut().zip(raw_targets) {
        // SAFETY: the byte slices live for the call.
        *file = unsafe {
            Target {
                path: raw.path.slice(),
                name: raw.name.slice(),
                role: match raw.role {
                    1 => Role::Destination,
                    2 => Role::Mounted,
                    _ => Role::Source,
                },
                truncated: raw.truncated,
            }
        };
    }
    let event = Event {
        kind,
        detail,
        process,
        ancestry: Ancestry::Unknown,
        targets: &files[..count],
    };
    Some(then(&event, raw))
}

/// Decides one event. `event` is an `MFG_EVENT_*` value; `detail` the
/// open's `fflag`, a setattrlist's `attrlist.commonattr` (every bit set
/// when it also names other attribute groups), or a mount's
/// `MFG_MOUNT_*` bits. Fails open on anything it cannot read.
///
/// # Safety
/// `engine` must be live; `process` must point to a valid `MfgProcess` and
/// `targets` to `count` valid `MfgTarget`s, all borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_evaluate(
    engine: *const Engine,
    event: u32,
    detail: i32,
    process: *const MfgProcess,
    targets: *const MfgTarget,
    count: usize,
) -> MfgVerdict {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return Verdict::FAIL_OPEN.into();
    };
    let decided = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller's contract above.
        unsafe {
            with_event(event, detail, process, targets, count, |event, raw| {
                engine.judge(event, raw.actor(), raw.parent())
            })
        }
    }));
    match decided {
        Ok(Some(verdict)) => verdict.into(),
        _ => {
            engine.count_error();
            Verdict::FAIL_OPEN.into()
        }
    }
}

/// Runs `f` on a live engine, catching a panic, which counts as an error.
///
/// # Safety
/// `engine` must be null or live.
unsafe fn on_engine<R: Default>(engine: *const Engine, f: impl FnOnce(&Engine) -> R) -> R {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return R::default();
    };
    catch_unwind(AssertUnwindSafe(|| f(engine))).unwrap_or_else(|_| {
        engine.count_error();
        R::default()
    })
}

/// Whether a rule in force has `tree:` entries: the extension then feeds
/// the process tree (ADR 0023).
///
/// # Safety
/// `engine` must be null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_uses_ancestry(engine: *const Engine) -> bool {
    // SAFETY: the caller's contract above.
    unsafe { on_engine(engine, Engine::uses_ancestry) }
}

/// `ES_EVENT_TYPE_NOTIFY_FORK`: the process `child` (pid and pid version)
/// forked from `parent`.
///
/// # Safety
/// `engine` must be null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_fork(
    engine: *const Engine,
    child: i32,
    child_version: u32,
    parent: i32,
    parent_version: u32,
) {
    // SAFETY: the caller's contract above.
    unsafe {
        on_engine(engine, |engine| {
            engine.fork(
                Pid::new(child, child_version),
                Pid::new(parent, parent_version),
            );
        });
    }
}

/// `ES_EVENT_TYPE_NOTIFY_EXEC`: the process of pid version `old_version`
/// is now `process` (the event's target, with its new pid version and its
/// parent).
///
/// # Safety
/// `engine` must be null or live; `process` must be null or point to a
/// valid `MfgProcess`, borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_exec(
    engine: *const Engine,
    process: *const MfgProcess,
    old_version: u32,
) {
    // SAFETY: the caller's contract above.
    let Some(raw) = (unsafe { process.as_ref() }) else {
        return;
    };
    // SAFETY: the caller's contract above.
    unsafe {
        on_engine(engine, |engine| {
            let identity = raw.identity();
            engine.exec(
                Pid::new(raw.pid, old_version),
                raw.actor(),
                raw.parent(),
                identity,
            );
        });
    }
}

/// `ES_EVENT_TYPE_NOTIFY_EXIT`.
///
/// # Safety
/// `engine` must be null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_exit(engine: *const Engine, pid: i32, version: u32) {
    // SAFETY: the caller's contract above.
    unsafe { on_engine(engine, |engine| engine.exit(Pid::new(pid, version))) }
}

/// Fills the process tree with the processes running now; call it after
/// subscribing to the fork, exec and exit notifications. Returns how many
/// processes the tree holds.
///
/// # Safety
/// `engine` must be null or live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_backfill(engine: *const Engine) -> usize {
    // SAFETY: the caller's contract above.
    unsafe { on_engine(engine, Engine::backfill) }
}

/// Looks for a process whose root directory is a block rule's path, inside
/// it or above it, and puts what it finds in the status. Waits at most two
/// seconds; call it off the Endpoint Security handler. True when the status
/// reports something.
///
/// # Safety
/// `engine` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_check_roots(engine: *const Engine) -> bool {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return false;
    };
    catch_unwind(AssertUnwindSafe(|| engine.check_roots())).unwrap_or_else(|_| {
        engine.count_error();
        false
    })
}

/// Validates, authorizes (`caller` must manage the rules) stores and
/// activates a rule set. On failure returns false, changes nothing and,
/// when `error` is non-null, puts a UTF-8 message there. A set with a block
/// rule at a new path or scope waits up to two seconds for the process
/// roots: call it off the Endpoint Security handler.
///
/// # Safety
/// `engine` must be live; `bytes` must point to `len` bytes; `error` must be
/// null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_apply(
    engine: *const Engine,
    caller: MfgCaller,
    bytes: *const u8,
    len: usize,
    error: *mut MfgBuffer,
) -> bool {
    // SAFETY: the caller's contract above.
    let input = unsafe { MfgBytes { ptr: bytes, len }.slice() };
    let result = match unsafe { engine.as_ref() } {
        None => Err("no engine".to_string()),
        Some(engine) => catch_unwind(AssertUnwindSafe(|| engine.apply(input, caller.into())))
            .unwrap_or_else(|_| Err("internal error".to_string())),
    };
    match result {
        Ok(()) => true,
        Err(message) => {
            if !error.is_null() {
                // SAFETY: non-null and writable per the contract.
                unsafe { error.write(MfgBuffer::new(message.into_bytes())) };
            }
            false
        }
    }
}

/// Applies the policy a configuration profile forces (ADR 0023): its rule
/// set (JSON) while `present`, none otherwise. 1 when the rules in force
/// changed, 0 when they did not, -1 when the policy changed nothing
/// because it was refused (`error` says why, as the status does).
///
/// # Safety
/// `engine` must be live; `bytes` must point to `len` bytes or be null;
/// `error` must be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_apply_managed(
    engine: *const Engine,
    bytes: *const u8,
    len: usize,
    present: bool,
    error: *mut MfgBuffer,
) -> i32 {
    // SAFETY: the caller's contract above.
    let input = unsafe { MfgBytes { ptr: bytes, len }.slice() };
    let result = match unsafe { engine.as_ref() } {
        None => Err("no engine".to_string()),
        Some(engine) => catch_unwind(AssertUnwindSafe(|| {
            engine.apply_managed(present.then_some(input))
        }))
        .unwrap_or_else(|_| Err("internal error".to_string())),
    };
    match result {
        Ok(changed) => i32::from(changed),
        Err(message) => {
            if !error.is_null() {
                // SAFETY: non-null and writable per the contract.
                unsafe { error.write(MfgBuffer::new(message.into_bytes())) };
            }
            -1
        }
    }
}

/// Follows the policy file a configuration profile names (ADR 0023):
/// `path`, a C string, read again on every call. Returns 1 when the rules
/// in force changed, 0 when they did not, -1 when the file was refused
/// and changed nothing (`error` says why, as the status does).
///
/// # Safety
/// `engine` must be live; `path` null or a valid C string; `error` null or
/// writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_apply_policy_file(
    engine: *const Engine,
    path: *const c_char,
    error: *mut MfgBuffer,
) -> i32 {
    let path = if path.is_null() {
        PathBuf::new()
    } else {
        // SAFETY: non-null C string per the contract.
        let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    };
    // SAFETY: the caller's contract above.
    let result = match unsafe { engine.as_ref() } {
        None => Err("no engine".to_string()),
        Some(engine) => catch_unwind(AssertUnwindSafe(|| engine.apply_policy_file(&path)))
            .unwrap_or_else(|_| Err("internal error".to_string())),
    };
    match result {
        Ok(changed) => i32::from(changed),
        Err(message) => {
            if !error.is_null() {
                // SAFETY: non-null and writable per the contract.
                unsafe { error.write(MfgBuffer::new(message.into_bytes())) };
            }
            -1
        }
    }
}

/// The status (JSON, `muster_fileguard::ExtensionStatus`) as `caller` may
/// see it. `client_state` is an `MFG_CLIENT_*` value; `detail` a C string
/// or null; `flags` `MFG_STATUS_*` bits.
///
/// # Safety
/// `engine` must be live; `detail` null or a valid C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_status(
    engine: *const Engine,
    caller: MfgCaller,
    client_state: u32,
    detail: *const c_char,
    flags: u32,
) -> MfgBuffer {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return MfgBuffer::EMPTY;
    };
    let detail = if detail.is_null() {
        String::new()
    } else {
        // SAFETY: non-null C string per the contract.
        unsafe { CStr::from_ptr(detail) }
            .to_string_lossy()
            .into_owned()
    };
    catch_unwind(AssertUnwindSafe(|| {
        engine
            .status(
                ClientState::from_raw(client_state),
                &detail,
                caller.into(),
                flags & MFG_STATUS_CACHE_PENDING != 0,
            )
            .to_json()
    }))
    .map(MfgBuffer::new)
    .unwrap_or(MfgBuffer::EMPTY)
}

/// The watch list (JSON, `muster_fileguard::TargetList`).
///
/// # Safety
/// `engine` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_targets(engine: *const Engine) -> MfgBuffer {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return MfgBuffer::EMPTY;
    };
    catch_unwind(AssertUnwindSafe(|| {
        serde_json::to_vec(&engine.targets()).unwrap_or_default()
    }))
    .map(MfgBuffer::new)
    .unwrap_or(MfgBuffer::EMPTY)
}

/// Counts an answer the extension gave without asking: 1 a deadline too
/// close, 2 an internal error or a response the kernel refused.
///
/// # Safety
/// `engine` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_count(engine: *const Engine, what: u32) {
    // SAFETY: the caller's contract above.
    if let Some(engine) = unsafe { engine.as_ref() } {
        match what {
            1 => engine.count_deadline_allow(),
            _ => engine.count_error(),
        }
    }
}

/// # Safety
/// `buffer` must come from this library and not be freed twice.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_buffer_free(buffer: MfgBuffer) {
    if !buffer.ptr.is_null() {
        // SAFETY: allocated by MfgBuffer::new with this length.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(buffer.ptr, buffer.len)) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_fileguard::{
        FREAD, FWRITE, MOUNT_APFS, MOUNT_NULLFS, MOUNT_READ_ONLY, MuteKind, O_TRUNC, Others,
    };
    use std::ffi::CString;
    use std::mem::{offset_of, size_of};
    use std::time::Instant;

    /// A Mac whose startup Data volume is `/dev/disk3s5`, and whose process
    /// roots and mounts are what the test sets.
    #[derive(Clone, Default)]
    struct Fake {
        roots: Arc<Mutex<Vec<ProcessRoot>>>,
        mounts: Arc<Mutex<Vec<Mount>>>,
        /// While set, reading the process roots hangs on process 66 until
        /// the test sends.
        stuck: Arc<Mutex<Option<std::sync::mpsc::Receiver<()>>>>,
        processes: Arc<Mutex<Vec<Running>>>,
    }

    impl Fake {
        fn system(&self) -> System {
            let roots = self.roots.clone();
            let stuck = self.stuck.clone();
            let mounts = self.mounts.clone();
            let processes = self.processes.clone();
            System {
                startup: vec![b"/dev/disk3s5".to_vec()],
                mounts: Box::new(move || mounts.lock().unwrap().clone()),
                processes: Box::new(move || processes.lock().unwrap().clone()),
                roots: Arc::new(move |reading: &AtomicI32| {
                    if let Some(wait) = stuck.lock().unwrap().take() {
                        reading.store(66, Ordering::SeqCst);
                        let _ = wait.recv();
                    }
                    roots.lock().unwrap().clone()
                }),
            }
        }
    }

    /// A block rule that protects reading /Users/example/Secret, with Launch
    /// Services and Time Machine exempt.
    fn secret_rules(mode: Mode) -> Vec<u8> {
        RuleSet::new(
            1,
            vec![Rule {
                id: "secret".into(),
                path: "/Users/example/Secret".into(),
                scope: Scope::Subtree,
                operations: vec![Operation::Read],
                mode,
                allowed: vec![
                    "signing:platform:com.apple.lsd".parse().unwrap(),
                    "signing:platform:com.apple.backupd".parse().unwrap(),
                ],
                allow_platform_binaries: false,
                notes: Default::default(),
                refused: Vec::new(),
                policy: String::new(),
                disabled: false,
                others: Others::Block,
                note: String::new(),
            }],
        )
        .to_json()
    }

    fn platform(executable: &'static [u8], signing_id: &'static [u8], pid: i32) -> MfgProcess {
        MfgProcess {
            executable: bytes(executable),
            signing_id: bytes(signing_id),
            team_id: bytes(b""),
            cdhash: std::ptr::null(),
            codesigning_flags: muster_fileguard::CS_VALID | muster_fileguard::CS_SIGNED,
            pid,
            platform_binary: true,
            pidversion: 0,
            parent_pid: 0,
            parent_pidversion: 0,
        }
    }

    fn file(path: &[u8], role: u32) -> MfgTarget {
        MfgTarget {
            path: bytes(path),
            name: bytes(b""),
            role,
            truncated: false,
        }
    }

    fn evaluate(
        engine: &Engine,
        process: &MfgProcess,
        event: EventKind,
        detail: i32,
        targets: &[MfgTarget],
    ) -> MfgVerdict {
        unsafe {
            muster_fileguard_evaluate(
                engine,
                event as u32,
                detail,
                process,
                targets.as_ptr(),
                targets.len(),
            )
        }
    }

    const TRANSLOCATED: &[u8] = b"/private/var/folders/xy/example/T/AppTranslocation/0A1B2C3D";
    const TIME_MACHINE: &str = "/Volumes/com.apple.TimeMachine.localsnapshots/Backups.backupdb/Mac/2026-12-03-120000/Macintosh HD - Data";

    const OWNER: MfgCaller = MfgCaller {
        uid: 501,
        guid: [1; 16],
        admin: true,
    };
    const OTHER_ADMIN: MfgCaller = MfgCaller {
        uid: 502,
        guid: [2; 16],
        admin: true,
    };
    const STANDARD: MfgCaller = MfgCaller {
        uid: 503,
        guid: [3; 16],
        admin: false,
    };
    const ROOT: MfgCaller = MfgCaller {
        uid: 0,
        guid: [0; 16],
        admin: true,
    };

    fn bytes(text: &[u8]) -> MfgBytes {
        MfgBytes {
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }

    fn take(buffer: MfgBuffer) -> Vec<u8> {
        let copy = if buffer.ptr.is_null() {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(buffer.ptr, buffer.len) }.to_vec()
        };
        unsafe { muster_fileguard_buffer_free(buffer) };
        copy
    }

    fn rules(revision: u64) -> Vec<u8> {
        RuleSet::new(
            revision,
            vec![Rule {
                id: "r1".into(),
                path: "/Users/example/Contracts".into(),
                scope: Scope::Subtree,
                operations: vec![Operation::Write, Operation::Delete],
                mode: Mode::Block,
                allowed: vec!["team:ABCDE12345".parse().unwrap()],
                allow_platform_binaries: false,
                notes: Default::default(),
                refused: Vec::new(),
                policy: String::new(),
                disabled: false,
                others: Others::Block,
                note: String::new(),
            }],
        )
        .to_json()
    }

    /// The kernel reports `path` for this watch list.
    fn watched(targets: &TargetList, path: &str) -> bool {
        targets
            .targets
            .iter()
            .any(|t| t.kind == MuteKind::Prefix && path.starts_with(&t.path))
    }

    const SEALED: u32 = muster_fileguard::CS_VALID
        | muster_fileguard::CS_SIGNED
        | muster_fileguard::CS_RUNTIME
        | muster_fileguard::CS_FORCED_LV;

    fn running(pid: i32, parent: i32, started: u64, executable: &str, team: &str) -> Running {
        Running {
            pid,
            parent,
            started,
            identity: Identity {
                executable: executable.as_bytes().into(),
                signing_id: b"com.example.app".as_slice().into(),
                team_id: team.as_bytes().into(),
                cdhash: None,
                codesigning_flags: SEALED,
                platform_binary: false,
            },
        }
    }

    /// `/bin/cat`, as process `pid` version `version` with its parent.
    fn cat(pid: i32, version: u32, parent: (i32, u32)) -> MfgProcess {
        MfgProcess {
            executable: bytes(b"/bin/cat"),
            signing_id: bytes(b"com.apple.cat"),
            team_id: bytes(b""),
            cdhash: std::ptr::null(),
            codesigning_flags: muster_fileguard::CS_VALID | muster_fileguard::CS_SIGNED,
            pid,
            platform_binary: true,
            pidversion: version,
            parent_pid: parent.0,
            parent_pidversion: parent.1,
        }
    }

    /// This test process, as the process table and its signature show it.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_process_table_shows_this_process_and_its_parent() {
        let me = std::process::id() as i32;
        let found = super::running(me).expect("this process");
        // SAFETY: getppid cannot fail.
        assert_eq!(found.parent, unsafe { libc::getppid() });
        let exe = std::env::current_exe().unwrap();
        let shown = String::from_utf8(found.identity.executable.to_vec()).unwrap();
        assert!(
            shown.ends_with(exe.file_name().unwrap().to_str().unwrap()),
            "{shown}"
        );
        assert!(found.started > 0);
        // A test binary is signed ad hoc by the linker: no team.
        assert!(found.identity.team_id.is_empty());
        let all = super::running_processes();
        assert!(all.iter().any(|p| p.pid == me));
        assert!(all.iter().any(|p| p.pid == 1) || all.len() > 1);
    }

    const MFG_ALLOW: u32 = 0;
    const MFG_DENY: u32 = 1;

    /// A rule like an MSanta policy: the terminal's team may read anywhere
    /// in the process tree, the launcher's team may not, nobody else may.
    #[test]
    fn a_tree_rule_judges_a_process_by_who_started_it() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        // Started out of order: the tree is filled parents first.
        *fake.processes.lock().unwrap() = vec![
            running(
                200,
                100,
                30,
                "/Applications/Term.app/Contents/MacOS/Term",
                "ABCDE12345",
            ),
            running(1, 0, 10, "/sbin/launchd", ""),
            running(
                100,
                1,
                20,
                "/Applications/Launcher.app/Contents/MacOS/Launcher",
                "ZZZZZ99999",
            ),
            running(
                300,
                1,
                40,
                "/Applications/Other.app/Contents/MacOS/Other",
                "QQQQQ11111",
            ),
        ];
        let engine = Engine::open_with(dir.path(), fake.system());
        assert!(!engine.uses_ancestry());
        let set = RuleSet::new(
            1,
            vec![Rule {
                id: "agents".into(),
                path: "/Users/example/.claude".into(),
                scope: Scope::Subtree,
                operations: Operation::ALL.to_vec(),
                mode: Mode::Block,
                allowed: vec!["tree:team:ABCDE12345".parse().unwrap()],
                allow_platform_binaries: false,
                notes: Default::default(),
                refused: vec!["tree:team:ZZZZZ99999".parse().unwrap()],
                policy: "Agents".into(),
                disabled: false,
                others: Others::Block,
                note: String::new(),
            }],
        );
        engine.apply(&set.to_json(), OWNER.into()).unwrap();
        // SAFETY: a live engine.
        assert!(unsafe { muster_fileguard_uses_ancestry(&engine) });
        assert_eq!(unsafe { muster_fileguard_backfill(&engine) }, 4);
        let target = [file(b"/Users/example/.claude/settings.json", 0)];
        let read = |process: &MfgProcess| {
            evaluate(&engine, process, EventKind::Open, FREAD, &target).decision
        };
        // A shell of the terminal forks and runs cat: allowed, by the
        // terminal, which is closer than the launcher.
        unsafe { muster_fileguard_fork(&engine, 400, 7, 200, 3) };
        let image = cat(400, 8, (200, 3));
        unsafe { muster_fileguard_exec(&engine, &image, 7) };
        assert_eq!(read(&image), MFG_ALLOW);
        // A cat the tree has not heard of yet is judged by its parent.
        assert_eq!(read(&cat(401, 2, (200, 3))), MFG_ALLOW);
        assert_eq!(read(&cat(402, 2, (300, 1))), MFG_DENY);
        // Neither it nor its parent is known: its ancestry is unknown.
        assert_eq!(read(&cat(403, 2, (999, 1))), MFG_DENY);
        // A hardened CLI without library validation matches the listed
        // team on its own read. Its child gets no such exception.
        let cli = MfgProcess {
            executable: bytes(b"/usr/local/bin/tool"),
            signing_id: bytes(b"com.example.tool"),
            team_id: bytes(b"ABCDE12345"),
            platform_binary: false,
            codesigning_flags: 0x2201_0301,
            ..cat(404, 2, (300, 1))
        };
        unsafe { muster_fileguard_exec(&engine, &cli, 1) };
        assert_eq!(read(&cli), MFG_ALLOW);
        assert_eq!(read(&cat(405, 2, (404, 2))), MFG_DENY);
        // The launcher itself is blocked.
        let launcher = MfgProcess {
            executable: bytes(b"/Applications/Launcher.app/Contents/MacOS/Launcher"),
            team_id: bytes(b"ZZZZZ99999"),
            platform_binary: false,
            codesigning_flags: SEALED,
            ..cat(100, 5, (1, 1))
        };
        assert_eq!(read(&launcher), MFG_DENY);
        // The terminal exits; what it started keeps its ancestry.
        unsafe { muster_fileguard_exit(&engine, 200, 3) };
        assert_eq!(read(&image), MFG_ALLOW);
        unsafe { muster_fileguard_exit(&engine, 400, 8) };
        // Pid 400 used again, by a process the other app starts.
        unsafe { muster_fileguard_fork(&engine, 400, 9, 300, 1) };
        assert_eq!(read(&cat(400, 9, (300, 1))), MFG_DENY);
        // Unreadable calls change nothing.
        unsafe { muster_fileguard_exec(&engine, std::ptr::null(), 0) };
        unsafe { muster_fileguard_exit(std::ptr::null(), 1, 1) };
        assert!(!unsafe { muster_fileguard_uses_ancestry(std::ptr::null()) });
    }

    /// The header's `_Static_assert`s pin the same numbers.
    #[test]
    fn the_c_layout_matches_the_header() {
        assert_eq!(size_of::<MfgBytes>(), 16);
        assert_eq!(size_of::<MfgBuffer>(), 16);
        assert_eq!(size_of::<MfgProcess>(), 80);
        assert_eq!(offset_of!(MfgProcess, cdhash), 48);
        assert_eq!(offset_of!(MfgProcess, codesigning_flags), 56);
        assert_eq!(offset_of!(MfgProcess, pid), 60);
        assert_eq!(offset_of!(MfgProcess, platform_binary), 64);
        assert_eq!(offset_of!(MfgProcess, pidversion), 68);
        assert_eq!(offset_of!(MfgProcess, parent_pid), 72);
        assert_eq!(offset_of!(MfgProcess, parent_pidversion), 76);
        assert_eq!(size_of::<MfgTarget>(), 40);
        assert_eq!(offset_of!(MfgTarget, role), 32);
        assert_eq!(offset_of!(MfgTarget, truncated), 36);
        assert_eq!(size_of::<MfgVerdict>(), 16);
        assert_eq!(offset_of!(MfgVerdict, cache), 12);
        assert_eq!(size_of::<MfgCaller>(), 24);
        assert_eq!(offset_of!(MfgCaller, guid), 4);
        assert_eq!(offset_of!(MfgCaller, admin), 20);
        // The values the header repeats.
        let header = include_str!("../include/muster_fileguard.h");
        for line in [
            format!("MFG_MOUNT_READ_ONLY = {MOUNT_READ_ONLY}"),
            format!("MFG_MOUNT_NULLFS = {MOUNT_NULLFS}"),
            format!("MFG_MOUNT_APFS = {MOUNT_APFS}"),
            format!("MFG_STATUS_CACHE_PENDING = {MFG_STATUS_CACHE_PENDING}"),
        ] {
            assert!(header.contains(&line), "{line}");
        }
    }

    #[test]
    fn an_applied_set_is_stored_enforced_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("FileGuard");
        let c_dir = CString::new(state.to_str().unwrap()).unwrap();
        let engine = unsafe { muster_fileguard_open(c_dir.as_ptr()) };
        assert!(!engine.is_null());
        let mode = fs::metadata(&state).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);

        let set = rules(5);
        let mut error = MfgBuffer::EMPTY;
        assert!(unsafe {
            muster_fileguard_apply(engine, OWNER, set.as_ptr(), set.len(), &mut error)
        });
        assert!(error.ptr.is_null());
        let stored = fs::metadata(state.join(RULES_FILE)).unwrap();
        assert_eq!(stored.permissions().mode() & 0o777, 0o600);

        let rm = MfgProcess {
            executable: bytes(b"/bin/rm"),
            signing_id: bytes(b"com.apple.rm"),
            team_id: bytes(b""),
            cdhash: std::ptr::null(),
            codesigning_flags: muster_fileguard::CS_VALID | muster_fileguard::CS_SIGNED,
            pid: 4242,
            platform_binary: true,
            pidversion: 0,
            parent_pid: 0,
            parent_pidversion: 0,
        };
        let target = MfgTarget {
            path: bytes(b"/Users/example/Contracts/a.pdf"),
            name: bytes(b""),
            role: 0,
            truncated: false,
        };
        let verdict = unsafe {
            muster_fileguard_evaluate(engine, EventKind::Unlink as u32, 0, &rm, &target, 1)
        };
        assert_eq!(verdict.decision, 1);
        assert_eq!(verdict.operation, u32::from(Operation::Delete.bit()));
        let read = unsafe {
            muster_fileguard_evaluate(engine, EventKind::Open as u32, FREAD, &rm, &target, 1)
        };
        assert_eq!(read.decision, 0);
        assert_eq!(read.authorized_flags, u32::MAX);
        let write = unsafe {
            muster_fileguard_evaluate(engine, EventKind::Open as u32, FWRITE, &rm, &target, 1)
        };
        assert_eq!((write.decision, write.authorized_flags), (1, 0));
        let emptied = unsafe {
            muster_fileguard_evaluate(
                engine,
                EventKind::Open as u32,
                FREAD | O_TRUNC,
                &rm,
                &target,
                1,
            )
        };
        assert_eq!(emptied.decision, 1);
        // Mounting over a directory above the rule, named through the Data
        // volume, is refused whoever asks.
        let mount_point = MfgTarget {
            path: bytes(b"/System/Volumes/Data/Users/example"),
            ..target
        };
        let mounted = unsafe {
            muster_fileguard_evaluate(engine, EventKind::Mount as u32, 0, &rm, &mount_point, 1)
        };
        assert_eq!(mounted.decision, 1);
        assert_eq!(mounted.operation, u32::from(Operation::Mount.bit()));
        // So is a root inside the rule.
        let root = MfgTarget {
            path: bytes(b"/Users/example/Contracts/jail"),
            ..target
        };
        let chrooted = unsafe {
            muster_fileguard_evaluate(engine, EventKind::Chroot as u32, 0, &rm, &root, 1)
        };
        assert_eq!(chrooted.decision, 1);
        assert_eq!(chrooted.operation, u32::from(Operation::Chroot.bit()));
        // And a writable nullfs mount of the rule's files, wherever it lands.
        let shown = [
            MfgTarget {
                path: bytes(b"/private/tmp/view"),
                ..target
            },
            MfgTarget {
                path: bytes(b"/Users/example"),
                role: 2,
                ..target
            },
        ];
        let writable = unsafe {
            muster_fileguard_evaluate(
                engine,
                EventKind::Mount as u32,
                MOUNT_NULLFS,
                &rm,
                shown.as_ptr(),
                2,
            )
        };
        assert_eq!(writable.decision, 1);
        assert_eq!(writable.operation, u32::from(Operation::Mount.bit()));
        let read_only = unsafe {
            muster_fileguard_evaluate(
                engine,
                EventKind::Mount as u32,
                MOUNT_NULLFS | MOUNT_READ_ONLY,
                &rm,
                shown.as_ptr(),
                2,
            )
        };
        assert_eq!(read_only.decision, 0, "the rule does not block reading");

        let detail = CString::new("ok").unwrap();
        let status = take(unsafe {
            muster_fileguard_status(engine, OWNER, 1, detail.as_ptr(), MFG_STATUS_CACHE_PENDING)
        });
        let status = ExtensionStatus::parse(&status).unwrap();
        assert_eq!(status.client, ClientState::Running);
        assert_eq!(status.client_detail, "ok");
        assert_eq!(status.rules.revision, 5);
        assert!(status.editable);
        assert!(status.cache_pending);
        assert_eq!(status.owner, Some(501));
        assert_eq!(status.stats.denied, 6);
        assert_eq!(status.events.len(), 6);
        assert_eq!(status.events[3].operation, Operation::Mount);
        assert_eq!(status.events[4].operation, Operation::Chroot);
        assert_eq!(status.events[5].path, "/Users/example");
        assert_eq!(status.events[0].path, "/Users/example/Contracts/a.pdf");
        assert_eq!(status.events[0].rule, "r1");
        assert_eq!(status.events[0].pid, 4242);

        let targets: TargetList =
            serde_json::from_slice(&take(unsafe { muster_fileguard_targets(engine) })).unwrap();
        assert_eq!(targets.revision, 5);
        assert!(watched(&targets, "/Users/example/Contracts/a.pdf"));
        assert!(watched(&targets, "/Users/example/contracts"));
        // The extension's own directory is always watched.
        assert!(watched(&targets, state.join(RULES_FILE).to_str().unwrap()));
        unsafe { muster_fileguard_close(engine) };

        let reopened = Engine::open(&state);
        let status = reopened.status(ClientState::Starting, "", OWNER.into(), false);
        assert_eq!(status.rules, RuleSet::parse(&set).unwrap());
        assert!(status.load_error.is_empty());
        assert!(status.events.is_empty());
        assert!(!status.cache_pending);
        // Who manages the rules survives the restart too.
        assert_eq!(status.owner, Some(501));
        assert!(
            !reopened
                .status(ClientState::Running, "", OTHER_ADMIN.into(), false)
                .editable
        );
    }

    /// A snapshot of this Mac's startup Data volume shows every rule's
    /// files wherever it is mounted.
    #[cfg(target_os = "macos")]
    #[test]
    fn mounting_a_snapshot_of_the_startup_disk_reads_the_protected_files() {
        let startup = startup_volumes();
        assert_eq!(startup.len(), 1, "{startup:?}");
        assert!(startup[0].starts_with(b"/dev/disk"), "{startup:?}");
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path());
        let set = RuleSet::new(
            1,
            vec![Rule {
                id: "r1".into(),
                path: "/Users/example/Contracts".into(),
                scope: Scope::Subtree,
                operations: vec![Operation::Read],
                mode: Mode::Block,
                allowed: Vec::new(),
                allow_platform_binaries: false,
                notes: Default::default(),
                refused: Vec::new(),
                policy: String::new(),
                disabled: false,
                others: Others::Block,
                note: String::new(),
            }],
        )
        .to_json();
        engine.apply(&set, OWNER.into()).unwrap();

        let mut from = b"com.apple.TimeMachine.2026-12-03-120000.local@".to_vec();
        from.extend_from_slice(&startup[0]);
        let mount = |from: &[u8]| {
            let targets = [
                Target::file(
                    b"/Volumes/com.apple.TimeMachine.localsnapshots/x",
                    Role::Source,
                ),
                Target::file(from, Role::Mounted),
            ];
            let event = Event {
                kind: EventKind::Mount,
                detail: MOUNT_READ_ONLY | MOUNT_APFS,
                process: Process {
                    executable: b"/sbin/mount_apfs",
                    ..Process::default()
                },
                ancestry: Ancestry::Unknown,
                targets: &targets,
            };
            engine.evaluate(&event, 9)
        };
        let snapshot = mount(&from);
        assert_eq!(snapshot.decision, Decision::Deny);
        assert_eq!(snapshot.operation, Some(Operation::Read));
        assert_eq!(snapshot.target, 1);
        // Another disk's snapshot shows none of them.
        let other = mount(b"backup@/dev/disk99s1");
        assert_eq!(other.decision, Decision::Allow);
    }

    #[test]
    fn only_the_managing_account_changes_the_rules_or_sees_the_records() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path());
        // Nobody manages the rules yet: only an administrator may start.
        let refused = engine.apply(&rules(1), STANDARD.into()).unwrap_err();
        assert!(refused.contains("管理员"), "{refused}");
        assert!(!dir.path().join(RULES_FILE).exists());
        engine.apply(&rules(1), OWNER.into()).unwrap();
        assert_eq!(
            read_owner(dir.path()),
            Some(Owner {
                uid: 501,
                guid: Some([1; 16])
            })
        );

        let process = Process {
            executable: b"/bin/rm",
            ..Process::default()
        };
        let targets = [Target::file(b"/Users/example/Contracts/a", Role::Source)];
        engine.evaluate(
            &Event {
                kind: EventKind::Unlink,
                detail: 0,
                process,
                ancestry: Ancestry::Unknown,
                targets: &targets,
            },
            9,
        );

        for other in [OTHER_ADMIN, STANDARD] {
            let mut error = MfgBuffer::EMPTY;
            let empty = RuleSet::new(2, Vec::new()).to_json();
            assert!(!unsafe {
                muster_fileguard_apply(&engine, other, empty.as_ptr(), empty.len(), &mut error)
            });
            let message = String::from_utf8(take(error)).unwrap();
            assert!(message.contains("501"), "{message}");
            let status = engine.status(ClientState::Running, "", other.into(), false);
            assert!(!status.editable);
            assert_eq!(status.rules.rules.len(), 1);
            assert_eq!(status.stats.denied, 1);
            assert!(status.events.is_empty(), "records are the owner's");
        }
        let root = MfgCaller {
            uid: 0,
            guid: [0; 16],
            admin: false,
        };
        assert_eq!(
            engine
                .status(ClientState::Running, "", root.into(), false)
                .events
                .len(),
            1
        );
        assert_eq!(
            engine
                .status(ClientState::Running, "", OWNER.into(), false)
                .events
                .len(),
            1
        );

        // An empty set gives the rules up; the next administrator takes over
        // without seeing the previous records.
        engine
            .apply(&RuleSet::new(2, Vec::new()).to_json(), OWNER.into())
            .unwrap();
        assert_eq!(read_owner(dir.path()), None);
        engine.apply(&rules(3), OTHER_ADMIN.into()).unwrap();
        let status = engine.status(ClientState::Running, "", OTHER_ADMIN.into(), false);
        assert_eq!(status.owner, Some(502));
        assert!(status.editable);
        assert!(status.events.is_empty());
        assert!(engine.apply(&rules(4), OWNER.into()).is_err());

        // The managing account must still be an administrator, and the same
        // account: a demoted one, or a new one given its user id, is not.
        let demoted = MfgCaller {
            admin: false,
            ..OTHER_ADMIN
        };
        let reused = MfgCaller {
            guid: [9; 16],
            ..OTHER_ADMIN
        };
        for caller in [demoted, reused] {
            assert!(engine.apply(&rules(5), caller.into()).is_err());
            let status = engine.status(ClientState::Running, "", caller.into(), false);
            assert!(!status.editable);
        }
        engine.apply(&rules(5), OTHER_ADMIN.into()).unwrap();
    }

    #[test]
    fn a_record_decided_under_the_previous_managers_rules_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path());
        engine.apply(&rules(1), OWNER.into()).unwrap();
        // A decision snapshots the rules and the recorder thread records it
        // afterwards (ADR 0023); the rules change hands in between.
        let era = engine.read().era;
        engine
            .apply(&RuleSet::new(2, Vec::new()).to_json(), OWNER.into())
            .unwrap();
        let record = EventRecord {
            unix_ms: 1,
            decision: Decision::Deny,
            operation: Operation::Delete,
            path: "/Users/example/Contracts/a".into(),
            process: "/bin/rm".into(),
            signing_id: String::new(),
            team_id: String::new(),
            pid: 9,
            rule: "r1".into(),
        };
        engine.events().keep(era, record.clone());
        engine.apply(&rules(3), OTHER_ADMIN.into()).unwrap();
        let status = engine.status(ClientState::Running, "", OTHER_ADMIN.into(), false);
        assert!(status.events.is_empty());
        // Records under the current manager's rules are kept.
        let era = engine.read().era;
        engine.events().keep(era, record);
        let status = engine.status(ClientState::Running, "", OTHER_ADMIN.into(), false);
        assert_eq!(status.events.len(), 1);
    }

    #[test]
    fn a_damaged_owner_record_lets_an_administrator_take_over() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(OWNER_FILE), b"{not json").unwrap();
        let engine = Engine::open(dir.path());
        let status = engine.status(ClientState::Running, "", OTHER_ADMIN.into(), false);
        assert_eq!(status.owner, None);
        assert!(status.editable);
        assert!(
            !engine
                .status(ClientState::Running, "", STANDARD.into(), false)
                .editable
        );
    }

    #[test]
    fn an_invalid_set_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path());
        engine.apply(&rules(1), OWNER.into()).unwrap();
        let bad = br#"{"format":"muster.fileguard.rules","version":1,"rules":[{"id":"r1","path":"/","operations":["write"]}]}"#;
        let mut error = MfgBuffer::EMPTY;
        assert!(!unsafe {
            muster_fileguard_apply(&engine, OWNER, bad.as_ptr(), bad.len(), &mut error)
        });
        let message = String::from_utf8(take(error)).unwrap();
        assert!(message.contains("根目录"), "{message}");
        assert_eq!(
            engine
                .status(ClientState::Running, "", OWNER.into(), false)
                .rules
                .revision,
            1
        );
        assert_eq!(
            RuleSet::parse(&fs::read(dir.path().join(RULES_FILE)).unwrap())
                .unwrap()
                .revision,
            1
        );
    }

    #[test]
    fn a_damaged_store_is_reported_and_enforces_only_its_own_protection() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(RULES_FILE), b"{not json").unwrap();
        let engine = Engine::open(dir.path());
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(
            status.load_error.contains("unreadable"),
            "{}",
            status.load_error
        );
        assert!(status.rules.rules.is_empty());
        let targets = engine.targets();
        assert!(watched(
            &targets,
            dir.path().join(RULES_FILE).to_str().unwrap()
        ));
    }

    #[test]
    fn unreadable_calls_fail_open_and_are_counted() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path());
        let process = MfgProcess {
            executable: bytes(b"/bin/rm"),
            signing_id: bytes(b""),
            team_id: bytes(b""),
            cdhash: std::ptr::null(),
            codesigning_flags: 0,
            pid: 1,
            platform_binary: false,
            pidversion: 0,
            parent_pid: 0,
            parent_pidversion: 0,
        };
        let target = MfgTarget {
            path: bytes(b"/x"),
            name: bytes(b""),
            role: 0,
            truncated: false,
        };
        let open = MfgVerdict::from(Verdict::FAIL_OPEN);
        unsafe {
            assert_eq!(
                muster_fileguard_evaluate(&engine, 99, 0, &process, &target, 1),
                open
            );
            assert_eq!(
                muster_fileguard_evaluate(&engine, 2, 0, std::ptr::null(), &target, 1),
                open
            );
            assert_eq!(
                muster_fileguard_evaluate(&engine, 2, 0, &process, &target, 0),
                open
            );
            assert_eq!(
                muster_fileguard_evaluate(&engine, 2, 0, &process, &target, 9),
                open
            );
            assert_eq!(
                muster_fileguard_evaluate(std::ptr::null(), 2, 0, &process, &target, 1),
                open
            );
            muster_fileguard_count(&engine, 1);
        }
        let stats = engine
            .status(ClientState::Running, "", STANDARD.into(), false)
            .stats;
        assert_eq!(stats.errors, 4);
        assert_eq!(stats.deadline_allows, 1);
        assert!(unsafe { muster_fileguard_open(std::ptr::null()) }.is_null());
    }

    #[test]
    fn deciding_never_waits_for_the_records() {
        // ADR 0023: a denial is counted at once and recorded off the
        // decision path, so a held records lock does not hold it up.
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(Engine::open(dir.path()));
        engine.apply(&rules(1), OWNER.into()).unwrap();
        let held = engine.events();
        let deciding = engine.clone();
        let (sent, decided) = mpsc::channel();
        std::thread::spawn(move || {
            let targets = [Target::file(
                b"/Users/example/Contracts/a.pdf",
                Role::Source,
            )];
            let process = Process {
                executable: b"/bin/rm",
                codesigning_flags: 0,
                ..Process::default()
            };
            let verdict = deciding.evaluate(
                &Event {
                    kind: EventKind::Unlink,
                    detail: 0,
                    process,
                    ancestry: Ancestry::Unknown,
                    targets: &targets,
                },
                7,
            );
            sent.send(verdict.decision).unwrap();
        });
        let decision = decided.recv_timeout(Duration::from_secs(5));
        assert_eq!(
            decision,
            Ok(Decision::Deny),
            "decided while the records were locked"
        );
        assert!(held.ring.is_empty());
        drop(held);
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.stats.denied, 1);
        assert_eq!(status.events.len(), 1, "the status waits for the recorder");
        assert_eq!(status.events[0].path, "/Users/example/Contracts/a.pdf");
        assert_eq!(status.events[0].process, "/bin/rm");
        assert_eq!(status.events[0].pid, 7);
    }

    #[test]
    fn records_keep_only_the_newest() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path());
        engine.apply(&rules(1), OWNER.into()).unwrap();
        let process = Process {
            executable: b"/bin/rm",
            codesigning_flags: 0,
            ..Process::default()
        };
        for i in 0..MAX_EVENTS + 3 {
            let path = format!("/Users/example/Contracts/f{i}");
            let targets = [Target::file(path.as_bytes(), Role::Source)];
            engine.evaluate(
                &Event {
                    kind: EventKind::Unlink,
                    detail: 0,
                    process,
                    ancestry: Ancestry::Unknown,
                    targets: &targets,
                },
                7,
            );
        }
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.events.len(), MAX_EVENTS);
        assert_eq!(status.events[0].path, "/Users/example/Contracts/f3");
        assert_eq!(status.stats.denied, (MAX_EVENTS + 3) as u64);
    }

    /// An exempt process may mount what shows a rule's files (Launch
    /// Services translocating an app inside the rule, Time Machine mounting
    /// a local snapshot); others may not. What such a mount shows is not
    /// followed: below its mount point no rule names the files, and reading
    /// them there is not judged (ADR 0023, the exempt mounter's exposure).
    #[test]
    fn an_exempt_mount_shows_the_files_where_no_rule_watches() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        let lsd = platform(b"/usr/libexec/lsd", b"com.apple.lsd", 88);
        let backupd = platform(
            b"/System/Library/CoreServices/backupd.bundle/Contents/Resources/backupd",
            b"com.apple.backupd",
            87,
        );
        let cat = platform(b"/bin/cat", b"com.apple.cat", 89);

        let translocation = [
            file(TRANSLOCATED, 0),
            file(b"/Users/example/Secret/Tool.app", 2),
        ];
        let detail = MOUNT_NULLFS | MOUNT_READ_ONLY;
        let refused = evaluate(&engine, &cat, EventKind::Mount, detail, &translocation);
        assert_eq!(refused.decision, 1);
        assert_eq!(refused.operation, u32::from(Operation::Read.bit()));
        let allowed = evaluate(&engine, &lsd, EventKind::Mount, detail, &translocation);
        assert_eq!(allowed.decision, 0);
        assert!(!allowed.cache);

        let snapshot = [
            file(TIME_MACHINE.as_bytes(), 0),
            file(
                b"com.apple.TimeMachine.2026-12-03-120000.local@/dev/disk3s5",
                2,
            ),
        ];
        let detail = MOUNT_READ_ONLY | MOUNT_APFS;
        assert_eq!(
            evaluate(&engine, &cat, EventKind::Mount, detail, &snapshot).decision,
            1
        );
        assert_eq!(
            evaluate(&engine, &backupd, EventKind::Mount, detail, &snapshot).decision,
            0
        );

        // Once mounted, the files are also below the mount points, which no
        // rule names and the watch list does not hold.
        let mut binary = TRANSLOCATED.to_vec();
        binary.extend_from_slice(b"/Tool.app/Contents/MacOS/Tool");
        let key = format!("{TIME_MACHINE}/Users/example/Secret/key");
        let targets = engine.targets();
        for path in [&binary[..], key.as_bytes()] {
            let read = evaluate(&engine, &cat, EventKind::Open, FREAD, &[file(path, 0)]);
            assert_eq!(read.decision, 0);
            assert!(!watched(&targets, std::str::from_utf8(path).unwrap()));
        }
        assert!(watched(&targets, "/Users/example/Secret/key"));
    }

    /// A stored set an earlier build accepted keeps every rule this build
    /// still accepts in force; the others are left out and returned as
    /// they were stored, to the managing account only.
    #[test]
    fn a_stored_rule_now_refused_is_left_out_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        engine.apply(&rules(1), OWNER.into()).unwrap();
        drop(engine);
        // An earlier build stored a rule for /Users/Shared next to it.
        let mut stored = RuleSet::parse(&rules(1)).unwrap();
        let shared = Rule {
            id: "r2".into(),
            path: "/Users/Shared".into(),
            note: "shared drafts".into(),
            ..stored.rules[0].clone()
        };
        stored.rules.push(shared.clone());
        fs::write(dir.path().join(RULES_FILE), stored.to_json()).unwrap();

        let engine = Engine::open_with(dir.path(), Fake::default().system());
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(status.load_error.is_empty(), "{}", status.load_error);
        assert_eq!(status.rules, RuleSet::parse(&rules(1)).unwrap());
        assert_eq!(status.dropped_rules.len(), 1);
        let dropped = &status.dropped_rules[0];
        assert_eq!(
            serde_json::from_value::<Rule>(dropped.rule.clone()).unwrap(),
            shared
        );
        assert!(dropped.reason.contains("/Users"), "{}", dropped.reason);
        // It reaches the app with the status.
        let read = ExtensionStatus::parse(&status.to_json()).unwrap();
        assert_eq!(read.dropped_rules, status.dropped_rules);
        let targets = [Target::file(b"/Users/example/Contracts/a", Role::Source)];
        let unlink = Event {
            kind: EventKind::Unlink,
            detail: 0,
            process: Process {
                executable: b"/bin/rm",
                ..Process::default()
            },
            ancestry: Ancestry::Unknown,
            targets: &targets,
        };
        assert_eq!(engine.evaluate(&unlink, 9).decision, Decision::Deny);
        // Others see the rules in force, not what was left out.
        let other = engine.status(ClientState::Running, "", OTHER_ADMIN.into(), false);
        assert!(other.dropped_rules.is_empty());
        assert_eq!(other.rules.rules.len(), 1);
        // Saving a set this build accepts stores it without them.
        engine.apply(&rules(2), OWNER.into()).unwrap();
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(status.dropped_rules.is_empty());
        drop(engine);
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(status.dropped_rules.is_empty());
        assert_eq!(status.rules.rules.len(), 1);
    }

    /// A process whose root is a rule's path, inside it or above it, names
    /// its mount points where the rule cannot see them.
    #[test]
    fn a_rule_over_a_process_root_is_refused() {
        let fake = Fake::default();
        *fake.roots.lock().unwrap() = vec![
            ProcessRoot {
                pid: 77,
                path: b"/Users/example".to_vec(),
            },
            ProcessRoot {
                pid: 78,
                path: b"/private/var/empty".to_vec(),
            },
        ];
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), fake.system());
        let refused = engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap_err();
        assert!(refused.contains("77"), "{refused}");
        assert!(refused.contains("/Users/example"), "{refused}");
        assert!(!dir.path().join(RULES_FILE).exists());
        // An audit rule refuses nothing; rules can always be removed.
        engine
            .apply(&secret_rules(Mode::Audit), OWNER.into())
            .unwrap();
        engine
            .apply(&RuleSet::new(2, Vec::new()).to_json(), OWNER.into())
            .unwrap();
        fake.roots.lock().unwrap().clear();
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        let notice = |engine: &Engine, caller: MfgCaller| {
            engine
                .status(ClientState::Running, "", caller.into(), false)
                .roots_notice
        };
        assert!(!unsafe { muster_fileguard_check_roots(&engine) });
        assert!(notice(&engine, OWNER).is_empty());
        // A root taken after the rules were applied is reported, to the
        // managing account only.
        fake.roots.lock().unwrap().push(ProcessRoot {
            pid: 79,
            path: b"/Users/example/Secret/jail".to_vec(),
        });
        assert!(unsafe { muster_fileguard_check_roots(&engine) });
        assert!(
            notice(&engine, OWNER).contains("79"),
            "{}",
            notice(&engine, OWNER)
        );
        assert!(notice(&engine, OTHER_ADMIN).is_empty());
        // It holds up a set that blocks there again, not one that relaxes.
        engine
            .apply(&secret_rules(Mode::Audit), OWNER.into())
            .unwrap();
        let refused = engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap_err();
        assert!(refused.contains("79"), "{refused}");
        fake.roots.lock().unwrap().clear();
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        assert!(!engine.check_roots());
        assert!(notice(&engine, OWNER).is_empty());

        // A scan that hangs (a directory on a dead network volume) is
        // waited for at most two seconds and never started twice. Meanwhile
        // a set that blocks somewhere new is refused, naming the process
        // the scan hangs on and the network volumes, and the rules in force
        // stay; a set that blocks nowhere new is applied.
        let (release, wait) = std::sync::mpsc::channel();
        *fake.stuck.lock().unwrap() = Some(wait);
        *fake.mounts.lock().unwrap() = vec![Mount {
            point: b"/Volumes/share".to_vec(),
            from: b"//example@server.example/share".to_vec(),
            detail: 0,
            network: true,
        }];
        let in_force = RuleSet::parse(&secret_rules(Mode::Block)).unwrap();
        let mut wider = in_force.clone();
        wider
            .rules
            .push(RuleSet::parse(&rules(1)).unwrap().rules.remove(0));
        let started = Instant::now();
        let refused = engine.apply(&wider.to_json(), OWNER.into()).unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(refused.contains("2 秒"), "{refused}");
        assert!(refused.contains("66"), "{refused}");
        assert!(refused.contains("/Volumes/share"), "{refused}");
        assert!(refused.contains("强制卸载"), "{refused}");
        assert!(refused.contains("结束这个进程无济于事"), "{refused}");
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.rules, in_force);
        let again = Instant::now();
        assert!(engine.check_roots());
        assert!(again.elapsed() < Duration::from_millis(500));
        assert!(
            notice(&engine, OWNER).contains("66"),
            "{}",
            notice(&engine, OWNER)
        );
        assert!(
            engine
                .apply(&secret_rules(Mode::Block), OWNER.into())
                .is_ok()
        );
        let mut exact = in_force.clone();
        exact.rules[0].scope = Scope::Exact;
        engine.apply(&exact.to_json(), OWNER.into()).unwrap();
        // Back to the subtree is somewhere new.
        assert!(engine.apply(&in_force.to_json(), OWNER.into()).is_err());
        engine
            .apply(&secret_rules(Mode::Audit), OWNER.into())
            .unwrap();
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while engine.scanning.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        engine.apply(&wider.to_json(), OWNER.into()).unwrap();
        assert!(!engine.check_roots());
        assert!(notice(&engine, OWNER).is_empty());
    }

    /// A nullfs mount made before a rule was judged without it. A block
    /// rule that newly protects what it shows waits until it is gone.
    #[test]
    fn a_mount_that_already_shows_newly_blocked_files_is_refused() {
        let fake = Fake::default();
        let translocated = |from: &[u8], detail: i32| Mount {
            point: TRANSLOCATED.to_vec(),
            from: from.to_vec(),
            detail,
            network: false,
        };
        let read_only = MOUNT_NULLFS | MOUNT_READ_ONLY;
        let app = b"/Users/example/Secret/Tool.app";
        *fake.mounts.lock().unwrap() = vec![
            Mount {
                point: b"/".to_vec(),
                from: b"/dev/disk3s1s1".to_vec(),
                detail: MOUNT_APFS | MOUNT_READ_ONLY,
                network: false,
            },
            translocated(app, read_only),
        ];
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), fake.system());
        let block = secret_rules(Mode::Block);
        let refused = engine.apply(&block, OWNER.into()).unwrap_err();
        assert!(refused.contains("规则 secret"), "{refused}");
        assert!(refused.contains(&lossy(TRANSLOCATED)), "{refused}");
        assert!(refused.contains("Tool.app"), "{refused}");
        assert!(refused.contains("com.apple.quarantine"), "{refused}");
        assert!(!dir.path().join(RULES_FILE).exists());
        // An audit rule, or a block rule that does not protect reading,
        // refuses nothing.
        engine
            .apply(&secret_rules(Mode::Audit), OWNER.into())
            .unwrap();
        let mut write_only = RuleSet::parse(&block).unwrap();
        write_only.rules[0].operations = vec![Operation::Write];
        write_only.revision = 2;
        engine.apply(&write_only.to_json(), OWNER.into()).unwrap();
        // Nor does a mount of something else.
        *fake.mounts.lock().unwrap() =
            vec![translocated(b"/Users/example/Other/Tool.app", read_only)];
        engine.apply(&block, OWNER.into()).unwrap();
        // A mount made under the rule (by an exempt program) does not hold
        // up the same rule again, or one that relaxes it.
        *fake.mounts.lock().unwrap() = vec![translocated(app, read_only)];
        engine.apply(&block, OWNER.into()).unwrap();
        engine.apply(&write_only.to_json(), OWNER.into()).unwrap();
        // It does hold up reading protected again, or a rule above.
        assert!(engine.apply(&block, OWNER.into()).is_err());
        let mut above = RuleSet::parse(&block).unwrap();
        above.rules[0].path = "/Users/example/Projects".into();
        engine.apply(&above.to_json(), OWNER.into()).unwrap();
        *fake.mounts.lock().unwrap() = vec![translocated(b"/Users/example/Projects", read_only)];
        let mut wider = above.clone();
        wider.rules[0].path = "/Users/example/Projects/Secret".into();
        engine.apply(&wider.to_json(), OWNER.into()).unwrap();
        // A source the engine cannot place could be anything.
        engine
            .apply(&RuleSet::new(3, Vec::new()).to_json(), OWNER.into())
            .unwrap();
        *fake.mounts.lock().unwrap() = vec![translocated(b"Tool.app", read_only)];
        assert!(engine.apply(&block, OWNER.into()).is_err());
        // A writable mount shows the files for everything: it holds up a
        // rule that protects only writing.
        *fake.mounts.lock().unwrap() = vec![translocated(b"/Users/example", MOUNT_NULLFS)];
        let refused = engine
            .apply(&write_only.to_json(), OWNER.into())
            .unwrap_err();
        assert!(refused.contains("可写"), "{refused}");
        assert!(engine.apply(&block, OWNER.into()).is_err());
        // Once it is gone the rule is applied.
        fake.mounts.lock().unwrap().clear();
        engine.apply(&block, OWNER.into()).unwrap();
    }

    #[test]
    fn newly_blocked_keeps_what_the_rules_in_force_do_not_block() {
        let rule = |path: &str, scope: Scope, mode: Mode, operations: &[Operation]| Rule {
            id: path.into(),
            path: path.into(),
            scope,
            operations: operations.to_vec(),
            mode,
            allowed: Vec::new(),
            allow_platform_binaries: false,
            notes: Default::default(),
            refused: Vec::new(),
            policy: String::new(),
            disabled: false,
            others: Others::Block,
            note: String::new(),
        };
        let set = |rules: Vec<Rule>| RuleSet {
            rules,
            ..RuleSet::default()
        };
        let (read, write) = (Operation::Read, Operation::Write);
        let notes = "/Users/example/Notes";
        let inside = "/Users/example/Notes/2026";
        let current = set(vec![rule(notes, Scope::Subtree, Mode::Block, &[write])]);
        let operations = |next: RuleSet| -> Vec<Vec<Operation>> {
            newly_blocked(&current, &next)
                .into_iter()
                .map(|rule| rule.operations)
                .collect()
        };
        assert!(operations(current.clone()).is_empty());
        assert!(
            operations(set(vec![rule(inside, Scope::Exact, Mode::Block, &[write])])).is_empty()
        );
        assert!(
            operations(set(vec![rule(notes, Scope::Subtree, Mode::Audit, &[read])])).is_empty()
        );
        assert_eq!(
            operations(set(vec![rule(
                inside,
                Scope::Subtree,
                Mode::Block,
                &[read, write]
            )])),
            [vec![read]]
        );
        assert_eq!(
            operations(set(vec![rule(
                "/Users/example",
                Scope::Subtree,
                Mode::Block,
                &[write]
            )])),
            [vec![write]]
        );
        // An audit rule in force covers nothing.
        let audited = set(vec![rule(notes, Scope::Subtree, Mode::Audit, &[read])]);
        assert_eq!(
            newly_blocked(
                &audited,
                &set(vec![rule(notes, Scope::Subtree, Mode::Block, &[read])])
            )
            .len(),
            1
        );
    }

    #[test]
    fn only_a_block_rule_somewhere_new_blocks_more() {
        use Mode::{Audit, Block};
        use Scope::{Exact, Subtree};
        let set = |rules: &[(&str, Scope, Mode)]| RuleSet {
            rules: rules
                .iter()
                .enumerate()
                .map(|(i, (path, scope, mode))| Rule {
                    id: format!("r{i}"),
                    path: (*path).into(),
                    scope: *scope,
                    operations: vec![Operation::Write],
                    mode: *mode,
                    allowed: Vec::new(),
                    allow_platform_binaries: false,
                    notes: Default::default(),
                    refused: Vec::new(),
                    policy: String::new(),
                    disabled: false,
                    others: Others::Block,
                    note: String::new(),
                })
                .collect(),
            ..RuleSet::default()
        };
        let notes = "/Users/example/Notes";
        let inside = "/Users/example/Notes/2026";
        let current = set(&[(notes, Subtree, Block)]);
        assert!(!blocks_more(&current, &set(&[])));
        assert!(!blocks_more(&current, &current));
        assert!(!blocks_more(&current, &set(&[(notes, Exact, Block)])));
        assert!(!blocks_more(&current, &set(&[(inside, Subtree, Block)])));
        assert!(!blocks_more(
            &current,
            &set(&[("/users/EXAMPLE/notes", Subtree, Block)])
        ));
        assert!(!blocks_more(&current, &set(&[(notes, Subtree, Audit)])));
        assert!(!blocks_more(
            &current,
            &set(&[("/Users/example/Other", Subtree, Audit)])
        ));
        assert!(blocks_more(
            &current,
            &set(&[("/Users/example", Subtree, Block)])
        ));
        assert!(blocks_more(
            &current,
            &set(&[("/Users/example/Other", Exact, Block)])
        ));
        let exact = set(&[(notes, Exact, Block)]);
        assert!(!blocks_more(&exact, &exact));
        assert!(blocks_more(&exact, &set(&[(notes, Subtree, Block)])));
        assert!(blocks_more(&exact, &set(&[(inside, Exact, Block)])));
        assert!(blocks_more(&set(&[(notes, Subtree, Audit)]), &current));
        // A rule of the default policy that lists nobody yet blocks nothing,
        // and covers nothing for a rule that comes after it (ADR 0023).
        let mut listing_nobody = set(&[("/Users/example", Subtree, Block)]);
        listing_nobody.rules[0].others = Others::Allow;
        assert!(!blocks_more(&current, &listing_nobody));
        assert!(blocks_more(&listing_nobody, &current));
        let mut listing_one = listing_nobody.clone();
        listing_one.rules[0].refused = vec!["team:ABCDE12345".parse().unwrap()];
        assert!(blocks_more(&current, &listing_one));
        // A turned-off rule blocks nothing either (ADR 0023).
        let mut off = set(&[("/Users/example", Subtree, Block)]);
        off.rules[0].disabled = true;
        assert!(!blocks_more(&current, &off));
        assert!(blocks_more(&off, &current));
    }

    /// A profile's policy replaces the rules whoever manages them, nobody
    /// changes it from the app, and it leaves with the profile (ADR 0023).
    #[test]
    fn a_forced_policy_replaces_the_rules_until_its_profile_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        engine.apply(&rules(5), OWNER.into()).unwrap();
        assert!(dir.path().join(OWNER_FILE).exists());

        let policy = secret_rules(Mode::Audit);
        assert_eq!(engine.apply_managed(Some(&policy)), Ok(true));
        assert_eq!(engine.apply_managed(Some(&policy)), Ok(false));
        assert!(dir.path().join(MANAGED_FILE).exists());
        assert!(!dir.path().join(OWNER_FILE).exists());
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(status.managed && status.editable);
        assert_eq!(status.rules.rules[0].id, "secret");
        let refused = engine.apply(&rules(6), OWNER.into()).unwrap_err();
        assert!(refused.contains("描述文件"), "{refused}");
        assert!(engine.apply(&rules(6), ROOT.into()).is_err());

        // Still forced after a restart, before the profile is read again.
        drop(engine);
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        assert!(
            engine
                .status(ClientState::Running, "", OWNER.into(), false)
                .managed
        );
        assert_eq!(engine.apply_managed(Some(&policy)), Ok(false));

        assert_eq!(engine.apply_managed(None), Ok(true));
        assert_eq!(engine.apply_managed(None), Ok(false));
        let status = engine.status(ClientState::Running, "", OTHER_ADMIN.into(), false);
        assert!(!status.managed && status.editable && status.rules.rules.is_empty());
        assert!(!dir.path().join(MANAGED_FILE).exists());
        engine.apply(&rules(7), OTHER_ADMIN.into()).unwrap();
    }

    #[test]
    fn an_invalid_policy_changes_nothing_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        engine.apply(&rules(5), OWNER.into()).unwrap();
        let error = engine.apply_managed(Some(b"{not json")).unwrap_err();
        assert!(error.contains("描述文件中的规则无效"), "{error}");
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(!status.managed);
        assert_eq!(status.policy_error, error);
        assert_eq!(status.rules.revision, 5);
        // No profile at all clears the report.
        assert_eq!(engine.apply_managed(None), Ok(false));
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(status.policy_error.is_empty());
    }

    #[test]
    fn the_c_abi_reports_a_forced_policy() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        let policy = secret_rules(Mode::Audit);
        let mut error = MfgBuffer::EMPTY;
        let applied = unsafe {
            muster_fileguard_apply_managed(&engine, policy.as_ptr(), policy.len(), true, &mut error)
        };
        assert_eq!(applied, 1);
        assert!(error.ptr.is_null());
        let gone = unsafe {
            muster_fileguard_apply_managed(&engine, std::ptr::null(), 0, false, &mut error)
        };
        assert_eq!(gone, 1);
        let bad = b"[]";
        let refused = unsafe {
            muster_fileguard_apply_managed(&engine, bad.as_ptr(), bad.len(), true, &mut error)
        };
        assert_eq!(refused, -1);
        assert!(!error.ptr.is_null());
        unsafe { muster_fileguard_buffer_free(error) };
    }

    #[cfg(target_os = "macos")]
    fn plist_of(json: &[u8]) -> Vec<u8> {
        policy_plist(&RuleSet::parse(json).unwrap()).unwrap()
    }

    #[cfg(target_os = "macos")]
    fn write_mode(path: &Path, bytes: &[u8], mode: u32) {
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// The profile names the extension's own policy file: the rules in
    /// force become its content, applies from the app are written to it,
    /// and removing the profile leaves it for the next one (ADR 0023).
    #[cfg(target_os = "macos")]
    #[test]
    fn the_own_policy_file_starts_from_the_rules_in_force_and_takes_applies() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join(POLICY_FILE_NAME);
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        engine.apply(&rules(5), OWNER.into()).unwrap();
        assert!(!own.exists());

        assert_eq!(engine.apply_policy_file(&own), Ok(false));
        assert_eq!(fs::read(&own).unwrap(), plist_of(&rules(5)));
        assert_eq!(engine.apply_policy_file(&own), Ok(false));
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(!status.managed && status.editable && status.policy_error.is_empty());
        assert_eq!(status.policy_file, own.display().to_string());
        assert_eq!(status.rules.revision, 5);
        assert_eq!(status.owner, Some(OWNER.uid));

        // The app writes the file; reading it back changes nothing.
        engine.apply(&rules(6), OWNER.into()).unwrap();
        assert_eq!(fs::read(&own).unwrap(), plist_of(&rules(6)));
        assert_eq!(engine.apply_policy_file(&own), Ok(false));
        // Whoever manages the rules still does.
        assert!(engine.apply(&rules(7), OTHER_ADMIN.into()).is_err());

        // A restart keeps following the file before the profile is read.
        drop(engine);
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(!status.managed && status.policy_file == own.display().to_string());
        assert_eq!(engine.apply_policy_file(&own), Ok(false));

        // A change to the file is followed.
        write_mode(&own, &plist_of(&rules(8)), 0o600);
        assert_eq!(engine.apply_policy_file(&own), Ok(true));
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.rules.revision, 8);

        // The profile removed: its rules go, the file stays.
        assert_eq!(engine.apply_managed(None), Ok(true));
        let status = engine.status(ClientState::Running, "", OTHER_ADMIN.into(), false);
        assert!(status.rules.rules.is_empty() && status.policy_file.is_empty());
        assert!(!dir.path().join(MANAGED_FILE).exists() && own.exists());
        // Installed again, it brings them back.
        assert_eq!(engine.apply_policy_file(&own), Ok(true));
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.rules.revision, 8);
    }

    /// A profile of an earlier build carried its rules; the profile that
    /// replaces it keeps them, in the policy file (ADR 0023).
    #[cfg(target_os = "macos")]
    #[test]
    fn rules_an_earlier_profile_carried_move_to_the_policy_file() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join(POLICY_FILE_NAME);
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        assert_eq!(
            engine.apply_managed(Some(&secret_rules(Mode::Audit))),
            Ok(true)
        );
        let refused = engine.apply(&rules(6), OWNER.into()).unwrap_err();
        assert!(refused.contains("更新描述文件"), "{refused}");

        assert_eq!(engine.apply_policy_file(&own), Ok(false));
        assert_eq!(
            fs::read(&own).unwrap(),
            plist_of(&secret_rules(Mode::Audit))
        );
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(!status.managed && status.editable);
        assert_eq!(status.rules.rules[0].id, "secret");
        engine.apply(&rules(6), OWNER.into()).unwrap();
        assert_eq!(fs::read(&own).unwrap(), plist_of(&rules(6)));
    }

    /// A file of its own the extension cannot read is reported, keeps the
    /// rules in force, and the next apply from the app replaces it.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_unreadable_own_policy_file_is_replaced_by_the_next_apply() {
        let dir = tempfile::tempdir().unwrap();
        let own = dir.path().join(POLICY_FILE_NAME);
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        engine.apply(&rules(5), OWNER.into()).unwrap();
        write_mode(&own, b"{not a plist", 0o600);
        let error = engine.apply_policy_file(&own).unwrap_err();
        assert!(error.contains("无法读取策略文件"), "{error}");
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.policy_error, error);
        assert_eq!(status.rules.revision, 5);
        assert_eq!(status.policy_file, own.display().to_string());

        engine.apply(&rules(6), OWNER.into()).unwrap();
        assert_eq!(engine.apply_policy_file(&own), Ok(false));
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(status.policy_error.is_empty());
    }

    /// Another file, which an MDM server keeps, is only read: it must be
    /// root's and writable by nobody else (ADR 0023).
    #[cfg(target_os = "macos")]
    #[test]
    fn another_policy_file_is_only_read_and_must_be_protected() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let file = elsewhere.path().join("faa-policy.plist");
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        engine.apply(&rules(5), OWNER.into()).unwrap();

        let missing = engine.apply_policy_file(&file).unwrap_err();
        assert!(missing.contains("找不到"), "{missing}");
        assert!(!file.exists());
        write_mode(&file, &plist_of(&secret_rules(Mode::Audit)), 0o644);
        assert_eq!(engine.apply_policy_file(&file), Ok(true));
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert!(status.managed && status.policy_error.is_empty());
        assert_eq!(status.policy_file, file.display().to_string());
        assert_eq!(status.rules.rules[0].id, "secret");
        assert_eq!(status.owner, None);
        let refused = engine.apply(&rules(6), OWNER.into()).unwrap_err();
        assert!(refused.contains(&file.display().to_string()), "{refused}");
        assert_eq!(
            fs::read(&file).unwrap(),
            plist_of(&secret_rules(Mode::Audit))
        );

        write_mode(&file, &plist_of(&rules(7)), 0o664);
        let writable = engine.apply_policy_file(&file).unwrap_err();
        assert!(writable.contains("不允许其他账户写入"), "{writable}");
        let link = elsewhere.path().join("link.plist");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(engine.apply_policy_file(&link).is_err());
        assert!(
            engine
                .apply_policy_file(Path::new("faa-policy.plist"))
                .is_err()
        );
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.rules.rules[0].id, "secret");
        assert!(!status.policy_error.is_empty());

        assert_eq!(engine.apply_policy_file(&file), Ok(true));
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.rules.revision, 7);
        assert!(status.policy_error.is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_c_abi_follows_a_policy_file() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), Fake::default().system());
        let own = CString::new(dir.path().join(POLICY_FILE_NAME).as_os_str().as_bytes()).unwrap();
        let mut error = MfgBuffer::EMPTY;
        let followed =
            unsafe { muster_fileguard_apply_policy_file(&engine, own.as_ptr(), &mut error) };
        assert_eq!(followed, 0);
        assert!(error.ptr.is_null());
        let refused =
            unsafe { muster_fileguard_apply_policy_file(&engine, std::ptr::null(), &mut error) };
        assert_eq!(refused, -1);
        assert!(!error.ptr.is_null());
        unsafe { muster_fileguard_buffer_free(error) };
    }
}
