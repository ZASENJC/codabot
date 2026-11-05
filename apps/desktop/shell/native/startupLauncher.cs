using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Text.RegularExpressions;
using System.Windows.Forms;

internal static class startupLauncher
{
    [STAThread]
    private static int Main()
    {
        // 关窗后应用留在后台：再次启动只显示已有窗口，不开第二个实例；更新事务必须启动新版本。
        if (String.IsNullOrEmpty(Environment.GetEnvironmentVariable("CODA_UPDATE_TRANSACTION")) && activateRunning()) return 0;
        string bin = Path.GetFullPath(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "../../bin"));
        int exitCode;
        string detail;
        try
        {
            exitCode = startApp(bin, false);
            if (exitCode == 0) return 0;
            detail = "退出码：" + exitCode + "（0x" + exitCode.ToString("X8") + "）";
        }
        catch (Exception error)
        {
            exitCode = error is Win32Exception ? ((Win32Exception)error).NativeErrorCode : error.HResult;
            if (exitCode == 0) exitCode = 1;
            detail = "错误码：0x" + exitCode.ToString("X8") + "\r\n" + error.Message;
        }

        // ACT: 更新事务的启动失败交给现有回滚流程，不弹兼容提示或自动改变启动方式。
        if (!String.IsNullOrEmpty(Environment.GetEnvironmentVariable("CODA_UPDATE_TRANSACTION"))) return exitCode;
        if (MessageBox.Show("正常启动方式失败或程序异常退出。\r\n" + detail
            + "\r\n\r\n是否尝试以兼容方式启动？\r\n兼容启动可能会额外出现一个黑色控制台窗口。使用期间请勿关闭该窗口，否则 Coda Bot 也可能退出。",
            "Coda Bot", MessageBoxButtons.YesNo, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) != DialogResult.Yes)
            return exitCode;

        try
        {
            exitCode = startApp(bin, true);
            if (exitCode != 0)
                MessageBox.Show("兼容方式启动失败或程序异常退出。\r\n退出码：" + exitCode + "（0x" + exitCode.ToString("X8") + "）",
                    "Coda Bot", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return exitCode;
        }
        catch (Exception error)
        {
            exitCode = error is Win32Exception ? ((Win32Exception)error).NativeErrorCode : error.HResult;
            if (exitCode == 0) exitCode = 1;
            MessageBox.Show("无法以兼容方式启动 Coda Bot。\r\n错误码：0x" + exitCode.ToString("X8") + "\r\n" + error.Message,
                "Coda Bot", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return exitCode;
        }
    }

    // desktopRuntime.json 由应用写入，进程还在且本机服务接受请求时才算已运行；其余情况都走正常启动。
    private static bool activateRunning()
    {
        try
        {
            string path = Path.GetFullPath(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "../desktopRuntime.json"));
            string runtime = File.ReadAllText(path);
            Match pid = Regex.Match(runtime, "\"pid\"\\s*:\\s*(\\d+)");
            Match port = Regex.Match(runtime, "\"port\"\\s*:\\s*(\\d+)");
            if (!pid.Success || !port.Success) return false;
            using (Process process = Process.GetProcessById(Int32.Parse(pid.Groups[1].Value)))
                if (process.HasExited) return false;
            string origin = "http://127.0.0.1:" + Int32.Parse(port.Groups[1].Value);
            var request = (HttpWebRequest)WebRequest.Create(origin + "/api/desktop/activate");
            request.Method = "POST";
            request.ContentLength = 0;
            request.Headers["Origin"] = origin;
            request.Headers["x-coda-desktop"] = "1";
            request.Proxy = null;
            request.AllowAutoRedirect = false;
            request.Timeout = 3000;
            using (var response = (HttpWebResponse)request.GetResponse()) return response.StatusCode == HttpStatusCode.OK;
        }
        // ACT: 只有连不上才算没在运行；已运行的服务响应慢或拒绝时不开第二个实例，与 protocolLauncher 一致。
        catch (WebException error) { return error.Status != WebExceptionStatus.ConnectFailure; }
        catch (Exception) { return false; }
    }

    private static int startApp(string bin, bool compatibility)
    {
        var options = new ProcessStartInfo(Path.Combine(bin, compatibility ? "bun.exe" : "launcher.exe"))
        {
            WorkingDirectory = bin,
            UseShellExecute = false,
            CreateNoWindow = !compatibility,
            WindowStyle = ProcessWindowStyle.Normal
        };
        if (compatibility)
            options.Arguments = "\"" + Path.GetFullPath(Path.Combine(bin, "../Resources/main.js")) + "\"";
        options.EnvironmentVariables.Remove("ELECTROBUN_LAUNCHER_PID");
        options.EnvironmentVariables.Remove("ELECTROBUN_INSTALL_ROOT_NAME");
        using (Process current = Process.GetCurrentProcess())
            options.EnvironmentVariables["CODA_STARTUP_PID"] = current.Id.ToString();
        using (Process child = Process.Start(options))
        {
            if (child == null) throw new InvalidOperationException("无法取得 Coda Bot 启动进程。");
            child.WaitForExit();
            return child.ExitCode;
        }
    }
}
