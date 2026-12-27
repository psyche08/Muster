using Google.Protobuf;
using Muster.App;
using Muster.Windows;
using System.Text;

internal static class DesktopDiagnosticsTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static byte[] Record(int i) => Encoding.UTF8.GetBytes($"{{\"index\":{i}}}");

    public static void Run()
    {
        string root = Path.Combine(Path.GetTempPath(), "muster-diagnostics-" + Guid.NewGuid().ToString("N"));
        string current = Path.Combine(root, "performance.jsonl"), previous = Path.Combine(root, "performance.previous.jsonl");
        string? configured = Environment.GetEnvironmentVariable("MUSTER_DIR");
        try
        {
            var log = new DesktopDiagnostics(root, 128);
            Check(!Directory.Exists(root), "no log before the first record");
            Check(!log.Append([]) && !log.Append(new byte[4097]) && !log.Append("{}\n{}"u8), "only bounded single-line records");
            for (int i = 0; i < 60; i++) Check(log.Append(Record(i)), "a record was refused");
            log.Close().Wait();
            Check(new FileInfo(current).Length is > 0 and <= 128 && new FileInfo(previous).Length is > 0 and <= 128, "bounded files");
            var rows = File.ReadAllLines(previous).Concat(File.ReadAllLines(current)).ToArray();
            Check(rows[^1] == "{\"index\":59}" && rows.SequenceEqual(Enumerable.Range(60 - rows.Length, rows.Length)
                .Select(i => Encoding.UTF8.GetString(Record(i)))), "the newest records in order");

            File.AppendAllText(current, "{\"torn\":");
            int kept = File.ReadAllLines(current).Length - 1;
            log = new DesktopDiagnostics(root, 4096);
            log.Append(Record(60));
            log.Close().Wait();
            rows = File.ReadAllLines(current);
            Check(rows.Length == kept + 1 && rows[^1] == "{\"index\":60}" && !rows.Any(r => r.Contains("torn")), "a torn last line is dropped");

            // A file stands where the directory should be: records are lost, nothing else.
            log = new DesktopDiagnostics(Path.Combine(current, "blocked"));
            log.Append(Record(0));
            log.Append(Record(1));
            log.Close().Wait();

            string state = Path.Combine(root, "state");
            Environment.SetEnvironmentVariable("MUSTER_DIR", state);
            var effects = new List<ulong>();
            using var core = new Core(_ => { }, (id, _) => effects.Add(id), true, Path.Combine(root, "missing.sock"));
            core.Received(0, new() { SendDiagnostic = new() { Json = ByteString.CopyFrom(Record(7)) } });
            core.Received(3, new() { PlaySpeech = ByteString.CopyFrom([1]) });
            Check(effects.SequenceEqual([3ul]), "a diagnostic record is no effect to answer");
            string written = Path.Combine(state, "Diagnostics", "performance.jsonl");
            core.Dispose();
            string? text = null;
            for (int wait = 0; text == null && wait < 1000; wait++)
            {
                Thread.Sleep(5);
                try { text = File.ReadAllText(written); }
                catch (IOException) { } // not written or not closed yet
            }
            Check(text == "{\"index\":7}\n", "the record is kept as Rust wrote it");
        }
        finally
        {
            Environment.SetEnvironmentVariable("MUSTER_DIR", configured);
            if (Directory.Exists(root)) Directory.Delete(root, recursive: true);
        }
        Console.WriteLine("Passed the local diagnostic log's bounds, rotation, recovery and failures.");
    }
}
