using System.Diagnostics;
using System.Globalization;
using System.Text.Json;
using NAudio.CoreAudioApi;
using NAudio.Wave;
using Windows.Devices.Enumeration;
using Windows.Media.Capture;
using Windows.Media.MediaProperties;
using Windows.Storage.Streams;

internal static class DeviceIo
{
    private const int FrameMilliseconds = 20;
    private static readonly WaveFormat CaptureFormat = new(16000, 16, 1);

    public static async Task List()
    {
        using var endpoints = new MMDeviceEnumerator();
        var microphones = Endpoints(endpoints, DataFlow.Capture);
        var speakers = Endpoints(endpoints, DataFlow.Render);
        var cameras = (await DeviceInformation.FindAllAsync(DeviceClass.VideoCapture))
            .Select(camera => new { id = camera.Id, name = camera.Name });
        Console.WriteLine(JsonSerializer.Serialize(new { microphones, speakers, cameras }));
    }

    private static object Endpoints(MMDeviceEnumerator endpoints, DataFlow flow)
    {
        var devices = new List<object>();
        foreach (var device in endpoints.EnumerateAudioEndPoints(flow, DeviceState.Active))
        {
            using (device)
                devices.Add(new { id = device.ID, name = device.FriendlyName });
        }
        return devices;
    }

    private static MMDevice Open(MMDeviceEnumerator endpoints, string id, DataFlow flow)
    {
        var device = id == "default" ? endpoints.GetDefaultAudioEndpoint(flow, Role.Multimedia) : endpoints.GetDevice(id);
        if (device.DataFlow == flow && device.State == DeviceState.Active)
            return device;
        device.Dispose();
        throw new InvalidDataException("Choose an active endpoint of the requested type from devices.");
    }

    public static async Task Record(string source, string endpoint, string duration, string? output)
    {
        int seconds = Seconds(duration, 300);
        using var endpoints = new MMDeviceEnumerator();
        bool loopback = source == "loopback";
        using var device = Open(endpoints, endpoint, loopback ? DataFlow.Render : DataFlow.Capture);
        using WasapiCapture capture = loopback ? new WasapiLoopbackCapture(device) : new WasapiCapture(device, true, 40);
        capture.WaveFormat = CaptureFormat;

        if (output is null)
        {
            using var stdout = Console.OpenStandardOutput();
            await Capture(capture, seconds, loopback, (frame, token) => stdout.WriteAsync(frame, token));
            return;
        }

        await SaveNew(output, async file =>
        {
            using var wave = new WaveFileWriter(file, CaptureFormat);
            await Capture(capture, seconds, loopback, (frame, token) => wave.WriteAsync(frame, token));
        });
    }

    private static async Task Capture(
        WasapiCapture capture, int seconds, bool loopback, Func<ReadOnlyMemory<byte>, CancellationToken, ValueTask> write)
    {
        // Render endpoints send no packets during silence. Clock the PCM output independently
        // and give WASAPI time to deliver regular packets before filling an empty frame.
        var pending = new BufferedWaveProvider(CaptureFormat) { BufferDuration = TimeSpan.FromSeconds(2), ReadFully = true };
        var firstPacket = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var stopped = new TaskCompletionSource<Exception?>(TaskCreationOptions.RunContinuationsAsynchronously);
        var overflow = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        capture.DataAvailable += (_, data) =>
        {
            try
            {
                pending.AddSamples(data.Buffer, 0, data.BytesRecorded);
                if (data.BytesRecorded > 0)
                    firstPacket.TrySetResult();
            }
            catch (InvalidOperationException) { overflow.TrySetResult(); }
        };
        capture.RecordingStopped += (_, result) => stopped.TrySetResult(result.Exception);
        capture.StartRecording();
        bool completed = false;
        try
        {
            if (!loopback)
            {
                var ready = await Task.WhenAny(firstPacket.Task, stopped.Task, Task.Delay(TimeSpan.FromSeconds(2)));
                if (ready == stopped.Task)
                    throw await stopped.Task ?? new InvalidDataException("The microphone stopped before sending audio.");
                if (ready != firstPacket.Task)
                    throw new InvalidDataException("The microphone sent no audio. Check Windows microphone permissions and the selected device.");
            }
            await Task.Delay(150);
            var frame = new byte[CaptureFormat.AverageBytesPerSecond * FrameMilliseconds / 1000];
            var clock = Stopwatch.StartNew();
            for (int i = 0; i < seconds * 1000 / FrameMilliseconds; i++)
            {
                var delay = (i + 1) * FrameMilliseconds - clock.ElapsedMilliseconds;
                if (delay > 0)
                    await Task.Delay((int)delay);
                if (overflow.Task.IsCompleted)
                    throw new InvalidDataException("Audio capture stopped because its output could not keep up.");
                if (stopped.Task.IsCompleted)
                    throw await stopped.Task ?? new InvalidDataException("The recording endpoint stopped unexpectedly.");
                pending.Read(frame, 0, frame.Length);
                using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(3));
                await write(frame, deadline.Token);
            }
            completed = true;
        }
        finally
        {
            capture.StopRecording();
            var error = await stopped.Task.WaitAsync(TimeSpan.FromSeconds(3));
            if (completed && error is not null)
                throw error;
        }
    }

    public static async Task Play(string endpoint, Stream input)
    {
        using var endpoints = new MMDeviceEnumerator();
        using var device = Open(endpoints, endpoint, DataFlow.Render);
        using var wave = new WaveFileReader(input);
        using var playback = new WasapiOut(device, AudioClientShareMode.Shared, true, 100);
        var completed = new TaskCompletionSource<Exception?>(TaskCreationOptions.RunContinuationsAsynchronously);
        playback.PlaybackStopped += (_, result) => completed.TrySetResult(result.Exception);
        playback.Init(wave);
        playback.Play();
        if (await completed.Task.WaitAsync(wave.TotalTime + TimeSpan.FromSeconds(5)) is { } error)
            throw error;
    }

    public static int Seconds(string duration, int max)
    {
        if (!int.TryParse(duration, NumberStyles.None, CultureInfo.InvariantCulture, out var seconds) || seconds < 1 || seconds > max)
            throw new InvalidDataException($"Capture duration must be 1–{max} seconds.");
        return seconds;
    }

    public static Task Camera(string camera, string output, int? seconds = null)
    {
        if (string.IsNullOrWhiteSpace(camera))
            throw new InvalidDataException("Choose a camera ID from devices.");
        // Windows requires the first MediaCapture initialization to start on an STA thread.
        var completed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try
            {
                using var startup = new CancellationTokenSource(TimeSpan.FromSeconds(8));
                SaveNew(output, async file =>
                {
                    using var capture = new MediaCapture();
                    await capture.InitializeAsync(new MediaCaptureInitializationSettings
                    {
                        VideoDeviceId = camera == "default" ? "" : camera,
                        StreamingCaptureMode = StreamingCaptureMode.Video,
                    }).AsTask(startup.Token);
                    using var stream = file.AsRandomAccessStream();
                    if (seconds is int length)
                    {
                        var profile = MediaEncodingProfile.CreateMp4(VideoEncodingQuality.Auto);
                        profile.Audio = null;
                        await capture.StartRecordToStreamAsync(profile, stream).AsTask(startup.Token);
                        try
                        {
                            await Task.Delay(TimeSpan.FromSeconds(length));
                        }
                        finally
                        {
                            using var shutdown = new CancellationTokenSource(TimeSpan.FromSeconds(5));
                            await capture.StopRecordAsync().AsTask(shutdown.Token);
                        }
                    }
                    else
                    {
                        await capture.CapturePhotoToStreamAsync(ImageEncodingProperties.CreateJpeg(), stream).AsTask(startup.Token);
                    }
                    using var flush = new CancellationTokenSource(TimeSpan.FromSeconds(2));
                    await stream.FlushAsync().AsTask(flush.Token);
                }).GetAwaiter().GetResult();
                completed.SetResult();
            }
            catch (Exception error)
            {
                completed.SetException(error);
            }
        }) { IsBackground = true };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return completed.Task.WaitAsync(TimeSpan.FromSeconds(20 + (seconds ?? 0)));
    }

    private static async Task SaveNew(string output, Func<FileStream, Task> write)
    {
        var destination = Path.GetFullPath(output);
        if (File.Exists(destination) || Directory.Exists(destination))
            throw new InvalidDataException("The output already exists. Choose a new destination.");
        var temporary = Path.Combine(Path.GetDirectoryName(destination)!, $".cpt-device-{Guid.NewGuid():N}.tmp");
        bool created = false;
        try
        {
            using (var file = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None, 4096, useAsync: true))
            {
                created = true;
                await write(file);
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
}
