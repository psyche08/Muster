//! What this PC can say about the desktop apps' own workers (ADR 0007 §8):
//! which Claude Code worker serves which session, and which Codex threads
//! the ChatGPT app has loaded. Everything here only reads. It starts and
//! signals nothing, and none of it is an authority to drive an app.
use super::provider;
use muster_agent::{
    claude_runtime::{self, PidDomain, Registration},
    controller::{ProcessIdentity, ProcessState},
    desktop_chat::ChatApp,
    viewer::is_uuid,
};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::File,
    io::{self, Read},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use windows_sys::{
    Wdk::Storage::FileSystem::{FileProcessIdsUsingFileInformation, NtQueryInformationFile},
    Win32::{
        Foundation::*,
        Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
        System::{
            Diagnostics::ToolHelp::*, IO::IO_STATUS_BLOCK, SystemInformation::*, Threading::*,
        },
    },
};

/// The most entries of a folder that are looked at, as on a Mac.
const MAX_ENTRIES: usize = 4096;
/// The largest registration that is read.
const MAX_REGISTRATION: u64 = 65536;

/// A running process and its launch as a FILETIME, or `None` when no process
/// runs as `pid`. While the handle is open the pid is not given to another
/// process, so everything read through it is about this launch.
fn running(pid: u32) -> io::Result<Option<(OwnedHandle, u64)>> {
    // SAFETY: a plain call; the handle it returns is owned below.
    let raw = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(code) if code == ERROR_INVALID_PARAMETER as i32 => Ok(None),
            _ => Err(error),
        };
    }
    // SAFETY: a valid handle nothing else owns.
    let process = unsafe { OwnedHandle::from_raw_handle(raw) };
    // A process that exited can still be opened for as long as another one,
    // such as the app that started it, keeps a handle to it.
    // SAFETY: a live process handle; a zero timeout never waits.
    match unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } {
        WAIT_TIMEOUT => {}
        WAIT_OBJECT_0 => return Ok(None),
        _ => return Err(io::Error::last_os_error()),
    }
    let start = provider::start(process.as_raw_handle())?;
    Ok(Some((process, start)))
}

/// The executable file the process runs.
fn image(process: &OwnedHandle) -> Option<PathBuf> {
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    // SAFETY: a live process handle and a buffer of the stated length.
    let read = unsafe {
        QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut len)
    };
    (read != 0).then(|| PathBuf::from(OsString::from_wide(&path[..len as usize])))
}

fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|file| file.eq_ignore_ascii_case(name))
}

fn lower(path: &Path) -> PathBuf {
    PathBuf::from(path.to_string_lossy().to_lowercase())
}

/// Claude Code's worker executable is over 300 MB, and checking its
/// signature reads all of it: most of a second on a fast disk. A file is
/// therefore checked once for as long as its size and write time stay the
/// same, whichever process runs it. A refusal is asked again after a while.
struct Checked {
    path: PathBuf,
    length: u64,
    written: u64,
    signed: bool,
    at: Instant,
}

const REFUSAL_STANDS: Duration = Duration::from_secs(600);
/// The checked files that are kept: an update leaves its predecessor behind.
const MAX_CHECKED: usize = 16;

static CHECKED: Mutex<Vec<Checked>> = Mutex::new(Vec::new());

fn signed_once(path: &Path, organization: &str) -> bool {
    let Ok(file) = std::fs::metadata(path) else {
        return false;
    };
    let (length, written) = (file.file_size(), file.last_write_time());
    let mut checked = CHECKED.lock().unwrap();
    if let Some(known) = checked.iter().find(|c| {
        c.path == path
            && c.length == length
            && c.written == written
            && (c.signed || c.at.elapsed() < REFUSAL_STANDS)
    }) {
        return known.signed;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let signed = provider::signed_by(&wide, organization);
    checked.retain(|c| c.path != path);
    if checked.len() >= MAX_CHECKED {
        checked.remove(0);
    }
    checked.push(Checked {
        path: path.to_owned(),
        length,
        written,
        signed,
        at: Instant::now(),
    });
    signed
}

/// Whether the process runs Claude Code's own executable.
fn claude_code(process: &OwnedHandle) -> bool {
    image(process)
        .is_some_and(|path| named(&path, "claude.exe") && signed_once(&path, "Anthropic, PBC"))
}

/// The names this PC goes by: its host name, and the shorter one kept for
/// NetBIOS. Which of them Claude Code registers shows only on a PC whose
/// name is longer than 15 characters.
fn host_names() -> Vec<String> {
    [ComputerNameDnsHostname, ComputerNameNetBIOS]
        .into_iter()
        .filter_map(|kind| {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            // SAFETY: a buffer of the stated length.
            let read = unsafe { GetComputerNameExW(kind, name.as_mut_ptr(), &mut len) };
            (read != 0).then(|| String::from_utf16_lossy(&name[..len as usize]))
        })
        .collect()
}

fn read_registration(path: &Path, here: &PidDomain) -> Option<Registration> {
    let pid = path.file_stem()?.to_str()?.parse().ok()?;
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_REGISTRATION + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_REGISTRATION {
        return None;
    }
    claude_runtime::parse(&bytes, pid, here)
}

/// The sessions Claude Code's workers registered in `registry`, each with
/// what this PC says about its worker. A registration counts only for the
/// process that has its pid and its exact launch and runs Claude Code's
/// signed executable. The app being open is not evidence of a worker.
pub fn claude_runtime_sessions(registry: &Path) -> Vec<(Registration, ProcessState)> {
    let Ok(entries) = std::fs::read_dir(registry) else {
        return Vec::new();
    };
    let here = PidDomain::Windows(host_names());
    entries
        .flatten()
        .take(MAX_ENTRIES)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| {
            let registration = read_registration(&path, &here)?;
            let worker = running(registration.process.pid);
            let launch = match &worker {
                Ok(found) => Ok(found.as_ref().map(|(_, start)| *start)),
                Err(_) => Err(()),
            };
            let state = registration.windows_state(
                launch,
                || matches!(&worker, Ok(Some((process, _))) if claude_code(process)),
            )?;
            Some((registration, state))
        })
        .collect()
}

/// A process on a Codex worker's line of launch.
struct Launch {
    parent: u32,
    start: u64,
    image: PathBuf,
}

/// The ChatGPT app process that started `pid`, a `codex` of that app's own
/// folder: directly, or through Muster's opt-in `relay` (ADR 0005). A
/// `codex` that Muster, a terminal or another worker started is not the
/// app's. Whether the app is the real one is the caller's to check.
fn app_of(pid: u32, relay: Option<&Path>, look: impl Fn(u32) -> Option<Launch>) -> Option<u32> {
    let worker = look(pid)?;
    if !named(&worker.image, "codex.exe") {
        return None;
    }
    let (mut parent, mut start) = (worker.parent, worker.start);
    for relayed in [false, true] {
        let launcher = look(parent)?;
        // Windows keeps the pid of a parent that exited, and gives it to
        // another process later.
        if launcher.start > start {
            return None;
        }
        if named(&launcher.image, "ChatGPT.exe") {
            return lower(&worker.image)
                .starts_with(lower(launcher.image.parent()?))
                .then_some(parent);
        }
        if relayed || relay.is_none_or(|relay| lower(relay) != lower(&launcher.image)) {
            return None;
        }
        (parent, start) = (launcher.parent, launcher.start);
    }
    None
}

/// Every process's parent, by pid.
fn parents() -> HashMap<u32, u32> {
    let mut parents = HashMap::new();
    // SAFETY: a plain call; the handle it returns is owned below.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return parents;
    }
    // SAFETY: a valid handle nothing else owns.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: a live snapshot and an entry that states its size.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) };
    while more != 0 {
        parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) };
    }
    parents
}

/// The launch of `pid` as a FILETIME when it is the official ChatGPT app's
/// own Codex worker.
fn codex_worker(pid: u32, parents: &HashMap<u32, u32>) -> Option<u64> {
    // Named by the file Muster's own installer puts beside this daemon.
    let relay = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name("muster-codex-desktop.exe"));
    let (_worker, start) = running(pid).ok()??;
    let app = app_of(pid, relay.as_deref(), |pid| {
        let (process, start) = running(pid).ok()??;
        Some(Launch {
            parent: *parents.get(&pid)?,
            start,
            image: image(&process)?,
        })
    })?;
    // The package folder, which only Windows writes, vouches for the worker
    // too: `app_of` found it inside.
    let (app_process, _) = running(app).ok()??;
    (provider::package_family(app).as_deref() == Some(provider::CODE_PACKAGE)
        && provider::is_provider(app_process.as_raw_handle(), ChatApp::ChatGpt))
    .then_some(start)
}

/// Whether another process has this writer lock. Codex locks the file
/// itself, and Windows refuses to read a locked range.
fn locked(lock: &mut File) -> bool {
    lock.read(&mut [0]).is_err_and(|error| {
        error
            .raw_os_error()
            .is_some_and(|code| code == ERROR_LOCK_VIOLATION as i32)
    })
}

/// Which file this is: a lock Codex removed and made again is another one.
fn file_identity(file: &File) -> Option<(u32, u64)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a live file handle and a structure of the type written.
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    (read != 0).then(|| {
        (
            info.dwVolumeSerialNumber,
            (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        )
    })
}

/// The processes that have the file open, this one included.
fn holders(file: &File) -> Option<Vec<u32>> {
    // FILE_PROCESS_IDS_USING_FILE_INFORMATION: a count, then the pids.
    let mut buffer = [0usize; 129];
    let mut status = IO_STATUS_BLOCK::default();
    // SAFETY: a live file handle and a buffer of the stated length.
    let answer = unsafe {
        NtQueryInformationFile(
            file.as_raw_handle(),
            &mut status,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            FileProcessIdsUsingFileInformation,
        )
    };
    let count = buffer[0] as u32 as usize;
    (answer == STATUS_SUCCESS && count < buffer.len()).then(|| {
        buffer[1..=count]
            .iter()
            .filter_map(|pid| u32::try_from(*pid).ok())
            .collect()
    })
}

/// Who holds one thread's writer lock. Asking Windows takes it about a tenth
/// of a second, so an answer stands while the same lock file stays locked
/// and the worker it names runs.
#[derive(Clone, Copy)]
struct Held {
    lock: (u32, u64),
    /// The app's worker, its start as a FILETIME; `None` for any other
    /// holder and for one that could not be read.
    worker: Option<ProcessIdentity>,
    at: Instant,
}

impl Held {
    fn stands(&self, lock: (u32, u64)) -> bool {
        self.lock == lock
            && match self.worker {
                Some(worker) => {
                    running(worker.pid).is_ok_and(|now| now.is_some_and(|(_, s)| s == worker.start))
                }
                None => self.at.elapsed() < REFUSAL_STANDS,
            }
    }
}

static HELD: Mutex<Option<HashMap<String, Held>>> = Mutex::new(None);

/// The Codex threads whose writer lock in `locks` the ChatGPT app's own
/// worker holds, by thread id, with that worker. Its launch is in
/// microseconds since 1970, as `AgentService::observe_runtime` takes it.
pub fn codex_threads(locks: &Path) -> Vec<(ProcessIdentity, String)> {
    let mut held = HELD.lock().unwrap();
    let before = held.take().unwrap_or_default();
    let now = held.insert(HashMap::new());
    let Ok(entries) = std::fs::read_dir(locks) else {
        return Vec::new();
    };
    let mut table = None;
    for entry in entries.flatten().take(MAX_ENTRIES) {
        let path = entry.path();
        let Some(thread) = path
            .file_name()
            .and_then(|name| name.to_str()?.strip_suffix(".lock"))
            .filter(|id| is_uuid(id))
        else {
            continue;
        };
        let Ok(mut lock) = File::open(&path) else {
            continue;
        };
        if !locked(&mut lock) {
            continue;
        }
        let Some(identity) = file_identity(&lock) else {
            continue;
        };
        let thread = thread.to_ascii_lowercase();
        let answer = match before.get(&thread).filter(|held| held.stands(identity)) {
            Some(held) => *held,
            None => Held {
                lock: identity,
                worker: holders(&lock).and_then(|pids| {
                    let parents = table.get_or_insert_with(parents);
                    pids.into_iter().find_map(|pid| {
                        codex_worker(pid, parents).map(|start| ProcessIdentity { pid, start })
                    })
                }),
                at: Instant::now(),
            },
        };
        now.insert(thread, answer);
    }
    now.iter()
        .filter_map(|(thread, held)| {
            let worker = held.worker?;
            let start = claude_runtime::filetime_micros(worker.start)?;
            Some((ProcessIdentity { start, ..worker }, thread.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_agent::model::SessionState;

    const SESSION: &str = "77d21975-c3ee-410a-b515-a4929b11cc2b";

    fn register(registry: &Path, pid: u32, start: u64, host: &str) {
        let record = serde_json::json!({
            "pid": pid, "sessionId": SESSION, "entrypoint": "claude-desktop",
            "pidDomain": format!("win32:{}", host.to_lowercase()),
            "procStart": start.to_string(), "kind": "interactive", "status": "busy",
            "statusUpdatedAt": 1_790_650_649_543_u64,
        });
        std::fs::write(registry.join(format!("{pid}.json")), record.to_string()).unwrap();
    }

    fn states(registry: &Path) -> Vec<ProcessState> {
        claude_runtime_sessions(registry)
            .into_iter()
            .map(|(registration, state)| {
                assert_eq!(registration.session, SESSION);
                assert_eq!(registration.activity, SessionState::Running);
                state
            })
            .collect()
    }

    /// This test's own process is the registered pid: its exact launch is
    /// found, but it is not Claude Code, so it proves nothing. Any other
    /// start time is a launch that is over.
    #[test]
    fn a_registration_counts_only_for_its_exact_launch_of_claude_code() {
        let dir = tempfile::tempdir().unwrap();
        let me = std::process::id();
        let host = host_names().remove(0);
        let (_, start) = running(me).unwrap().unwrap();
        register(dir.path(), me, start, &host);
        assert_eq!(states(dir.path()), []);
        register(dir.path(), me, start + 1, &host);
        assert_eq!(states(dir.path()), [ProcessState::Ended]);
        // Another machine's registration in a shared home folder.
        register(dir.path(), me, start + 1, "example-other-pc");
        assert_eq!(states(dir.path()), []);
    }

    /// A folder that is not there, other files, a folder with a
    /// registration's name and one too large to be a registration.
    #[test]
    fn reads_only_registrations() {
        let dir = tempfile::tempdir().unwrap();
        assert!(claude_runtime_sessions(&dir.path().join("missing")).is_empty());
        let host = host_names().remove(0);
        register(dir.path(), 7, 134_351_188_831_234_567, &host);
        let bytes = std::fs::read(dir.path().join("7.json")).unwrap();
        for name in ["7.key", "7.json.tmp", "seven.json", "8.json"] {
            std::fs::write(dir.path().join(name), &bytes).unwrap();
        }
        std::fs::create_dir(dir.path().join("9.json")).unwrap();
        assert_eq!(states(dir.path()).len(), 1);
        let mut large = bytes;
        large.resize(MAX_REGISTRATION as usize + 1, b' ');
        std::fs::write(dir.path().join("7.json"), &large).unwrap();
        assert!(claude_runtime_sessions(dir.path()).is_empty());
        large.pop();
        std::fs::write(dir.path().join("7.json"), large).unwrap();
        assert_eq!(states(dir.path()).len(), 1);
    }

    /// The app keeps a handle to a worker it started, and Windows keeps the
    /// process object for it. The worker has ended all the same.
    #[test]
    fn a_process_that_exited_does_not_run_while_a_handle_to_it_is_open() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "set /p _="])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let (process, start) = running(pid).unwrap().unwrap();
        assert!(named(&image(&process).unwrap(), "cmd.exe"));
        assert!(!claude_code(&process));
        drop(process);
        child.kill().unwrap();
        child.wait().unwrap();
        // `child` still holds its handle, so the pid still opens.
        assert_eq!(provider::observe_process_start(pid).unwrap(), Some(start));
        assert!(running(pid).unwrap().is_none());
    }

    /// An unsigned executable with the worker's name is refused, and the
    /// answer is kept for the file, not for its name.
    #[test]
    fn an_executable_needs_claude_codes_signature() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("claude.exe");
        std::fs::write(&fake, b"MZ not signed").unwrap();
        assert!(!signed_once(&fake, "Anthropic, PBC"));
        let known = |path: &Path| {
            CHECKED
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.path == path)
                .map(|c| c.length)
                .collect::<Vec<_>>()
        };
        assert_eq!(known(&fake), [13]);
        std::fs::write(&fake, b"MZ not signed either").unwrap();
        assert!(!signed_once(&fake, "Anthropic, PBC"));
        assert_eq!(known(&fake), [20]);
        assert!(!signed_once(&dir.path().join("gone.exe"), "Anthropic, PBC"));
    }

    const APP: &str =
        r"C:\Program Files\WindowsApps\OpenAI.Codex_1.0.0.0_x64__example\app\ChatGPT.exe";
    const CLI: &str =
        r"C:\Program Files\WindowsApps\OpenAI.Codex_1.0.0.0_x64__example\app\resources\codex.exe";
    const RELAY: &str = r"C:\Program Files\Muster\muster-codex-desktop.exe";

    /// The app's processes and every other way a `codex` runs on a PC.
    fn pc() -> HashMap<u32, (u32, u64, &'static str)> {
        HashMap::from([
            (100, (1, 10, APP)),
            (110, (100, 11, APP)),
            // `codex app-server`, from the app's service process, and the
            // one its main process starts.
            (120, (110, 12, CLI)),
            (130, (100, 12, CLI)),
            // Another program of the app's.
            (
                121,
                (
                    120,
                    13,
                    r"C:\Program Files\Example\codex-code-mode-host.exe",
                ),
            ),
            // Muster's own child, the CLI in a terminal, and a `codex` that
            // a worker or its shell started.
            (200, (1, 5, r"C:\Program Files\Muster\musterd.exe")),
            (201, (200, 20, CLI)),
            (300, (1, 5, r"C:\Windows\System32\cmd.exe")),
            (301, (300, 20, CLI)),
            (302, (120, 20, CLI)),
            // Started by a process that exited; the app has its pid now.
            (400, (100, 9, CLI)),
            (401, (999, 20, CLI)),
            // Another folder's `codex` under the app.
            (500, (110, 20, r"C:\Users\example\bin\codex.exe")),
            // Through the relay.
            (600, (110, 14, RELAY)),
            (601, (600, 15, CLI)),
            (602, (600, 15, RELAY)),
            (603, (602, 16, CLI)),
        ])
    }

    fn found(relay: Option<&str>) -> Vec<(u32, u32)> {
        let pc = pc();
        let look = |pid: u32| {
            pc.get(&pid).map(|&(parent, start, image)| Launch {
                parent,
                start,
                image: image.into(),
            })
        };
        let mut found: Vec<_> = pc
            .keys()
            .filter_map(|&pid| Some((pid, app_of(pid, relay.map(Path::new), look)?)))
            .collect();
        found.sort_unstable();
        found
    }

    #[test]
    fn a_codex_worker_is_one_the_app_started_from_its_own_folder() {
        assert_eq!(found(None), [(120, 110), (130, 100)]);
    }

    /// Only this daemon's own relay may stand between, and only once.
    #[test]
    fn the_relay_may_stand_between_the_app_and_its_worker() {
        assert_eq!(
            found(Some(&RELAY.to_uppercase())),
            [(120, 110), (130, 100), (601, 110)]
        );
        assert_eq!(
            found(Some(r"C:\Users\example\muster-codex-desktop.exe")),
            found(None)
        );
    }

    /// A lock counts while it is held, and only for the app's worker: this
    /// test's own lock is somebody else's.
    #[test]
    fn a_writer_lock_is_read_without_taking_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{SESSION}.lock"));
        let owner = File::create(&path).unwrap();
        assert!(!locked(&mut File::open(&path).unwrap()));
        owner.lock().unwrap();
        let mut seen = File::open(&path).unwrap();
        assert!(locked(&mut seen));
        assert_eq!(holders(&seen).unwrap(), [std::process::id()]);
        assert_eq!(file_identity(&seen), file_identity(&owner));
        assert!(codex_threads(dir.path()).is_empty());
        // Looking neither took the lock nor kept it from being released.
        drop(seen);
        owner.unlock().unwrap();
        assert!(!locked(&mut File::open(&path).unwrap()));
        owner.lock().unwrap();
        drop(owner);
        std::fs::remove_file(&path).unwrap();
        assert!(codex_threads(dir.path()).is_empty());
        assert!(codex_threads(&dir.path().join("missing")).is_empty());
    }

    /// Reads this PC's own registrations and locks twice and prints counts,
    /// states and times. No id, title or path is printed, and nothing is
    /// written, started or sent.
    #[tokio::test]
    #[ignore = "reads the desktop apps' own sessions on a device"]
    async fn lists_the_states_of_this_pcs_sessions() {
        use muster_agent::{AgentConfig, AgentService};
        let service = AgentService::start(AgentConfig::default());
        service.rescan().await;
        let states = |when: &str| {
            let mut counts = std::collections::BTreeMap::<_, usize>::new();
            for row in service.list(None, usize::MAX) {
                if matches!(row.provider.as_str(), "claude" | "codex") && row.mode == "code" {
                    assert!(!row.process_endable, "End process was offered");
                    *counts
                        .entry((row.provider, row.process_state, row.state))
                        .or_default() += 1;
                }
            }
            eprintln!("{when}:");
            for ((provider, process, state), count) in counts {
                eprintln!("  {provider}: process {process}, session {state}: {count}");
            }
        };
        states("Without this evidence");
        for pass in ["first", "second"] {
            let started = Instant::now();
            let claude = claude_runtime_sessions(&service.claude_registry().unwrap());
            let claude_took = started.elapsed();
            let started = Instant::now();
            let codex = codex_threads(&service.codex_writer_locks().unwrap());
            let codex_took = started.elapsed();
            let started = Instant::now();
            let threads: Vec<_> = codex.iter().map(|(_, thread)| thread.clone()).collect();
            let files = service.codex_rollouts(codex);
            eprintln!(
                "{pass} pass: {} Claude Code registrations in {} ms; {} Codex threads in {} ms, {} rollouts in {} ms",
                claude.len(),
                claude_took.as_millis(),
                threads.len(),
                codex_took.as_millis(),
                files.len(),
                started.elapsed().as_millis()
            );
            for (registration, state) in &claude {
                eprintln!(
                    "  registered {}, process {}, interactive {}",
                    registration.activity.as_str(),
                    state.as_str(),
                    registration.interactive
                );
            }
            service.observe_runtime(files, claude);
            for thread in threads {
                match service.session(&thread) {
                    Some(row) => eprintln!(
                        "  loaded Codex thread ({}): process {}, session {}",
                        row.relationship, row.process_state, row.state
                    ),
                    None => eprintln!("  loaded Codex thread that is not listed"),
                }
            }
        }
        states("With it");
    }
}
