//! The C ABI of the macOS Endpoint Security extension (ADR 0378), declared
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
use std::io::{self, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use muster_fileguard::{
    Caller, ClientState, Compiled, Decision, Event, EventKind, EventRecord, ExtensionStatus,
    MAX_EVENTS, MAX_NULLFS_VIEWS, MAX_SNAPSHOT_VIEWS, MuteKind, MuteTarget, Operation, Owner,
    Process, Role, RuleSet, Stats, Target, TargetList, Verdict, View,
};

/// The stored rule set inside the extension's directory.
pub const RULES_FILE: &str = "rules.json";
/// The account that manages the rules (`muster_fileguard::Owner`), next to
/// them.
pub const OWNER_FILE: &str = "owner.json";
/// The most files one event names (rename, link, clone, copy, exchange: 2).
const MAX_TARGETS: usize = 4;
/// A view followed this recently is kept even when the system does not
/// list its mount yet: the mount completes after the extension allows it
/// (and after any other Endpoint Security client does). The extension
/// checks again once this has passed.
pub const SETTLING: Duration = Duration::from_secs(10);
/// How long `apply` and `check_roots` wait for the scan of process roots,
/// which can hang on a process whose directory is on a dead network volume.
const ROOT_SCAN_WAIT: Duration = Duration::from_secs(2);

/// What the engine asks the system, replaced in tests.
pub struct System {
    /// The startup disk's Data volume device, read once at start.
    pub startup: Vec<Vec<u8>>,
    /// The mounts now (`getfsstat`, which never waits for a file system);
    /// None when the system will not say.
    pub mounts: Box<dyn Fn() -> Option<Vec<Mount>> + Send + Sync>,
    /// Every process whose root directory is not `/`. May block: it runs
    /// on a thread of its own.
    pub roots: Arc<dyn Fn() -> Vec<ProcessRoot> + Send + Sync>,
    /// How long a view just followed is kept before its mount is listed
    /// (`SETTLING`).
    pub settling: Duration,
}

impl System {
    /// This Mac.
    pub fn host() -> System {
        System {
            startup: startup_volumes(),
            mounts: Box::new(system_mounts),
            roots: Arc::new(process_roots),
            settling: SETTLING,
        }
    }
}

/// One mounted file system, as `statfs` describes it.
#[derive(Clone, Debug)]
pub struct Mount {
    pub point: Vec<u8>,
    pub from: Vec<u8>,
    /// `MOUNT_*` bits.
    pub detail: i32,
}

/// A process that changed its root directory.
#[derive(Clone, Debug)]
pub struct ProcessRoot {
    pub pid: i32,
    pub path: Vec<u8>,
}

/// What a rescan changed (`muster_fileguard_rescan`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rescan {
    /// The followed views are the same.
    Same = 0,
    /// Views were dropped: the watch list shrinks.
    Dropped = 1,
    /// A view is followed that was not: the watch list grows, and answers
    /// the kernel cached for paths below it before must be cleared.
    Added = 2,
}

/// The extension's state: one per process.
pub struct Engine {
    dir: PathBuf,
    system: System,
    active: RwLock<Active>,
    /// Applies run one at a time; evaluation never waits for their I/O.
    applying: Mutex<()>,
    /// Taken after `active` whenever both are held.
    events: Mutex<Records>,
    /// Set while a scan of process roots runs. A scan that never returns
    /// keeps it set, and no other scan starts.
    scanning: Arc<AtomicBool>,
    /// What the last look at process roots found (`ExtensionStatus`).
    roots_notice: Mutex<String>,
    denied: AtomicU64,
    audited: AtomicU64,
    deadline_allows: AtomicU64,
    errors: AtomicU64,
}

struct Active {
    set: RuleSet,
    /// The rules following `views`.
    compiled: Arc<Compiled>,
    load_error: String,
    owner: Option<Owner>,
    /// Which manager's records decisions under these rules make.
    era: u64,
    /// The mounted views of the rules' files the engine follows.
    views: Vec<Followed>,
}

#[derive(Clone, Debug)]
struct Followed {
    view: View,
    since: Instant,
}

fn plain(views: &[Followed]) -> Vec<View> {
    views.iter().map(|followed| followed.view.clone()).collect()
}

/// Recent denials and audits, all made under one manager's rules.
struct Records {
    era: u64,
    ring: VecDeque<EventRecord>,
}

impl Engine {
    /// Loads the stored set from `dir`, creating the directory (0700) when
    /// it is missing. A set that cannot be read is reported, and nothing is
    /// enforced beyond the directory's own protection until a valid set is
    /// applied.
    pub fn open(dir: &Path) -> Engine {
        Engine::open_with(dir, System::host())
    }

    pub fn open_with(dir: &Path, system: System) -> Engine {
        let mut load_error = String::new();
        if let Err(e) = ensure_dir(dir) {
            load_error = format!("cannot create {}: {e}", dir.display());
        }
        let set = match fs::read(dir.join(RULES_FILE)) {
            Ok(bytes) => RuleSet::parse(&bytes).unwrap_or_else(|e| {
                load_error = format!("stored rules unreadable: {e}");
                RuleSet::default()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => RuleSet::default(),
            Err(e) => {
                load_error = format!("cannot read stored rules: {e}");
                RuleSet::default()
            }
        };
        let compiled = compile(dir, &set, &system.startup);
        let (views, _) = merge(
            &[],
            scanned(&system, &compiled),
            Instant::now(),
            system.settling,
        );
        let compiled = Arc::new(compiled.with_views(&plain(&views)));
        Engine {
            dir: dir.to_path_buf(),
            system,
            active: RwLock::new(Active {
                set,
                compiled,
                load_error,
                owner: read_owner(dir),
                era: 0,
                views,
            }),
            applying: Mutex::new(()),
            events: Mutex::new(Records {
                era: 0,
                ring: VecDeque::with_capacity(MAX_EVENTS),
            }),
            scanning: Arc::new(AtomicBool::new(false)),
            roots_notice: Mutex::new(String::new()),
            denied: AtomicU64::new(0),
            audited: AtomicU64::new(0),
            deadline_allows: AtomicU64::new(0),
            errors: AtomicU64::new(0),
        }
    }

    /// Validates `bytes` as a rule set, checks that `caller` may replace
    /// the rules, stores the set (and who now manages it) atomically, then
    /// makes it active. A set refused at any step changes nothing.
    pub fn apply(&self, bytes: &[u8], caller: Caller) -> Result<(), String> {
        let _one = self.applying.lock().unwrap_or_else(|e| e.into_inner());
        let owner = self.read().owner;
        if !caller.may_manage(owner) {
            return Err(caller.refusal(owner));
        }
        let set = RuleSet::parse(bytes).map_err(|e| e.to_string())?;
        if !set.rules.is_empty() {
            match self.scan_roots() {
                Some(roots) => {
                    if let Some(found) = root_under_rule(&set, &roots) {
                        return Err(format!(
                            "{found}；这个进程装载的宗卷无法与规则比对，请先结束它再保存"
                        ));
                    }
                }
                None => self.set_roots_notice(ROOTS_UNCHECKED.into()),
            }
        }
        let next_owner = caller.next_owner(owner, &set);
        let store_error =
            |e: io::Error| format!("cannot store rules in {}: {e}", self.dir.display());
        // Taking the rules over is stored before them and giving them up
        // after them, so a failure in between never leaves stored rules
        // that nobody manages.
        if next_owner.is_some() && next_owner != owner {
            write_owner(&self.dir, next_owner).map_err(store_error)?;
        }
        persist(&self.dir, RULES_FILE, &set.to_json()).map_err(store_error)?;
        if next_owner.is_none() && owner.is_some() && write_owner(&self.dir, None).is_err() {
            // The previous manager stays recorded: stricter, not weaker.
            self.count_error();
        }
        let compiled = compile(&self.dir, &set, &self.system.startup);
        let found = scanned(&self.system, &compiled);
        let mut active = self.write();
        let (views, overflow) = merge(&active.views, found, Instant::now(), self.system.settling);
        self.count_errors(overflow);
        let compiled = Arc::new(compiled.with_views(&plain(&views)));
        let mut era = active.era;
        if next_owner != owner {
            // Records made under the previous manager's rules are theirs,
            // including one a decision under those rules adds later.
            let mut records = self.events.lock().unwrap_or_else(|e| e.into_inner());
            records.era += 1;
            records.ring.clear();
            era = records.era;
        }
        *active = Active {
            set,
            compiled,
            load_error: String::new(),
            owner: next_owner,
            era,
            views,
        };
        Ok(())
    }

    /// Looks again at every process's root directory under the rules now
    /// in force, as `apply` did before them: a process that took a root
    /// inside or above a block rule's path in between, while the kernel
    /// did not deliver its chroot yet, is put in the status. True when
    /// something is reported.
    pub fn check_roots(&self) -> bool {
        let set = self.read().set.clone();
        let notice = if set.rules.is_empty() {
            String::new()
        } else {
            match self.scan_roots() {
                Some(roots) => root_under_rule(&set, &roots)
                    .map(|found| format!("{found}；它装载的宗卷不会按规则检查，请结束它"))
                    .unwrap_or_default(),
                None => ROOTS_UNCHECKED.into(),
            }
        };
        let reported = !notice.is_empty();
        self.set_roots_notice(notice);
        reported
    }

    /// Every process's root directory, read on a thread of its own and
    /// waited for at most `ROOT_SCAN_WAIT`. None when it does not finish in
    /// time, or an earlier scan never finished.
    fn scan_roots(&self) -> Option<Vec<ProcessRoot>> {
        if self.scanning.swap(true, Ordering::SeqCst) {
            return None;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let scanning = self.scanning.clone();
        let roots = self.system.roots.clone();
        let started = std::thread::Builder::new()
            .name("fileguard-roots".into())
            .spawn(move || {
                let found = roots();
                scanning.store(false, Ordering::SeqCst);
                let _ = sender.send(found);
            });
        if started.is_err() {
            self.scanning.store(false, Ordering::SeqCst);
            return None;
        }
        receiver.recv_timeout(ROOT_SCAN_WAIT).ok()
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

    /// Follows `view` from now on. False when the engine cannot: the slots
    /// for its kind are taken, or it cannot place the view.
    fn follow(&self, view: View) -> bool {
        let mut active = self.write();
        let mut views = active.views.clone();
        let followed = Followed {
            view,
            since: Instant::now(),
        };
        match views
            .iter()
            .position(|f| same_point(&f.view, &followed.view))
        {
            Some(same) => views[same] = followed,
            None if !room_for(&views, &followed.view) => return false,
            None => views.push(followed),
        }
        let compiled = active.compiled.with_views(&plain(&views));
        if compiled.views().count() != views.len() {
            return false;
        }
        active.compiled = Arc::new(compiled);
        active.views = views;
        true
    }

    /// Stops following the view `event` (an allowed mount) was followed
    /// as, because its paths could not all be watched before the deadline,
    /// and decides the mount again without it: refused when a block rule
    /// would refuse it to a process the rule does not exempt.
    pub fn unfollow(&self, event: &Event, pid: i32) -> Verdict {
        if let Some(point) = event.targets.iter().find(|t| t.role == Role::Source) {
            let mut active = self.write();
            let before = active.views.len();
            active
                .views
                .retain(|f| trimmed(&f.view.mount_point) != trimmed(point.path));
            if active.views.len() != before {
                active.compiled = Arc::new(active.compiled.with_views(&plain(&active.views)));
            }
        }
        let (compiled, era) = {
            let active = self.read();
            (active.compiled.clone(), active.era)
        };
        let verdict = match compiled.view_of(event).and_then(|shown| shown.blocks) {
            Some((rule, operation)) => refusal(event, rule, operation),
            None => {
                self.count_error();
                Verdict::FAIL_OPEN
            }
        };
        self.note(&compiled, era, event, pid, verdict);
        verdict
    }

    /// Whether a view mounted at `point` is followed: its unmount may be
    /// under way (Endpoint Security reports one before the kernel decides
    /// whether it may happen, and a refused one stays mounted), so the
    /// mounts are listed again soon.
    pub fn follows(&self, point: &[u8]) -> bool {
        let point = trimmed(point);
        self.read()
            .views
            .iter()
            .any(|f| trimmed(&f.view.mount_point) == point)
    }

    /// Brings the followed views up to the mounts the system lists: one a
    /// process the extension never hears from mounted, one that was
    /// unmounted. A view is dropped only when no mount with its mount
    /// point and source is listed (or a later view is mounted over it),
    /// and, if it was followed within the settling time, not before that
    /// has passed. Never when the system will not list the mounts.
    pub fn rescan(&self) -> Rescan {
        let found = scanned(&self.system, &self.compiled());
        let mut active = self.write();
        let (views, overflow) = merge(&active.views, found, Instant::now(), self.system.settling);
        self.count_errors(overflow);
        let added = views
            .iter()
            .any(|f| !active.views.iter().any(|c| same_mount(&c.view, &f.view)));
        if plain(&views) == plain(&active.views) {
            active.views = views;
            return Rescan::Same;
        }
        active.compiled = Arc::new(active.compiled.with_views(&plain(&views)));
        active.views = views;
        if added {
            Rescan::Added
        } else {
            Rescan::Dropped
        }
    }

    /// The views followed now.
    pub fn views(&self) -> Vec<View> {
        plain(&self.read().views)
    }

    /// What the view followed at `point` adds to the watch list.
    pub fn view_targets(&self, point: &[u8]) -> Vec<MuteTarget> {
        self.compiled().view_targets(point)
    }

    fn compiled(&self) -> Arc<Compiled> {
        self.read().compiled.clone()
    }

    /// Decides one event and records a denial or an audit.
    pub fn evaluate(&self, event: &Event, pid: i32) -> Verdict {
        self.decide(event, pid).0
    }

    /// Decides one event and records a denial or an audit. A mount that
    /// shows the rules' files and is allowed is followed as a view; true
    /// then, and the watch list must take in its paths
    /// ([`Engine::view_targets`]) before the kernel has the answer. A view
    /// that cannot be followed is refused instead, when a block rule would
    /// refuse it to a process it does not exempt.
    pub fn decide(&self, event: &Event, pid: i32) -> (Verdict, bool) {
        let (compiled, era) = {
            let active = self.read();
            (active.compiled.clone(), active.era)
        };
        let mut verdict = compiled.evaluate(event);
        let mut watch = false;
        if verdict.decision != Decision::Deny
            && let Some(shown) = compiled.view_of(event)
        {
            if shown.view.is_some_and(|view| self.follow(view)) {
                watch = true;
            } else if let Some((rule, operation)) = shown.blocks {
                verdict = refusal(event, rule, operation);
            } else {
                self.count_error();
            }
        }
        self.note(&compiled, era, event, pid, verdict);
        (verdict, watch)
    }

    /// Counts and records a denial or an audit.
    fn note(&self, compiled: &Compiled, era: u64, event: &Event, pid: i32, verdict: Verdict) {
        let counter = match verdict.decision {
            Decision::Allow => return,
            Decision::Deny => &self.denied,
            Decision::Audit => &self.audited,
        };
        counter.fetch_add(1, Ordering::Relaxed);
        let target = event.targets.get(verdict.target);
        let mut path = target.map(|t| lossy(t.path)).unwrap_or_default();
        if let Some(name) = target.map(|t| t.name).filter(|n| !n.is_empty()) {
            if !path.ends_with('/') {
                path.push('/');
            }
            path.push_str(&lossy(name));
        }
        let record = EventRecord {
            unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or_default(),
            decision: verdict.decision,
            operation: verdict.operation.unwrap_or(Operation::Write),
            path,
            process: lossy(event.process.executable),
            signing_id: lossy(event.process.signing_id),
            team_id: lossy(event.process.team_id),
            pid,
            rule: verdict
                .rule
                .map(|r| compiled.rule_id(r).to_string())
                .unwrap_or_default(),
        };
        self.record(era, record);
    }

    /// Keeps `record` unless the rules it was decided under belonged to a
    /// previous manager.
    fn record(&self, era: u64, record: EventRecord) {
        let mut records = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if records.era != era {
            return;
        }
        if records.ring.len() == MAX_EVENTS {
            records.ring.pop_front();
        }
        records.ring.push_back(record);
    }

    /// The status as `caller` may see it: the rules and counters for
    /// anyone, the records only for an account that may manage the rules.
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
        status.cache_pending = cache_pending;
        status.roots_notice = self
            .roots_notice
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        status.stats = Stats {
            denied: self.denied.load(Ordering::Relaxed),
            audited: self.audited.load(Ordering::Relaxed),
            deadline_allows: self.deadline_allows.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
        };
        if status.editable {
            status.events = self
                .events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ring
                .iter()
                .cloned()
                .collect();
        }
        status
    }

    pub fn targets(&self) -> TargetList {
        let compiled = self.compiled();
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

    fn count_errors(&self, count: usize) {
        self.errors.fetch_add(count as u64, Ordering::Relaxed);
    }
}

/// What the status says when the process roots could not be read in time.
const ROOTS_UNCHECKED: &str = "没能在 2 秒内读完各进程的根目录（可能有进程的目录在无响应的网络宗卷上），这次没有检查是否有进程把根目录设在受保护的位置或其上层";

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

/// The answer to a mount that shows rule `rule`'s files but cannot be
/// followed: refused, as reading them (or as `operation`).
fn refusal(event: &Event, rule: usize, operation: Operation) -> Verdict {
    Verdict {
        decision: Decision::Deny,
        cache: false,
        authorized_flags: 0,
        operation: Some(operation),
        rule: Some(rule),
        target: event
            .targets
            .iter()
            .position(|t| t.role == Role::Mounted)
            .unwrap_or_default(),
    }
}

fn compile(dir: &Path, set: &RuleSet, startup: &[Vec<u8>]) -> Compiled {
    let reserved = dir.to_string_lossy();
    Compiled::new(set, &[reserved.as_ref()]).with_startup_volumes(startup)
}

/// The views among the mounts the system lists now, in mount order, as
/// `compiled` sees them; None when the system will not say.
fn scanned(system: &System, compiled: &Compiled) -> Option<Vec<View>> {
    let mounts = (system.mounts)()?;
    Some(
        mounts
            .iter()
            .filter_map(|mount| {
                let targets = [
                    Target::file(&mount.point, Role::Source),
                    Target::file(&mount.from, Role::Mounted),
                ];
                compiled
                    .view_of(&Event {
                        kind: EventKind::Mount,
                        detail: mount.detail,
                        process: Process::default(),
                        targets: &targets,
                    })?
                    .view
            })
            .collect(),
    )
}

/// The views to follow, and how many listed views found no slot. Kept
/// first: the views followed now whose mount is still listed (the latest
/// view mounted at its point; a mount of anything else over it leaves it
/// mounted), then those followed within `settling`, whose mount may not
/// be listed yet; then views listed but not followed, while their kind has
/// slots. All of the current ones when the system will not say.
fn merge(
    current: &[Followed],
    found: Option<Vec<View>>,
    now: Instant,
    settling: Duration,
) -> (Vec<Followed>, usize) {
    let Some(found) = found else {
        return (current.to_vec(), 0);
    };
    // A later mount at the same point covers an earlier one.
    let mut listed: Vec<View> = Vec::new();
    for view in found {
        listed.retain(|v| !same_point(v, &view));
        listed.push(view);
    }
    let mut views: Vec<Followed> = current
        .iter()
        .filter(|f| listed.iter().any(|v| same_mount(v, &f.view)))
        .cloned()
        .collect();
    for followed in current {
        let unlisted = !listed.iter().any(|v| same_point(v, &followed.view));
        if unlisted && now.duration_since(followed.since) < settling {
            views.push(followed.clone());
        }
    }
    let mut overflow = 0;
    for view in listed {
        if views.iter().any(|f| same_point(&f.view, &view)) {
            continue;
        }
        if room_for(&views, &view) {
            views.push(Followed { view, since: now });
        } else {
            overflow += 1;
        }
    }
    (views, overflow)
}

/// Whether another view of `view`'s kind fits.
fn room_for(views: &[Followed], view: &View) -> bool {
    let most = if view.snapshot {
        MAX_SNAPSHOT_VIEWS
    } else {
        MAX_NULLFS_VIEWS
    };
    views
        .iter()
        .filter(|f| f.view.snapshot == view.snapshot)
        .count()
        < most
}

fn same_point(a: &View, b: &View) -> bool {
    trimmed(&a.mount_point) == trimmed(&b.mount_point)
}

/// The same mount: mount point, what it shows, kind, and whether it is
/// read-only (a view remounted writable shows more rules).
fn same_mount(a: &View, b: &View) -> bool {
    same_point(a, b)
        && trimmed(&a.source) == trimmed(&b.source)
        && a.snapshot == b.snapshot
        && a.read_only == b.read_only
}

/// A path without trailing slashes (`/` stays).
fn trimmed(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|b| *b != b'/') {
        Some(at) => &path[..=at],
        None => &path[..path.len().min(1)],
    }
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

#[cfg(target_os = "macos")]
fn system_mounts() -> Option<Vec<Mount>> {
    // SAFETY: with a null buffer getfsstat only counts the mounts.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    let room = usize::try_from(count).ok()? + 16;
    let mut buffer: Vec<libc::statfs> = Vec::with_capacity(room);
    let bytes = i32::try_from(room * std::mem::size_of::<libc::statfs>()).ok()?;
    // SAFETY: the buffer has room for `bytes` bytes; getfsstat writes whole
    // statfs records and returns how many.
    let filled = unsafe { libc::getfsstat(buffer.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    let filled = usize::try_from(filled).ok()?.min(room);
    // SAFETY: getfsstat initialized the first `filled` records.
    unsafe { buffer.set_len(filled) };
    Some(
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
                }
            })
            .collect(),
    )
}

#[cfg(not(target_os = "macos"))]
fn system_mounts() -> Option<Vec<Mount>> {
    None
}

/// Every process whose root directory is not `/`, as root may see them
/// (`proc_pidinfo` `PROC_PIDVNODEPATHINFO`); a process it cannot read is
/// left out.
#[cfg(target_os = "macos")]
fn process_roots() -> Vec<ProcessRoot> {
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
    pids[..filled]
        .iter()
        .filter(|pid| **pid > 0)
        .filter_map(|pid| {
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
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn process_roots() -> Vec<ProcessRoot> {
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
    /// The watch list changed (a mount is now followed as a view): bring
    /// the kernel's up to it before answering.
    pub watch: bool,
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
            watch: false,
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
    then: impl FnOnce(&Event, i32) -> R,
) -> Option<R> {
    let kind = EventKind::from_raw(event)?;
    if process.is_null() || targets.is_null() || count == 0 || count > MAX_TARGETS {
        return None;
    }
    // SAFETY: checked non-null; valid for the call per the contract.
    let raw = unsafe { &*process };
    let cdhash = if raw.cdhash.is_null() {
        None
    } else {
        // SAFETY: a non-null cdhash points to 20 bytes.
        Some(unsafe { &*raw.cdhash.cast::<[u8; 20]>() })
    };
    // SAFETY: the byte slices live for the call.
    let process = unsafe {
        Process {
            executable: raw.executable.slice(),
            signing_id: raw.signing_id.slice(),
            team_id: raw.team_id.slice(),
            cdhash,
            codesigning_flags: raw.codesigning_flags,
            platform_binary: raw.platform_binary,
        }
    };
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
        targets: &files[..count],
    };
    Some(then(&event, raw.pid))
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
            with_event(event, detail, process, targets, count, |event, pid| {
                engine.decide(event, pid)
            })
        }
    }));
    match decided {
        Ok(Some((verdict, watch))) => MfgVerdict {
            watch,
            ..verdict.into()
        },
        _ => {
            engine.count_error();
            Verdict::FAIL_OPEN.into()
        }
    }
}

/// What the view now followed at `mount_point` adds to the kernel's watch
/// list, for the handler to select before it answers the mount: entries
/// of one kind byte (1 prefix, 2 ancestor literal), the path, and a NUL.
///
/// # Safety
/// `engine` must be live; `mount_point` borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_view_targets(
    engine: *const Engine,
    mount_point: MfgBytes,
) -> MfgBuffer {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return MfgBuffer::EMPTY;
    };
    // SAFETY: borrowed for the call.
    let point = unsafe { mount_point.slice() };
    catch_unwind(AssertUnwindSafe(|| {
        let mut bytes = Vec::new();
        for target in engine.view_targets(point) {
            bytes.push(match target.kind {
                MuteKind::Prefix => 1,
                MuteKind::AncestorLiteral => 2,
            });
            bytes.extend(target.path.bytes().filter(|b| *b != 0));
            bytes.push(0);
        }
        bytes
    }))
    .map(MfgBuffer::new)
    .unwrap_or_else(|_| {
        engine.count_error();
        MfgBuffer::EMPTY
    })
}

/// The mount `muster_fileguard_evaluate` allowed and followed as a view
/// could not have its paths watched in time: stop following it and answer
/// this instead (a denial when a block rule covers what it shows). Same
/// arguments as `muster_fileguard_evaluate`.
///
/// # Safety
/// As `muster_fileguard_evaluate`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_unfollow(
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
            with_event(event, detail, process, targets, count, |event, pid| {
                engine.unfollow(event, pid)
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

/// Whether a view mounted at `mount_point` (`f_mntonname` of
/// ES_EVENT_TYPE_NOTIFY_UNMOUNT) is followed. The event comes before the
/// kernel decides whether the unmount may happen, so it changes nothing:
/// the extension lists the mounts again soon (`muster_fileguard_rescan`).
///
/// # Safety
/// `engine` must be live; `mount_point` borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_follows(
    engine: *const Engine,
    mount_point: MfgBytes,
) -> bool {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return false;
    };
    // SAFETY: borrowed for the call.
    let point = unsafe { mount_point.slice() };
    catch_unwind(AssertUnwindSafe(|| engine.follows(point))).unwrap_or_else(|_| {
        engine.count_error();
        false
    })
}

/// Brings the followed views up to the mounts the system lists now: 0
/// nothing changed, 1 views were dropped, 2 a view is followed that was
/// not (bring the watch list up to date, then clear the kernel's cache).
///
/// # Safety
/// `engine` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_rescan(engine: *const Engine) -> u32 {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return 0;
    };
    catch_unwind(AssertUnwindSafe(|| engine.rescan() as u32)).unwrap_or_else(|_| {
        engine.count_error();
        0
    })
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
/// when `error` is non-null, puts a UTF-8 message there.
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
        FREAD, FWRITE, MOUNT_APFS, MOUNT_NULLFS, MOUNT_READ_ONLY, Mode, MuteKind, O_TRUNC, Rule,
        Scope,
    };
    use std::ffi::CString;
    use std::mem::{offset_of, size_of};

    /// A Mac whose startup Data volume is `/dev/disk3s5`, and whose mounts
    /// and process roots are what the test sets.
    #[derive(Clone, Default)]
    struct Fake {
        mounts: Arc<Mutex<Option<Vec<Mount>>>>,
        roots: Arc<Mutex<Vec<ProcessRoot>>>,
        /// While set, listing process roots waits for the test to send.
        stuck: Arc<Mutex<Option<std::sync::mpsc::Receiver<()>>>>,
    }

    impl Fake {
        fn system(&self, settling: Duration) -> System {
            let mounts = self.mounts.clone();
            let roots = self.roots.clone();
            let stuck = self.stuck.clone();
            System {
                startup: vec![b"/dev/disk3s5".to_vec()],
                mounts: Box::new(move || mounts.lock().unwrap().clone()),
                roots: Arc::new(move || {
                    if let Some(wait) = stuck.lock().unwrap().take() {
                        let _ = wait.recv();
                    }
                    roots.lock().unwrap().clone()
                }),
                settling,
            }
        }

        fn set_mounts(&self, mounts: Option<Vec<(&str, &str, i32)>>) {
            *self.mounts.lock().unwrap() = mounts.map(|list| {
                list.into_iter()
                    .map(|(point, from, detail)| Mount {
                        point: point.into(),
                        from: from.into(),
                        detail,
                    })
                    .collect()
            });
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

    /// The entries of `muster_fileguard_view_targets`.
    fn view_targets(engine: &Engine, point: &[u8]) -> Vec<(u8, String)> {
        let buffer = take(unsafe { muster_fileguard_view_targets(engine, bytes(point)) });
        buffer
            .split(|b| *b == 0)
            .filter(|entry| !entry.is_empty())
            .map(|entry| (entry[0], String::from_utf8(entry[1..].to_vec()).unwrap()))
            .collect()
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

    /// The header's `_Static_assert`s pin the same numbers.
    #[test]
    fn the_c_layout_matches_the_header() {
        assert_eq!(size_of::<MfgBytes>(), 16);
        assert_eq!(size_of::<MfgBuffer>(), 16);
        assert_eq!(size_of::<MfgProcess>(), 72);
        assert_eq!(offset_of!(MfgProcess, cdhash), 48);
        assert_eq!(offset_of!(MfgProcess, codesigning_flags), 56);
        assert_eq!(offset_of!(MfgProcess, pid), 60);
        assert_eq!(offset_of!(MfgProcess, platform_binary), 64);
        assert_eq!(size_of::<MfgTarget>(), 40);
        assert_eq!(offset_of!(MfgTarget, role), 32);
        assert_eq!(offset_of!(MfgTarget, truncated), 36);
        assert_eq!(size_of::<MfgVerdict>(), 16);
        assert_eq!(offset_of!(MfgVerdict, cache), 12);
        assert_eq!(offset_of!(MfgVerdict, watch), 13);
        assert_eq!(size_of::<MfgCaller>(), 24);
        assert_eq!(offset_of!(MfgCaller, guid), 4);
        assert_eq!(offset_of!(MfgCaller, admin), 20);
        // The values the header repeats.
        let header = include_str!("../include/muster_fileguard.h");
        for line in [
            format!("#define MFG_SETTLING_SECONDS {}", SETTLING.as_secs()),
            format!("#define MFG_RESCAN_SAME {}u", Rescan::Same as u32),
            format!("#define MFG_RESCAN_DROPPED {}u", Rescan::Dropped as u32),
            format!("#define MFG_RESCAN_ADDED {}u", Rescan::Added as u32),
            "#define MFG_TARGET_PREFIX 1u".into(),
            "#define MFG_TARGET_ANCESTOR_LITERAL 2u".into(),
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
        // And a writable nullfs view of the rule's files, wherever it lands.
        let view = [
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
        let viewed = unsafe {
            muster_fileguard_evaluate(
                engine,
                EventKind::Mount as u32,
                MOUNT_NULLFS,
                &rm,
                view.as_ptr(),
                2,
            )
        };
        assert_eq!(viewed.decision, 1);
        assert_eq!(viewed.operation, u32::from(Operation::Mount.bit()));
        let read_only = unsafe {
            muster_fileguard_evaluate(
                engine,
                EventKind::Mount as u32,
                MOUNT_NULLFS | MOUNT_READ_ONLY,
                &rm,
                view.as_ptr(),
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
        // A decision snapshots the rules and records afterwards; the rules
        // change hands in between.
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
        engine.record(era, record.clone());
        engine.apply(&rules(3), OTHER_ADMIN.into()).unwrap();
        let status = engine.status(ClientState::Running, "", OTHER_ADMIN.into(), false);
        assert!(status.events.is_empty());
        // Records under the current manager's rules are kept.
        engine.record(engine.read().era, record);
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

    /// A nullfs view an exempt process mounts (`lsd` translocating an app
    /// inside a rule) is followed from the moment it is allowed: reads
    /// through it are judged as reads of the rule's files.
    /// A nullfs view an exempt process mounts (`lsd` translocating an app
    /// inside a rule) is followed from the moment it is allowed, its paths
    /// are handed to the handler to watch, and reads through it are judged
    /// as reads of the rule's files. An unmount event changes nothing until
    /// the mount is no longer listed.
    #[test]
    fn an_exempt_nullfs_mount_is_followed_until_it_is_no_longer_listed() {
        let fake = Fake::default();
        fake.set_mounts(Some(Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), fake.system(Duration::ZERO));
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        let lsd = platform(b"/usr/libexec/lsd", b"com.apple.lsd", 88);
        let cat = platform(b"/bin/cat", b"com.apple.cat", 89);
        let mount = [
            file(TRANSLOCATED, 0),
            file(b"/Users/example/Secret/Tool.app", 2),
        ];
        let detail = MOUNT_NULLFS | MOUNT_READ_ONLY;
        // Anyone else is refused, and nothing is followed.
        let refused = evaluate(&engine, &cat, EventKind::Mount, detail, &mount);
        assert_eq!((refused.decision, refused.watch), (1, false));
        assert!(engine.views().is_empty());
        assert!(view_targets(&engine, TRANSLOCATED).is_empty());
        let allowed = evaluate(&engine, &lsd, EventKind::Mount, detail, &mount);
        assert_eq!(
            (allowed.decision, allowed.cache, allowed.watch),
            (0, false, true)
        );
        let views = engine.views();
        assert_eq!(views.len(), 1);
        assert_eq!(&views[0].mount_point[..], TRANSLOCATED);
        assert_eq!(&views[0].source[..], b"/Users/example/Secret/Tool.app");
        assert!(!views[0].snapshot);
        // What the handler selects before it answers: everything below the
        // mount point, and the mount point and the directories above it.
        let added = view_targets(&engine, TRANSLOCATED);
        let point = String::from_utf8(TRANSLOCATED.to_vec()).unwrap();
        assert!(added.contains(&(1, format!("{point}/"))), "{added:?}");
        assert!(added.contains(&(2, point.clone())), "{added:?}");
        assert!(
            added.contains(&(2, "/private/var/folders".into())),
            "{added:?}"
        );
        // Files of the view are at d/<the app's name>.
        let binary = [file(
            b"/private/var/folders/xy/example/T/AppTranslocation/0A1B2C3D/d/Tool.app/Contents/MacOS/Tool",
            0,
        )];
        let read = evaluate(&engine, &cat, EventKind::Open, FREAD, &binary);
        assert_eq!(read.decision, 1);
        assert_eq!(read.operation, u32::from(Operation::Read.bit()));
        assert_eq!(
            evaluate(&engine, &lsd, EventKind::Open, FREAD, &binary).decision,
            0
        );
        // Mounting over the view covers its names, not the files.
        let over = evaluate(
            &engine,
            &cat,
            EventKind::Mount,
            0,
            &[file(TRANSLOCATED, 0), file(b"/dev/disk9s1", 2)],
        );
        assert_eq!((over.decision, over.watch), (0, false));
        assert_eq!(engine.views().len(), 1);

        // The kernel reports an unmount before deciding whether it may
        // happen: the view stays while its mount is listed.
        let with_slash = b"/private/var/folders/xy/example/T/AppTranslocation/0A1B2C3D/";
        assert!(unsafe { muster_fileguard_follows(&engine, bytes(with_slash)) });
        assert!(!unsafe { muster_fileguard_follows(&engine, bytes(b"/private/tmp")) });
        fake.set_mounts(Some(vec![(
            point.as_str(),
            "/Users/example/Secret/Tool.app",
            detail,
        )]));
        assert_eq!(
            unsafe { muster_fileguard_rescan(&engine) },
            Rescan::Same as u32
        );
        assert_eq!(
            evaluate(&engine, &cat, EventKind::Open, FREAD, &binary).decision,
            1
        );
        // Covered by another mount, it is still mounted: kept.
        fake.set_mounts(Some(vec![
            (point.as_str(), "/Users/example/Secret/Tool.app", detail),
            (point.as_str(), "/dev/disk9s1", 0),
        ]));
        assert_eq!(
            unsafe { muster_fileguard_rescan(&engine) },
            Rescan::Same as u32
        );
        assert_eq!(engine.views().len(), 1);
        // Only a mount from elsewhere at that point: it is gone.
        fake.set_mounts(Some(vec![(point.as_str(), "/dev/disk9s1", 0)]));
        assert_eq!(
            unsafe { muster_fileguard_rescan(&engine) },
            Rescan::Dropped as u32
        );
        assert!(engine.views().is_empty());
        assert_eq!(
            evaluate(&engine, &cat, EventKind::Open, FREAD, &binary).decision,
            0
        );
        assert!(!watched(
            &engine.targets(),
            "/private/var/folders/xy/example/T/AppTranslocation/0A1B2C3D/d/Tool.app/Contents/MacOS/Tool"
        ));
        assert!(!unsafe { muster_fileguard_follows(std::ptr::null(), bytes(with_slash)) });
        assert_eq!(unsafe { muster_fileguard_rescan(std::ptr::null()) }, 0);

        // A view whose paths could not be watched before the deadline is
        // dropped, and the mount refused when a block rule covers it.
        fake.set_mounts(Some(Vec::new()));
        assert!(evaluate(&engine, &lsd, EventKind::Mount, detail, &mount).watch);
        let undone = unsafe {
            muster_fileguard_unfollow(
                &engine,
                EventKind::Mount as u32,
                detail,
                &lsd,
                mount.as_ptr(),
                mount.len(),
            )
        };
        assert_eq!((undone.decision, undone.watch), (1, false));
        assert_eq!(undone.operation, u32::from(Operation::Read.bit()));
        assert!(engine.views().is_empty());
    }

    /// Mounts the extension never heard of are found when it starts, when
    /// rules are applied and on every rescan, and dropped once no longer
    /// listed.
    #[test]
    fn views_follow_the_mount_list() {
        let snapshot = "com.apple.TimeMachine.2026-12-03-120000.local@/dev/disk3s5";
        let system_mounts = vec![
            (
                "/",
                "com.apple.os.update-ABCDEF@/dev/disk3s1",
                MOUNT_READ_ONLY | MOUNT_APFS,
            ),
            ("/System/Volumes/Data", "/dev/disk3s5", MOUNT_APFS),
            ("/Volumes/Archive", "/dev/disk9s1", MOUNT_APFS),
        ];
        let with_snapshot = || {
            let mut mounts = system_mounts.clone();
            mounts.push((TIME_MACHINE, snapshot, MOUNT_READ_ONLY | MOUNT_APFS));
            mounts
        };
        let fake = Fake::default();
        fake.set_mounts(Some(system_mounts.clone()));
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), fake.system(Duration::ZERO));
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        assert!(engine.views().is_empty());
        let key = format!("{TIME_MACHINE}/Users/example/Secret/key");
        let read = |engine: &Engine| {
            let targets = [Target::file(key.as_bytes(), Role::Source)];
            engine
                .evaluate(
                    &Event {
                        kind: EventKind::Open,
                        detail: FREAD,
                        process: Process {
                            executable: b"/bin/cat",
                            ..Process::default()
                        },
                        targets: &targets,
                    },
                    9,
                )
                .decision
        };
        // Mounted by a process the extension never hears from.
        fake.set_mounts(Some(with_snapshot()));
        assert_eq!(engine.rescan(), Rescan::Added);
        let views = engine.views();
        assert_eq!(views.len(), 1, "{views:?}");
        assert_eq!(&views[0].mount_point[..], TIME_MACHINE.as_bytes());
        assert!(views[0].snapshot);
        assert!(watched(&engine.targets(), &key));
        assert_eq!(read(&engine), Decision::Deny);
        assert_eq!(engine.rescan(), Rescan::Same);
        // The system will not say: the views stay.
        fake.set_mounts(None);
        assert_eq!(engine.rescan(), Rescan::Same);
        assert_eq!(engine.views().len(), 1);
        // A restart, and a new rule set, find it again.
        fake.set_mounts(Some(with_snapshot()));
        let reopened = Engine::open_with(dir.path(), fake.system(Duration::ZERO));
        assert_eq!(reopened.views().len(), 1);
        assert_eq!(read(&reopened), Decision::Deny);
        // Unmounted: dropped.
        fake.set_mounts(Some(system_mounts.clone()));
        assert_eq!(engine.rescan(), Rescan::Dropped);
        assert!(engine.views().is_empty());
        assert_eq!(read(&engine), Decision::Allow);

        // Followed just now, and not listed yet: kept for the settling
        // time, then dropped.
        let settling = Engine::open_with(
            tempfile::tempdir().unwrap().path(),
            fake.system(Duration::from_secs(3600)),
        );
        settling
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        let backupd = platform(
            b"/System/Library/CoreServices/TimeMachine/backupd",
            b"com.apple.backupd",
            90,
        );
        let tm = [
            file(TIME_MACHINE.as_bytes(), 0),
            file(snapshot.as_bytes(), 2),
        ];
        let mounted = evaluate(
            &settling,
            &backupd,
            EventKind::Mount,
            MOUNT_READ_ONLY | MOUNT_APFS,
            &tm,
        );
        assert_eq!((mounted.decision, mounted.watch), (0, true));
        assert_eq!(settling.rescan(), Rescan::Same);
        assert_eq!(settling.views().len(), 1);
        let now = Instant::now();
        let followed = Followed {
            view: settling.views()[0].clone(),
            since: now,
        };
        let later = now + Duration::from_secs(11);
        let (kept, _) = merge(
            std::slice::from_ref(&followed),
            Some(Vec::new()),
            now,
            SETTLING,
        );
        assert_eq!(kept.len(), 1);
        let (kept, _) = merge(
            std::slice::from_ref(&followed),
            Some(Vec::new()),
            later,
            SETTLING,
        );
        assert!(kept.is_empty());
    }

    /// A view followed now is never dropped for one that is listed but
    /// not followed, and snapshots have slots of their own, so views
    /// anyone can cause (translocation) cannot stop Time Machine.
    #[test]
    fn followed_views_keep_their_slots() {
        let fake = Fake::default();
        let apps: Vec<(String, String)> = (0..=MAX_NULLFS_VIEWS)
            .map(|n| {
                (
                    format!("/private/var/folders/xy/example/T/AppTranslocation/{n:08X}"),
                    format!("/Users/example/Secret/App{n}.app"),
                )
            })
            .collect();
        fn listed(apps: &[(String, String)]) -> Option<Vec<(&str, &str, i32)>> {
            Some(
                apps.iter()
                    .map(|(point, from)| {
                        (
                            point.as_str(),
                            from.as_str(),
                            MOUNT_NULLFS | MOUNT_READ_ONLY,
                        )
                    })
                    .collect(),
            )
        }
        fake.set_mounts(listed(&apps));
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), fake.system(Duration::ZERO));
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        // One more than fits: counted as an error.
        assert_eq!(engine.views().len(), MAX_NULLFS_VIEWS);
        let status = engine.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.stats.errors, 1);
        // Time Machine still gets its snapshot followed, and keeps it
        // when it is listed after all the others.
        let backupd = platform(
            b"/System/Library/CoreServices/TimeMachine/backupd",
            b"com.apple.backupd",
            90,
        );
        let snapshot = "com.apple.TimeMachine.2026-12-03-120000.local@/dev/disk3s5";
        let tm = [
            file(TIME_MACHINE.as_bytes(), 0),
            file(snapshot.as_bytes(), 2),
        ];
        let mounted = evaluate(
            &engine,
            &backupd,
            EventKind::Mount,
            MOUNT_READ_ONLY | MOUNT_APFS,
            &tm,
        );
        assert_eq!((mounted.decision, mounted.watch), (0, true));
        let mut all = listed(&apps).unwrap();
        all.push((TIME_MACHINE, snapshot, MOUNT_READ_ONLY | MOUNT_APFS));
        *fake.mounts.lock().unwrap() = Some(
            all.iter()
                .map(|(point, from, detail)| Mount {
                    point: point.as_bytes().to_vec(),
                    from: from.as_bytes().to_vec(),
                    detail: *detail,
                })
                .collect(),
        );
        assert_eq!(engine.rescan(), Rescan::Same);
        let views = engine.views();
        assert_eq!(views.len(), MAX_NULLFS_VIEWS + 1);
        assert!(views.iter().any(|v| v.snapshot));
        // The first app's view is unmounted: the one left out takes its
        // slot, and the kernel's cache must be cleared for it.
        let rest: Vec<(String, String)> = apps[1..].to_vec();
        let mut remaining = listed(&rest).unwrap();
        remaining.push((TIME_MACHINE, snapshot, MOUNT_READ_ONLY | MOUNT_APFS));
        fake.set_mounts(Some(remaining));
        assert_eq!(engine.rescan(), Rescan::Added);
        let views = engine.views();
        assert!(
            views
                .iter()
                .any(|v| v.mount_point[..] == *apps[MAX_NULLFS_VIEWS].0.as_bytes())
        );
        assert!(views.iter().any(|v| v.snapshot));

        // Past the snapshot slots, a snapshot a block rule covers is
        // refused even to Time Machine.
        fake.set_mounts(Some(Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let full = Engine::open_with(dir.path(), fake.system(Duration::from_secs(3600)));
        full.apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        let points: Vec<String> = (0..=MAX_SNAPSHOT_VIEWS)
            .map(|n| {
                format!("/Volumes/com.apple.TimeMachine.localsnapshots/Backups.backupdb/Mac/{n}")
            })
            .collect();
        for (n, point) in points.iter().enumerate() {
            let targets = [file(point.as_bytes(), 0), file(snapshot.as_bytes(), 2)];
            let verdict = evaluate(
                &full,
                &backupd,
                EventKind::Mount,
                MOUNT_READ_ONLY | MOUNT_APFS,
                &targets,
            );
            if n < MAX_SNAPSHOT_VIEWS {
                assert_eq!((verdict.decision, verdict.watch), (0, true), "{n}");
            } else {
                assert_eq!((verdict.decision, verdict.watch), (1, false), "{n}");
                assert_eq!(verdict.operation, u32::from(Operation::Read.bit()));
            }
        }
        // An audit rule has nothing to refuse with: the mount is allowed,
        // unfollowed, and counted as an error.
        let dir = tempfile::tempdir().unwrap();
        let audit = Engine::open_with(dir.path(), fake.system(Duration::from_secs(3600)));
        audit
            .apply(&secret_rules(Mode::Audit), OWNER.into())
            .unwrap();
        for (point, from) in &apps {
            let targets = [
                Target::file(point.as_bytes(), Role::Source),
                Target::file(from.as_bytes(), Role::Mounted),
            ];
            audit.decide(
                &Event {
                    kind: EventKind::Mount,
                    detail: MOUNT_NULLFS | MOUNT_READ_ONLY,
                    process: Process::default(),
                    targets: &targets,
                },
                9,
            );
        }
        let status = audit.status(ClientState::Running, "", OWNER.into(), false);
        assert_eq!(status.stats.errors, 1);
        assert_eq!(audit.views().len(), MAX_NULLFS_VIEWS);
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
        let engine = Engine::open_with(dir.path(), fake.system(SETTLING));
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
        let status = |engine: &Engine| {
            engine
                .status(ClientState::Running, "", OWNER.into(), false)
                .roots_notice
        };
        assert!(!unsafe { muster_fileguard_check_roots(&engine) });
        assert!(status(&engine).is_empty());
        // A root taken after the rules were applied is reported.
        fake.roots.lock().unwrap().push(ProcessRoot {
            pid: 79,
            path: b"/Users/example/Secret/jail".to_vec(),
        });
        assert!(unsafe { muster_fileguard_check_roots(&engine) });
        assert!(status(&engine).contains("79"), "{}", status(&engine));
        fake.roots.lock().unwrap().clear();
        assert!(!engine.check_roots());
        assert!(status(&engine).is_empty());

        // A scan that hangs (a directory on a dead network volume) is
        // waited for at most two seconds, never started twice, and said.
        let (release, wait) = std::sync::mpsc::channel();
        *fake.stuck.lock().unwrap() = Some(wait);
        let started = Instant::now();
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(status(&engine).contains("2 秒"), "{}", status(&engine));
        let again = Instant::now();
        assert!(engine.check_roots());
        assert!(again.elapsed() < Duration::from_millis(500));
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while engine.scanning.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!engine.check_roots());
        assert!(status(&engine).is_empty());
    }
}
