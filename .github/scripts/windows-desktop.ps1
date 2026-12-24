# Gives a Windows runner a clear desktop. Windows 11 starts behind the first-run privacy page, with
# the Start menu open under it, and a window that offers to update WSL comes a little later. The page
# is turned off with its own policy, without answering it. Only for throwaway machines.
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
# WSL off, by its own policy, so that it has nothing to offer.
New-Item -Path "HKLM:\SOFTWARE\Policies\WSL" -Force | Out-Null
foreach ($name in "AllowWSL", "AllowInboxWSL") {
    Set-ItemProperty -Path "HKLM:\SOFTWARE\Policies\WSL" -Name $name -Value 0 -Type DWord
}
$quiet = 0
foreach ($i in 1..30) {
    $before = InFront
    $did = @()
    Get-Process WWAHost -ErrorAction SilentlyContinue | ForEach-Object { $did += "first-run page"; $_ | Stop-Process -Force }
    Get-CimInstance Win32_Process -Filter "Name = 'wsl.exe'" | Where-Object CommandLine -match "--update" |
        ForEach-Object {
            $by = (Get-Process -Id $_.ParentProcessId -ErrorAction SilentlyContinue).ProcessName
            $did += "WSL update, started by $by"; Stop-Process -Id $_.ProcessId -Force
        }
    if ($before -in "SearchHost", "StartMenuExperienceHost") { $did += "Start menu"; [Windows.Forms.SendKeys]::SendWait("{ESC}") }
    if ($did) { "closed: $($did -join ', ')"; $quiet = 0 } else { $quiet++ }
    # The WSL window comes some seconds after the shell.
    if ($quiet -ge 10) { break }
    Start-Sleep 1
}
# That window can come back minutes later, in the middle of a task.
$log = "$env:RUNNER_TEMP\wsl.log"
$watch = 'foreach ($i in 1..7200) { Get-CimInstance Win32_Process -Filter "Name = ''wsl.exe''" | ' +
    'ForEach-Object { $p = Get-CimInstance Win32_Process -Filter "ProcessId = $($_.ParentProcessId)"; ' +
    'Add-Content "LOG" "$(Get-Date -Format T) $($_.CommandLine) <- $($p.Name) $($p.CommandLine)"; ' +
    'if ($_.CommandLine -match "--update") { Stop-Process -Id $_.ProcessId -Force } }; Start-Sleep -Milliseconds 500 }'
$watch = $watch.Replace("LOG", $log)
Start-Process powershell -WindowStyle Hidden -ArgumentList "-NoProfile", "-EncodedCommand",
    ([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($watch)))
(New-Object -ComObject Shell.Application).MinimizeAll()
Start-Sleep 1
"in front: $(InFront)"
$v = Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion"
"$($v.EditionID) $($v.DisplayVersion) build $($v.CurrentBuild).$($v.UBR)"
exit 0
