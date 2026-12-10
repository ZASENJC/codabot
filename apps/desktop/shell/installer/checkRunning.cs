using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

internal static class checkRunning
{
    [DllImport("kernel32.dll", EntryPoint = "OpenProcess", SetLastError = true)]
    private static extern IntPtr openProcess(uint access, bool inherit, int processId);

    [DllImport("kernel32.dll", EntryPoint = "QueryFullProcessImageNameW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool queryProcessImageName(IntPtr process, uint flags, StringBuilder path, ref uint size);

    [DllImport("kernel32.dll", EntryPoint = "GetExitCodeProcess", SetLastError = true)]
    private static extern bool getExitCodeProcess(IntPtr process, out uint exitCode);

    [DllImport("kernel32.dll", EntryPoint = "GetProcessTimes", SetLastError = true)]
    private static extern bool getProcessTimes(IntPtr process, out long creation, out long exit, out long kernel, out long user);

    [DllImport("kernel32.dll", EntryPoint = "CloseHandle")]
    private static extern bool closeHandle(IntPtr handle);

    [DllImport("ntdll.dll", EntryPoint = "NtQueryInformationProcess")]
    private static extern int ntQueryInformationProcess(IntPtr process, int infoClass, IntPtr info, uint length, out uint returnLength);

    [DllImport("shell32.dll", EntryPoint = "CommandLineToArgvW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr commandLineToArgvW(string commandLine, out int numArgs);

    [DllImport("kernel32.dll", EntryPoint = "LocalFree", SetLastError = true)]
    private static extern IntPtr localFree(IntPtr memory);

    [StructLayout(LayoutKind.Sequential)]
    private struct UnicodeString
    {
        public ushort Length;
        public ushort MaximumLength;
        public IntPtr Buffer;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessBasicInformation
    {
        public IntPtr ExitStatus;
        public IntPtr PebBaseAddress;
        public IntPtr AffinityMask;
        public IntPtr BasePriority;
        public IntPtr UniqueProcessId;
        public IntPtr InheritedFromUniqueProcessId;
    }

    private static string tryGetCommandLine(IntPtr processHandle)
    {
        const int processCommandLineInformation = 60;
        const int statusInfoLengthMismatch = unchecked((int)0xC0000004);
        const int statusBufferTooSmall = unchecked((int)0xC0000023);
        uint size = 4096;
        for (int attempt = 0; attempt < 3; attempt++)
        {
            IntPtr buffer = Marshal.AllocHGlobal((int)size);
            try
            {
                uint returned = 0;
                int status = ntQueryInformationProcess(processHandle, processCommandLineInformation, buffer, size, out returned);
                if (status >= 0)
                {
                    UnicodeString unicode = (UnicodeString)Marshal.PtrToStructure(buffer, typeof(UnicodeString));
                    if (unicode.Length == 0 || unicode.Buffer == IntPtr.Zero) return "";
                    return Marshal.PtrToStringUni(unicode.Buffer, unicode.Length / 2);
                }
                if ((status == statusInfoLengthMismatch || status == statusBufferTooSmall) && returned > size && returned <= 1024 * 1024)
                {
                    size = returned;
                    continue;
                }
                return null;
            }
            catch { return null; }
            finally { Marshal.FreeHGlobal(buffer); }
        }
        return null;
    }

    private static bool isStdioBridgeProcess(IntPtr processHandle)
    {
        string commandLine = tryGetCommandLine(processHandle);
        if (string.IsNullOrEmpty(commandLine)) return false;
        int numArgs = 0;
        IntPtr argv = commandLineToArgvW(commandLine, out numArgs);
        if (argv == IntPtr.Zero) return false;
        try
        {
            if (numArgs < 2) return false;
            IntPtr arg1Ptr = Marshal.ReadIntPtr(argv, IntPtr.Size);
            if (arg1Ptr == IntPtr.Zero) return false;
            string arg1 = Marshal.PtrToStringUni(arg1Ptr);
            return string.Equals(arg1, "--coda-mcp-stdio", StringComparison.Ordinal);
        }
        finally { localFree(argv); }
    }

    private static string tryGetParentSuffix(IntPtr childHandle)
    {
        try
        {
            int size = Marshal.SizeOf(typeof(ProcessBasicInformation));
            IntPtr buffer = Marshal.AllocHGlobal(size);
            long rawParentId = 0;
            try
            {
                uint returned = 0;
                int status = ntQueryInformationProcess(childHandle, 0, buffer, (uint)size, out returned);
                if (status < 0) return "";
                ProcessBasicInformation pbi = (ProcessBasicInformation)Marshal.PtrToStructure(buffer, typeof(ProcessBasicInformation));
                rawParentId = pbi.InheritedFromUniqueProcessId.ToInt64();
            }
            finally { Marshal.FreeHGlobal(buffer); }

            if (rawParentId <= 0 || rawParentId > int.MaxValue) return "";
            long childCreate, childExit, childKernel, childUser;
            if (!getProcessTimes(childHandle, out childCreate, out childExit, out childKernel, out childUser)) return "";

            IntPtr parentHandle = openProcess(0x1000, false, (int)rawParentId);
            if (parentHandle == IntPtr.Zero) return "";
            try
            {
                uint exitCode = 0;
                if (!getExitCodeProcess(parentHandle, out exitCode) || exitCode != 259) return "";
                long parentCreate, parentExit, parentKernel, parentUser;
                if (!getProcessTimes(parentHandle, out parentCreate, out parentExit, out parentKernel, out parentUser)) return "";
                if (parentCreate > childCreate) return "";

                StringBuilder parentPath = new StringBuilder(32768);
                uint parentPathLen = (uint)parentPath.Capacity;
                if (!queryProcessImageName(parentHandle, 0, parentPath, ref parentPathLen)) return "";
                string exeName = Path.GetFileName(parentPath.ToString());
                if (string.IsNullOrEmpty(exeName)) return "";
                return ", parent: " + exeName;
            }
            finally { closeHandle(parentHandle); }
        }
        catch { return ""; }
    }

    [DllImport("kernel32.dll", EntryPoint = "CreateFileW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle openFile(string path, uint access, uint share, IntPtr security, uint creation, uint flags, IntPtr template);

    [DllImport("kernel32.dll", EntryPoint = "GetFinalPathNameByHandleW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint getFinalPathName(SafeFileHandle file, StringBuilder path, uint size, uint flags);

    private static string getFinalPath(string path)
    {
        using (SafeFileHandle file = openFile(path, 0, 7, IntPtr.Zero, 3, 0x02000000, IntPtr.Zero))
        {
            if (file.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error());
            StringBuilder result = new StringBuilder(32768);
            uint length = getFinalPathName(file, result, (uint)result.Capacity, 0);
            if (length == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
            if (length >= result.Capacity) throw new IOException("Executable path is too long.");
            return result.ToString().TrimEnd('\\');
        }
    }

    private static int Main(string[] args)
    {
        try
        {
            if (args.Length != 1) throw new ArgumentException("Expected the installation directory.");
            string appDirectory = Path.Combine(Path.GetFullPath(args[0]), "app");
            try
            {
                if ((File.GetAttributes(appDirectory) & FileAttributes.Directory) == 0)
                    throw new IOException("The app path is not a directory.");
            }
            catch (FileNotFoundException) { return 0; }
            catch (DirectoryNotFoundException) { return 0; }

            string appPrefix = getFinalPath(appDirectory) + "\\";
            HashSet<string> processNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (string file in Directory.EnumerateFiles(appDirectory, "*.exe", SearchOption.AllDirectories))
                processNames.Add(Path.GetFileNameWithoutExtension(file));

            List<string> stdioProcesses = new List<string>();
            foreach (string processName in processNames)
            {
                foreach (Process process in Process.GetProcessesByName(processName))
                {
                    using (process)
                    {
                        IntPtr handle = openProcess(0x1000, false, process.Id);
                        if (handle == IntPtr.Zero)
                        {
                            int errorCode = Marshal.GetLastWin32Error();
                            if (errorCode == 87) continue; // 进程在枚举后已退出。
                            throw new Win32Exception(errorCode, "Cannot inspect " + processName + " (PID " + process.Id + ").");
                        }
                        try
                        {
                            StringBuilder imagePath = new StringBuilder(32768);
                            uint size = (uint)imagePath.Capacity;
                            if (!queryProcessImageName(handle, 0, imagePath, ref size))
                            {
                                int errorCode = Marshal.GetLastWin32Error();
                                if (process.HasExited) continue;
                                throw new Win32Exception(errorCode);
                            }
                            if (getFinalPath(imagePath.ToString()).StartsWith(appPrefix, StringComparison.OrdinalIgnoreCase))
                            {
                                if (isStdioBridgeProcess(handle))
                                {
                                    stdioProcesses.Add(processName + " --coda-mcp-stdio (PID " + process.Id + tryGetParentSuffix(handle) + ")");
                                    continue;
                                }
                                Console.WriteLine(processName + " (PID " + process.Id + ")");
                                return 1;
                            }
                        }
                        finally { closeHandle(handle); }
                    }
                }
            }
            if (stdioProcesses.Count > 0)
            {
                foreach (string line in stdioProcesses)
                    Console.WriteLine(line);
                return 3;
            }
            return 0;
        }
        catch (Exception error)
        {
            Console.WriteLine("Running process check failed: " + error.Message);
            return 2;
        }
    }
}
