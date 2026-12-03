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
use std::time::{SystemTime, UNIX_EPOCH};

use muster_fileguard::{
    Caller, ClientState, Compiled, Decision, Event, EventKind, EventRecord, ExtensionStatus,
    MAX_EVENTS, Operation, Owner, Process, Role, RuleSet, Stats, Target, TargetList, Verdict,
};

/// The stored rule set inside the extension's directory.
pub const RULES_FILE: &str = "rules.json";
/// The account that manages the rules (`muster_fileguard::Owner`), next to
/// them.
pub const OWNER_FILE: &str = "owner.json";
/// The most files one event names (rename, link, clone, copy, exchange: 2).
const MAX_TARGETS: usize = 4;

/// The extension's state: one per process.
pub struct Engine {
    dir: PathBuf,
    /// The startup disk's Data volume device, read once at start.
    startup: Vec<Vec<u8>>,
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
    compiled: Arc<Compiled>,
    load_error: String,
    owner: Option<Owner>,
    /// Which manager's records decisions under these rules make.
    era: u64,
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
        let startup = startup_volumes();
        let compiled = Arc::new(compile(dir, &set, &startup));
        Engine {
            dir: dir.to_path_buf(),
            startup,
            active: RwLock::new(Active {
                set,
                compiled,
                load_error,
                owner: read_owner(dir),
                era: 0,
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
        let compiled = Arc::new(compile(&self.dir, &set, &self.startup));
        let mut active = self.active.write().unwrap_or_else(|e| e.into_inner());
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
        };
        Ok(())
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Active> {
        self.active.read().unwrap_or_else(|e| e.into_inner())
    }

    fn compiled(&self) -> Arc<Compiled> {
        self.read().compiled.clone()
    }

    /// Decides one event and records a denial or an audit.
    pub fn evaluate(&self, event: &Event, pid: i32) -> Verdict {
        let (compiled, era) = {
            let active = self.read();
            (active.compiled.clone(), active.era)
        };
        let verdict = compiled.evaluate(event);
        let counter = match verdict.decision {
            Decision::Allow => return verdict,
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
        verdict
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
        Some(engine.evaluate(&event, raw.pid))
    }));
    match decided {
        Ok(Some(verdict)) => verdict.into(),
        _ => {
            engine.count_error();
            Verdict::FAIL_OPEN.into()
        }
    }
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
        FREAD, FWRITE, MOUNT_NULLFS, MOUNT_READ_ONLY, Mode, MuteKind, O_TRUNC, Rule, Scope,
    };
    use std::ffi::CString;
    use std::mem::{offset_of, size_of};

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
                detail: MOUNT_READ_ONLY,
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
}
