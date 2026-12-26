$ErrorActionPreference = "Stop"

$Repo = "tuakpina/Apple-Music-Rich-Presence"
$BinName = "apple-music-rpc"
$Version = if ($env:VERSION) { $env:VERSION } else { "latest" }

$Arch = if ([Environment]::Is64BitOperatingSystem) {
    if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "aarch64-pc-windows-msvc" } else { "x86_64-pc-windows-msvc" }
} else {
    throw "32-bit Windows is not supported."
}

$Asset = "$BinName-$Arch.zip"
$DownloadUrl = if ($Version -eq "latest") {
    "https://github.com/$Repo/releases/latest/download/$Asset"
} else {
    "https://github.com/$Repo/releases/download/$Version/$Asset"
}

$InstallDir = Join-Path $env:LOCALAPPDATA "apple-music-rpc\bin"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("amrpc-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    $ZipPath = Join-Path $TmpDir $Asset
    Write-Host "Downloading $BinName ($Arch)..."
    Invoke-WebRequest -Uri $DownloadUrl -OutFile $ZipPath -UseBasicParsing

    Expand-Archive -Path $ZipPath -DestinationPath $TmpDir -Force
    Copy-Item -Path (Join-Path $TmpDir "$BinName.exe") -Destination (Join-Path $InstallDir "$BinName.exe") -Force
} finally {
    Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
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
