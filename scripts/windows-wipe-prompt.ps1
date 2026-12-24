# Shared Windows UI: one dialog for Ghal Bol local-data wipe.
# Dot-source and call: $wipe = Get-GhalbolWipeConfirm -AppLabel "Ghal Bol" -DataDir $path
# Returns $true only when the owner ticks delete and confirms.
# Used by MSI Start Menu "Delete local data" (via delete-local-data.ps1).

function Get-GhalbolWipeConfirm {
    param(
        [Parameter(Mandatory = $true)][string]$AppLabel,
        [Parameter(Mandatory = $true)][string]$DataDir
    )

    Add-Type -AssemblyName System.Windows.Forms | Out-Null
    Add-Type -AssemblyName System.Drawing | Out-Null

    $form = New-Object System.Windows.Forms.Form
    $form.Text = "Uninstall $AppLabel - local data"
    $form.Size = New-Object System.Drawing.Size(520, 240)
    $form.StartPosition = "CenterScreen"
    $form.FormBorderStyle = "FixedDialog"
    $form.MaximizeBox = $false
    $form.MinimizeBox = $false
    $form.TopMost = $true

    $label = New-Object System.Windows.Forms.Label
    $label.Location = New-Object System.Drawing.Point(16, 12)
    $label.Size = New-Object System.Drawing.Size(470, 72)
    $label.Text = "Local data for $AppLabel is on this computer.`r`n$DataDir`r`nIt holds your identity, contacts and chats. Deleting it cannot be undone. Leave the box unchecked to keep everything."
    $form.Controls.Add($label)

    $cb = New-Object System.Windows.Forms.CheckBox
    $cb.Location = New-Object System.Drawing.Point(20, 96)
    $cb.Size = New-Object System.Drawing.Size(460, 32)
    $cb.Text = "Delete identity, contacts and chats"
    $form.Controls.Add($cb)

    $ok = New-Object System.Windows.Forms.Button
    $ok.Text = "Continue"
    $ok.Location = New-Object System.Drawing.Point(280, 150)
    $ok.Size = New-Object System.Drawing.Size(100, 28)
    $ok.DialogResult = [System.Windows.Forms.DialogResult]::OK
    $form.Controls.Add($ok)
    $form.AcceptButton = $ok

    $cancel = New-Object System.Windows.Forms.Button
    $cancel.Text = "Keep all data"
    $cancel.Location = New-Object System.Drawing.Point(390, 150)
    $cancel.Size = New-Object System.Drawing.Size(100, 28)
    $cancel.DialogResult = [System.Windows.Forms.DialogResult]::Cancel
    $form.Controls.Add($cancel)
    $form.CancelButton = $cancel

    $result = $form.ShowDialog()
    $form.Dispose()
    if ($result -ne [System.Windows.Forms.DialogResult]::OK) {
        return $false
    }
    return [bool]$cb.Checked
}
