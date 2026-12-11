# PecoDesk 安装脚本（无需管理员权限）
# 用法：右键"使用 PowerShell 运行"，或在终端执行 .\install.ps1

$ErrorActionPreference = "Stop"

$src = Join-Path $PSScriptRoot "target\x86_64-pc-windows-gnu\release\pecodesk.exe"
if (-not (Test-Path $src)) {
    $src = Join-Path $PSScriptRoot "pecodesk.exe"
}
if (-not (Test-Path $src)) {
    throw "找不到 pecodesk.exe，请先运行 .\build.ps1"
}

$dest = Join-Path $env:LOCALAPPDATA "PecoDesk"
New-Item -ItemType Directory -Force -Path $dest | Out-Null

Get-Process pecodesk -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 600

Copy-Item $src (Join-Path $dest "pecodesk.exe") -Force

# 数据目录：已有配置就保留，不覆盖
$data = Join-Path $dest "data"
if (-not (Test-Path $data)) {
    New-Item -ItemType Directory -Force -Path $data | Out-Null
}

# 开机自启：开始菜单启动文件夹快捷方式（不需要管理员权限）
$startup = [Environment]::GetFolderPath("Startup")
$lnk = Join-Path $startup "PecoDesk.lnk"
$shell = New-Object -ComObject WScript.Shell
$sc = $shell.CreateShortcut($lnk)
$sc.TargetPath = Join-Path $dest "pecodesk.exe"
$sc.WorkingDirectory = $dest
$sc.WindowStyle = 1
$sc.Description = "PecoDesk 桌面层"
$sc.Save()

Write-Host "已安装到 $dest"
Write-Host "已创建开机自启快捷方式 $lnk"

Start-Process (Join-Path $dest "pecodesk.exe")
Write-Host "已启动。托盘图标可开关桌面图标、自启与退出。"