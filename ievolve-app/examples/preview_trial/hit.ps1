# Probe only the trial's own client area. Do not capture the screen or move the pointer.
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class TrialHit {
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X, Y; }
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern IntPtr ChildWindowFromPointEx(IntPtr h, Point p, uint skip);
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out Rect r);
    public static int Check(long id, uint owner) {
        var h = new IntPtr(id);
        uint pid;
        if (GetWindowThreadProcessId(h, out pid) == 0 || owner != pid) throw new Exception("Missing trial window");
        Rect rect;
        if (!GetClientRect(h, out rect)) throw new Exception("Missing client area");
        var x = rect.Right / 4;
        var y = rect.Bottom / 4;
        var main = ChildWindowFromPointEx(h, new Point { X=x, Y=y }, 1);
        var pane = ChildWindowFromPointEx(h, new Point { X=3*x, Y=3*y }, 1);
        var overlap = ChildWindowFromPointEx(h, new Point { X=3*x, Y=y }, 1);
        foreach (var child in new[] { main, pane, overlap }) {
            if (child == IntPtr.Zero || child == h) throw new Exception("Missing webview");
        }
        if (main == pane || (overlap != main && overlap != pane)) throw new Exception("Ambiguous pane");
        return overlap == main ? 1 : 0;
    }
}
'@
[TrialHit]::Check($env:TRIAL_HWND, $env:TRIAL_OWNER)
