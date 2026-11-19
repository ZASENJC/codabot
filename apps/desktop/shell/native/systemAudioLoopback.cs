using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

// 以 WASAPI 回环抓取默认输出设备的混音，混成单声道 float32 写到标准输出：先写 4 字节小端采样率，之后是连续样本。
// 只供定位条计算律动，不保存、不上传；回环抓取不需要系统授权。标准输入关闭（父进程停止或退出）时结束；
// 默认输出设备切换或失效时以退出码 1 结束，由父进程重新启动并读取新设备的采样率；没有输出设备或混音格式不支持时退出码 2，父进程不再重启。
// ACT: 写法限于 .NET Framework 自带 csc 支持的 C# 5。
static class SystemAudioLoopback
{
    const int ClsctxAll = 23;
    const int DataFlowRender = 0;
    const int RoleMultimedia = 1;
    const int ShareModeShared = 0;
    const int StreamFlagsLoopback = 0x00020000;
    const int BufferFlagsSilent = 0x2;
    const long BufferDuration = 2000000; // 200ms，单位 100ns。
    static readonly Guid FloatSubFormat = new Guid("00000003-0000-0010-8000-00aa00389b71");

    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")]
    class MMDeviceEnumerator { }

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceEnumerator
    {
        void EnumAudioEndpoints(int dataFlow, int stateMask, out IntPtr devices);
        void GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDevice
    {
        void Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object instance);
    }

    [ComImport, Guid("1CB9AD4C-DBFA-4c32-B178-C2F568A703B2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioClient
    {
        void Initialize(int shareMode, int streamFlags, long bufferDuration, long periodicity, IntPtr format, IntPtr sessionGuid);
        void GetBufferSize(out uint frames);
        void GetStreamLatency(out long latency);
        void GetCurrentPadding(out uint padding);
        void IsFormatSupported(int shareMode, IntPtr format, out IntPtr closest);
        void GetMixFormat(out IntPtr format);
        void GetDevicePeriod(out long defaultPeriod, out long minimumPeriod);
        void Start();
        void Stop();
        void Reset();
        void SetEventHandle(IntPtr handle);
        void GetService(ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object service);
    }

    [ComImport, Guid("C8ADBD64-E71E-48a0-A4DE-185C395CD317"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioCaptureClient
    {
        void GetBuffer(out IntPtr data, out uint frames, out int flags, out ulong devicePosition, out ulong qpcPosition);
        void ReleaseBuffer(uint frames);
        void GetNextPacketSize(out uint frames);
    }

    static int Main()
    {
        Thread watcher = new Thread(() =>
        {
            try { Console.OpenStandardInput().CopyTo(Stream.Null); } catch (IOException) { }
            Environment.Exit(0);
        });
        watcher.IsBackground = true;
        watcher.Start();
        try
        {
            Capture(Console.OpenStandardOutput());
            return 0;
        }
        catch (IOException)
        {
            // 管道已关闭：父进程不再读取。
            return 0;
        }
        catch (NotSupportedException error)
        {
            // 混音格式不支持（如 24 位整数）不会自行恢复，同样不再重启。
            Console.Error.WriteLine(error.Message);
            return 2;
        }
        catch (COMException error)
        {
            // 没有可用的输出设备（E_NOTFOUND）不是暂时故障，退出码 2 让父进程本次不再重启。
            bool missing = error.ErrorCode == unchecked((int)0x80070490);
            Console.Error.WriteLine(missing ? "没有可用的音频输出设备" : error.Message);
            return missing ? 2 : 1;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error.Message);
            return 1;
        }
    }

    static void Capture(Stream output)
    {
        IMMDeviceEnumerator enumerator = (IMMDeviceEnumerator)new MMDeviceEnumerator();
        IMMDevice device;
        enumerator.GetDefaultAudioEndpoint(DataFlowRender, RoleMultimedia, out device);
        Guid clientId = typeof(IAudioClient).GUID;
        object instance;
        device.Activate(ref clientId, ClsctxAll, IntPtr.Zero, out instance);
        IAudioClient client = (IAudioClient)instance;

        IntPtr format;
        client.GetMixFormat(out format);
        int channels, rate, bits;
        bool isFloat;
        try
        {
            ushort tag = (ushort)Marshal.ReadInt16(format, 0);
            channels = Marshal.ReadInt16(format, 2);
            rate = Marshal.ReadInt32(format, 4);
            bits = Marshal.ReadInt16(format, 14);
            byte[] subFormat = new byte[16];
            if (tag == 0xFFFE) Marshal.Copy(IntPtr.Add(format, 24), subFormat, 0, 16);
            isFloat = tag == 3 || (tag == 0xFFFE && new Guid(subFormat) == FloatSubFormat);
            if (channels < 1 || !(isFloat && bits == 32) && !(!isFloat && bits == 16)) throw new NotSupportedException("不支持的系统音频格式");
            client.Initialize(ShareModeShared, StreamFlagsLoopback, BufferDuration, 0, format, IntPtr.Zero);
        }
        finally
        {
            Marshal.FreeCoTaskMem(format);
        }

        Guid captureId = typeof(IAudioCaptureClient).GUID;
        object service;
        client.GetService(ref captureId, out service);
        IAudioCaptureClient capture = (IAudioCaptureClient)service;
        output.Write(BitConverter.GetBytes(rate), 0, 4);
        output.Flush();
        client.Start();

        float[] floats = new float[0];
        short[] shorts = new short[0];
        while (true)
        {
            Thread.Sleep(15);
            uint packet;
            capture.GetNextPacketSize(out packet);
            while (packet > 0)
            {
                IntPtr data;
                uint frames;
                int flags;
                ulong devicePosition, qpcPosition;
                capture.GetBuffer(out data, out frames, out flags, out devicePosition, out qpcPosition);
                int count = (int)frames * channels;
                float[] samples = new float[frames];
                if ((flags & BufferFlagsSilent) == 0 && frames > 0)
                {
                    if (isFloat)
                    {
                        if (floats.Length < count) floats = new float[count];
                        Marshal.Copy(data, floats, 0, count);
                    }
                    else
                    {
                        if (shorts.Length < count) shorts = new short[count];
                        if (floats.Length < count) floats = new float[count];
                        Marshal.Copy(data, shorts, 0, count);
                        for (int index = 0; index < count; index++) floats[index] = shorts[index] / 32768f;
                    }
                    for (int frame = 0; frame < frames; frame++)
                    {
                        float sum = 0;
                        for (int channel = 0; channel < channels; channel++) sum += floats[frame * channels + channel];
                        samples[frame] = sum / channels;
                    }
                }
                capture.ReleaseBuffer(frames);
                byte[] mono = new byte[samples.Length * 4];
                Buffer.BlockCopy(samples, 0, mono, 0, mono.Length);
                output.Write(mono, 0, mono.Length);
                output.Flush();
                capture.GetNextPacketSize(out packet);
            }
        }
    }
}
