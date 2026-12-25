# Gives a Windows runner a clear desktop. Windows 11 starts behind the first-run privacy page, with
# the Start menu open under it. The page is turned off with its own policy, without answering it.
# Only for throwaway machines.
$ErrorActionPreference = "Continue"
Add-Type -AssemblyName System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Front {
  [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  public static uint Pid() { uint p; GetWindowThreadProcessId(GetForegroundWindow(), out p); return p; }
}
"@
function InFront { (Get-Process -Id ([Front]::Pid()) -ErrorAction SilentlyContinue).ProcessName }

$policy = "HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE"
New-Item -Path $policy -Force | Out-Null
Set-ItemProperty -Path $policy -Name DisablePrivacyExperience -Value 1 -Type DWord
# Something on the runner starts "wsl.exe --update" every 30 seconds, and its window takes the keys of
# whatever is in front: Windows starts a program that ends at once in its place.
$wsl = "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\wsl.exe"
New-Item -Path $wsl -Force | Out-Null
Set-ItemProperty -Path $wsl -Name Debugger -Value "$env:SystemRoot\System32\systray.exe"
$quiet = 0
foreach ($i in 1..30) {
    $before = InFront
    $did = @()
    Get-Process WWAHost -ErrorAction SilentlyContinue | ForEach-Object { $did += "first-run page"; $_ | Stop-Process -Force }
    Get-CimInstance Win32_Process -Filter "Name = 'wsl.exe'" | Where-Object CommandLine -match "--update" |
        ForEach-Object {
            $did += "WSL update"; Stop-Process -Id $_.ProcessId -Force
        }
    if ($before -in "SearchHost", "StartMenuExperienceHost") { $did += "Start menu"; [Windows.Forms.SendKeys]::SendWait("{ESC}") }
    if ($did) { "closed: $($did -join ', ')"; $quiet = 0 } else { $quiet++ }
    # The Start menu comes some seconds after the shell.
    if ($quiet -ge 10) { break }
    Start-Sleep 1
}
(New-Object -ComObject Shell.Application).MinimizeAll()
Start-Sleep 1
"in front: $(InFront)"
$v = Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion"
"$($v.EditionID) $($v.DisplayVersion) build $($v.CurrentBuild).$($v.UBR)"
exit 0
