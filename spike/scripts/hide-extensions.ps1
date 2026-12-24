# File Explorer hides the extensions again, the way Windows comes. Written in the registry alone, the
# change does not reach the File Explorer that is running.
Add-Type -Namespace Win -Name Shell -MemberDefinition @'
[DllImport("shell32.dll")] public static extern void SHGetSetSettings(byte[] state, uint mask, bool set);
'@
$showExtensions = 2
$state = New-Object byte[] 64
[Win.Shell]::SHGetSetSettings($state, $showExtensions, $true)
$now = New-Object byte[] 64
[Win.Shell]::SHGetSetSettings($now, $showExtensions, $false)
if ($now[0] -band 2) { Write-Error "the extensions are still shown"; exit 1 }
