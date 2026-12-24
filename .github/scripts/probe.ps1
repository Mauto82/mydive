Add-Type @"
using System; using System.Runtime.InteropServices;
public static class W {
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
}
"@
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
function Front { $p = 0; [void][W]::GetWindowThreadProcessId([W]::GetForegroundWindow(), [ref]$p); (Get-Process -Id $p -ErrorAction SilentlyContinue).ProcessName }
function Shot($n) { $b = New-Object Drawing.Bitmap 1024, 768; [Drawing.Graphics]::FromImage($b).CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save("$PWD\probe\$n.png") }
function Trace($what, $secs) {
  $t = [Diagnostics.Stopwatch]::StartNew(); $last = ""
  while ($t.Elapsed.TotalSeconds -lt $secs) {
    $n = Get-Process notepad -ErrorAction SilentlyContinue
    $now = "front=$(Front) notepad=$(if ($n) { 'running, window: ' + ($n | % MainWindowTitle) } else { 'no' })"
    if ($now -ne $last) { "PROBE $what {0,5:n1}s $now" -f $t.Elapsed.TotalSeconds; $last = $now }
    Start-Sleep -Milliseconds 200
  }
}
mkdir probe | Out-Null
Get-Process WWAHost -ErrorAction SilentlyContinue | Stop-Process -Force
Trace "uncovered" 15; Shot 1-uncovered
Get-CimInstance Win32_Process | ? { $_.Name -match "wsl|WindowsTerminal|conhost|cmd|OpenConsole" } | % { "PROBE process $($_.Name) $($_.CommandLine)" }
Start-Process "shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"
Trace "first" 25; Shot 2-first
Stop-Process -Name notepad -Force -ErrorAction SilentlyContinue
[Windows.Forms.SendKeys]::SendWait("^{ESC}"); Trace "start-key" 3; Shot 3-start
Start-Process "shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"
Trace "over-start" 12; Shot 4-over-start
[Windows.Forms.SendKeys]::SendWait("{ESC}"); Trace "escape" 3; Shot 5-escape
exit 0
