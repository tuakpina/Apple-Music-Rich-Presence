$ErrorActionPreference = "Stop"

$RepoUrl = "https://github.com/tuakpina/Apple-Music-Rich-Presence.git"
$BinName = "apple-music-rpc"

# Ensure cargo bin directory is on PATH if already installed
$CargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if (Test-Path $CargoBin) {
    $env:Path = "$CargoBin;$env:Path"
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host "Rust (cargo) not found. Trying to install via winget..."
    if (Get-Command winget -ErrorAction SilentlyContinue) {
        winget install --id Rustlang.Rustup -e --accept-source-agreements --accept-package-agreements
        $env:Path = "$CargoBin;$env:Path"
    }
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw "Rust (cargo) is required. Install it from https://rustup.rs and re-run install.ps1."
    }
}

$TmpDir = $null
$SrcDir = $null

try {
    if ((Test-Path ".\Cargo.toml") -and (Select-String -Path ".\Cargo.toml" -Pattern 'name = "apple-music-rpc"' -Quiet)) {
        $SrcDir = (Get-Location).Path
        Write-Host "Building $BinName from local repository ($SrcDir)..."
    } else {
        if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
            throw "Git is required. Install Git from https://git-scm.com/download/win and re-run install.ps1."
        }
        $TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("amrpc-" + [Guid]::NewGuid().ToString("N"))
        $SrcDir = Join-Path $TmpDir "repo"
        Write-Host "Cloning $RepoUrl..."
        git clone --depth 1 $RepoUrl $SrcDir
    }

    Push-Location $SrcDir
    try {
        cargo build --release
    } finally {
        Pop-Location
    }

    $InstallDir = Join-Path $env:LOCALAPPDATA "apple-music-rpc\bin"
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Copy-Item -Path (Join-Path $SrcDir "target\release\$BinName.exe") -Destination (Join-Path $InstallDir "$BinName.exe") -Force
} finally {
    if ($TmpDir -and (Test-Path $TmpDir)) {
        Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
    }
}

# Add install directory to user PATH if missing
$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not $UserPath) { $UserPath = "" }
$Parts = $UserPath -split ";" | Where-Object { $_ -ne "" }
if ($Parts -notcontains $InstallDir) {
    $NewPath = ($Parts + $InstallDir) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
    $env:Path = "$env:Path;$InstallDir"
    Write-Host "Added $InstallDir to your User PATH."
}

Write-Host ""
Write-Host "Installed $BinName to $InstallDir\$BinName.exe"
Write-Host ""

if ($env:AMRP_NO_SETUP -ne "1") {
    Write-Host "Launching quick setup..."
    & (Join-Path $InstallDir "$BinName.exe") setup
} else {
    Write-Host "Next step: run '$BinName setup' to configure and enable autostart."
}
