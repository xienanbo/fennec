# 一键编译：产物只留在 .\target\ 里，不污染源码目录
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

cargo build --release
if ($LASTEXITCODE -ne 0) { throw "编译失败" }

$exe = Join-Path $PSScriptRoot 'target\x86_64-pc-windows-gnu\release\fennec.exe'
if (-not (Test-Path $exe)) { throw "找不到编译产物: $exe" }

$kb = [math]::Round((Get-Item $exe).Length / 1KB, 1)
Write-Host "OK -> $exe  ($kb KB)"
Write-Host "安装到 C:\Program Files\Fennec: 以管理员身份运行 .\install.ps1 -Autostart"
