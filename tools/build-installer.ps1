# Builds the MediaConverter per-user installer with Inno Setup 6.3+.
# Requires: Inno Setup 6 (ISCC.exe) on PATH or in its default install location.
# Requires: the release tree in .\app\ (MediaConverter.exe, MediaConverterShell.dll, engine.lock.json, engine\ffmpeg.exe, engine\ffprobe.exe).

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$InstallerDir = Join-Path $RepoRoot "installer"
$IssPath = Join-Path $InstallerDir "MediaConverter.iss"
$OutputExe = Join-Path $InstallerDir "MediaConverterSetup-0.1.0.exe"

function Find-Issc {
    $candidates = @(
        (Get-Command ISCC -ErrorAction SilentlyContinue),
        "C:\Users\Leshik\AppData\Local\Programs\Inno Setup 6\ISCC.exe",
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe"
    )
    foreach ($c in $candidates) {
        if ($c -is [string] -and (Test-Path -LiteralPath $c)) { return $c }
        if ($c -is [System.Management.Automation.CommandInfo] -and $c.Source) { return $c.Source }
    }
    return $null
}

$Issc = Find-Issc
if (-not $Issc) {
    Write-Error "Inno Setup 6 (ISCC.exe) not found. Install Inno Setup 6.3+ and retry."
    exit 1
}

# Verify the release tree exists and engine files match engine.lock.json.
$RequiredFiles = @(
    (Join-Path $RepoRoot "app\MediaConverter.exe"),
    (Join-Path $RepoRoot "app\MediaConverterShell.dll"),
    (Join-Path $RepoRoot "app\engine.lock.json"),
    (Join-Path $RepoRoot "app\engine\ffmpeg.exe"),
    (Join-Path $RepoRoot "app\engine\ffprobe.exe")
)
foreach ($f in $RequiredFiles) {
    if (-not (Test-Path -LiteralPath $f)) {
        Write-Error "Missing required file: $f"
        exit 1
    }
}

# Verify engine hashes against engine.lock.json.
$Lock = Get-Content -LiteralPath (Join-Path $RepoRoot "app\engine.lock.json") -Raw | ConvertFrom-Json
$ExpectedFfmpeg = $Lock.files.'ffmpeg.exe'.sha256.ToLower()
$ExpectedFfprobe = $Lock.files.'ffprobe.exe'.sha256.ToLower()
$ActualFfmpeg = (Get-FileHash -LiteralPath (Join-Path $RepoRoot "app\engine\ffmpeg.exe") -Algorithm SHA256).Hash.ToLower()
$ActualFfprobe = (Get-FileHash -LiteralPath (Join-Path $RepoRoot "app\engine\ffprobe.exe") -Algorithm SHA256).Hash.ToLower()
if ($ActualFfmpeg -ne $ExpectedFfmpeg) {
    Write-Error "ffmpeg.exe SHA-256 mismatch: expected $ExpectedFfmpeg, got $ActualFfmpeg"
    exit 1
}
if ($ActualFfprobe -ne $ExpectedFfprobe) {
    Write-Error "ffprobe.exe SHA-256 mismatch: expected $ExpectedFfprobe, got $ActualFfprobe"
    exit 1
}

# Build the installer.
Push-Location $InstallerDir
try {
    & $Issc "/O`"$InstallerDir`"" "/F`"MediaConverterSetup-0.1.0`"" $IssPath
    if ($LASTEXITCODE -ne 0) {
        Write-Error "ISCC failed with exit code $LASTEXITCODE"
        exit $LASTEXITCODE
    }
} finally {
    Pop-Location
}

if (-not (Test-Path -LiteralPath $OutputExe)) {
    Write-Error "Installer was not produced: $OutputExe"
    exit 1
}

Write-Output "Installer built: $OutputExe"
