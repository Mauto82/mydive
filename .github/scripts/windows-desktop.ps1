# Windows 11 runners start behind the first-run privacy page, which covers the desktop. Turn that
# page off with its own policy, without answering it, and close it. Only for throwaway machines.
$ErrorActionPreference = "Continue"
$policy = "HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE"
New-Item -Path $policy -Force | Out-Null
Set-ItemProperty -Path $policy -Name DisablePrivacyExperience -Value 1 -Type DWord
foreach ($i in 1..10) {
    $page = Get-Process WWAHost -ErrorAction SilentlyContinue
    if ($page) { "closing the first-run page (try $i)"; $page | Stop-Process -Force }
    Start-Sleep 2
    if (-not (Get-Process WWAHost -ErrorAction SilentlyContinue) -and $i -ge 3) { break }
}
if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { "starting the shell"; Start-Process explorer; Start-Sleep 5 }
"windows on screen:"
Get-Process | Where-Object MainWindowTitle | ForEach-Object { "  $($_.ProcessName): $($_.MainWindowTitle)" }
$v = Get-ItemProperty "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion"
"$($v.EditionID) $($v.DisplayVersion) build $($v.CurrentBuild).$($v.UBR)"
exit 0
