using System.Globalization;
using System.Speech.AudioFormat;
using System.Speech.Recognition;
using System.Speech.Synthesis;
using System.Text;
using System.Text.Json;
using Windows.Globalization;
using Windows.Graphics.Imaging;
using Windows.Media.Ocr;
using Windows.Storage;

Console.OutputEncoding = Encoding.UTF8;
try
{
    switch (args)
    {
        case ["--list"]:
            ListModels();
            break;
        case ["devices"]:
            await DeviceIo.List();
            break;
        case ["record", ("microphone" or "loopback") and var source, var endpoint, var duration, var wave]:
            await DeviceIo.Record(source, endpoint, duration, wave);
            break;
        case ["stream", ("microphone" or "loopback") and var source, var endpoint, var duration]:
            await DeviceIo.Record(source, endpoint, duration, output: null);
            break;
        case ["play", var endpoint, var wave]:
            using (var inputWave = File.OpenRead(wave))
                await DeviceIo.Play(endpoint, inputWave);
            break;
        case ["speak", var endpoint, var model, var language, var textFile]:
            using (var spokenWave = new MemoryStream())
            {
                using var source = File.OpenRead(textFile);
                var buffer = new byte[32 * 1024 + 1];
                var count = source.ReadAtLeast(buffer, buffer.Length, false);
                if (count == buffer.Length)
                    throw new InvalidDataException("TTS requires text within 32 KiB.");
                var text = new UTF8Encoding(false, true).GetString(buffer.AsSpan(0, count)).TrimStart('\uFEFF');
                SynthesizeWave(model, language, text, spokenWave);
                spokenWave.Position = 0;
                await DeviceIo.Play(endpoint, spokenWave);
            }
            break;
        case ["photo", var camera, var image]:
            await DeviceIo.Camera(camera, image);
            break;
        case ["video", var camera, var duration, var video]:
            await DeviceIo.Camera(camera, video, DeviceIo.Seconds(duration, 30));
            break;
        case ["ocr", var language, var image]:
            Console.WriteLine(await ReadImage(language, image));
            break;
        case ["cpt.voice-tts/1", var model, var language, var output]:
            Synthesize(model, language, output);
            break;
        case ["cpt.voice-transcribe/1", var model, var language, "microphone" or "playback", var input]:
            await Transcribe(model, language, input);
            break;
        default:
            Console.Error.WriteLine("Usage: cpt-windows-media --list | ocr <language|system> <image> | cpt.voice-tts/1 <model> <language> <output.wav> | cpt.voice-transcribe/1 <model> <language> <track> <input.wav>");
            Console.Error.WriteLine("Devices: devices | record <microphone|loopback> <id|default> <seconds> <new.wav> | stream <microphone|loopback> <id|default> <seconds> | play <id|default> <input.wav> | speak <id|default> <model> <language> <input.txt> | photo <id|default> <new.jpg> | video <id|default> <seconds> <new.mp4>");
            return 2;
    }
    return 0;
}
catch (InvalidDataException error)
{
    Console.Error.WriteLine($"Windows media: {error.Message}");
    return 1;
}
catch (UnauthorizedAccessException)
{
    Console.Error.WriteLine("Windows media: access denied. Check the selected file and Windows privacy settings for the microphone or camera.");
    return 1;
}
catch (Exception error) when (error is TimeoutException or OperationCanceledException)
{
    Console.Error.WriteLine("Windows media: the device or output timed out. Check the device connection and retry.");
    return 1;
}
catch (Exception error)
{
    // Media paths and user content can be present in OS exception messages.
    Console.Error.WriteLine($"Windows media failed ({error.GetType().Name}, 0x{error.HResult:X8}).");
    return 1;
}

static void ListModels()
{
    using var synthesizer = new SpeechSynthesizer();
    var voices = synthesizer.GetInstalledVoices().Where(voice => voice.Enabled)
        .Select(voice => new { id = voice.VoiceInfo.Id, name = voice.VoiceInfo.Name, language = voice.VoiceInfo.Culture.Name });
    var recognizers = SpeechRecognitionEngine.InstalledRecognizers()
        .Select(recognizer => new { id = recognizer.Id, language = recognizer.Culture.Name });
    var ocr = OcrEngine.AvailableRecognizerLanguages.Select(language => language.LanguageTag);
    Console.WriteLine(JsonSerializer.Serialize(new { ocr, tts = voices, stt = recognizers }));
}

static async Task<string> ReadImage(string language, string input)
{
    var engine = language == "system"
        ? OcrEngine.TryCreateFromUserProfileLanguages()
        : OcrEngine.TryCreateFromLanguage(new Language(language));
    if (engine is null)
        throw new InvalidDataException("Install the Windows OCR language feature or choose an installed language with --list.");

    var file = await StorageFile.GetFileFromPathAsync(Path.GetFullPath(input));
    using var stream = await file.OpenAsync(FileAccessMode.Read);
    var decoder = await BitmapDecoder.CreateAsync(stream);
    if (decoder.PixelWidth > OcrEngine.MaxImageDimension || decoder.PixelHeight > OcrEngine.MaxImageDimension)
        throw new InvalidDataException($"Resize the image to at most {OcrEngine.MaxImageDimension} pixels on each side.");
    using var bitmap = await decoder.GetSoftwareBitmapAsync(BitmapPixelFormat.Bgra8, BitmapAlphaMode.Premultiplied);
    var result = await engine.RecognizeAsync(bitmap);
    return string.Join(Environment.NewLine, result.Lines.Select(line => line.Text));
}

static bool Matches(CultureInfo installed, CultureInfo requested) =>
    string.Equals(installed.Name, requested.Name, StringComparison.OrdinalIgnoreCase)
    || (requested.IsNeutralCulture && installed.TwoLetterISOLanguageName == requested.TwoLetterISOLanguageName);

static void Synthesize(string model, string language, string output)
{
    using var request = Console.OpenStandardInput();
    using var data = new MemoryStream();
    var buffer = new byte[4096];
    int count;
    while ((count = request.Read(buffer)) > 0)
    {
        if (data.Length + count > 128 * 1024)
            throw new InvalidDataException("TTS request exceeds 128 KiB.");
        data.Write(buffer, 0, count);
    }
    data.Position = 0;
    using var json = JsonDocument.Parse(data);
    using var wave = new MemoryStream();
    SynthesizeWave(model, language, json.RootElement.GetProperty("text").GetString(), wave);
    using var destination = new FileStream(output, FileMode.CreateNew, FileAccess.Write);
    wave.Position = 0;
    wave.CopyTo(destination);
}

static void SynthesizeWave(string model, string language, string? text, Stream destination)
{
    if (string.IsNullOrWhiteSpace(text) || Encoding.UTF8.GetByteCount(text) > 32 * 1024)
        throw new InvalidDataException("TTS requires nonempty text within 32 KiB.");

    using var synthesizer = new SpeechSynthesizer();
    var culture = CultureInfo.GetCultureInfo(language);
    var voice = synthesizer.GetInstalledVoices().Where(voice => voice.Enabled)
        .Select(voice => voice.VoiceInfo)
        .FirstOrDefault(voice => Matches(voice.Culture, culture) && (model == "system" || model == voice.Id || model == voice.Name));
    if (voice is null)
        throw new InvalidDataException("Choose an installed desktop speech voice for this language with --list.");
    synthesizer.SelectVoice(voice.Name);

    const int sampleRate = 16000;
    const short bytesPerSample = 2;
    using var pcm = new MemoryStream();
    synthesizer.SetOutputToAudioStream(pcm, new SpeechAudioFormatInfo(sampleRate, AudioBitsPerSample.Sixteen, AudioChannel.Mono));
    synthesizer.Speak(text);
    synthesizer.SetOutputToNull();
    if (pcm.Length == 0 || pcm.Length > 30 * sampleRate * bytesPerSample || pcm.Length % bytesPerSample != 0)
        throw new InvalidDataException("Synthesized speech must be nonempty and at most 30 seconds.");
    using var wav = new BinaryWriter(destination, Encoding.UTF8, leaveOpen: true);
    wav.Write("RIFF"u8);
    wav.Write(36 + (int)pcm.Length);
    wav.Write("WAVEfmt "u8);
    wav.Write(16);
    wav.Write((short)1); // PCM
    wav.Write((short)1); // mono
    wav.Write(sampleRate);
    wav.Write(sampleRate * bytesPerSample);
    wav.Write(bytesPerSample);
    wav.Write((short)(8 * bytesPerSample));
    wav.Write("data"u8);
    wav.Write((int)pcm.Length);
    pcm.Position = 0;
    pcm.CopyTo(destination);
}

static async Task Transcribe(string model, string language, string input)
{
    var culture = CultureInfo.GetCultureInfo(language);
    var selected = SpeechRecognitionEngine.InstalledRecognizers()
        .FirstOrDefault(recognizer => Matches(recognizer.Culture, culture) && (model == "system" || model == recognizer.Id));
    if (selected is null)
        throw new InvalidDataException("Choose an installed desktop speech recognizer for this language with --list.");
    using var recognizer = new SpeechRecognitionEngine(selected);
    recognizer.LoadGrammar(new DictationGrammar());
    recognizer.SetInputToWaveFile(input);
    var segments = new List<Segment>();
    var completion = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
    recognizer.SpeechRecognized += (_, speech) =>
    {
        var audio = speech.Result.Audio;
        var text = speech.Result.Text.Trim();
        if (audio is null || text.Length == 0)
            return;
        var start = Math.Max((long)audio.AudioPosition.TotalMilliseconds, segments.Count == 0 ? 0 : segments[^1].end_ms);
        var end = (long)(audio.AudioPosition + audio.Duration).TotalMilliseconds;
        if (start < end)
            segments.Add(new Segment(start, end, text));
    };
    recognizer.RecognizeCompleted += (_, result) =>
    {
        if (result.Error is { } error)
            completion.TrySetException(error);
        else if (result.Cancelled)
            completion.TrySetCanceled();
        else
            completion.TrySetResult();
    };
    recognizer.RecognizeAsync(RecognizeMode.Multiple);
    await completion.Task;
    Console.WriteLine(JsonSerializer.Serialize(new { schema = "cpt.voice-transcript/1", segments }));
}

record Segment(long start_ms, long end_ms, string text);
