# 安装 Fennec 到 D:\Program Files\Fennec（没有 D: 时回退到 Program Files），建桌面快捷方式，注册开机自启
# 同时把旧版 NetSpeedTray 的配置、自启项和快捷方式迁移过来并清理旧目录
#Requires -RunAsAdministrator
param(
    [switch]$Autostart,   # 注册开机自启（旧版/现有注册项也会自动迁移）
    [switch]$Start        # 安装完立即启动。默认不启动：脚本是提权运行的，
                          # 由它拉起的程序也会带管理员权限，推荐双击桌面快捷方式启动
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

# 只从构建目录取文件，源码根目录不落任何产物
$src = Join-Path $PSScriptRoot 'target\x86_64-pc-windows-gnu\release\fennec.exe'
if (-not (Test-Path $src)) { throw "找不到编译产物，请先运行 build.ps1: $src" }

$programRoot = if (Test-Path 'D:\') { 'D:\Program Files' } else { $env:ProgramFiles }
$dest = Join-Path $programRoot 'Fennec'
$exePath = Join-Path $dest 'Fennec.exe'
$icoPath = Join-Path $dest 'Fennec.ico'
$desktop = [Environment]::GetFolderPath('Desktop')
$lnk = Join-Path $desktop 'Fennec.lnk'
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'

# ---- 旧版 NetSpeedTray 迁移 ----
$legacyDest = Join-Path $env:ProgramFiles 'NetSpeedTray'
$legacyLnk = Join-Path $desktop 'NetSpeedTray.lnk'
$legacyCfgDir = Join-Path $env:APPDATA 'NetSpeedTray'
$newCfgDir = Join-Path $env:APPDATA 'Fennec'
$legacyRun = (Get-ItemProperty -Path $runKey -Name 'NetSpeedTray' -ErrorAction SilentlyContinue).NetSpeedTray
$existingRun = (Get-ItemProperty -Path $runKey -Name 'Fennec' -ErrorAction SilentlyContinue).Fennec
$wantAutostart = [bool]($Autostart -or $legacyRun -or $existingRun)

Get-Process Fennec, NetSpeedTray -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400

# 迁移配置（如果新配置还不存在）
if ((Test-Path (Join-Path $legacyCfgDir 'config.ini')) -and
    -not (Test-Path (Join-Path $newCfgDir 'config.ini'))) {
    New-Item -ItemType Directory -Force -Path $newCfgDir | Out-Null
    Copy-Item (Join-Path $legacyCfgDir 'config.ini') (Join-Path $newCfgDir 'config.ini') -Force
    Write-Host "配置已迁移: $legacyCfgDir -> $newCfgDir"
}

# 清掉旧自启项、旧快捷方式、旧程序目录
Remove-ItemProperty -Path $runKey -Name 'NetSpeedTray' -ErrorAction SilentlyContinue
Remove-Item $legacyLnk -Force -ErrorAction SilentlyContinue
if (Test-Path $legacyDest) {
    Remove-Item $legacyDest -Recurse -Force -ErrorAction SilentlyContinue
    if (Test-Path $legacyDest) { Write-Warning "旧目录未能完全删除，请手动清理: $legacyDest" }
}

# ---- 安装本体 ----
New-Item -ItemType Directory -Force -Path $dest | Out-Null
Copy-Item $src $exePath -Force

# ---- 生成多尺寸图标（母版: assets\icon-512.png，已裁到磁贴边缘满幅） ----
$iconSrc = Join-Path $PSScriptRoot 'assets\icon-512.png'
if (-not (Test-Path $iconSrc)) { throw "找不到图标母版: $iconSrc" }
& (Join-Path $PSScriptRoot 'tools\make-icon.ps1') -Png $iconSrc -OutFile $icoPath

# ---- 桌面快捷方式 ----
$ws = New-Object -ComObject WScript.Shell
$sc = $ws.CreateShortcut($lnk)
$sc.TargetPath = $exePath
$sc.WorkingDirectory = $dest
$sc.IconLocation = "$icoPath,0"
$sc.Description = 'Fennec · 任务栏实时网速'
$sc.Save()

# ---- 开机自启（用户级 Run 键） ----
if ($wantAutostart) {
    New-Item -Path $runKey -Force | Out-Null
    Set-ItemProperty -Path $runKey -Name 'Fennec' -Value "`"$exePath`" --autostart"
    $autostartMsg = '已注册 → ' + $exePath
} else {
    $autostartMsg = '未注册（右键小窗 → 勾选“开机自启”，或重跑 install.ps1 -Autostart）'
}

# 刷新图标缓存，让桌面快捷方式立刻显示新图标
try { & ie4uinit.exe -show | Out-Null } catch { }

if ($Start -and -not (Get-Process Fennec -ErrorAction SilentlyContinue)) {
    Start-Process $exePath
}

Write-Host ""
Write-Host "已安装到 : $dest"
Write-Host "桌面快捷方式: $lnk"
Write-Host "开机自启  : $autostartMsg"
if ($Start) {
    Write-Host "程序已启动（继承管理员权限）。日常使用建议退出后双击桌面快捷方式。"
} else {
    Write-Host "双击桌面快捷方式即可启动（非管理员权限运行）。"
}
