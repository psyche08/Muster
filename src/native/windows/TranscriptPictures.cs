using Google.Protobuf;
using Muster.V1;

namespace Muster.Windows;

// A thumbnail in the transcript, and what Rust needs to fetch its original.
internal sealed record TranscriptPicture(int Line, ByteString Bytes, TranscriptImage? Source = null);

internal sealed partial class TranscriptSteps
{
    // An older host sends no hash. Rust then shows the thumbnail, so none is made up here.
    static IEnumerable<TranscriptPicture> Pictures(AgentMessage message, int line) =>
        message.PreviewJpegs.Select((bytes, index) => new TranscriptPicture(line, bytes, new() { MessageId = message.Id,
            Index = (uint)index, Sha256 = index < message.ImageSha256.Count ? message.ImageSha256[index] : ByteString.Empty }));

    IEnumerable<(AgentMessage Message, TranscriptPicture Picture)> VisiblePictures() =>
        VisibleBlocks().Where(e => e.Block.Message != null && (e.Expanded || !TranscriptKinds.Folds(e.Block.Kind)))
            .SelectMany(e => Pictures(e.Block.Message, 0).Select(picture => (e.Block.Message, picture)));

    /// <summary>The conversation's pictures, newest first, for readers who do not click them. A single one opens at once.</summary>
    public ContextMenuStrip? ImageMenu(Action<TranscriptPicture> open)
    {
        var pictures = VisiblePictures().Reverse().ToArray();
        if (pictures.Length == 1) open(pictures[0].Picture);
        if (pictures.Length < 2) return null;
        var menu = new ContextMenuStrip { Name = "TranscriptImageMenu", AccessibleName = L.T("chat_open_image") };
        var openedIn = scope;
        for (int index = 0; index < pictures.Length; index++)
        {
            var (message, picture) = pictures[index];
            menu.Items.Add($"{index + 1}. {(message.Text.Length > 0 ? Label(message.Text) : L.T("chat_image_preview"))}", null, (_, _) =>
            {
                if (scope == openedIn && VisiblePictures().Any(p => p.Picture == picture)) open(picture);
            });
        }
        return menu;
    }
}
