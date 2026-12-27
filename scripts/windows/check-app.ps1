<#
.SYNOPSIS
  Start the GhalBol Store package on a test machine and look at what it does.

.DESCRIPTION
  Installs the unpacked .msix (developer mode, so no signature), starts the app three times (from
  the menu twice, once by an invitation link) and checks that one copy runs. Then puts a made-up
  account file in its place and checks that the start asks for the password with a notice.

  Only for a machine that has no GhalBol account: .github/workflows/packages.yml runs it.
  Keep this file ASCII: Windows PowerShell 5.1 reads BOM-less scripts as ANSI.
#>
param(
  [Parameter(Mandatory)][string]$Package,
  [Parameter(Mandatory)][string]$PictureDir
)
$ErrorActionPreference = 'Stop'
$data = Join-Path $env:LOCALAPPDATA 'com.ghalbol\data'
$account = Join-Path $data 'keystore_v1.json'
if (Test-Path $account) { throw "There is a GhalBol account on this computer: $account" }
New-Item -ItemType Directory -Force -Path $PictureDir | Out-Null

function Save-Screen([string]$Name) {
  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $area = [Windows.Forms.SystemInformation]::VirtualScreen
  $picture = New-Object Drawing.Bitmap $area.Width, $area.Height
  $pen = [Drawing.Graphics]::FromImage($picture)
  try { $pen.CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size) } catch { Write-Host "no picture: $_" }
  $picture.Save((Join-Path $PictureDir "$Name.png"))
}
function Get-Copies { @(Get-Process -Name 'ghalbol-app' -ErrorAction SilentlyContinue) }
# Starts the app inside its package and returns the file with what it writes.
function Start-InPackage {
  $text = Join-Path $env:TEMP 'packaged.txt'
  $exe = Join-Path $layout 'ghalbol-app.exe'
  Set-Content $text ''
  Invoke-CommandInDesktopPackage -PackageFamilyName $app.Split('!')[0] -AppId 'App' -Command 'cmd.exe' -Args "/c `"$exe 2>> $text`"" | Out-Null
  return $text
}
# What a wrong number of copies needs to be understood.
function Show-Copies {
  $ErrorActionPreference = 'Continue'
  Get-CimInstance Win32_Process -Filter "Name = 'ghalbol-app.exe'" | ForEach-Object {
    $who = (Invoke-CimMethod -InputObject $_ -MethodName GetOwner).User
    Write-Host "$($_.ProcessId) by $who, session $($_.SessionId), parent $($_.ParentProcessId), since $($_.CreationDate.ToString('HH:mm:ss')): $($_.CommandLine)"
  }
  Write-Host "now $(Get-Date -Format 'HH:mm:ss'), pipes: $([IO.Directory]::GetFiles('\\.\pipe\') -match 'ghalbol')"
  foreach ($copy in Get-Copies) { Write-Host "$($copy.Id) answers: $($copy.Responding), window '$($copy.MainWindowTitle)'" }
  # One more, to read what it writes.
  $text = Start-InPackage
  Start-Sleep -Seconds 20
  Get-Content $text | Out-String | Write-Host
  Write-Host "20 seconds later: $((Get-Copies).Id -join ', ')"
}
function Assert-OneCopy([string]$After) {
  Start-Sleep -Seconds 12
  $copies = Get-Copies
  Write-Host "after ${After}: $($copies.Count) running, id $($copies.Id -join ', ')"
  Save-Screen $After.Replace(' ', '-')
  if ($copies.Count -ne 1) {
    Show-Copies
    throw "expected one running copy after $After"
  }
  # Without a window it stopped before it began, for example at a missing DLL.
  Write-Host "window '$($copies[0].MainWindowTitle)'"
  if (-not $copies[0].MainWindowTitle) {
    Show-Copies
    throw "no window after $After"
  }
  return $copies[0].Id
}

$unlock = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock'
New-Item -Path $unlock -Force | Out-Null
Set-ItemProperty -Path $unlock -Name AllowDevelopmentWithoutDevLicense -Value 1 -Type DWord

$layout = Join-Path $env:TEMP 'ghalbol-layout'
Remove-Item $layout -Recurse -Force -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::ExtractToDirectory((Resolve-Path $Package).Path, $layout)
$manifest = Join-Path $layout 'AppxManifest.xml'
$name = ([xml](Get-Content $manifest)).Package.Identity.Name
Get-AppxPackage -Name $name | Remove-AppxPackage
Add-AppxPackage -Register $manifest
$app = "$((Get-AppxPackage -Name $name).PackageFamilyName)!App"
Write-Host "installed: $app"

try {
  # The program without its package, to see what it writes.
  $exe = Join-Path $layout 'ghalbol-app.exe'
  $running = Start-Process $exe -PassThru -RedirectStandardError "$env:TEMP\first.txt"
  Start-Sleep -Seconds 10
  $clock = [Diagnostics.Stopwatch]::StartNew()
  $second = Start-Process $exe -ArgumentList 'ghalbol://connect/test' -PassThru -RedirectStandardError "$env:TEMP\second.txt"
  $ended = $second.WaitForExit(20000)
  Write-Host "second start ended: $ended after $($clock.ElapsedMilliseconds) ms"
  Get-Content "$env:TEMP\first.txt", "$env:TEMP\second.txt" | Select-String '\[start\]|\[notice\]|D3D11|panic' -Context 0, 2 | Out-String | Write-Host
  if (-not $ended -or $running.HasExited) { throw 'the second start must end, and the first stay' }
  if (-not (Select-String -Path "$env:TEMP\first.txt" -Pattern 'started again, for an invitation' -Quiet)) { throw 'the link did not reach the first copy' }
  $running | Stop-Process -Force
  Start-Sleep -Seconds 1

  Start-Process "shell:AppsFolder\$app"
  $first = Assert-OneCopy 'the first start'
  Start-Process "shell:AppsFolder\$app"
  if ((Assert-OneCopy 'the second start') -ne $first) { throw 'the first copy did not stay' }
  Start-Process 'ghalbol://connect/test'
  if ((Assert-OneCopy 'an invitation link') -ne $first) { throw 'the first copy did not stay' }

  # Closed and started again at once: the new copy waits for the old one.
  (Get-Process -Id $first).CloseMainWindow() | Out-Null
  New-Item -ItemType Directory -Force -Path $data | Out-Null
  Set-Content -Path $account -Value '{}'
  Start-Process "shell:AppsFolder\$app"
  if ((Assert-OneCopy 'closing and starting') -eq $first) { throw 'the first copy did not close' }

  # The notice that asks for the password. The window takes it away as soon as it has the focus,
  # so the app itself says that Windows took it.
  Get-Copies | Stop-Process -Force
  Start-Sleep -Seconds 1
  $text = Start-InPackage
  Start-Sleep -Seconds 12
  $notices = @(Get-Content $text | Select-String '\[notice\]')
  Write-Host "notices: $notices"
  if (-not ($notices -match 'shown: Unlock') -or ($notices -match 'not shown|not be heard')) {
    Get-Content $text | Out-String | Write-Host
    throw 'no notice asks for the password'
  }
} finally {
  Get-Copies | Stop-Process -Force
  Remove-Item $account -ErrorAction SilentlyContinue
  Get-AppxPackage -Name $name | Remove-AppxPackage
}
Write-Host 'OK'
