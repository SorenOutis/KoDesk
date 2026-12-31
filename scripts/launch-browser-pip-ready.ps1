param(
    [ValidateSet("opera", "edge", "chrome")]
    [string]$Browser = "opera",
    [switch]$Restart
)

$flags = "--disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows --disable-background-timer-throttling --disable-renderer-backgrounding"

$candidates = switch ($Browser) {
    "opera" {
        @(
            "$env:LOCALAPPDATA\Programs\Opera GX\opera.exe",
            "$env:LOCALAPPDATA\Programs\Opera\opera.exe"
        )
    }
    "edge" {
        @(
            "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            "C:\Program Files\Microsoft\Edge\Application\msedge.exe"
        )
    }
    "chrome" {
        @(
            "C:\Program Files\Google\Chrome\Application\chrome.exe",
            "C:\Program Files (x86)\Google\Chrome\Application\chrome.exe"
        )
    }
}

$exe = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) {
    Write-Error "Could not find executable for '$Browser'."
    exit 1
}

$procName = [System.IO.Path]::GetFileNameWithoutExtension($exe)
if ($Restart) {
    Write-Host "Closing running $procName processes..."
    Get-Process -Name $procName -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
}

Write-Host "Launching $exe with KoDesk occlusion-free flags..."
Start-Process -FilePath $exe -ArgumentList $flags
