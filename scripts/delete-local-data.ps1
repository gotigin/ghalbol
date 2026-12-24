# Delete selected __APP_LABEL__ local data for __APP_ID__.
# Installed into the app folder by the MSI; Start Menu shortcut runs this.
# Placeholders are replaced by build-msi.sh. Prompts before deleting anything.
# (MSI Settings uninstall uses msi-uninstall-data.js - not this script.)
# Keep this file ASCII: Windows PowerShell 5.1 reads BOM-less scripts as ANSI.
$ErrorActionPreference = "Stop"

$DataRoot = Join-Path $env:LOCALAPPDATA "com.ghalbol\data"
if ("__APP_ID__" -eq "com.ghalbol") {
    $DataShown = $DataRoot
    $items = @(Get-ChildItem -LiteralPath $DataRoot -Force -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -notlike "com.ghalbol.*" })
} else {
    $DataShown = Join-Path $DataRoot "__APP_ID__"
    $items = @(Get-Item -LiteralPath $DataShown -Force -ErrorAction SilentlyContinue)
}

Write-Host "__APP_LABEL__ local data:"
Write-Host "  $DataShown"
Write-Host ""
if ($items.Count -eq 0) {
    Write-Host "No local data found - nothing to delete."
    Write-Host ""
    Write-Host "Press Enter to close this window..."
    try { [void][Console]::ReadLine() } catch { Read-Host | Out-Null }
    exit 0
}

$PromptScript = Join-Path $PSScriptRoot "windows-wipe-prompt.ps1"
if (-not (Test-Path $PromptScript)) {
    Write-Error "Missing windows-wipe-prompt.ps1 beside this script."
    exit 1
}
. $PromptScript
$wipe = Get-GhalbolWipeConfirm -AppLabel "__APP_LABEL__" -DataDir $DataShown
if (-not $wipe) {
    Write-Host "Cancelled. Nothing was deleted."
    Write-Host ""
    Write-Host "Press Enter to close this window..."
    try { [void][Console]::ReadLine() } catch { Read-Host | Out-Null }
    exit 0
}

$items | Remove-Item -Recurse -Force
Write-Host "Data deleted."
Write-Host ""
Write-Host "Press Enter to close this window..."
try { [void][Console]::ReadLine() } catch { Read-Host | Out-Null }
