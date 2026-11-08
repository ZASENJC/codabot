using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Forms;

internal sealed class overlayHost : Form
{
    [StructLayout(LayoutKind.Sequential)]
    private struct bitmapInfo
    {
        public uint size;
        public int width, height;
        public ushort planes, bitCount;
        public uint compression, imageSize;
        public int xPixels, yPixels;
        public uint colors, importantColors;
    }
    [StructLayout(LayoutKind.Sequential, Pack = 1)]
    private struct blendFunction { public byte operation, flags, alpha, format; }
    [DllImport("user32.dll", EntryPoint = "SetProcessDPIAware")]
    private static extern bool setProcessDpiAware();
    [DllImport("user32.dll", EntryPoint = "UpdateLayeredWindow", SetLastError = true)]
    private static extern bool updateLayeredWindow(IntPtr window, IntPtr destination, ref Point position, ref Size size, IntPtr source, ref Point origin, int key, ref blendFunction blend, uint flags);
    [DllImport("gdi32.dll", EntryPoint = "CreateCompatibleDC")]
    private static extern IntPtr createCompatibleDc(IntPtr dc);
    [DllImport("gdi32.dll", EntryPoint = "CreateDIBSection")]
    private static extern IntPtr createDibSection(IntPtr dc, ref bitmapInfo info, uint usage, out IntPtr bits, IntPtr section, uint offset);
    [DllImport("gdi32.dll", EntryPoint = "SelectObject")]
    private static extern IntPtr selectObject(IntPtr dc, IntPtr value);
    [DllImport("gdi32.dll", EntryPoint = "DeleteObject")]
    private static extern bool deleteObject(IntPtr value);
    [DllImport("gdi32.dll", EntryPoint = "DeleteDC")]
    private static extern bool deleteDc(IntPtr dc);

    private readonly JavaScriptSerializer serializer = new JavaScriptSerializer { MaxJsonLength = 65536 };
    private readonly HttpClient client;
    private readonly System.Windows.Forms.Timer animation = new System.Windows.Forms.Timer { Interval = 50 };
    private readonly Stopwatch clock = Stopwatch.StartNew();
    private readonly ContextMenuStrip menu = new ContextMenuStrip();
    private readonly float scale;
    private readonly Font bubbleFont;
    private readonly Dictionary<string, Bitmap> sprites = new Dictionary<string, Bitmap>();
    private Dictionary<string, object> state = new Dictionary<string, object>();
    private CancellationTokenSource connection;
    private Uri server;
    private Bitmap surface;
    private Graphics painter;
    private IntPtr memoryDc, dib, previousBitmap;
    private string bubble = "", lastStateBubble = "";
    private double bubbleUntil, bounceUntil;
    private bool closing, pressed, dragging, facingRight, actionPending;
    private Point pressPoint, pressLocation;
    private RectangleF petBounds;

    [STAThread]
    private static int Main(string[] args)
    {
        try
        {
            Console.InputEncoding = new UTF8Encoding(false);
            Console.OutputEncoding = new UTF8Encoding(false);
            int parentId;
            if (args.Length != 1 || !Int32.TryParse(args[0], out parentId)) return 2;
            var parent = Process.GetProcessById(parentId);
            Task.Run(delegate { parent.WaitForExit(); Environment.Exit(0); });
            setProcessDpiAware();
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            using (var form = new overlayHost()) Application.Run(form);
            return 0;
        }
        catch (Exception error) { Console.Error.WriteLine(error.Message); return 1; }
    }

    private overlayHost()
    {
        var handler = new HttpClientHandler { UseProxy = false, AllowAutoRedirect = false };
        client = new HttpClient(handler) { Timeout = Timeout.InfiniteTimeSpan, MaxResponseContentBufferSize = 4 * 1024 * 1024 };
        using (var graphics = Graphics.FromHwnd(IntPtr.Zero)) scale = graphics.DpiX / 96f;
        bubbleFont = new Font("Microsoft YaHei UI", 12 * scale, FontStyle.Regular, GraphicsUnit.Pixel);
        Text = "大肥鱼桌宠";
        FormBorderStyle = FormBorderStyle.None;
        TopMost = true;
        ShowInTaskbar = false;
        StartPosition = FormStartPosition.Manual;
        AutoScaleMode = AutoScaleMode.None;
        ClientSize = new Size((int)(280 * scale), (int)(376 * scale));
        var area = Screen.PrimaryScreen.WorkingArea;
        Location = new Point(area.Right - Width - 16, area.Bottom - Height);
        clampLocation();
        menu.Items.Add("摸摸头", null, async delegate { await performAction(new { type = "interact", interactionType = "pat" }); });
        menu.Items.Add("投喂小鱼干", null, async delegate { await performAction(new { type = "feed", tokens = 300, foodLabel = "小鱼干" }); });
        menu.Items.Add("休息 / 叫醒", null, async delegate { await performAction(new { type = "interact", interactionType = textValue(state, "mood") == "sleeping" ? "wake" : "nap" }); });
        menu.Items.Add("看看状态", null, delegate
        {
            say(String.Format("Lv.{0} · 饱食 {1} · 心情 {2} · 精力 {3}", textValue(state, "level"), textValue(state, "satiety"), textValue(state, "happiness"), textValue(state, "energy")));
        });
        menu.Items.Add(new ToolStripSeparator());
        menu.Items.Add("收起桌宠", null, delegate { Close(); });
        animation.Tick += delegate
        {
            try { render(); }
            catch (Exception error) { Console.Error.WriteLine(error.Message); Close(); }
        };
    }

    protected override bool ShowWithoutActivation { get { return true; } }
    protected override CreateParams CreateParams
    {
        get { var value = base.CreateParams; value.ExStyle |= 0x80000 | 0x80 | 0x08000000; return value; }
    }
    protected override void OnPaintBackground(PaintEventArgs args) { }
    protected override void OnPaint(PaintEventArgs args) { }

    protected override void OnShown(EventArgs args)
    {
        base.OnShown(args);
        memoryDc = createCompatibleDc(IntPtr.Zero);
        var info = new bitmapInfo { size = (uint)Marshal.SizeOf(typeof(bitmapInfo)), width = Width, height = -Height, planes = 1, bitCount = 32 };
        IntPtr bits;
        dib = createDibSection(memoryDc, ref info, 0, out bits, IntPtr.Zero, 0);
        if (memoryDc == IntPtr.Zero || dib == IntPtr.Zero || bits == IntPtr.Zero) throw new Win32Exception();
        previousBitmap = selectObject(memoryDc, dib);
        surface = new Bitmap(Width, Height, Width * 4, PixelFormat.Format32bppPArgb, bits);
        painter = Graphics.FromImage(surface);
        painter.SmoothingMode = SmoothingMode.AntiAlias;
        painter.InterpolationMode = InterpolationMode.HighQualityBicubic;
        painter.PixelOffsetMode = PixelOffsetMode.HighQuality;
        painter.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
        Task.Run(async delegate
        {
            try
            {
                string line;
                while ((line = await Console.In.ReadLineAsync()) != null)
                {
                    if (line.Length > 8192) throw new InvalidOperationException("桌宠命令过长");
                    var command = new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(line);
                    BeginInvoke(new Action(async delegate { await handleCommand(command); }));
                }
            }
            catch (Exception error) { Console.Error.WriteLine(error.Message); }
            Environment.Exit(0);
        });
    }

    private async Task handleCommand(Dictionary<string, object> command)
    {
        object id;
        if (!command.TryGetValue("id", out id)) return;
        try
        {
            if (textValue(command, "action") == "close") { reply(id, null); Close(); return; }
            if (textValue(command, "action") != "open") throw new ArgumentException("未知桌宠命令");
            var url = new Uri(textValue(command, "url"), UriKind.Absolute);
            if (url.Scheme != "http" || url.Host != "127.0.0.1" || url.IsDefaultPort || url.UserInfo.Length != 0)
                throw new ArgumentException("桌宠仅允许本机临时服务地址");
            Text = textValue(command, "title");
            if (server == null || server.Authority != url.Authority || sprites.Count == 0)
            {
                if (connection != null) { connection.Cancel(); connection.Dispose(); }
                var session = connection = new CancellationTokenSource();
                server = new Uri(url.GetLeftPart(UriPartial.Authority));
                var loaded = new Dictionary<string, Bitmap>();
                try
                {
                    foreach (var name in new[] { "front", "side", "back" })
                    {
                        var bytes = await requestBytes("/assets/" + name + ".png", null, session.Token);
                        using (var stream = new MemoryStream(bytes))
                        using (var image = Image.FromStream(stream))
                        {
                            if (image.Width > 2048 || image.Height > 2048) throw new InvalidOperationException("桌宠素材尺寸过大");
                            loaded.Add(name, new Bitmap(image));
                        }
                    }
                    var snapshot = parseState(await requestBytes("/api/state", null, session.Token));
                    session.Token.ThrowIfCancellationRequested();
                    foreach (var sprite in sprites.Values) sprite.Dispose();
                    sprites.Clear();
                    foreach (var item in loaded) sprites.Add(item.Key, item.Value);
                    loaded.Clear();
                    applyState(snapshot);
                    render();
                    animation.Start();
                    var streamTask = readStateStream(server, session.Token);
                }
                finally { foreach (var sprite in loaded.Values) sprite.Dispose(); }
            }
            if (closing) throw new InvalidOperationException("桌宠正在关闭");
            Show();
            render();
            reply(id, null);
        }
        catch (Exception error) { reply(id, error.Message); }
    }

    private async Task<byte[]> requestBytes(string path, object payload, CancellationToken token)
    {
        using (var timeout = CancellationTokenSource.CreateLinkedTokenSource(token))
        using (var request = new HttpRequestMessage(payload == null ? HttpMethod.Get : HttpMethod.Post, new Uri(server, path)))
        {
            timeout.CancelAfter(10000);
            if (payload != null) request.Content = new StringContent(serializer.Serialize(payload), Encoding.UTF8, "application/json");
            using (var response = await client.SendAsync(request, HttpCompletionOption.ResponseContentRead, timeout.Token))
            {
                response.EnsureSuccessStatusCode();
                return await response.Content.ReadAsByteArrayAsync();
            }
        }
    }

    private Dictionary<string, object> parseState(byte[] bytes)
    {
        if (bytes.Length > 65536) throw new InvalidOperationException("桌宠状态过大");
        return serializer.Deserialize<Dictionary<string, object>>(Encoding.UTF8.GetString(bytes));
    }

    private async Task readStateStream(Uri origin, CancellationToken token)
    {
        int failures = 0;
        while (!token.IsCancellationRequested)
        {
            try
            {
                using (var timeout = CancellationTokenSource.CreateLinkedTokenSource(token))
                {
                    timeout.CancelAfter(10000);
                    using (var response = await client.GetAsync(new Uri(origin, "/api/events"), HttpCompletionOption.ResponseHeadersRead, timeout.Token))
                    {
                        response.EnsureSuccessStatusCode();
                        timeout.CancelAfter(Timeout.Infinite);
                        using (token.Register(response.Dispose))
                        using (var stream = await response.Content.ReadAsStreamAsync())
                        using (var reader = new StreamReader(stream, Encoding.UTF8))
                        {
                            string line;
                            while ((line = await reader.ReadLineAsync()) != null)
                            {
                                token.ThrowIfCancellationRequested();
                                if (line.Length > 65536) throw new InvalidOperationException("桌宠状态流过大");
                                if (!line.StartsWith("data: ")) continue;
                                applyState(serializer.Deserialize<Dictionary<string, object>>(line.Substring(6)));
                                failures = 0;
                            }
                        }
                    }
                }
            }
            catch (Exception error)
            {
                if (token.IsCancellationRequested) return;
                if (failures == 0) { Console.Error.WriteLine(error.Message); say("连接暂时断开，正在重连…"); }
            }
            try { await Task.Delay(Math.Min(15000, 1000 * (1 << Math.Min(failures++, 4))), token); }
            catch (OperationCanceledException) { return; }
        }
    }

    private async Task performAction(object payload)
    {
        if (closing || actionPending || connection == null || server == null) return;
        actionPending = true;
        bounceUntil = clock.Elapsed.TotalSeconds + 0.45;
        try { applyState(parseState(await requestBytes("/api/action", payload, connection.Token))); }
        catch (Exception error) { if (!closing) { Console.Error.WriteLine(error.Message); say("这次没连上，稍后再试一下吧"); } }
        finally { actionPending = false; }
    }

    private static string textValue(Dictionary<string, object> value, string key)
    {
        object result;
        return value != null && value.TryGetValue(key, out result) ? Convert.ToString(result) : "";
    }

    private void applyState(Dictionary<string, object> value)
    {
        if (closing || value == null) return;
        state = value;
        animation.Interval = textValue(state, "mood") == "sleeping" ? 200 : 50;
        var next = textValue(state, "bubbleText");
        if (next.Length > 0 && next != lastStateBubble) { lastStateBubble = next; say(next); }
    }

    private void say(string text)
    {
        bubble = text.Length > 90 ? text.Substring(0, 89).TrimEnd() + "…" : text;
        bubbleUntil = clock.Elapsed.TotalSeconds + 6;
        render();
    }

    private void render()
    {
        if (closing || painter == null || !sprites.ContainsKey("front")) return;
        painter.Clear(Color.Transparent);
        var now = clock.Elapsed.TotalSeconds;
        var asleep = textValue(state, "mood") == "sleeping";
        float breathing = dragging || asleep ? 0 : (float)Math.Sin(now * 1.8) * 1.1f * scale;
        float jump = now < bounceUntil ? (float)Math.Sin((bounceUntil - now) / 0.45 * Math.PI) * 8 * scale : 0;
        float height = 256 * scale + breathing;
        float width = height * 440 / 640;
        petBounds = new RectangleF((Width - width) / 2, Height - 6 * scale - height - jump, width, height);
        var image = sprites[dragging ? "side" : "front"];
        if (dragging && facingRight)
        {
            painter.TranslateTransform(petBounds.Right, petBounds.Top);
            painter.ScaleTransform(-1, 1);
            painter.DrawImage(image, new RectangleF(0, 0, petBounds.Width, petBounds.Height));
            painter.ResetTransform();
        }
        else painter.DrawImage(image, petBounds);
        if (now < bubbleUntil && bubble.Length > 0)
        {
            float maxWidth = Width - 36 * scale;
            var measured = painter.MeasureString(bubble, bubbleFont, (int)(maxWidth - 24 * scale));
            float bubbleWidth = Math.Min(maxWidth, Math.Max(80 * scale, measured.Width + 26 * scale));
            float bubbleHeight = Math.Min(92 * scale, measured.Height + 22 * scale);
            var bounds = new RectangleF((Width - bubbleWidth) / 2, Math.Max(4 * scale, petBounds.Top - bubbleHeight - 5 * scale), bubbleWidth, bubbleHeight);
            using (var path = roundedRectangle(bounds, 12 * scale))
            using (var background = new SolidBrush(Color.FromArgb(246, 250, 252, 255)))
            using (var outline = new Pen(Color.FromArgb(210, 174, 203, 227), scale))
            using (var foreground = new SolidBrush(Color.FromArgb(40, 61, 86)))
            using (var format = new StringFormat { Trimming = StringTrimming.EllipsisCharacter, Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center })
            {
                painter.FillPath(background, path);
                painter.DrawPath(outline, path);
                var tail = new[] { new PointF(Width / 2f - 5 * scale, bounds.Bottom - scale), new PointF(Width / 2f + 5 * scale, bounds.Bottom - scale), new PointF(Width / 2f, bounds.Bottom + 5 * scale) };
                painter.FillPolygon(background, tail);
                painter.DrawString(bubble, bubbleFont, foreground, RectangleF.Inflate(bounds, -12 * scale, -8 * scale), format);
            }
        }
        painter.Flush();
        var position = Location;
        var size = Size;
        var origin = Point.Empty;
        var blend = new blendFunction { alpha = 255, format = 1 };
        if (!updateLayeredWindow(Handle, IntPtr.Zero, ref position, ref size, memoryDc, ref origin, 0, ref blend, 2)) throw new Win32Exception();
    }

    private static GraphicsPath roundedRectangle(RectangleF bounds, float radius)
    {
        var path = new GraphicsPath();
        float diameter = radius * 2;
        path.AddArc(bounds.Left, bounds.Top, diameter, diameter, 180, 90);
        path.AddArc(bounds.Right - diameter, bounds.Top, diameter, diameter, 270, 90);
        path.AddArc(bounds.Right - diameter, bounds.Bottom - diameter, diameter, diameter, 0, 90);
        path.AddArc(bounds.Left, bounds.Bottom - diameter, diameter, diameter, 90, 90);
        path.CloseFigure();
        return path;
    }

    protected override void OnMouseDown(MouseEventArgs args)
    {
        base.OnMouseDown(args);
        if (args.Button != MouseButtons.Left) return;
        if (!petBounds.Contains(args.Location)) { bubbleUntil = 0; render(); return; }
        pressed = true;
        dragging = false;
        pressPoint = Cursor.Position;
        pressLocation = Location;
        Capture = true;
    }

    protected override void OnMouseMove(MouseEventArgs args)
    {
        base.OnMouseMove(args);
        if (!pressed) return;
        var cursor = Cursor.Position;
        int dx = cursor.X - pressPoint.X, dy = cursor.Y - pressPoint.Y;
        if (Math.Abs(dx) > SystemInformation.DragSize.Width || Math.Abs(dy) > SystemInformation.DragSize.Height) dragging = true;
        if (!dragging) return;
        facingRight = dx > 0;
        Location = new Point(pressLocation.X + dx, pressLocation.Y + dy);
        clampLocation();
    }

    protected override async void OnMouseUp(MouseEventArgs args)
    {
        base.OnMouseUp(args);
        if (args.Button == MouseButtons.Right) { menu.Show(this, args.Location); return; }
        if (args.Button != MouseButtons.Left || !pressed) return;
        bool clicked = !dragging;
        pressed = false;
        dragging = false;
        Capture = false;
        render();
        if (clicked) await performAction(new { type = "interact", interactionType = "pat" });
    }

    protected override void OnMouseCaptureChanged(EventArgs args)
    {
        base.OnMouseCaptureChanged(args);
        if (!Capture) { pressed = false; dragging = false; }
    }

    private void clampLocation()
    {
        var area = Screen.FromPoint(new Point(Left + Width / 2, Top + Height / 2)).WorkingArea;
        Location = new Point(Math.Max(area.Left, Math.Min(Left, area.Right - Width)), Math.Max(area.Top, Math.Min(Top, area.Bottom - Height)));
    }

    protected override void WndProc(ref Message message)
    {
        if (message.Msg == 0x84 && surface != null)
        {
            long packed = message.LParam.ToInt64();
            var point = PointToClient(new Point((short)(packed & 0xffff), (short)((packed >> 16) & 0xffff)));
            if (point.X >= 0 && point.Y >= 0 && point.X < surface.Width && point.Y < surface.Height && surface.GetPixel(point.X, point.Y).A < 12)
            {
                message.Result = new IntPtr(-1);
                return;
            }
        }
        base.WndProc(ref message);
        if (message.Msg == 0x7e && !closing) clampLocation();
    }

    private void reply(object id, string error)
    {
        Console.WriteLine(serializer.Serialize(new { id = id, ok = error == null, error = error }));
        Console.Out.Flush();
    }

    protected override void OnFormClosed(FormClosedEventArgs args)
    {
        closing = true;
        animation.Stop();
        animation.Dispose();
        if (connection != null) { connection.Cancel(); connection.Dispose(); }
        client.Dispose();
        menu.Dispose();
        foreach (var sprite in sprites.Values) sprite.Dispose();
        bubbleFont.Dispose();
        if (painter != null) painter.Dispose();
        if (surface != null) { surface.Dispose(); surface = null; }
        if (previousBitmap != IntPtr.Zero) selectObject(memoryDc, previousBitmap);
        if (dib != IntPtr.Zero) deleteObject(dib);
        if (memoryDc != IntPtr.Zero) deleteDc(memoryDc);
        base.OnFormClosed(args);
    }
}
