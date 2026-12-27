using Google.Protobuf;
using Muster.App;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json;

[assembly:DefaultDllImportSearchPaths(DllImportSearchPath.ApplicationDirectory | DllImportSearchPath.System32)]

namespace Muster.Windows;

internal sealed class Core : IDisposable
{
    const string Library = "muster_ffi.dll";
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    internal delegate void ViewCallback(nint ctx, nint bytes, nuint length);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    internal delegate void EffectCallback(nint ctx, ulong id, nint bytes, nuint length);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    delegate nint PresenceCallback(nint ctx, nint bytes, nuint capacity);
    [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
    delegate int ServiceCallback(uint action);
    [StructLayout(LayoutKind.Sequential)]
    struct Platform
    {
        public nint Context;
        public ViewCallback View;
        public EffectCallback Effect;
        public nint Key, Sign;
        public PresenceCallback? Presence;
    }

    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern int muster_desktop_check([MarshalAs(UnmanagedType.LPUTF8Str)] string socket, byte managed,
                                           byte resumed, ServiceCallback? inspect, out nint error);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern int muster_desktop_prepare([MarshalAs(UnmanagedType.LPUTF8Str)] string socket, byte managed,
                                             ServiceCallback? start, out nint error);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern nint muster_core_new(byte[] config, nuint length, ref Platform platform, out nint error);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern void muster_log_init_file(uint level);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern void muster_set_locale([MarshalAs(UnmanagedType.LPUTF8Str)] string tag);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern void muster_string_free(nint value);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern void muster_core_intent(nint core, byte[] data, nuint length);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern void muster_core_effect_result(nint core, ulong id, byte[] data, nuint length);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern void muster_core_lifecycle(nint core, uint state);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern void muster_core_free(nint core);
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern void muster_desktop_update_startup();
    [DllImport(Library, CallingConvention = CallingConvention.Cdecl)]
    static extern byte muster_desktop_take_update_restart();
    /// Installer lifecycle hooks; Program runs them before any window or runtime.
    internal static void DesktopUpdateStartup() => muster_desktop_update_startup();
    Platform platform;
    nint handle;
    readonly bool attachOnly;
    readonly string? fixtureSocket;
    readonly Action<ulong, Effect> effect;
    readonly DesktopDiagnostics diagnostics = new(Path.Combine(StateDirectory, "Diagnostics"));
    // The language Rust text uses: the one this desktop's catalog resolved (ADR 0018).
    string locale = L.T("core_locale");
    bool localeSet;
    public string Socket => fixtureSocket ?? Path.Combine(attachOnly ? InstalledDirectory : StateDirectory, "musterd.sock");
    public Core(Action<ViewModel> view, Action<ulong, Effect> effect, bool attachOnly, string? fixtureSocket)
    {
        this.attachOnly = attachOnly || fixtureSocket != null;
        this.fixtureSocket = fixtureSocket;
        this.effect = effect;
        if (fixtureSocket == null) platform.Presence = Presence.CopyCandidate;
        platform.View = (_, p, n) => view(ViewModel.Parser.ParseFrom(Copy(p, n)));
        platform.Effect = (_, id, p, n) => Received(id, Effect.Parser.ParseFrom(Copy(p, n)));
    }
    /// Takes an effect on Rust's thread. A diagnostic record goes straight to the local log: it expects no
    /// answer (id 0) and must not wait for the window.
    internal void Received(ulong id, Effect request)
    {
        if (request.SendDiagnostic is {} record) diagnostics.Append(record.Json.Span);
        else effect(id, request);
    }
    static byte[] Copy(nint pointer, nuint length)
    {
        byte[] bytes = new byte[checked((int)length)];
        Marshal.Copy(pointer, bytes, 0, bytes.Length);
        return bytes;
    }
    static Exception Error(nint pointer)
    {
        try
        {
            return new InvalidOperationException(Marshal.PtrToStringUTF8(pointer) ?? L.T("core_start_failed"));
        }
        finally
        {
            if (pointer != 0)
                muster_string_free(pointer);
        }
    }
    static string InstalledDirectory => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Muster");
    static string StateDirectory => Environment.GetEnvironmentVariable("MUSTER_DIR") ?? InstalledDirectory;
    internal static string DaemonPath => Path.Combine(AppContext.BaseDirectory, "musterd.exe");
    /// This window started (or may start) the daemon from its own installation,
    /// so it may stop and restart it around an update.
    internal bool OwnsDaemon => !attachOnly;
    static int Inspect(uint action) => action == 3 && File.Exists(DaemonPath) ? 1 : -1;
    // The desktop startup checks run before any core exists and report Rust text.
    void SetStartupLocale()
    {
        if (localeSet) return;
        muster_set_locale(locale);
        localeSet = true;
    }
    public bool NeedsStart()
    {
        muster_log_init_file(3);
        SetStartupLocale();
        byte automatic = attachOnly ? (byte)0 : muster_desktop_take_update_restart();
        int phase = muster_desktop_check(Socket, (byte)(attachOnly ? 0 : 1), automatic, attachOnly ? null : Inspect, out var error);
        return phase switch
        {
            0 => false,
            33 when !attachOnly => false, // Start with automatic preparation (muster.h).
            1 when fixtureSocket != null => throw new InvalidOperationException(L.T("core_isolated_daemon_unavailable")),
            1 when attachOnly => throw new InvalidOperationException(L.T("core_start_installed_service")),
            1 => true,
            -1 => throw Error(error),
            _ => throw new InvalidOperationException(L.F("core_unexpected_phase", phase))
        };
    }
    public void Open()
    {
        string dir = StateDirectory;
        string socket = Socket;
        using var owned = new Process { StartInfo = new ProcessStartInfo(
                                            DaemonPath,
                                            "--log") { UseShellExecute = false, CreateNoWindow = true } };
        bool started = false;
        int Start(uint action)
        {
            try
            {
                // Inspect describes the installed daemon without launching it.
                if (action == 3)
                    return Inspect(action);
                if (action != 0 && action != 1)
                    return 2;
                if (started)
                {
                    if (!owned.HasExited)
                        return 0;
                    if (action != 1)
                        return 2;
                }
                started = owned.Start();
                return started ? 0 : 2;
            }
            catch
            {
                return 2;
            }
        }
        SetStartupLocale();
        if (muster_desktop_prepare(socket, (byte)(attachOnly ? 0 : 1), attachOnly ? null : Start, out var error) != 0)
            throw Error(error);
        byte[] config = JsonSerializer.SerializeToUtf8Bytes(new { dir, socket, mode = "socket", locale });
        handle = muster_core_new(config, (nuint)config.Length, ref platform, out error);
        if (handle == 0)
            throw Error(error);
    }
    public void Send(Intent intent)
    {
        if (handle != 0)
        {
            var b = intent.ToByteArray();
            muster_core_intent(handle, b, (nuint)b.Length);
        }
    }
    /// <summary>Switches Rust text to <paramref name="tag"/> (a <c>core_locale</c> value) while the core runs.</summary>
    public void SetLocale(string tag)
    {
        locale = tag;
        if (localeSet) muster_set_locale(tag);
        Send(new Intent { SetLocale = tag });
    }
    public void Answer(ulong id, EffectResult result)
    {
        if (id != 0 && handle != 0)
        {
            var b = result.ToByteArray();
            muster_core_effect_result(handle, id, b, (nuint)b.Length);
        }
    }
    public void Lifecycle(uint state)
    {
        if (handle != 0)
            muster_core_lifecycle(handle, state);
    }
    public void Dispose()
    {
        if (handle != 0)
        {
            Lifecycle(3);
            muster_core_free(handle);
            handle = 0;
        }
        GC.KeepAlive(platform);
        _ = diagnostics.Close();
    }
}
