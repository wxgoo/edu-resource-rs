# 教学资源库 Rust 版一键启动脚本
# 双击 start.bat 或在本目录执行: powershell -ExecutionPolicy Bypass -File .\start.ps1

$ErrorActionPreference = 'Stop'
Set-Location -Path $PSScriptRoot

# 若存在新版本程序，先替换旧 exe（需先停止正在运行的服务）。
$exe = Join-Path $PSScriptRoot 'edu-resource-rs.exe'
$newExe = Join-Path $PSScriptRoot 'edu-resource-rs.exe.new'
if (Test-Path $newExe) {
    try {
        Move-Item -Force -Path $newExe -Destination $exe
        Write-Host '已更新主程序' -ForegroundColor Green
    } catch {
        Write-Host "主程序更新失败，请先停止正在运行的服务：$($_.Exception.Message)" -ForegroundColor Yellow
    }
}

$port = if ($env:PORT) { $env:PORT } else { '3100' }
$env:PORT = $port

$keyFile = Join-Path $PSScriptRoot 'data/session.key'
New-Item -ItemType Directory -Force -Path (Split-Path $keyFile) | Out-Null

if ($env:SESSION_KEY) {
    if ($env:SESSION_KEY.Length -ne 128) {
        throw 'SESSION_KEY 必须是 128 个 hex 字符（64 字节）。'
    }
    if (-not (Test-Path $keyFile)) {
        [System.IO.File]::WriteAllText($keyFile, $env:SESSION_KEY, (New-Object System.Text.UTF8Encoding($false)))
        Write-Host "已将当前 SESSION_KEY 保存到 $keyFile" -ForegroundColor Green
    }
} elseif (Test-Path $keyFile) {
    $env:SESSION_KEY = ([System.IO.File]::ReadAllText($keyFile)).Trim()
    if ($env:SESSION_KEY.Length -ne 128) {
        throw "$keyFile 内容无效，应为 128 个 hex 字符。"
    }
} else {
    $bytes = New-Object byte[] 64
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $hex = [System.BitConverter]::ToString($bytes).Replace('-', '').ToLower()
    [System.IO.File]::WriteAllText($keyFile, $hex, (New-Object System.Text.UTF8Encoding($false)))
    $env:SESSION_KEY = $hex
    Write-Host "已生成会话密钥并保存到 $keyFile" -ForegroundColor Green
}

if (-not $env:MEDIA_DIR) { $env:MEDIA_DIR = Join-Path $PSScriptRoot 'media' }
if (-not $env:ELIB_ROOT) { $env:ELIB_ROOT = Join-Path $PSScriptRoot 'elib' }

Write-Host "服务地址: https://localhost:$port" -ForegroundColor Cyan
Write-Host "媒体目录: $env:MEDIA_DIR" -ForegroundColor DarkGray
Write-Host "电子阅览室根目录: $env:ELIB_ROOT" -ForegroundColor DarkGray
Write-Host '按 Ctrl+C 停止服务' -ForegroundColor DarkGray

& (Join-Path $PSScriptRoot 'edu-resource-rs.exe')
