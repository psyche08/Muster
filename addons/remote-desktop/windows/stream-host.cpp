// SPDX-License-Identifier: Apache-2.0
// Session-zero supervisor. Task Scheduler owns the ordinary interactive logon.
// No network endpoint, capture, configuration input, or user token is held here.
// As LocalSystem it also starts the secure-surface helper for the stream
// worker's pipe (ADR 0397). The helper verifies the worker and applies the gate.
#include <windows.h>
#include <taskschd.h>
#include <wrl/client.h>
#include <sddl.h>
#include <cwchar>
#include <string>

using Microsoft::WRL::ComPtr;

namespace {
// mingw-w64 taskschd.h omits the TASK_RUN_FLAGS enum.
constexpr LONG use_session_id = 0x4; // TASK_RUN_USE_SESSION_ID in the Windows SDK
constexpr LONG use_user_sid = 0x8; // TASK_RUN_USER_SID
constexpr wchar_t service_name[] = L"MusterStream";
constexpr wchar_t task_name[] = L"Muster Stream Worker";
HANDLE events[2]{};
SERVICE_STATUS_HANDLE status_handle;
SRWLOCK status_lock = SRWLOCK_INIT;
DWORD current_state = SERVICE_START_PENDING;
BSTR enrolled_sid;

void status(DWORD state, DWORD error = NO_ERROR) {
    AcquireSRWLockExclusive(&status_lock);
    // A stop delivered between registration and initialization wins.
    if (current_state != SERVICE_STOP_PENDING || state == SERVICE_STOPPED) {
        current_state = state;
        SERVICE_STATUS s{};
        s.dwServiceType = SERVICE_WIN32_OWN_PROCESS;
        s.dwCurrentState = state;
        s.dwWin32ExitCode = error;
        if (state == SERVICE_RUNNING)
            s.dwControlsAccepted = SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE;
        SetServiceStatus(status_handle, &s);
    }
    ReleaseSRWLockExclusive(&status_lock);
}

DWORD WINAPI control(DWORD code, DWORD, void*, void*) {
    switch (code) {
    case SERVICE_CONTROL_STOP:
    case SERVICE_CONTROL_SHUTDOWN:
        status(SERVICE_STOP_PENDING);
        SetEvent(events[0]);
        return NO_ERROR;
    case SERVICE_CONTROL_SESSIONCHANGE:
        SetEvent(events[1]);
        return NO_ERROR;
    case SERVICE_CONTROL_INTERROGATE:
        return NO_ERROR;
    default:
        return ERROR_CALL_NOT_IMPLEMENTED;
    }
}

HRESULT worker_task(ComPtr<IRegisteredTask>& task) {
    ComPtr<ITaskService> service;
    HRESULT hr = CoCreateInstance(CLSID_TaskScheduler, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&service));
    VARIANT empty{};
    if (FAILED(hr) || FAILED(hr = service->Connect(empty, empty, empty, empty))) return hr;
    ComPtr<ITaskFolder> root;
    BSTR root_path = SysAllocString(L"\\");
    if (!root_path) return E_OUTOFMEMORY;
    hr = service->GetFolder(root_path, &root);
    SysFreeString(root_path);
    if (FAILED(hr)) return hr;
    BSTR name = SysAllocString(task_name);
    if (!name) return E_OUTOFMEMORY;
    hr = root->GetTask(name, &task);
    SysFreeString(name);
    return hr;
}

void supervise() {
    ComPtr<IRunningTask> worker;
    DWORD selected = 0xffffffff;
    for (;;) {
        auto id = WTSGetActiveConsoleSessionId();
        if (worker) {
            TASK_STATE state{};
            if (id != selected) {
                worker->Stop();
                worker.Reset();
            } else if (FAILED(worker->Refresh()) || FAILED(worker->get_State(&state)) ||
                       (state != TASK_STATE_RUNNING && state != TASK_STATE_QUEUED)) {
                worker.Reset();
            }
        }
        if (!worker && id != 0 && id != 0xffffffff) {
            ComPtr<IRegisteredTask> task;
            if (SUCCEEDED(worker_task(task)) && WTSGetActiveConsoleSessionId() == id) {
                VARIANT empty{};
                // The fixed task has an interactive-token, least-privilege principal.
                if (SUCCEEDED(task->RunEx(empty, use_session_id | use_user_sid, id, enrolled_sid, &worker)))
                    selected = id;
            }
        }
        auto result = WaitForMultipleObjects(2, events, FALSE, 30000);
        if (result != WAIT_OBJECT_0 + 1 && result != WAIT_TIMEOUT) break;
    }
    if (worker) worker->Stop();
}

constexpr wchar_t secure_pipe[] = L"\\\\.\\pipe\\MusterSecureSurface-v1";

struct Handle {
    HANDLE h = nullptr;
    Handle() = default;
    explicit Handle(HANDLE value) : h(value == INVALID_HANDLE_VALUE ? nullptr : value) {}
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    ~Handle() { if (h) CloseHandle(h); }
    explicit operator bool() const { return h != nullptr; }
};

// A restricted copy of this LocalSystem token, retargeted to the console
// session. Every privilege except SeChangeNotifyPrivilege is removed.
HANDLE helper_token(DWORD session) {
    HANDLE raw = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &raw)) return nullptr;
    Handle own(raw);
    HANDLE restricted_raw = nullptr;
    if (!CreateRestrictedToken(own.h, DISABLE_MAX_PRIVILEGE, 0, nullptr, 0, nullptr, 0, nullptr, &restricted_raw)) return nullptr;
    Handle restricted(restricted_raw);
    HANDLE token = nullptr;
    if (!DuplicateTokenEx(restricted.h, TOKEN_ALL_ACCESS, nullptr, SecurityImpersonation, TokenPrimary, &token)) return nullptr;
    if (!SetTokenInformation(token, TokenSessionId, &session, sizeof(session))) {
        CloseHandle(token);
        return nullptr;
    }
    return token;
}

// Start the helper in the console session with the connected pipe as its only
// inherited handle, inside a kill-on-close job, and wait for it to finish.
void serve_helper(HANDLE pipe, DWORD session) {
    wchar_t module[MAX_PATH];
    DWORD n = GetModuleFileNameW(nullptr, module, MAX_PATH);
    if (!n || n >= MAX_PATH) return;
    std::wstring exe(module, n);
    auto slash = exe.find_last_of(L'\\');
    if (slash == std::wstring::npos) return;
    exe = exe.substr(0, slash + 1) + L"muster-secure-surface.exe";
    std::wstring directory = exe.substr(0, slash);

    Handle token(helper_token(session));
    HANDLE inheritable_raw = nullptr;
    if (!token || !DuplicateHandle(GetCurrentProcess(), pipe, GetCurrentProcess(), &inheritable_raw, 0, TRUE, DUPLICATE_SAME_ACCESS)) return;
    Handle inheritable(inheritable_raw);
    Handle job(CreateJobObjectW(nullptr, nullptr));
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
    if (!job || !SetInformationJobObject(job.h, JobObjectExtendedLimitInformation, &limits, sizeof(limits))) return;

    SIZE_T size = 0;
    InitializeProcThreadAttributeList(nullptr, 1, 0, &size);
    std::string storage(size, '\0');
    auto attributes = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
    if (!InitializeProcThreadAttributeList(attributes, 1, 0, &size)) return;
    HANDLE inherit_list[] = {inheritable.h};
    bool ready = UpdateProcThreadAttribute(attributes, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherit_list, sizeof(inherit_list), nullptr, nullptr);
    std::wstring command = L"\"" + exe + L"\" --serve " +
        std::to_wstring(reinterpret_cast<UINT_PTR>(inheritable.h)) + L" " + enrolled_sid + L" " + std::to_wstring(session);
    STARTUPINFOEXW startup{};
    startup.StartupInfo.cb = sizeof(startup);
    startup.StartupInfo.lpDesktop = const_cast<LPWSTR>(L"winsta0\\default");
    startup.lpAttributeList = attributes;
    PROCESS_INFORMATION info{};
    ready = ready && CreateProcessAsUserW(token.h, exe.c_str(), command.data(), nullptr, nullptr, TRUE,
        EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
        nullptr, directory.c_str(), &startup.StartupInfo, &info);
    DeleteProcThreadAttributeList(attributes);
    if (!ready) return;
    Handle process(info.hProcess), thread(info.hThread);
    if (!AssignProcessToJobObject(job.h, process.h)) {
        TerminateProcess(process.h, 1);
        return;
    }
    ResumeThread(thread.h);
    // Closing the job on return terminates the helper if it is still running:
    // when it exits, when the service stops, or once the worker's end breaks.
    HANDLE waits[] = {process.h, events[0]};
    while (WaitForMultipleObjects(2, waits, FALSE, 500) == WAIT_TIMEOUT) {
        if (!PeekNamedPipe(pipe, nullptr, 0, nullptr, nullptr, nullptr)) break;
    }
}

// One stream worker at a time. The pipe admits only LocalSystem and the
// enrolled account; the helper checks the client's image, SID and session.
DWORD WINAPI secure_surface(void*) {
    std::wstring sddl = std::wstring(L"O:SYG:SYD:P(A;;GA;;;SY)(A;;GRGW;;;") + enrolled_sid + L")";
    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &descriptor, nullptr)) return 1;
    SECURITY_ATTRIBUTES attributes{sizeof(attributes), descriptor, FALSE};
    // The only instance, kept for the service's lifetime so that no other
    // process can take the name between clients.
    Handle pipe(CreateNamedPipeW(secure_pipe, PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1, 1, 1, 0, &attributes));
    LocalFree(descriptor);
    if (!pipe) return 1;
    while (WaitForSingleObject(events[0], 0) == WAIT_TIMEOUT) {
        if (!ConnectNamedPipe(pipe.h, nullptr) && GetLastError() != ERROR_PIPE_CONNECTED) {
            DisconnectNamedPipe(pipe.h);
            Sleep(100);
            continue;
        }
        ULONG client = 0;
        DWORD client_session = 0;
        DWORD console = WTSGetActiveConsoleSessionId();
        if (GetNamedPipeClientProcessId(pipe.h, &client) && ProcessIdToSessionId(client, &client_session) &&
            client_session != 0 && client_session == console)
            serve_helper(pipe.h, console);
        DisconnectNamedPipe(pipe.h);
    }
    return 0;
}

void WINAPI run(DWORD, LPWSTR*) {
    status_handle = RegisterServiceCtrlHandlerExW(service_name, control, nullptr);
    if (!status_handle) return;
    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    if (FAILED(hr)) { status(SERVICE_STOPPED, ERROR_DLL_INIT_FAILED); return; }
    status(SERVICE_RUNNING);
    if (HANDLE thread = CreateThread(nullptr, 0, secure_surface, nullptr, 0, nullptr)) CloseHandle(thread);
    supervise();
    CoUninitialize();
    status(SERVICE_STOPPED);
}
} // namespace

int wmain(int argc, wchar_t** argv) {
    if (argc != 3 || wcscmp(argv[1], L"--service") != 0) return ERROR_BAD_ARGUMENTS;
    PSID sid = nullptr;
    if (!ConvertStringSidToSidW(argv[2], &sid)) return ERROR_INVALID_SID;
    LocalFree(sid);
    enrolled_sid = SysAllocString(argv[2]);
    if (!enrolled_sid) return ERROR_OUTOFMEMORY;
    events[0] = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    events[1] = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    if (!events[0] || !events[1]) return ERROR_NOT_ENOUGH_MEMORY;
    SERVICE_TABLE_ENTRYW table[] = {{const_cast<LPWSTR>(service_name), run}, {nullptr, nullptr}};
    DWORD result = StartServiceCtrlDispatcherW(table) ? NO_ERROR : GetLastError();
    CloseHandle(events[1]);
    CloseHandle(events[0]);
    SysFreeString(enrolled_sid);
    return result;
}
