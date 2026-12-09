@echo off
setlocal

set "ROOT=%~dp0"
set "VCVARS=C:\BuildTools\VC\Auxiliary\Build\vcvars64.bat"

pushd "%ROOT%" || goto :fail
set "PUSHD_OK=1"

if not exist "%VCVARS%" (
    echo ERROR: Visual Studio x64 build environment not found:
    echo        %VCVARS%
    goto :fail
)

call "%VCVARS%"
if errorlevel 1 goto :fail

echo.
echo Building Naro Windows x64 release...
cargo build --manifest-path desktop/Cargo.toml --target-dir target --release --locked
if errorlevel 1 goto :fail

echo.
echo Backing up the installed app and installing the build...
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$ErrorActionPreference='Stop'; $root='%ROOT%'; $source=Join-Path $root 'target\release\narolink.exe'; $install=Join-Path $env:LOCALAPPDATA 'Programs\Naro\Naro.exe'; $dist=Join-Path $root 'desktop\dist\Naro.exe'; if (!(Test-Path -LiteralPath $source)) { throw 'Build output not found.' }; $version=[System.Diagnostics.FileVersionInfo]::GetVersionInfo($source); if ($version.ProductName -ne 'Naro') { throw ('Unexpected product name: ' + $version.ProductName) }; $running=Get-Process -Name Naro -ErrorAction SilentlyContinue; foreach ($p in $running) { if ($p.MainWindowHandle -ne 0) { [void]$p.CloseMainWindow() } }; foreach ($p in $running) { if (!$p.WaitForExit(10000)) { throw 'Naro is still running. Close it and run this script again.' } }; $stamp=Get-Date -Format 'yyyyMMdd-HHmmss'; $backupDir=Join-Path $root ('desktop\dist\backups\' + $stamp); New-Item -ItemType Directory -Path $backupDir -Force | Out-Null; if (Test-Path -LiteralPath $install) { Copy-Item -LiteralPath $install -Destination (Join-Path $backupDir 'Naro-installed-before.exe') }; $stage=Join-Path (Split-Path $install) 'Naro.exe.new'; $rollback=Join-Path (Split-Path $install) ('Naro.exe.previous-' + $stamp); Copy-Item -LiteralPath $source -Destination $stage -Force; [System.IO.File]::Replace($stage,$install,$rollback); Copy-Item -LiteralPath $source -Destination $dist -Force; $expected=(Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash; $installedHash=(Get-FileHash -LiteralPath $install -Algorithm SHA256).Hash; $distHash=(Get-FileHash -LiteralPath $dist -Algorithm SHA256).Hash; if ($expected -ne $installedHash -or $expected -ne $distHash) { throw 'SHA-256 verification failed.' }; Write-Host ('Installed Naro ' + $version.FileVersion); Write-Host ('SHA-256: ' + $expected); Write-Host ('Backup: ' + $backupDir)"
if errorlevel 1 goto :fail

echo.
echo Naro was installed successfully.
popd
pause
exit /b 0

:fail
echo.
echo Naro installation failed. Review the error above.
if defined PUSHD_OK popd
pause
exit /b 1
