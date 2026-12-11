$ErrorActionPreference = 'Stop'

# 链接器：优先用环境变量，其次用仓库旁边的 tools\llvm-mingw-*，最后用 PATH 里的 gcc
$mingw = $env:PECODESK_MINGW
if (-not $mingw) {
    $found = Get-ChildItem -Path (Join-Path $PSScriptRoot '..\tools') -Filter 'llvm-mingw*' -Directory -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($found) { $mingw = Join-Path $found.FullName 'bin' }
}
if ($mingw -and (Test-Path $mingw)) {
    $env:PATH = "$mingw;$env:USERPROFILE\.cargo\bin;$env:PATH"
} else {
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
    Write-Host "警告：未找到 llvm-mingw，将使用 PATH 中的链接器" -ForegroundColor Yellow
}

$self = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\lib\self-contained"
$env:RUSTFLAGS = "-C target-feature=+crt-static -C link-self-contained=yes -L $self"

# 跳过 proc-macro2 的 build.rs 目录清理，某些受限目录下会失败
$env:RUSTC_STAGE = '1'

Push-Location $PSScriptRoot
try {
    cargo build --release 2>&1 | ForEach-Object { $_ }
    $code = $LASTEXITCODE
} finally {
    Pop-Location
}

$exe = Join-Path $PSScriptRoot 'target\x86_64-pc-windows-gnu\release\pecodesk.exe'
if ($code -eq 0 -and (Test-Path $exe)) {
    $kb = [int]((Get-Item $exe).Length / 1KB)
    Write-Output "BUILD_OK  exe=${kb}KB"
} else {
    Write-Output "BUILD_FAIL code=$code"
}
exit $code