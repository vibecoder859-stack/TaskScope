param(
    [Parameter(Mandatory)][string]$Exe,
    [int]$Seconds = 60,
    [int]$Warmup = 10,
    [string]$Csv,
    [switch]$Modules,
    [int]$ExistingId,
    [switch]$CycleTabs
)
$ErrorActionPreference = "Stop"
if (-not ("TaskScopeMetrics" -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class TaskScopeMetrics {
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int Left,Top,Right,Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    struct Point { public int X,Y; }
    [DllImport("user32.dll")]
    static extern bool GetClientRect(IntPtr hwnd,out Rect rect);
    [DllImport("user32.dll")]
    static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")]
    static extern IntPtr WindowFromPoint(Point pt);
    [DllImport("user32.dll")]
    static extern bool ClientToScreen(IntPtr hwnd,ref Point pt);
    [DllImport("user32.dll")]
    static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    public static string Size(IntPtr hwnd) {
        if (IsIconic(hwnd)) return "Minimized";
        var old = SetThreadDpiAwarenessContext((IntPtr)(-4));
        try {
            Rect r;
            return GetClientRect(hwnd,out r) ? r.Right+"x"+r.Bottom : "Unknown";
        } finally { SetThreadDpiAwarenessContext(old); }
    }
    [DllImport("user32.dll")]
    static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")]
    static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")]
    static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32.dll")]
    static extern uint GetPixel(IntPtr dc, int x, int y);
    public static int SelectedTab(IntPtr hwnd) {
        // OpenGL windows can lack a readable client DC. Probe only the
        // seven sidebar pixels that belong to this visible test window.
        var old = SetThreadDpiAwarenessContext((IntPtr)(-4));
        double scale = GetDpiForWindow(hwnd)/96.0;
        var dc = GetDC(IntPtr.Zero);
        try {
            for (int i=0; i<7; i++) {
                var pt = new Point { X=(int)(19*scale), Y=(int)((102+42*i)*scale) };
                if (!ClientToScreen(hwnd, ref pt) || WindowFromPoint(pt)!=hwnd) continue;
                uint pixel = GetPixel(dc, pt.X, pt.Y);
                int r=(int)(pixel&255), g=(int)(pixel>>8&255), b=(int)(pixel>>16&255);
                if (Math.Abs(r-24)<=4 && Math.Abs(g-58)<=4 && Math.Abs(b-60)<=4) return i;
            }
            return -1;
        } finally { ReleaseDC(IntPtr.Zero,dc); SetThreadDpiAwarenessContext(old); }
    }
    [DllImport("user32.dll", SetLastError=true)]
    static extern bool PostMessageW(IntPtr hwnd, uint message, IntPtr wparam, IntPtr lparam);
    public static void Tab(IntPtr hwnd, int tab) {
        double scale = GetDpiForWindow(hwnd)/96.0;
        int x = (int)(85*scale), y = (int)((102+42*tab)*scale);
        var xy = (IntPtr)((y<<16)|x);
        if (!PostMessageW(hwnd, 0x200, IntPtr.Zero, xy) ||
            !PostMessageW(hwnd, 0x201, (IntPtr)1, xy) ||
            !PostMessageW(hwnd, 0x202, IntPtr.Zero, xy))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Counters {
        public uint cb, faults;
        public ulong peakWS, ws, peakPaged, paged, peakNonPaged, nonPaged,
                     pageFile, peakPageFile, privateBytes, privateWS, sharedCommit;
    }
    [DllImport("psapi.dll", SetLastError=true)]
    static extern bool GetProcessMemoryInfo(IntPtr process, ref Counters counters, uint size);
    
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern IntPtr OpenProcess(uint access, bool inherit, int id);
    [DllImport("kernel32.dll")]
    static extern bool CloseHandle(IntPtr handle);
    public static ulong[] Read(int id) {
        var handle = OpenProcess(0x1000, false, id);
        try {
        var c = new Counters();
        c.cb = (uint)Marshal.SizeOf(c);
        if (!GetProcessMemoryInfo(handle, ref c, c.cb))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return new ulong[]{c.privateWS, c.ws, c.privateBytes, c.peakWS, c.peakPageFile};
        } finally { CloseHandle(handle); }
    }
}
'@
}
$path = (Resolve-Path -LiteralPath $Exe).Path
if (!$ExistingId -and [IO.Path]::GetFileName($path) -ieq 'taskmgr.exe' -and (Get-Process -Name taskmgr -ErrorAction SilentlyContinue)) {
    throw 'Task Manager is already running. No existing window will be touched.'
}
$p = if ($ExistingId) { Get-Process -Id $ExistingId } else { Start-Process -FilePath $path -PassThru }
try {
    Start-Sleep -Seconds $Warmup
    $p.Refresh()
    if ($p.HasExited -and $path -ieq "$env:SystemRoot\System32\Taskmgr.exe" -and !$ExistingId) {
        # The Windows launcher can exit and hand off to a different PID.
        $native = @(Get-Process -Name Taskmgr | Where-Object { $_.SessionId -eq (Get-Process -Id $PID).SessionId })
        if ($native.Count -ne 1) { throw 'Could not identify the Task Manager window.' }
        $p = $native[0]
    }
    if ($p.HasExited -or !$p.MainWindowHandle) { throw "No live main window for $path" }
    if ($CycleTabs -and ($ExistingId -or $p.MainWindowTitle -ne "TaskScope · Task Manager")) {
        throw 'Tab cycling is only for a newly launched TaskScope window.'
    }
    $p | Select-Object Id,ProcessName,MainWindowTitle,Responding,SessionId | Format-Table
    $cpu = $p.TotalProcessorTime.TotalMilliseconds
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $rows = for ($i=1; $i -le $Seconds; $i++) {
        if ($CycleTabs -and ($i-1)%3 -eq 0) {
            [TaskScopeMetrics]::Tab($p.MainWindowHandle, [int](($i-1)/3)%7)
        }
        Start-Sleep -Milliseconds ([Math]::Max(0,1000*$i-$clock.ElapsedMilliseconds))
        $p.Refresh()
        $m = [TaskScopeMetrics]::Read($p.Id)
        [pscustomobject]@{
            TimeS = $clock.Elapsed.TotalSeconds
            CpuMs = $p.TotalProcessorTime.TotalMilliseconds - $cpu
            PrivateWS = $m[0]/1MB
            WS = $m[1]/1MB
            Commit = $m[2]/1MB
            PeakWS = $m[3]/1MB
            PeakCommit = $m[4]/1MB
            Threads = $p.Threads.Count
            Handles = $p.HandleCount
            ClientSize = [TaskScopeMetrics]::Size($p.MainWindowHandle)
            SelectedTab = if ($CycleTabs) { [TaskScopeMetrics]::SelectedTab($p.MainWindowHandle) }
        }
    }
    if ($Csv) { $rows | Export-Csv -LiteralPath $Csv }
    $last = $rows[-1]
    'CPU {0:F3} ms/s, {1:F4}% of {2} logical processors' -f ($last.CpuMs/$last.TimeS), ($last.CpuMs/$last.TimeS/10/[Environment]::ProcessorCount), [Environment]::ProcessorCount
    $rows | Measure-Object -Property PrivateWS,WS,Commit,PeakWS,PeakCommit,Threads,Handles -Average -Minimum -Maximum | Format-Table Property,Average,Minimum,Maximum
    if ($Modules) { ($p.Modules | ForEach-Object ModuleName) -join ' ' }
} finally {
    $p.Refresh()
    if (!$ExistingId -and !$p.HasExited -and $p.MainWindowHandle) {
        [void]$p.CloseMainWindow()
        if (!$p.WaitForExit(4000)) { Write-Warning "Window $($p.Id) remains open" }
    }
}

