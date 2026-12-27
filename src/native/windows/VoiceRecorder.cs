using System.Buffers.Binary;
using System.Diagnostics;
using System.Runtime.InteropServices;
using Windows.Devices.Enumeration;

namespace Muster.Windows;

/// Why no clip was recorded, in words the composer shows. `Privacy` means Windows
/// refuses the microphone to desktop apps, which only its settings page can change.
internal sealed class VoiceException(string message, bool privacy = false) : Exception(message)
{
    public bool Privacy => privacy;
}

/// One open microphone, recording into the clip it was given.
internal interface IMicrophone : IDisposable
{
    /// It ended by itself: the clip has no room left, or the device went away.
    bool Ended { get; }
    /// Ends the recording and returns how many bytes it left in the clip.
    int Stop();
}

// The composer's microphone (ADR 0010), an OS-only effect: one clip of 16 kHz mono 16-bit PCM WAV, at most
// MaxSeconds long. It stays in this process's memory, is handed over once and never touches the disk. Shared
// Rust bounds, sends and transcribes the bytes. Used on the UI thread only.
internal sealed class VoiceRecorder : IDisposable
{
    public const int MaxSeconds = 120; // as muster_agent::voice::MAX_SECONDS
    public const string MediaType = "audio/wav";
    const int Rate = 16_000, Header = 44;
    // A WAV header and a tenth of a second: anything shorter is a mis-tap.
    public const int Shortest = Header + 3_200;
    readonly Func<ArraySegment<byte>, IMicrophone> open;
    readonly System.Windows.Forms.Timer timer = new() { Interval = 200 };
    readonly Stopwatch clock = new();
    IMicrophone? microphone;
    byte[] clip = [];
    Action<ReadOnlyMemory<byte>>? finished;
    // Raised by every start and cancel, so an opening whose composer went away never records.
    int ticket;

    public bool Recording => microphone != null;
    public bool Starting { get; private set; }
    public TimeSpan Elapsed => clock.Elapsed;
    /// The clock of a running recording moved on.
    public event Action? Ticked;

    public VoiceRecorder(Func<ArraySegment<byte>, IMicrophone>? open = null)
    {
        this.open = open ?? (room => new WaveMicrophone(room));
        timer.Tick += (_, _) =>
        {
            // The clock is the second bound, for a device that stops filling the clip.
            if (microphone is { Ended: true } || clock.Elapsed.TotalSeconds > MaxSeconds + 1) Stop();
            else Ticked?.Invoke();
        };
    }

    /// Records until Stop or the longest clip; `done` then receives the WAV file's bytes, valid during the call.
    /// Throws a VoiceException when recording could not start. A cancelled start records and reports nothing.
    public async Task Start(Action<ReadOnlyMemory<byte>> done)
    {
        if (Starting || Recording) return;
        int mine = Interlocked.Increment(ref ticket);
        Starting = true;
        var room = new byte[Header + MaxSeconds * Rate * 2];
        IMicrophone? opened;
        try
        {
            // A wireless headset can take seconds to open its microphone.
            opened = await Task.Run(() =>
            {
                var device = open(new ArraySegment<byte>(room, Header, room.Length - Header));
                if (mine == Volatile.Read(ref ticket)) return device;
                device.Dispose();
                return null;
            });
        }
        catch (Exception e)
        {
            if (mine != ticket) return;
            Starting = false;
            throw e as VoiceException ?? new VoiceException(L.T("voice_start_failed"));
        }
        if (mine != ticket)
        {
            opened?.Dispose();
            return;
        }
        Starting = false;
        (microphone, clip, finished) = (opened, room, done);
        clock.Restart();
        timer.Start();
    }

    /// Ends the clip and hands it over.
    public void Stop()
    {
        var (room, done) = (clip, finished);
        int recorded = Release();
        if (done == null) return;
        WriteHeader(room, recorded);
        done(room.AsMemory(0, Header + recorded));
    }

    /// Ends the clip, or a start still opening the device, and throws it away.
    public void Cancel()
    {
        Interlocked.Increment(ref ticket);
        Starting = false;
        Release();
    }

    int Release()
    {
        if (microphone is not {} device) return 0;
        int room = clip.Length - Header;
        (microphone, clip, finished) = (null, [], null);
        timer.Stop();
        clock.Reset();
        using (device) return Math.Clamp(device.Stop(), 0, room) & ~1;
    }

    static void WriteHeader(Span<byte> file, int data)
    {
        "RIFF"u8.CopyTo(file);
        BinaryPrimitives.WriteInt32LittleEndian(file[4..], Header - 8 + data);
        "WAVEfmt "u8.CopyTo(file[8..]);
        BinaryPrimitives.WriteInt32LittleEndian(file[16..], 16);
        BinaryPrimitives.WriteInt16LittleEndian(file[20..], 1); // PCM
        BinaryPrimitives.WriteInt16LittleEndian(file[22..], 1); // channels
        BinaryPrimitives.WriteInt32LittleEndian(file[24..], Rate);
        BinaryPrimitives.WriteInt32LittleEndian(file[28..], Rate * 2);
        BinaryPrimitives.WriteInt16LittleEndian(file[32..], 2); // bytes per sample
        BinaryPrimitives.WriteInt16LittleEndian(file[34..], 16); // bits per sample
        "data"u8.CopyTo(file[36..]);
        BinaryPrimitives.WriteInt32LittleEndian(file[40..], data);
    }

    public void Dispose()
    {
        Cancel();
        timer.Dispose();
    }

    // The default recording device through winmm, which needs no package. One buffer holds the longest clip, so
    // nothing is queued again while recording and no callback thread runs.
    sealed class WaveMicrophone : IMicrophone
    {
        [StructLayout(LayoutKind.Sequential, Pack = 1)]
        struct WaveFormat
        {
            public ushort Tag, Channels;
            public uint SamplesPerSecond, BytesPerSecond;
            public ushort BlockAlign, BitsPerSample, ExtraSize;
        }
        [StructLayout(LayoutKind.Sequential)]
        struct WaveHeader
        {
            public nint Data;
            public uint Length, Recorded;
            public nint User;
            public uint Flags, Loops;
            public nint Next, Reserved;
        }
        [DllImport("winmm.dll")]
        static extern uint waveInGetNumDevs();
        [DllImport("winmm.dll")]
        static extern uint waveInOpen(out nint device, uint id, ref WaveFormat format, nint callback, nint instance, uint flags);
        [DllImport("winmm.dll")]
        static extern uint waveInPrepareHeader(nint device, nint header, uint size);
        [DllImport("winmm.dll")]
        static extern uint waveInAddBuffer(nint device, nint header, uint size);
        [DllImport("winmm.dll")]
        static extern uint waveInStart(nint device);
        [DllImport("winmm.dll")]
        static extern uint waveInReset(nint device);
        [DllImport("winmm.dll")]
        static extern uint waveInUnprepareHeader(nint device, nint header, uint size);
        [DllImport("winmm.dll")]
        static extern uint waveInClose(nint device);
        const uint DefaultDevice = uint.MaxValue, BadDevice = 2, NoDriver = 6, Done = 1;
        static readonly uint HeaderSize = (uint)Marshal.SizeOf<WaveHeader>();

        nint device, header;
        GCHandle pin;

        public WaveMicrophone(ArraySegment<byte> room)
        {
            if (Denied()) throw new VoiceException(L.T("voice_microphone_denied"), privacy: true);
            if (waveInGetNumDevs() == 0) throw new VoiceException(L.T("voice_no_microphone"));
            var format = new WaveFormat { Tag = 1, Channels = 1, SamplesPerSecond = Rate, BytesPerSecond = Rate * 2,
                                          BlockAlign = 2, BitsPerSample = 16 };
            uint result = waveInOpen(out device, DefaultDevice, ref format, 0, 0, 0);
            if (result != 0)
            {
                device = 0;
                throw new VoiceException(result is BadDevice or NoDriver ? L.T("voice_no_microphone") : L.T("voice_start_failed"));
            }
            pin = GCHandle.Alloc(room.Array, GCHandleType.Pinned);
            header = Marshal.AllocHGlobal((int)HeaderSize);
            Marshal.StructureToPtr(new WaveHeader { Data = pin.AddrOfPinnedObject() + room.Offset, Length = (uint)room.Count },
                                   header, false);
            if (waveInPrepareHeader(device, header, HeaderSize) == 0 && waveInAddBuffer(device, header, HeaderSize) == 0
                && waveInStart(device) == 0) return;
            Dispose();
            throw new VoiceException(L.T("voice_start_failed"));
        }

        // winmm does not say why an open failed, and may record silence, when Windows withholds the microphone.
        static bool Denied()
        {
            try
            {
                return DeviceAccessInformation.CreateFromDeviceClass(DeviceClass.AudioCapture).CurrentStatus
                    is DeviceAccessStatus.DeniedByUser or DeviceAccessStatus.DeniedBySystem;
            }
            catch (Exception) { return false; } // Opening the device still decides.
        }

        WaveHeader Buffer => Marshal.PtrToStructure<WaveHeader>(header);
        public bool Ended => device != 0 && (Buffer.Flags & Done) != 0;

        public int Stop()
        {
            if (device == 0) return 0;
            waveInReset(device); // returns the buffer with what it holds so far
            return (int)Buffer.Recorded;
        }

        public void Dispose()
        {
            if (device == 0) return;
            waveInReset(device);
            // While winmm still owns the buffer it may write to it: then the memory stays allocated and pinned.
            if (waveInUnprepareHeader(device, header, HeaderSize) == 0)
            {
                Marshal.FreeHGlobal(header);
                pin.Free();
            }
            waveInClose(device);
            device = 0;
        }
    }
}
