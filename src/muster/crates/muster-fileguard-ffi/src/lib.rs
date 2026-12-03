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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use muster_fileguard::{
    Caller, ClientState, Compiled, Decision, Event, EventKind, EventRecord, ExtensionStatus,
    MAX_EVENTS, MAX_VIEWS, Operation, Owner, Process, Role, RuleSet, Stats, Target, TargetList,
    Verdict, View,
};

/// The stored rule set inside the extension's directory.
pub const RULES_FILE: &str = "rules.json";
/// The account that manages the rules (`muster_fileguard::Owner`), next to
/// them.
pub const OWNER_FILE: &str = "owner.json";
/// The most files one event names (rename, link, clone, copy, exchange: 2).
const MAX_TARGETS: usize = 4;
/// A view followed this recently is kept even when the system does not
/// list its mount yet: the mount completes after the extension allows it.
const SETTLING: Duration = Duration::from_secs(10);

/// What the engine asks the system, replaced in tests.
pub struct System {
    /// The startup disk's Data volume device, read once at start.
    pub startup: Vec<Vec<u8>>,
    /// The mounts now (`getfsstat`); None when the system will not say.
    pub mounts: fn() -> Option<Vec<Mount>>,
    /// Every process whose root directory is not `/`.
    pub roots: fn() -> Vec<ProcessRoot>,
}

impl System {
    /// This Mac.
    pub fn host() -> System {
        System {
            startup: startup_volumes(),
            mounts: system_mounts,
            roots: process_roots,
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

/// The extension's state: one per process.
pub struct Engine {
    dir: PathBuf,
    system: System,
    active: RwLock<Active>,
    /// Applies run one at a time; evaluation never waits for their I/O.
    applying: Mutex<()>,
    /// Taken after `active` whenever both are held.
    events: Mutex<Records>,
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
        let views = merge(&[], scanned(&system, &compiled), Instant::now());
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
        self.check_roots(&set)?;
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
        let views = merge(&active.views, found, Instant::now());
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

    /// Refuses a set with a block rule that would refuse, as a new root,
    /// the root directory a process already has: the kernel names the
    /// mount points that process mounts from its root, so the rule could
    /// not tell a mount over its path. Only the set's own rules count, so
    /// the rules can always be removed.
    fn check_roots(&self, set: &RuleSet) -> Result<(), String> {
        if set.rules.is_empty() {
            return Ok(());
        }
        let compiled = Compiled::new(set, &[]);
        for root in (self.system.roots)() {
            let targets = [Target::file(&root.path, Role::Source)];
            let verdict = compiled.evaluate(&Event {
                kind: EventKind::Chroot,
                detail: 0,
                process: Process::default(),
                targets: &targets,
            });
            if verdict.decision == Decision::Deny {
                let rule = verdict
                    .rule
                    .map(|r| compiled.rule_id(r).to_string())
                    .unwrap_or_default();
                return Err(format!(
                    "进程 {} 的根目录是 {}，在规则 {rule} 保护的位置或其上层；这个进程装载的宗卷无法与规则比对，请先结束它再保存",
                    root.pid,
                    lossy(&root.path)
                ));
            }
        }
        Ok(())
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Active> {
        self.active.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Active> {
        self.active.write().unwrap_or_else(|e| e.into_inner())
    }

    /// Follows `view` from now on. False when the engine cannot: the most
    /// views are followed already, or it cannot place the view.
    fn follow(&self, view: View) -> bool {
        let mut active = self.write();
        let mut views = active.views.clone();
        let followed = Followed {
            view,
            since: Instant::now(),
        };
        match views
            .iter()
            .position(|f| f.view.mount_point == followed.view.mount_point)
        {
            Some(same) => views[same] = followed,
            None if views.len() >= MAX_VIEWS => return false,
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

    /// Stops following the view mounted at `point`, now unmounted. True
    /// when the watch list changed.
    pub fn unmounted(&self, point: &[u8]) -> bool {
        let point = trimmed(point);
        let mut active = self.write();
        let before = active.views.len();
        active
            .views
            .retain(|f| trimmed(&f.view.mount_point) != point);
        if active.views.len() == before {
            return false;
        }
        active.compiled = Arc::new(active.compiled.with_views(&plain(&active.views)));
        true
    }

    /// Brings the followed views up to the mounts the system lists: one a
    /// process the extension never hears from mounted, one whose unmount
    /// went unseen. True when the watch list changed.
    pub fn rescan(&self) -> bool {
        let found = scanned(&self.system, &self.compiled());
        let mut active = self.write();
        let views = merge(&active.views, found, Instant::now());
        if plain(&views) == plain(&active.views) {
            active.views = views;
            return false;
        }
        active.compiled = Arc::new(active.compiled.with_views(&plain(&views)));
        active.views = views;
        true
    }

    /// The views followed now.
    pub fn views(&self) -> Vec<View> {
        plain(&self.read().views)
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
    /// then, and the watch list must take in its paths before the kernel
    /// has the answer. A view that cannot be followed is refused instead,
    /// when a block rule would refuse it to a process it does not exempt.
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
                verdict = Verdict {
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
                };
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
}

fn compile(dir: &Path, set: &RuleSet, startup: &[Vec<u8>]) -> Compiled {
    let reserved = dir.to_string_lossy();
    Compiled::new(set, &[reserved.as_ref()]).with_startup_volumes(startup)
}

/// The views among the mounts the system lists now, as `compiled` sees
/// them; None when the system will not say.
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

/// The views to follow: those the system lists, and those followed in the
/// last `SETTLING`, whose mounts may not be listed yet; all of the current
/// ones when the system will not say. At most `MAX_VIEWS`.
fn merge(current: &[Followed], found: Option<Vec<View>>, now: Instant) -> Vec<Followed> {
    let Some(found) = found else {
        return current.to_vec();
    };
    let mut views: Vec<Followed> = Vec::new();
    for view in found {
        if views.iter().any(|f| f.view.mount_point == view.mount_point) {
            continue;
        }
        let since = current
            .iter()
            .find(|f| f.view == view)
            .map_or(now, |f| f.since);
        views.push(Followed { view, since });
    }
    for followed in current {
        let listed = views
            .iter()
            .any(|f| f.view.mount_point == followed.view.mount_point);
        if !listed && now.duration_since(followed.since) < SETTLING {
            views.push(followed.clone());
        }
    }
    views.truncate(MAX_VIEWS);
    views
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
        Some(engine.decide(&event, raw.pid))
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

/// A file system mounted at `mount_point` (`f_mntonname` of
/// ES_EVENT_TYPE_NOTIFY_UNMOUNT) is gone: stop following it as a view.
/// True when the watch list changed.
///
/// # Safety
/// `engine` must be live; `mount_point` borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_unmounted(
    engine: *const Engine,
    mount_point: MfgBytes,
) -> bool {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return false;
    };
    // SAFETY: borrowed for the call.
    let point = unsafe { mount_point.slice() };
    catch_unwind(AssertUnwindSafe(|| engine.unmounted(point))).unwrap_or_else(|_| {
        engine.count_error();
        false
    })
}

/// Brings the followed views up to the mounts the system lists now. True
/// when the watch list changed.
///
/// # Safety
/// `engine` must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn muster_fileguard_rescan(engine: *const Engine) -> bool {
    // SAFETY: the caller's contract above.
    let Some(engine) = (unsafe { engine.as_ref() }) else {
        return false;
    };
    catch_unwind(AssertUnwindSafe(|| engine.rescan())).unwrap_or_else(|_| {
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
    use std::cell::RefCell;
    use std::ffi::CString;
    use std::mem::{offset_of, size_of};

    thread_local! {
        static MOUNTS: RefCell<Option<Vec<Mount>>> = const { RefCell::new(None) };
        static ROOTS: RefCell<Vec<ProcessRoot>> = const { RefCell::new(Vec::new()) };
    }

    /// A Mac whose startup Data volume is `/dev/disk3s5` and whose mounts
    /// and process roots are what the test thread last set.
    fn fake_system() -> System {
        System {
            startup: vec![b"/dev/disk3s5".to_vec()],
            mounts: || MOUNTS.with(|m| m.borrow().clone()),
            roots: || ROOTS.with(|r| r.borrow().clone()),
        }
    }

    fn set_mounts(mounts: Option<Vec<(&str, &str, i32)>>) {
        let mounts = mounts.map(|list| {
            list.into_iter()
                .map(|(point, from, detail)| Mount {
                    point: point.into(),
                    from: from.into(),
                    detail,
                })
                .collect()
        });
        MOUNTS.with(|m| *m.borrow_mut() = mounts);
    }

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

    fn file(path: &'static [u8], role: u32) -> MfgTarget {
        MfgTarget {
            path: bytes(path),
            name: bytes(b""),
            role,
            truncated: false,
        }
    }

    const TRANSLOCATED: &[u8] = b"/private/var/folders/xy/example/T/AppTranslocation/0000/d";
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
    #[test]
    fn an_exempt_nullfs_mount_is_followed_until_it_is_unmounted() {
        set_mounts(Some(Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), fake_system());
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        let lsd = platform(b"/usr/libexec/lsd", b"com.apple.lsd", 88);
        let cat = platform(b"/bin/cat", b"com.apple.cat", 89);
        let mount = [
            file(TRANSLOCATED, 0),
            file(b"/Users/example/Secret/Tool.app", 2),
        ];
        let evaluate =
            |process: &MfgProcess, event: EventKind, detail: i32, targets: &[MfgTarget]| unsafe {
                muster_fileguard_evaluate(
                    &engine,
                    event as u32,
                    detail,
                    process,
                    targets.as_ptr(),
                    targets.len(),
                )
            };
        let detail = MOUNT_NULLFS | MOUNT_READ_ONLY;
        // Anyone else is refused, and nothing is followed.
        let refused = evaluate(&cat, EventKind::Mount, detail, &mount);
        assert_eq!((refused.decision, refused.watch), (1, false));
        assert!(engine.views().is_empty());
        let allowed = evaluate(&lsd, EventKind::Mount, detail, &mount);
        assert_eq!(
            (allowed.decision, allowed.cache, allowed.watch),
            (0, false, true)
        );
        let views = engine.views();
        assert_eq!(views.len(), 1);
        assert_eq!(&views[0].mount_point[..], TRANSLOCATED);
        assert_eq!(&views[0].source[..], b"/Users/example/Secret/Tool.app");
        assert!(!views[0].snapshot);
        let binary = [file(
            b"/private/var/folders/xy/example/T/AppTranslocation/0000/d/Contents/MacOS/Tool",
            0,
        )];
        let read = evaluate(&cat, EventKind::Open, FREAD, &binary);
        assert_eq!(read.decision, 1);
        assert_eq!(read.operation, u32::from(Operation::Read.bit()));
        assert_eq!(evaluate(&lsd, EventKind::Open, FREAD, &binary).decision, 0);
        let targets: TargetList =
            serde_json::from_slice(&take(unsafe { muster_fileguard_targets(&engine) })).unwrap();
        assert!(watched(
            &targets,
            "/private/var/folders/xy/example/T/AppTranslocation/0000/d/Contents/MacOS/Tool"
        ));
        // Mounting over it is mounting over what it shows, which no
        // exception allows.
        let over = evaluate(&lsd, EventKind::Mount, detail, &mount);
        assert_eq!((over.decision, over.watch), (1, false));
        assert_eq!(over.operation, u32::from(Operation::Mount.bit()));
        assert_eq!(engine.views().len(), 1);

        // Once unmounted, the path is no rule's again.
        let point = b"/private/var/folders/xy/example/T/AppTranslocation/0000/d/";
        assert!(unsafe { muster_fileguard_unmounted(&engine, bytes(point)) });
        assert!(!unsafe { muster_fileguard_unmounted(&engine, bytes(point)) });
        assert!(engine.views().is_empty());
        assert_eq!(evaluate(&cat, EventKind::Open, FREAD, &binary).decision, 0);
        let targets = engine.targets();
        assert!(!watched(
            &targets,
            "/private/var/folders/xy/example/T/AppTranslocation/0000/d/Contents/MacOS/Tool"
        ));
        unsafe { muster_fileguard_unmounted(std::ptr::null(), bytes(point)) };
    }

    /// Mounts the extension never heard of are found when it starts, when
    /// rules are applied and on every rescan; a view that cannot be
    /// followed is refused when a block rule covers it.
    #[test]
    fn views_are_found_by_listing_the_mounts_and_bounded() {
        let snapshot = "com.apple.TimeMachine.2026-12-03-120000.local@/dev/disk3s5";
        set_mounts(Some(vec![
            (
                "/",
                "com.apple.os.update-ABCDEF@/dev/disk3s1",
                MOUNT_READ_ONLY | MOUNT_APFS,
            ),
            ("/System/Volumes/Data", "/dev/disk3s5", MOUNT_APFS),
            (TIME_MACHINE, snapshot, MOUNT_READ_ONLY | MOUNT_APFS),
            ("/Volumes/Archive", "/dev/disk9s1", MOUNT_APFS),
        ]));
        let dir = tempfile::tempdir().unwrap();
        engine_with_rules(dir.path(), |engine| {
            let views = engine.views();
            assert_eq!(views.len(), 1, "{views:?}");
            assert_eq!(&views[0].mount_point[..], TIME_MACHINE.as_bytes());
            assert!(views[0].snapshot);
            let key = format!("{TIME_MACHINE}/Users/example/Secret/key");
            assert!(watched(&engine.targets(), &key));
            let targets = [Target::file(key.as_bytes(), Role::Source)];
            let read = engine.evaluate(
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
            );
            assert_eq!(read.decision, Decision::Deny);

            // Nothing changed: nothing to tell the kernel.
            assert!(!engine.rescan());
            // The system will not say: the views stay.
            set_mounts(None);
            assert!(!engine.rescan());
            assert_eq!(engine.views().len(), 1);
            // Unmounted unseen, long ago: dropped. Followed just now and
            // not listed yet: kept.
            let now = Instant::now();
            let old = Followed {
                view: views[0].clone(),
                since: now,
            };
            assert!(merge(std::slice::from_ref(&old), Some(Vec::new()), now + SETTLING).is_empty());
            assert_eq!(
                merge(std::slice::from_ref(&old), Some(Vec::new()), now).len(),
                1
            );
            assert_eq!(merge(&[old], None, now + SETTLING).len(), 1);
        });

        // No more than MAX_VIEWS are followed; past that, a mount a block
        // rule covers is refused even to a process the rule exempts.
        set_mounts(Some(Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), fake_system());
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        let lsd = platform(b"/usr/libexec/lsd", b"com.apple.lsd", 88);
        let points: Vec<Vec<u8>> = (0..=MAX_VIEWS)
            .map(|n| format!("/private/tmp/view{n}").into_bytes())
            .collect();
        let mount = |point: &[u8]| {
            let targets = [
                MfgTarget {
                    path: bytes(point),
                    ..file(b"", 0)
                },
                file(b"/Users/example/Secret", 2),
            ];
            unsafe {
                muster_fileguard_evaluate(
                    &engine,
                    EventKind::Mount as u32,
                    MOUNT_NULLFS | MOUNT_READ_ONLY,
                    &lsd,
                    targets.as_ptr(),
                    2,
                )
            }
        };
        for point in &points[..MAX_VIEWS] {
            let verdict = mount(point);
            assert_eq!((verdict.decision, verdict.watch), (0, true));
        }
        let full = mount(&points[MAX_VIEWS]);
        assert_eq!((full.decision, full.watch), (1, false));
        assert_eq!(full.operation, u32::from(Operation::Read.bit()));
        assert_eq!(engine.views().len(), MAX_VIEWS);
        // An audit rule has nothing to refuse with: the mount is allowed,
        // unfollowed, and counted as an error.
        let dir = tempfile::tempdir().unwrap();
        let audit = Engine::open_with(dir.path(), fake_system());
        audit
            .apply(&secret_rules(Mode::Audit), OWNER.into())
            .unwrap();
        for point in &points {
            let targets = [
                Target::file(point, Role::Source),
                Target::file(b"/Users/example/Secret", Role::Mounted),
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
        assert_eq!(audit.views().len(), MAX_VIEWS);
    }

    /// Opens an engine over `dir` on the fake system, applies the block
    /// rules, and hands it to `check`.
    fn engine_with_rules(dir: &Path, check: impl FnOnce(&Engine)) {
        let engine = Engine::open_with(dir, fake_system());
        // No rule watches anything yet, so no mount is a view.
        assert!(engine.views().is_empty());
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
        check(&engine);
        // A restart finds the same views.
        drop(engine);
        let reopened = Engine::open_with(dir, fake_system());
        let listed = MOUNTS.with(|m| m.borrow().as_ref().map_or(0, Vec::len));
        if listed > 0 {
            assert!(!reopened.views().is_empty());
        }
    }

    /// A process whose root is a rule's path, inside it or above it, names
    /// its mount points where the rule cannot see them.
    #[test]
    fn a_rule_over_a_process_root_is_refused() {
        set_mounts(None);
        ROOTS.with(|r| {
            *r.borrow_mut() = vec![
                ProcessRoot {
                    pid: 77,
                    path: b"/Users/example".to_vec(),
                },
                ProcessRoot {
                    pid: 78,
                    path: b"/private/var/empty".to_vec(),
                },
            ]
        });
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with(dir.path(), fake_system());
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
        ROOTS.with(|r| r.borrow_mut().clear());
        engine
            .apply(&secret_rules(Mode::Block), OWNER.into())
            .unwrap();
    }
}
