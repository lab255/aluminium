# Minimise the hosted Windows runner's own top-level windows before the
# native Win32 suites, and log every visible top-level window found, so a
# change in what the runner image leaves on the desktop is easy to see.
#
# The windows-2025 image started leaving a Windows Terminal window
# ("hosted-compute-agent") on the desktop, over the point where the
# conformance toolbar scene clicks. The test driver puts its own window in
# front before pointer input and names any window still over the point;
# this keeps the desktop clear as well. The shell's own windows (taskbar,
# desktop) and cloaked windows are logged and left alone.

$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class RunnerWindows {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr hwnd, int index);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hwnd, int cmd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out int value, int size);

    public static List<IntPtr> Visible() {
        var found = new List<IntPtr>();
        EnumWindows((h, _) => { if (IsWindowVisible(h)) found.Add(h); return true; }, IntPtr.Zero);
        return found;
    }

    public static string Class(IntPtr h) { var b = new StringBuilder(256); GetClassNameW(h, b, b.Capacity); return b.ToString(); }
    public static string Title(IntPtr h) { var b = new StringBuilder(512); GetWindowTextW(h, b, b.Capacity); return b.ToString(); }
    public static uint Pid(IntPtr h) { uint pid; GetWindowThreadProcessId(h, out pid); return pid; }
    public static RECT Rect(IntPtr h) { RECT r; GetWindowRect(h, out r); return r; }
    public static bool Topmost(IntPtr h) { return (GetWindowLongW(h, -20) & 0x8) != 0; }
    public static bool Cloaked(IntPtr h) { int v; return DwmGetWindowAttribute(h, 14, out v, 4) == 0 && v != 0; }
}
'@

# The shell's windows: the taskbars and the desktop.
$shell = @('Shell_TrayWnd', 'Shell_SecondaryTrayWnd', 'Progman', 'WorkerW')

function Describe([IntPtr]$h) {
    $pid_ = [RunnerWindows]::Pid($h)
    $process = (Get-Process -Id $pid_ -ErrorAction SilentlyContinue).ProcessName
    $r = [RunnerWindows]::Rect($h)
    '0x{0:X} pid {1} ({2}) class "{3}" title "{4}" rect ({5},{6})-({7},{8}){9}{10}{11}' -f `
        $h.ToInt64(), $pid_, $process, [RunnerWindows]::Class($h), [RunnerWindows]::Title($h),
        $r.Left, $r.Top, $r.Right, $r.Bottom,
        $(if ([RunnerWindows]::Topmost($h)) { ' topmost' } else { '' }),
        $(if ([RunnerWindows]::Cloaked($h)) { ' cloaked' } else { '' }),
        $(if ([RunnerWindows]::IsIconic($h)) { ' minimised' } else { '' })
}

Write-Output "Foreground: $(Describe ([RunnerWindows]::GetForegroundWindow()))"
Write-Output 'Visible top-level windows, top first:'
$minimised = 0
foreach ($h in [RunnerWindows]::Visible()) {
    $line = Describe $h
    $class = [RunnerWindows]::Class($h)
    if ($shell -contains $class -or [RunnerWindows]::Cloaked($h) -or [RunnerWindows]::IsIconic($h)) {
        Write-Output "  left alone: $line"
        continue
    }
    # SW_MINIMIZE, asynchronously so a hung window cannot stall the step.
    [void][RunnerWindows]::ShowWindowAsync($h, 6)
    $minimised++
    Write-Output "  minimised:  $line"
}
Start-Sleep -Milliseconds 500
Write-Output "Minimised $minimised window(s). Visible and not minimised afterwards:"
foreach ($h in [RunnerWindows]::Visible()) {
    if (-not [RunnerWindows]::IsIconic($h)) { Write-Output "  $(Describe $h)" }
}
