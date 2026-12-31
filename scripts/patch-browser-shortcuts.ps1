[CmdletBinding(SupportsShouldProcess = $true)]
param()

$requiredFlags = @(
    "--disable-features=CalculateNativeWinOcclusion",
    "--disable-backgrounding-occluded-windows",
    "--disable-background-timer-throttling",
    "--disable-renderer-backgrounding"
)

$locations = @(
    "$env:USERPROFILE\Desktop",
    "$env:APPDATA\Microsoft\Windows\Start Menu\Programs",
    "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"
)

$shell = New-Object -ComObject WScript.Shell
$matched = 0
$updated = 0

foreach ($dir in $locations) {
    if (-not (Test-Path $dir)) { continue }
    $links = Get-ChildItem -Path $dir -Filter "*.lnk" -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match "Opera|Edge|Chrome" }

    foreach ($lnk in $links) {
        $matched++
        $sc = $shell.CreateShortcut($lnk.FullName)
        $existing = if ($sc.Arguments) { $sc.Arguments.Trim() } else { "" }
        $missing = $requiredFlags | Where-Object { $existing -notlike "*$_*" }

        if ($missing.Count -eq 0) {
            Write-Host "OK (already configured): $($lnk.FullName)"
            continue
        }

        $nextArgs = ($existing + " " + ($missing -join " ")).Trim()
        if ($PSCmdlet.ShouldProcess($lnk.FullName, "Append flags: $($missing -join ' ')")) {
            $sc.Arguments = $nextArgs
            $sc.Save()
            $updated++
            Write-Host "UPDATED: $($lnk.FullName)"
        }
    }
}

Write-Host "Done. Scanned $matched browser shortcut(s); updated $updated."
