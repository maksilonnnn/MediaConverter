# Builds the MediaConverter per-user installer with Inno Setup 6.3+.
#
# Usage (from any directory):
#   powershell -ExecutionPolicy Bypass -File installer\build-installer.ps1
#
# Inputs: .\app (release staging: MediaConverter.exe, MediaConverterShell.dll,
#         engine.lock.json, engine\ffmpeg.exe, engine\ffprobe.exe).
# Output: .\dist\MediaConverterSetup-<version>.exe and .\dist\SHA256SUMS.txt.
#
# The version is read from Cargo.toml. The script checks that the staged exe
# reports the same version and that the bundled FFmpeg binaries match
# engine.lock.json before invoking ISCC.

[CmdletBinding()]
param(
    [string]$AppDir = "",
    [string]$OutputDir = ""
)

$ErrorActionPreference = "Stop"
$InstallerDir = $PSScriptRoot
$RepoRoot = Split-Path -Parent $InstallerDir
if (-not $AppDir) { $AppDir = Join-Path $RepoRoot "app" }
if (-not $OutputDir) { $OutputDir = Join-Path $RepoRoot "dist" }
$IssPath = Join-Path $InstallerDir "MediaConverter.iss"

function Find-Issc {
    $cmd = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $paths = @(
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe"
    )
    foreach ($p in $paths) {
        if (Test-Path -LiteralPath $p) { return $p }
    }
    return $null
}

function Invoke-Capture {
    param([string]$FilePath, [string]$Arguments)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $FilePath
    $psi.Arguments = $Arguments
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    $stdout = $p.StandardOutput.ReadToEnd()
    $stderr = $p.StandardError.ReadToEnd()
    $p.WaitForExit()
    return [pscustomobject]@{ ExitCode = $p.ExitCode; StdOut = $stdout; StdErr = $stderr }
}

$Issc = Find-Issc
if (-not $Issc) {
    Write-Error "Inno Setup 6 (ISCC.exe) not found. Install Inno Setup 6.3+ and retry."
    exit 1
}

$CargoTomlPath = Join-Path $RepoRoot "Cargo.toml"
$CargoToml = Get-Content -LiteralPath $CargoTomlPath -Raw -Encoding UTF8
if ($CargoToml -notmatch '(?ms)^\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
    Write-Error "Could not read [workspace.package] version from $CargoTomlPath"
    exit 1
}
$Version = $Matches[1]
if ($Version -notmatch '^\d+\.\d+\.\d+([-.][0-9A-Za-z.-]+)?$') {
    Write-Error "Unsupported version format in Cargo.toml: $Version"
    exit 1
}

$RequiredFiles = @(
    (Join-Path $AppDir "MediaConverter.exe"),
    (Join-Path $AppDir "MediaConverterShell.dll"),
    (Join-Path $AppDir "engine.lock.json"),
    (Join-Path $AppDir "engine\ffmpeg.exe"),
    (Join-Path $AppDir "engine\ffprobe.exe"),
    (Join-Path $RepoRoot "engine.lock.json"),
    (Join-Path $RepoRoot "LICENSE-MIT"),
    (Join-Path $RepoRoot "LICENSE-APACHE"),
    (Join-Path $RepoRoot "licenses\OFL.txt"),
    (Join-Path $RepoRoot "licenses\FFmpeg-GPL-3.0.txt"),
    (Join-Path $RepoRoot "licenses\THIRD-PARTY.md"),
    (Join-Path $InstallerDir "README.txt")
)
foreach ($f in $RequiredFiles) {
    if (-not (Test-Path -LiteralPath $f -PathType Leaf)) {
        Write-Error "Missing required file: $f"
        exit 1
    }
}

# The staged lock file must be the repository's pinned engine.lock.json.
$RepoLockHash = (Get-FileHash -LiteralPath (Join-Path $RepoRoot "engine.lock.json") -Algorithm SHA256).Hash
$AppLockHash = (Get-FileHash -LiteralPath (Join-Path $AppDir "engine.lock.json") -Algorithm SHA256).Hash
if ($RepoLockHash -ne $AppLockHash) {
    Write-Error "app\engine.lock.json does not match the repository engine.lock.json (stale staging?)"
    exit 1
}

# Verify engine hashes against engine.lock.json.
$Lock = Get-Content -LiteralPath (Join-Path $AppDir "engine.lock.json") -Raw -Encoding UTF8 | ConvertFrom-Json
$ExpectedFfmpeg = $Lock.files.'ffmpeg.exe'.sha256.ToLowerInvariant()
$ExpectedFfprobe = $Lock.files.'ffprobe.exe'.sha256.ToLowerInvariant()
$ActualFfmpeg = (Get-FileHash -LiteralPath (Join-Path $AppDir "engine\ffmpeg.exe") -Algorithm SHA256).Hash.ToLowerInvariant()
$ActualFfprobe = (Get-FileHash -LiteralPath (Join-Path $AppDir "engine\ffprobe.exe") -Algorithm SHA256).Hash.ToLowerInvariant()
if ($ActualFfmpeg -ne $ExpectedFfmpeg) {
    Write-Error "ffmpeg.exe SHA-256 mismatch: expected $ExpectedFfmpeg, got $ActualFfmpeg"
    exit 1
}
if ($ActualFfprobe -ne $ExpectedFfprobe) {
    Write-Error "ffprobe.exe SHA-256 mismatch: expected $ExpectedFfprobe, got $ActualFfprobe"
    exit 1
}

# The packaged application must report the same version that Inno Setup writes
# into Apps & features and into the installer metadata.
$VersionRun = Invoke-Capture -FilePath (Join-Path $AppDir "MediaConverter.exe") -Arguments "--version"
$VersionLine = $VersionRun.StdOut.Trim()
if ($VersionRun.ExitCode -ne 0 -or $VersionLine -ne "MediaConverter $Version") {
    Write-Error "app\MediaConverter.exe version check failed: expected 'MediaConverter $Version', got '$VersionLine' (exit $($VersionRun.ExitCode)). Rebuild/sync .\app first."
    exit 1
}

New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
$OutputExe = Join-Path $OutputDir "MediaConverterSetup-$Version.exe"

Push-Location $InstallerDir
try {
    & $Issc "/O`"$OutputDir`"" "/DAppVersion=$Version" $IssPath
    $IsccExit = $LASTEXITCODE
    if ($IsccExit -ne 0) {
        Write-Error "ISCC failed with exit code $IsccExit"
        exit $IsccExit
    }
} finally {
    Pop-Location
}

if (-not (Test-Path -LiteralPath $OutputExe -PathType Leaf)) {
    Write-Error "Installer was not produced: $OutputExe"
    exit 1
}

$InstallerHash = (Get-FileHash -LiteralPath $OutputExe -Algorithm SHA256).Hash.ToLowerInvariant()
$ChecksumFile = Join-Path $OutputDir "SHA256SUMS.txt"
$ChecksumLine = "$InstallerHash *MediaConverterSetup-$Version.exe"
Set-Content -LiteralPath $ChecksumFile -Value $ChecksumLine -Encoding ASCII
Write-Output "Version: $Version"
Write-Output "Installer: $OutputExe"
Write-Output "SHA-256: $InstallerHash"
Write-Output "Checksums: $ChecksumFile"
