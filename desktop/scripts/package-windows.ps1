[CmdletBinding()]
param([string]$ISCCPath = "")

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

if ($env:OS -ne "Windows_NT") {
    throw "Build the Naro Windows installer on Windows."
}

Push-Location (Join-Path $PSScriptRoot "..")
try {
    $rustVersion = & rustc -vV
    if ($LASTEXITCODE -ne 0) { throw "Cannot inspect the Rust toolchain." }
    if ($rustVersion -notcontains "host: x86_64-pc-windows-msvc") {
        throw "The Naro Windows installer requires the x86_64 MSVC Rust toolchain."
    }

    if (-not $ISCCPath) {
        $compiler = Get-Command ISCC.exe -ErrorAction SilentlyContinue
        if ($compiler) {
            $ISCCPath = $compiler.Source
        } else {
            $ISCCPath = Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"
        }
    }
    if (-not (Test-Path -LiteralPath $ISCCPath -PathType Leaf)) {
        throw "Install Inno Setup 6 or pass -ISCCPath with the path to ISCC.exe."
    }

    $metadataJson = & cargo metadata --locked --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw "Cannot read Cargo metadata." }
    $metadata = $metadataJson | ConvertFrom-Json
    $package = $metadata.packages | Where-Object { $_.name -eq "narolink" }
    if (-not $package) { throw "Cannot find the narolink package." }
    $version = $package.version
    $numericVersion = $version.Split("-")[0]
    $dist = Join-Path $PWD.Path "dist"
    $project = Split-Path $PWD.Path -Parent

    & cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "The Naro release build failed." }
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    Copy-Item -LiteralPath (Join-Path $metadata.target_directory "release\narolink.exe") -Destination (Join-Path $dist "Naro.exe") -Force

    & $ISCCPath "/DAppVersion=$version" "/DAppNumericVersion=$numericVersion.0" "/DBuildDir=$dist" "/DProjectDir=$project" (Join-Path $PSScriptRoot "windows-installer.iss")
    if ($LASTEXITCODE -ne 0) { throw "The Naro installer build failed." }
    Write-Output (Join-Path $dist "Naro-$version-Windows-x86_64-Setup.exe")
} finally {
    Pop-Location
}
