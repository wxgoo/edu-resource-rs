# 以管理员身份运行：安装并启动 Windows 服务（无控制台窗口）
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $root

$service = 'EduResourceRs'
$keyFile = Join-Path $root 'data/session.key'
New-Item -ItemType Directory -Force -Path (Split-Path $keyFile) | Out-Null
if (-not (Test-Path $keyFile)) {
    $bytes = New-Object byte[] 64
    [System.Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $hex = [System.BitConverter]::ToString($bytes).Replace('-', '').ToLower()
    [System.IO.File]::WriteAllText($keyFile, $hex, (New-Object System.Text.UTF8Encoding($false)))
}
$sessionKey = ([System.IO.File]::ReadAllText($keyFile)).Trim()
if ($sessionKey.Length -ne 128) { throw 'data/session.key 内容无效，应为 128 个 hex 字符。' }

$envLines = @(
    "SESSION_KEY=$sessionKey",
    "DATABASE_URL=$root\data\edu.db",
    "MEDIA_DIR=$root\media",
    "ELIB_ROOT=$root\elib",
    "STATIC_DIR=$root\static",
    "UPLOAD_DIR=$root\uploads",
    "TLS_DIR=$root\data\tls",
    'PORT=3100',
    'RUST_LOG=edu_resource_rs=info'
)

if (-not (Get-Service -Name $service -ErrorAction SilentlyContinue)) {
    & (Join-Path $root 'edu-resource-rs.exe') --install-service
}
$regPath = "HKLM:\SYSTEM\CurrentControlSet\Services\$service"
New-ItemProperty -Path $regPath -Name Environment -PropertyType MultiString -Value $envLines -Force | Out-Null
Set-Service -Name $service -StartupType Automatic
if ((Get-Service -Name $service).Status -ne 'Running') { Start-Service -Name $service }

Write-Host "服务已安装并启动：$service" -ForegroundColor Green
Write-Host '访问 https://localhost:3100'
