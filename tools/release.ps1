# 发布脚本：更新版本号 -> 编译 -> Inno Setup 打包 -> 可选上传 GitHub Release
#
# 用法：
#   .\tools\release.ps1 -Version 1.1.0
#   .\tools\release.ps1 -Version 1.1.0 -Publish
#
# -Publish 会：提交当前工作区、推送、创建 tag vX.Y.Z 并把安装包以固定文件名
# Fennec-Setup.exe 上传到 GitHub Release（自动更新的下载地址依赖这个固定名）。
# 注意：-Publish 是公开操作，且需要先 gh auth login。
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$NotesFile = '',
    [string]$Iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
    [switch]$Publish
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "版本号必须是 x.y.z: $Version" }

$cargoToml = Join-Path $PWD 'Cargo.toml'
$text = [System.IO.File]::ReadAllText($cargoToml, [System.Text.Encoding]::UTF8)
$cur = [regex]::Match($text, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if (-not $cur) { throw 'Cargo.toml 里找不到 version' }
if ($cur -ne $Version) {
    $text = [regex]::Replace($text, '(?m)^version\s*=\s*"[^"]+"', "version = `"$Version`"", 1)
    [System.IO.File]::WriteAllText($cargoToml, $text, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "Cargo.toml: $cur -> $Version"
}

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Write-Host '编译中…'
& cargo +stable-x86_64-pc-windows-gnu build --release
if ($LASTEXITCODE -ne 0) { throw '编译失败' }
$exe = Join-Path $PWD 'target\x86_64-pc-windows-gnu\release\fennec.exe'
if (-not (Test-Path $exe)) { throw "找不到编译产物: $exe" }

if (-not (Test-Path $Iscc)) { throw "找不到 ISCC.exe，请安装 Inno Setup 6 或传 -Iscc 路径: $Iscc" }
Write-Host '打包中…'
& $Iscc "/DMyAppVersion=$Version" 'installer\fennec.iss'
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup 打包失败' }

$setup = Join-Path $PWD "dist\Fennec-Setup-$Version.exe"
if (-not (Test-Path $setup)) { throw "找不到安装包: $setup" }
$hash = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
$size = (Get-Item $setup).Length
Write-Host ("安装包: {0}  ({1} bytes)" -f $setup, $size)
Write-Host ("SHA256: {0}" -f $hash)

# 上传用固定文件名，保证 /releases/latest/download/Fennec-Setup.exe 永久有效
$stage = Join-Path $env:TEMP 'FennecRelease'
New-Item -ItemType Directory -Force -Path $stage | Out-Null
$asset = Join-Path $stage 'Fennec-Setup.exe'
Copy-Item $setup $asset -Force

if (-not $Publish) {
    Write-Host ''
    Write-Host '未上传。确认无误后运行：'
    Write-Host ("  .\tools\release.ps1 -Version {0} -Publish" -f $Version)
    exit 0
}

# ---- 发布 ----
& gh auth status *> $null
if ($LASTEXITCODE -ne 0) { throw 'gh 未登录，请先运行: gh auth login' }

$tag = "v$Version"
$branch = (& git rev-parse --abbrev-ref HEAD).Trim()
$notes = if ($NotesFile) {
    if (-not (Test-Path $NotesFile)) { throw "找不到发布说明: $NotesFile" }
    $NotesFile
} else {
    $tmp = Join-Path $stage 'notes.md'
    Set-Content -Path $tmp -Value "Fennec $Version" -Encoding utf8
    $tmp
}

Write-Host '提交并推送…'
& git add -A
& git commit -m "release: v$Version"
if ($LASTEXITCODE -ne 0) { throw 'git commit 失败（工作区没有变化？）' }
& git push
if ($LASTEXITCODE -ne 0) { throw 'git push 失败' }

Write-Host '创建 GitHub Release…'
& gh release create $tag $asset --title "Fennec $Version" --notes-file $notes --latest --target $branch
if ($LASTEXITCODE -ne 0) { throw '创建 Release 失败' }

Write-Host '校验最新 Release…'
$rel = Invoke-RestMethod "https://api.github.com/repos/xienanbo/fennec/releases/latest"
$latest = $rel.assets | Where-Object name -eq 'Fennec-Setup.exe' | Select-Object -First 1
Write-Host ("latest tag: {0}" -f $rel.tag_name)
if ($latest) {
    Write-Host ("asset: {0}  size={1}  digest={2}" -f $latest.name, $latest.size, $latest.digest)
} else {
    throw '最新 Release 里没有 Fennec-Setup.exe 资产'
}
if ($rel.tag_name -ne $tag) { throw "最新 tag 不是 $tag" }
