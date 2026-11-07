using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;

// Git Bash 的管道可能留下父进程已退出的 MSYS 子进程。每次调用先把自己加入独立 Job，
// 再启动 Bash。包装进程退出（包括 SDK 超时或取消）时，由 Windows 一并结束该 Job。
internal static class shellJob
{
    [StructLayout(LayoutKind.Sequential)]
    private struct basicLimits
    {
        public long processTime, jobTime;
        public uint flags;
        public UIntPtr minWorkingSet, maxWorkingSet;
        public uint activeProcesses;
        public UIntPtr affinity;
        public uint priority, scheduling;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct extendedLimits
    {
        public basicLimits basic;
        public ulong readOps, writeOps, otherOps, readBytes, writeBytes, otherBytes;
        public UIntPtr processMemory, jobMemory, peakProcessMemory, peakJobMemory;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr CreateJobObject(IntPtr attributes, IntPtr name);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetInformationJobObject(IntPtr job, int kind, ref extendedLimits limits, int length);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();

    private static int Main(string[] args)
    {
        try {
            if (args.Length != 2 || args[0] != "-c") throw new ArgumentException("Expected -c and a bash command.");
            // 非继承句柄由 Windows 在本进程终止时关闭；不能提前关闭，否则会连本进程一起终止。
            IntPtr job = CreateJobObject(IntPtr.Zero, IntPtr.Zero);
            var limits = new extendedLimits();
            limits.basic.flags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            if (job == IntPtr.Zero || !SetInformationJobObject(job, 9, ref limits, Marshal.SizeOf(limits))
                || !AssignProcessToJobObject(job, GetCurrentProcess())) throw new Win32Exception(Marshal.GetLastWin32Error());

            // 透传 SDK 已按 Windows argv 规则编码好的 "-c <命令>"，保留引号、反斜杠和换行。
            string line = Environment.CommandLine;
            int end = line[0] == '"' ? line.IndexOf('"', 1) + 1 : line.IndexOf(' ');
            bool stdin = Environment.GetEnvironmentVariable("CODA_JOB_STDIN") == "1";
            var start = new ProcessStartInfo(Environment.GetEnvironmentVariable("CODA_JOB_BASH"), stdin ? "-s" : line.Substring(end).TrimStart()) {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true,
                RedirectStandardOutput = true, RedirectStandardError = true
            };
            using (var child = Process.Start(start)) {
                var stdout = child.StandardOutput.BaseStream.CopyToAsync(Console.OpenStandardOutput());
                var stderr = child.StandardError.BaseStream.CopyToAsync(Console.OpenStandardError());
                using (var input = child.StandardInput.BaseStream) {
                    if (stdin) {
                        byte[] bytes = Encoding.UTF8.GetBytes(args[1]);
                        input.Write(bytes, 0, bytes.Length);
                    }
                }
                child.WaitForExit();
                // 后台子进程可能一直持有管道；主命令结束后只等剩余输出排空。
                Task.WaitAll(new[] { stdout, stderr }, 1000);
                return child.ExitCode;
            }
        } catch (Exception error) {
            Console.Error.WriteLine("Windows shell job: " + error.Message);
            return 1;
        }
    }
}
