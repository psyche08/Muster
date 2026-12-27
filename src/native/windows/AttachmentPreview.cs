using Google.Protobuf;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using Windows.Graphics.Imaging;

namespace Muster.Windows;

internal static class AttachmentPreview
{
    // Full size up to 24 megapixels and 16384 pixels a side, otherwise reduced: the Mac's bounds.
    public static Task<Bitmap> DecodeFull(ByteString bytes) => Decode(bytes, (width, height) =>
        Math.Max(width, height) <= 16384 && (ulong)width * height <= 24_000_000 ? uint.MaxValue : 4096, null);

    public static Task<Bitmap> Decode(ByteString bytes, uint longestSide, Guid? codec = null) =>
        Decode(bytes, (_, _) => longestSide, codec);

    static async Task<Bitmap> Decode(ByteString bytes, Func<uint, uint, uint> longestSide, Guid? codec)
    {
        using var source = new MemoryStream(bytes.ToByteArray(), writable: false);
        using var stream = source.AsRandomAccessStream();
        var decoder = codec is {} id ? await BitmapDecoder.CreateAsync(id, stream) : await BitmapDecoder.CreateAsync(stream);
        double scale = Math.Min(1, (double)longestSide(decoder.PixelWidth, decoder.PixelHeight) / Math.Max(decoder.PixelWidth, decoder.PixelHeight));
        var transform = new BitmapTransform {
            ScaledWidth = Math.Max(1, (uint)(decoder.PixelWidth * scale)),
            ScaledHeight = Math.Max(1, (uint)(decoder.PixelHeight * scale))
        };
        using var decoded = await decoder.GetSoftwareBitmapAsync(BitmapPixelFormat.Bgra8,
            BitmapAlphaMode.Premultiplied, transform, ExifOrientationMode.RespectExifOrientation,
            ColorManagementMode.ColorManageToSRgb);
        var pixels = new byte[checked(decoded.PixelWidth * decoded.PixelHeight * 4)];
        decoded.CopyToBuffer(pixels.AsBuffer());
        var image = new Bitmap(decoded.PixelWidth, decoded.PixelHeight, PixelFormat.Format32bppPArgb);
        try
        {
            var bitmap = image.LockBits(new Rectangle(Point.Empty, image.Size), ImageLockMode.WriteOnly, image.PixelFormat);
            try { Marshal.Copy(pixels, 0, bitmap.Scan0, pixels.Length); }
            finally { image.UnlockBits(bitmap); }
            return image;
        }
        catch { image.Dispose(); throw; }
    }
}
