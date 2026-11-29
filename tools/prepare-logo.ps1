# 把 1200px 线稿母版压成 512px 安装用 PNG，并保证白底完全不透明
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
$g.Clear([System.Drawing.Color]::White)
$g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
$g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
$g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
$g.DrawImage($img, (New-Object System.Drawing.Rectangle 0, 0, $Size, $Size))
$g.Dispose()
$img.Dispose()

# 近白像素归一到纯白，alpha 全部置 255（白底不透明）
$rect = New-Object System.Drawing.Rectangle 0, 0, $Size, $Size
$data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadWrite, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
$len = [Math]::Abs($data.Stride) * $Size
$buf = New-Object byte[] $len
[System.Runtime.InteropServices.Marshal]::Copy($data.Scan0, $buf, 0, $len)
for ($i = 0; $i -lt $len; $i += 4) {
    if ($buf[$i] -gt 240 -and $buf[$i + 1] -gt 240 -and $buf[$i + 2] -gt 240) {
        $buf[$i] = 255; $buf[$i + 1] = 255; $buf[$i + 2] = 255
    }
    $buf[$i + 3] = 255
}
[System.Runtime.InteropServices.Marshal]::Copy($buf, 0, $data.Scan0, $len)
$bmp.UnlockBits($data)

New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outPath) | Out-Null
$bmp.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Host "PNG -> $outPath  (${Size}x${Size}, white opaque)"
