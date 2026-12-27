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
