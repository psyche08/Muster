using System.Threading.Channels;

namespace Muster.Windows;

// Keeps Rust's content-free diagnostic records (SendDiagnostic) in a bounded local log, one JSON object per line:
// the current file and the one before it. Nothing here reads a record or takes it for product state, and a log
// that cannot be written never holds up the app.
internal sealed class DesktopDiagnostics
{
    const int LongestRecord = 4096, MostPending = 256;
    readonly string directory;
    readonly int fileLimit;
    readonly Channel<byte[]> pending = Channel.CreateBounded<byte[]>(new BoundedChannelOptions(MostPending) { SingleReader = true });
    readonly Lazy<Task> writer;
    FileStream? file;

    string Current => Path.Combine(directory, "performance.jsonl");
    string Previous => Path.Combine(directory, "performance.previous.jsonl");

    public DesktopDiagnostics(string directory, int fileLimit = 2 * 1024 * 1024)
    {
        (this.directory, this.fileLimit) = (directory, fileLimit);
        writer = new(() => Task.Run(WritePending));
    }

    /// Queues one record from any thread; false when it is not a bounded single line or too many wait already.
    public bool Append(ReadOnlySpan<byte> json)
    {
        if (json.Length is 0 or > LongestRecord || json.IndexOfAny((byte)'\n', (byte)'\r') >= 0) return false;
        bool queued = pending.Writer.TryWrite(json.ToArray());
        _ = writer.Value;
        return queued;
    }

    async Task WritePending()
    {
        await foreach (var record in pending.Reader.ReadAllAsync())
        {
            try { Write(record); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or NotSupportedException or System.Security.SecurityException)
            {
                // The next record tries again from a new handle.
                file?.Dispose();
                file = null;
            }
        }
        file?.Dispose();
        file = null;
    }

    void Write(byte[] record)
    {
        file ??= Open();
        if (file.Length + record.Length + 1 > fileLimit)
        {
            file.Dispose();
            file = null;
            File.Move(Current, Previous, overwrite: true);
            file = Open();
        }
        file.Write([.. record, (byte)'\n']);
        file.Flush();
    }

    FileStream Open()
    {
        Directory.CreateDirectory(directory);
        var opened = new FileStream(Current, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.Read | FileShare.Delete);
        try
        {
            // A process that died while writing leaves a torn last line; drop it, not the lines before.
            var tail = new byte[(int)Math.Min(opened.Length, LongestRecord + 1)];
            long start = opened.Length - tail.Length;
            opened.Position = start;
            opened.ReadExactly(tail);
            opened.SetLength(start + Array.LastIndexOf(tail, (byte)'\n') + 1);
            opened.Position = opened.Length;
            return opened;
        }
        catch
        {
            opened.Dispose();
            throw;
        }
    }

    /// Takes no more records; the task ends once the queued ones are written and the file is closed.
    public Task Close()
    {
        pending.Writer.TryComplete();
        return writer.IsValueCreated ? writer.Value : Task.CompletedTask;
    }
}
