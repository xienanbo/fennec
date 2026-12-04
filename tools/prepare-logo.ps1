# 把 1200px 母版压成 512px 安装用 PNG，保留圆角磁贴外的透明通道
param(
    [string]$Source = (Join-Path $PSScriptRoot '..\assets\logo-source.png'),
    [string]$OutPng = (Join-Path $PSScriptRoot '..\assets\icon-512.png'),
    [int]$Size = 512
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$srcPath = (Resolve-Path $Source).Path
$outPath = [System.IO.Path]::GetFullPath($OutPng)
$img = [System.Drawing.Image]::FromFile($srcPath)

$bmp = New-Object System.Drawing.Bitmap $Size, $Size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$g = [System.Drawing.Graphics]::FromImage($bmp)
$g.Clear([System.Drawing.Color]::Transparent)
$g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceOver
$g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
$g.DrawImage($img, (New-Object System.Drawing.Rectangle 0, 0, $Size, $Size))
$g.Dispose()
$img.Dispose()

New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outPath) | Out-Null
$bmp.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Host "PNG -> $outPath  (${Size}x${Size}, alpha preserved)"
