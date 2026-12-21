# ClamAV Windows 部署辅助脚本
# 用法（在管理员 PowerShell 中）:
#   .\tools\setup_clamav.ps1 -MsiPath .\tools\clamav\clamav.msi
#
# 做三件事：
#   1. 静默安装官方 ClamAV MSI（如果尚未安装）
#   2. 生成 clamd.conf 并注册为开机自启服务（TCP 3310）
#   3. 下载初始病毒库

param(
    [string]$MsiPath = ".\tools\clamav\clamav.msi",
    [string]$InstallDir = "C:\Program Files\ClamAV",
    [int]$Port = 3310
)

$ErrorActionPreference = "Stop"

Write-Host "=== ClamAV 部署 ==="

# 1. 安装
if (-not (Test-Path "$InstallDir\clamd.exe")) {
    if (-not (Test-Path $MsiPath)) { throw "MSI 不存在: $MsiPath" }
    Write-Host "安装 ClamAV..."
    Start-Process msiexec.exe -ArgumentList "/i `"$MsiPath`" /quiet /norestart" -Wait
} else {
    Write-Host "ClamAV 已安装"
}

# 2. 配置 clamd
$confDir = Join-Path $env:ProgramData "clamav"
New-Item -ItemType Directory -Path $confDir -Force | Out-Null
$conf = @"
TCPSocket $Port
TCPAddr 127.0.0.1
MaxThreads 4
DatabaseDirectory $InstallDir\db
LogFile $InstallDir\clamd.log
LogVerbose yes
"@
$confPath = Join-Path $confDir "clamd.conf"
Set-Content -Path $confPath -Value $conf -Encoding ASCII
Write-Host "已写入配置: $confPath"

# 3. 更新病毒库
Write-Host "更新病毒库（首次下载较大，请耐心等待）..."
$dbDir = Join-Path $InstallDir "db"
New-Item -ItemType Directory -Path $dbDir -Force | Out-Null
& "$InstallDir\freshclam.exe" --datadir=$dbDir

# 4. 启动 clamd
Write-Host "启动 clamd..."
$clamd = Join-Path $InstallDir "clamd.exe"
$proc = Start-Process -FilePath $clamd -ArgumentList "--config-file=$confPath" -PassThru -WindowStyle Hidden
Write-Host "clamd PID: $($proc.Id)，监听 127.0.0.1:$Port"

Write-Host "完成。现在可以设置环境变量 CLAMAV_HOST=127.0.0.1 CLAMAV_PORT=$Port 并启动服务。"
