using Windows.Media.Core;
using Windows.Media.Playback;

namespace Muster.Windows;

// Reads a reply aloud (ADR 0010): plays the MP3 or WAV bytes the host made, from memory and one clip at a time. Each
// request is answered once, on the UI thread, when its sound starts or cannot. Used on the UI thread only.
internal sealed class SpeechPlayer : IDisposable
{
    readonly WindowsFormsSynchronizationContext ui = new(); // posts to the thread that made this player
    readonly System.Windows.Forms.Timer limit = new() { Interval = 5_000 };
    MediaPlayer? player;
    MediaSource? source;
    Action<bool>? started;
    int ticket;
    bool disposed;

    public SpeechPlayer() => limit.Tick += (_, _) => End(false);

    /// Stops the clip that plays and starts this one; `answer` receives whether its sound started.
    public void Play(byte[] clip, Action<bool> answer)
    {
        // A clip replaced before it was heard did not fail.
        End(true);
        started = answer;
        if (disposed || clip.Length == 0)
        {
            End(false);
            return;
        }
        int mine = ticket;
        // Media events arrive on other threads, also after their player was replaced.
        void Report(Action heard) => ui.Post(_ => { if (mine == ticket) heard(); }, null);
        try
        {
            player = new MediaPlayer { AudioCategory = MediaPlayerAudioCategory.Speech };
            player.CommandManager.IsEnabled = false; // no media keys or volume flyout for a reply
            player.PlaybackSession.PlaybackStateChanged += (session, _) =>
            {
                if (session.PlaybackState == MediaPlaybackState.Playing) Report(() => Answer(true));
            };
            player.MediaFailed += (_, _) => Report(() => End(false));
            player.MediaEnded += (_, _) => Report(() => End(true));
            source = MediaSource.CreateFromStream(new MemoryStream(clip, writable: false).AsRandomAccessStream(), MediaType(clip));
            player.Source = source;
            player.Play();
            limit.Start();
        }
        catch (Exception) { End(false); } // Windows N has no media support without the Media Feature Pack.
    }

    // The bytes arrive without a type. A DeepSeek gateway answers with WAV, the others with MP3.
    internal static string MediaType(ReadOnlySpan<byte> clip) =>
        clip.Length >= 12 && clip[..4].SequenceEqual("RIFF"u8) && clip[8..12].SequenceEqual("WAVE"u8) ? "audio/wav" : "audio/mpeg";

    void Answer(bool ok)
    {
        limit.Stop();
        var answer = started;
        started = null;
        answer?.Invoke(ok);
    }

    void End(bool ok)
    {
        ticket++;
        var (old, clip) = (player, source);
        (player, source) = (null, null);
        old?.Dispose();
        clip?.Dispose();
        Answer(ok);
    }

    /// Answers a request still waiting for its sound, so nothing is left open when the window closes.
    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        End(false);
        limit.Dispose();
    }
}
