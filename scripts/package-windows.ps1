# Ander 的 Windows 打包脚本（PowerShell 5+ / 7）。
#
# 用法：scripts\package-windows.ps1 [-Release] [-Out dist]
# 版本号取自 Cargo.toml；-Release 用 release 构建（发布用必须加）。
# 图标：packaging\windows\ander.ico 由 build.rs 在 windows 目标上编进 exe（见 ander.rc）。

param(
    [switch]$Release,
    [string]$Out = "dist"
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
Set-Location $Root

$Version = (Select-String -Path "Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if (-not $Version) { throw "无法从 Cargo.toml 读出版本号" }

$CargoArgs = @("build")
$Profile = "debug"
if ($Release) { $CargoArgs += "--release"; $Profile = "release" }

Write-Host "==> cargo $($CargoArgs -join ' ')（v$Version）"
& cargo @CargoArgs
if ($LASTEXITCODE -ne 0) { throw "cargo build 失败" }

$Exe = Join-Path $Root "target\$Profile\ander.exe"
if (-not (Test-Path $Exe)) { throw "未生成 $Exe" }

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Zip = Join-Path $Out "ander-$Version-x64.zip"
if (Test-Path $Zip) { Remove-Item $Zip }
Write-Host "==> Compress-Archive"
Compress-Archive -Path $Exe -DestinationPath $Zip
Write-Host "==> $Zip"
