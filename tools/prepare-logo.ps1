# 把 1200px 母版裁到白色磁贴边缘（满幅），再压成 512px 安装用 PNG。
# InsetRatio 来自 logo.svg：viewBox -120..4496（宽 4616），磁贴 0..4376，
# 四周各 120 单位的透明边距（主要留给外阴影）。裁掉后磁贴占满图标画布，
# 桌面/标题栏图标视觉大小和常见应用一致；外阴影在画布边缘被裁掉。
param(
    [string]$Source = (Join-Path $PSScriptRoot '..\assets\logo-source.png'),
    [string]$OutPng = (Join-Path $PSScriptRoot '..\assets\icon-512.png'),
    [int]$Size = 512,
    [double]$InsetRatio = (120.0 / 4616.0)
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

$w = [double]$img.Width
$h = [double]$img.Height
$insetX = $w * $InsetRatio
$insetY = $h * $InsetRatio
$srcRect = New-Object System.Drawing.RectangleF $insetX, $insetY, ($w - 2 * $insetX), ($h - 2 * $insetY)
$dstRect = New-Object System.Drawing.RectangleF 0, 0, $Size, $Size
$g.DrawImage($img, $dstRect, $srcRect, [System.Drawing.GraphicsUnit]::Pixel)
$g.Dispose()
$img.Dispose()

New-Item -ItemType Directory -Force -Path (Split-Path -Parent $outPath) | Out-Null
$bmp.Save($outPath, [System.Drawing.Imaging.ImageFormat]::Png)
$bmp.Dispose()
Write-Host "PNG -> $outPath  (${Size}x${Size}, full-bleed tile, alpha preserved)"
