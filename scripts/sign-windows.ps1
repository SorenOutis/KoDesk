param(
    [string[]]$Files = @()
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($Files.Count -eq 0) {
    $candidates = @()
    $exe = Join-Path $PSScriptRoot '..\src-tauri\target\release\kodesk.exe'
    if (Test-Path $exe) {
        $candidates += (Resolve-Path $exe).Path
    }
    $nsisDir = Join-Path $PSScriptRoot '..\src-tauri\target\release\bundle\nsis'
    if (Test-Path $nsisDir) {
        $candidates += Get-ChildItem -Path $nsisDir -Filter 'KoDesk_*_x64-setup.exe' | ForEach-Object { $_.FullName }
    }
    $Files = $candidates
}

if ($Files.Count -eq 0) {
    Write-Host 'No release binaries found to sign.'
    exit 0
}

$certBase64 = $env:WINDOWS_CERT_BASE64
$certPfxPath = $env:WINDOWS_CERT_PFX_PATH
$certPassword = $env:WINDOWS_CERT_PASSWORD
$timestampUrl = if ($env:WINDOWS_TIMESTAMP_URL) { $env:WINDOWS_TIMESTAMP_URL } else { 'http://timestamp.digicert.com' }

if (-not $certBase64 -and -not $certPfxPath) {
    Write-Host 'Skipping Windows code signing: neither WINDOWS_CERT_BASE64 nor WINDOWS_CERT_PFX_PATH is set.'
    exit 0
}

$tempPfx = $null
try {
    if ($certBase64) {
        $tempPfx = Join-Path ([System.IO.Path]::GetTempPath()) ("kodesk-sign-" + [Guid]::NewGuid().ToString('N') + '.pfx')
        [System.IO.File]::WriteAllBytes($tempPfx, [Convert]::FromBase64String($certBase64))
        $pfxToUse = $tempPfx
    } else {
        if (-not (Test-Path $certPfxPath)) {
            throw "Certificate file not found: $certPfxPath"
        }
        $pfxToUse = (Resolve-Path $certPfxPath).Path
    }

    $signtool = Get-Command signtool.exe -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Source
    if (-not $signtool) {
        $sdkRoots = @('C:\Program Files (x86)\Windows Kits\10\bin')
        foreach ($root in $sdkRoots) {
            if (Test-Path $root) {
                $found = Get-ChildItem -Path $root -Recurse -Filter 'signtool.exe' -ErrorAction SilentlyContinue |
                    Where-Object { $_.FullName -match '\\x64\\signtool\.exe$' } |
                    Sort-Object FullName -Descending |
                    Select-Object -First 1
                if ($found) {
                    $signtool = $found.FullName
                    break
                }
            }
        }
    }

    if (-not $signtool) {
        throw 'signtool.exe not found. Install the Windows 10/11 SDK or add signtool.exe to PATH.'
    }

    foreach ($file in $Files) {
        if (-not (Test-Path $file)) {
            throw "File to sign not found: $file"
        }
        Write-Host "Signing $file ..."
        $args = @(
            'sign',
            '/fd', 'sha256',
            '/tr', $timestampUrl,
            '/td', 'sha256',
            '/f', $pfxToUse
        )
        if ($certPassword) {
            $args += @('/p', $certPassword)
        }
        $args += $file

        & $signtool @args
        if ($LASTEXITCODE -ne 0) {
            throw "signtool failed with exit code $LASTEXITCODE for $file"
        }

        $sig = Get-AuthenticodeSignature -FilePath $file
        Write-Host "  Signature status: $($sig.Status)"
        if ($sig.Status -ne 'Valid') {
            throw "Authenticode signature verification failed for ${file}: $($sig.Status) ($($sig.StatusMessage))"
        }
    }
}
finally {
    if ($tempPfx -and (Test-Path $tempPfx)) {
        Remove-Item -Path $tempPfx -Force -ErrorAction SilentlyContinue
    }
}
