using Muster.Windows;
using System.Diagnostics;
using Windows.Media.Devices;

internal static class SpeechPlayerTests
{
    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    // Two seconds of silent MP3: Layer III frames with an empty side info.
    static byte[] Silence()
    {
        var frame = new byte[417];
        (frame[0], frame[1], frame[2], frame[3]) = (0xFF, 0xFB, 0x90, 0xC4);
        return Enumerable.Repeat(frame, 80).SelectMany(b => b).ToArray();
    }

    // Two seconds of silent PCM. A host that streams the answer cannot know the sizes in its header.
    static byte[] SilentWave(bool sized)
    {
        const int bytes = 96_000;
        var clip = new MemoryStream();
        using var writer = new BinaryWriter(clip);
        writer.Write("RIFF"u8);
        writer.Write(sized ? 36 + bytes : -1);
        writer.Write("WAVEfmt "u8);
        foreach (int field in new[] { 16, 1 | 1 << 16, 24_000, 48_000, 2 | 16 << 16 }) writer.Write(field);
        writer.Write("data"u8);
        writer.Write(sized ? bytes : -1);
        writer.Write(new byte[bytes]);
        return clip.ToArray();
    }

    static void Until(Func<bool> done, string message)
    {
        var clock = Stopwatch.StartNew();
        while (!done())
        {
            Check(clock.Elapsed.TotalSeconds < 10, message);
            Application.DoEvents();
            Thread.Sleep(5);
        }
    }

    public static void Run()
    {
        Check(SpeechPlayer.MediaType(SilentWave(true)) == "audio/wav" && SpeechPlayer.MediaType(SilentWave(false)) == "audio/wav" &&
              SpeechPlayer.MediaType(Silence()) == "audio/mpeg" && SpeechPlayer.MediaType("RIFF"u8) == "audio/mpeg" &&
              SpeechPlayer.MediaType("RIFF----AVI LIST"u8) == "audio/mpeg", "the declared type follows the bytes");
        int thread = Environment.CurrentManagedThreadId;
        var answers = new List<bool>();
        void Answer(bool ok)
        {
            Check(Environment.CurrentManagedThreadId == thread, "playback answered on another thread");
            answers.Add(ok);
        }
        var player = new SpeechPlayer();
        player.Play([], Answer);
        Check(answers.SequenceEqual([false]), "nothing to play");
        player.Play([1, 2, 3, 4, 5, 6, 7, 8, 9], Answer);
        Until(() => answers.Count == 2, "bytes that are no MP3 were never answered");
        Check(!answers[1], "bytes that are no MP3 cannot play");
        bool output = MediaDevice.GetDefaultAudioRenderId(AudioDeviceRole.Default).Length > 0;
        if (output)
        {
            answers.Clear();
            player.Play(Silence(), Answer);
            Check(answers.Count == 0, "playback is answered when its sound starts");
            Until(() => answers.Count == 1, "playback never started");
            Check(answers[0], "playable speech");
            // The replaced clip was already answered; its end answers nothing again.
            player.Play(Silence(), Answer);
            player.Play(Silence(), Answer);
            Until(() => answers.Count == 3, "a new request was not answered");
            Check(answers.All(ok => ok), "a replaced request did not fail");
            var clock = Stopwatch.StartNew();
            Until(() => clock.ElapsedMilliseconds > 2_600, "");
            Check(answers.Count == 3, "each request is answered once");
            foreach (bool sized in new[] { true, false })
            {
                answers.Clear();
                player.Play(SilentWave(sized), Answer);
                Until(() => answers.Count == 1, "a WAV was never answered");
                Check(answers[0], "a WAV plays, also with unknown sizes in its header");
            }
        }
        answers.Clear();
        player.Play(Silence(), Answer);
        player.Dispose();
        player.Dispose();
        Check(answers.SequenceEqual([false]), "closing the window answers a waiting request");
        player.Play(Silence(), Answer);
        Check(answers.SequenceEqual([false, false]), "nothing plays after closing");
        Console.WriteLine($"Passed speech playback answers, replacement and closing{(output ? "" : " (no audio output)")}.");
    }
}
