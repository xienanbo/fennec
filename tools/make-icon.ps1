# 从 512px PNG 母版生成多尺寸 Windows ICO（16/24/32/48/64/128/256，PNG 条目）
# 注意：近白像素会归一为纯白、alpha 置 255 —— Fennec 使用不透明白底
# 用法: .\tools\make-icon.ps1 -Png .\assets\icon-512.png -OutFile .\Fennec.ico
param(
    [Parameter(Mandatory = $true)][string]$Png,
    [Parameter(Mandatory = $true)][string]$OutFile
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$srcPath = (Resolve-Path $Png).Path
$src = [System.Drawing.Image]::FromFile($srcPath)
$sizes = 16, 24, 32, 48, 64, 128, 256
$entries = @()

foreach ($s in $sizes) {
    $bmp = New-Object System.Drawing.Bitmap $s, $s, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.Clear([System.Drawing.Color]::White)
    $g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceOver
    $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
    $g.DrawImage($src, (New-Object System.Drawing.Rectangle 0, 0, $s, $s))
    $g.Dispose()

    # 强制白底不透明：近白归一到纯白，alpha 全部置 255（边缘不留半透明）
    $rect = New-Object System.Drawing.Rectangle 0, 0, $s, $s
    $data = $bmp.LockBits($rect, [System.Drawing.Imaging.ImageLockMode]::ReadWrite, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $len = [Math]::Abs($data.Stride) * $s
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

    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    $entries += ,@{ Size = $s; Bytes = $ms.ToArray() }
    $ms.Dispose()
}
$src.Dispose()

$outDir = Split-Path -Parent $OutFile
if ($outDir) { New-Item -ItemType Directory -Force -Path $outDir | Out-Null }

$fs = [System.IO.File]::Create($OutFile)
$bw = New-Object System.IO.BinaryWriter $fs

# ICONDIR
$bw.Write([UInt16]0); $bw.Write([UInt16]1); $bw.Write([UInt16]$entries.Count)

# ICONDIRENTRY × N
$offset = 6 + 16 * $entries.Count
foreach ($e in $entries) {
    $dim = if ($e.Size -ge 256) { 0 } else { $e.Size }
    $bw.Write([Byte]$dim); $bw.Write([Byte]$dim)
    $bw.Write([Byte]0); $bw.Write([Byte]0)          # 调色板 / 保留
    $bw.Write([UInt16]1); $bw.Write([UInt16]32)     # planes / bpp
    $bw.Write([UInt32]$e.Bytes.Length); $bw.Write([UInt32]$offset)
    $offset += $e.Bytes.Length
}
foreach ($e in $entries) { $bw.Write($e.Bytes) }
$bw.Close()

Write-Host "ICO -> $OutFile  ($($entries.Count) sizes: $($sizes -join ', '))"
