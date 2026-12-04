# 从矢量母版 assets/logo.svg 渲染透明边角 PNG（构建期工具，App 本身不依赖浏览器）
# 默认输出 1200px 的 assets/logo-source.png，再交给 prepare-logo.ps1 / make-icon.ps1
# 用法: .\tools\render-logo.ps1 [-Size 1200]
param(
    [string]$Svg = (Join-Path $PSScriptRoot '..\assets\logo.svg'),
    [string]$OutPng = (Join-Path $PSScriptRoot '..\assets\logo-source.png'),
    [int]$Size = 1200,
    [string]$Browser = ''
)
$ErrorActionPreference = 'Stop'

if (-not $Browser) {
    $pf86 = [Environment]::GetFolderPath('ProgramFilesX86')
    $candidates = @(
        (Join-Path $pf86 'Microsoft\Edge\Application\msedge.exe'),
        (Join-Path $env:ProgramFiles 'Microsoft\Edge\Application\msedge.exe'),
        (Join-Path $env:ProgramFiles 'Google\Chrome\Application\chrome.exe'),
        (Join-Path $pf86 'Google\Chrome\Application\chrome.exe')
    )
    $Browser = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $Browser -or -not (Test-Path $Browser)) {
    throw '找不到 Edge/Chrome，可用 -Browser 指定可执行文件路径'
}

$svgPath = (Resolve-Path $Svg).Path
$outPath = [System.IO.Path]::GetFullPath($OutPng)
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outPath) | Out-Null

$tmp = Join-Path $env:TEMP 'fennec-logo-render'
New-Item -ItemType Directory -Force -Path $tmp | Out-Null
$html = Join-Path $tmp 'render.html'
$profile = Join-Path $tmp ("profile-" + [Guid]::NewGuid().ToString('N'))
$svgUrl = ([System.Uri]$svgPath).AbsoluteUri
$doc = @"
<!doctype html>
<html><head><meta charset="utf-8"><style>
html,body{margin:0;padding:0;width:100%;height:100%;background:transparent;overflow:hidden}
img{display:block;width:100%;height:100%;object-fit:contain}
</style></head><body><img src="$svgUrl"></body></html>
"@
[System.IO.File]::WriteAllText($html, $doc, (New-Object System.Text.UTF8Encoding($false)))

Remove-Item $outPath -Force -ErrorAction SilentlyContinue
& $Browser --headless=new --disable-gpu --hide-scrollbars --no-first-run `
    --force-device-scale-factor=1 "--window-size=$Size,$Size" `
    --default-background-color=00000000 "--user-data-dir=$profile" `
    "--screenshot=$outPath" ([System.Uri]$html).AbsoluteUri 2>$null
# Edge 的退出码不一定是 0（还会打印无关的导入器错误），以文件是否生成为准
for ($i = 0; $i -lt 40 -and -not (Test-Path $outPath); $i++) {
    Start-Sleep -Milliseconds 100
}
if (-not (Test-Path $outPath)) { throw "渲染没有生成文件: $outPath" }

Add-Type -AssemblyName System.Drawing
$img = [System.Drawing.Image]::FromFile($outPath)
$w = $img.Width
$h = $img.Height
$img.Dispose()
if ($w -ne $Size -or $h -ne $Size) { throw "渲染尺寸不对: ${w}x${h}，期望 ${Size}x${Size}" }

Remove-Item $html -Force -ErrorAction SilentlyContinue
Write-Host "PNG -> $outPath  (${Size}x${Size}, transparent corners)"
