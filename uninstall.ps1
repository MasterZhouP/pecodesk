# PecoDesk 卸载脚本
# 删除程序、开机自启快捷方式；配置与随笔默认保留，加 -Purge 一起删。

param([switch]$Purge)

$ErrorActionPreference = "Continue"

Get-Process pecodesk -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 600

$startup = [Environment]::GetFolderPath("Startup")
$lnk = Join-Path $startup "PecoDesk.lnk"
if (Test-Path $lnk) {
    Remove-Item $lnk -Force
    Write-Host "已删除自启快捷方式"
}

Remove-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "PecoDesk" -ErrorAction SilentlyContinue

$dest = Join-Path $env:LOCALAPPDATA "PecoDesk"
if ($Purge) {
    if (Test-Path $dest) {
        Remove-Item $dest -Recurse -Force
        Write-Host "已删除 $dest（含配置与随笔）"
    }
} else {
    $exe = Join-Path $dest "pecodesk.exe"
    if (Test-Path $exe) {
        Remove-Item $exe -Force
        Write-Host "已删除程序，配置保留在 $dest\data"
    }
}

Write-Host "完成。桌面图标可通过托盘或右键桌面 > 查看 > 显示桌面图标 恢复。"