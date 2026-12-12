using System.Text;
using System.Text.Json;
using Microsoft.Graphics.Imaging;
using Microsoft.Windows.AI;
using Microsoft.Windows.AI.Imaging;
using Windows.ApplicationModel;
using Windows.Graphics.Imaging;

Console.OutputEncoding = Encoding.UTF8;
try
{
    switch (args)
    {
        case ["--probe"]:
            var state = ReadyState();
            Console.WriteLine(JsonSerializer.Serialize(new { readyState = state.ToString() }));
            return 0;
        case ["--prepare"]:
            if (ReadyState() == AIFeatureReadyState.Ready)
                return 0;
            var preparation = await ImageGenerator.EnsureReadyAsync();
            if (preparation.Status != AIFeatureReadyResultState.Success)
                throw new InvalidDataException($"Windows could not prepare the image model ({preparation.Status}).");
            return 0;
        case [var promptFile, var output] when !promptFile.StartsWith("--", StringComparison.Ordinal):
            await Generate(promptFile, output, source: null);
            return 0;
        case ["--restyle", var source, var promptFile, var output]:
            await Generate(promptFile, output, source);
            return 0;
        default:
            Console.Error.WriteLine("Usage: cpt-windows-image --probe | --prepare | <prompt.txt> <new-output.png> | --restyle <input-image> <prompt.txt> <new-output.png>");
            return 2;
    }
}
catch (InvalidDataException error)
{
    Console.Error.WriteLine($"Windows image: {error.Message}");
    return 1;
}
catch (DecoderFallbackException)
{
    Console.Error.WriteLine("Windows image: save the prompt as UTF-8.");
    return 1;
}
catch (Exception error) when (error.HResult == unchecked((int)0x80073D54))
{
    Console.Error.WriteLine("Windows image: register the app package and launch it through its app execution alias.");
    return 1;
}
catch (Exception error)
{
    Console.Error.WriteLine($"Windows image failed ({error.GetType().Name}, 0x{error.HResult:X8}).");
    return 1;
}

static AIFeatureReadyState ReadyState()
{
    _ = Package.Current;
    return ImageGenerator.GetReadyState();
}

static async Task Generate(string promptFile, string output, string? source)
{
    var prompt = ReadPrompt(promptFile);
    var destination = Path.GetFullPath(output);
    if (File.Exists(destination) || Directory.Exists(destination))
        throw new InvalidDataException("The output already exists. Choose a new destination.");
    if (ReadyState() != AIFeatureReadyState.Ready)
        throw new InvalidDataException("The Windows image model is unavailable. Check --probe and use --prepare to install it.");

    using var generator = await ImageGenerator.CreateAsync();
    var options = new ImageGenerationOptions { MaxInferenceSteps = 6, Creativity = 0.8f };
    ImageGeneratorResult result;
    if (source is null)
    {
        result = generator.GenerateImageFromTextPrompt(prompt, options);
    }
    else
    {
        using var file = File.OpenRead(source);
        using var stream = file.AsRandomAccessStream();
        var decoder = await BitmapDecoder.CreateAsync(stream);
        if (decoder.PixelWidth > 4096 || decoder.PixelHeight > 4096)
            throw new InvalidDataException("Resize the source image to at most 4096 pixels on each side.");
        using var bitmap = await decoder.GetSoftwareBitmapAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied);
        using var image = ImageBuffer.CreateForSoftwareBitmap(bitmap);
        var restyle = new ImageFromImageGenerationOptions { Style = ImageFromImageGenerationStyle.Restyle, ColorPreservation = 0.7f };
        result = generator.GenerateImageFromImageBuffer(image, prompt, options, restyle);
    }
    if (result.Status != ImageGeneratorResultStatus.Success)
        throw new InvalidDataException($"Windows image generation failed ({result.Status}).");
    using var generated = result.Image.CopyToSoftwareBitmap();
    await SavePng(generated, destination);
}

static string ReadPrompt(string file)
{
    const int limit = 4096;
    using var stream = File.OpenRead(file);
    var bytes = new byte[limit + 1];
    var count = stream.ReadAtLeast(bytes, bytes.Length, false);
    if (count > limit)
        throw new InvalidDataException("The UTF-8 prompt exceeds 4096 bytes.");
    var prompt = new UTF8Encoding(false, true).GetString(bytes.AsSpan(0, count)).TrimStart('\uFEFF').Trim();
    return prompt.Length == 0 ? throw new InvalidDataException("The prompt file is empty.") : prompt;
}

static async Task SavePng(SoftwareBitmap bitmap, string destination)
{
    var temporary = Path.Combine(Path.GetDirectoryName(destination)!, $".cpt-image-{Guid.NewGuid():N}.tmp");
    bool created = false;
    try
    {
        using (var file = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None))
        {
            created = true;
            using var stream = file.AsRandomAccessStream();
            var encoder = await BitmapEncoder.CreateAsync(BitmapEncoder.PngEncoderId, stream);
            encoder.SetSoftwareBitmap(bitmap);
            await encoder.FlushAsync();
        }
        File.Move(temporary, destination);
        created = false;
    }
    finally
    {
        if (created)
            File.Delete(temporary);
    }
}
