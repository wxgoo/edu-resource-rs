# 以管理员身份运行：停止并卸载 Windows 服务
$ErrorActionPreference = 'Stop'
$service = 'EduResourceRs'
$svc = Get-Service -Name $service -ErrorAction SilentlyContinue
if (-not $svc) {
    Write-Host '服务不存在。'
    exit 0
}
if ($svc.Status -eq 'Running') { Stop-Service -Name $service -Force }
& (Join-Path $PSScriptRoot 'edu-resource-rs.exe') --uninstall-service
Remove-ItemProperty -Path "HKLM:\SYSTEM\CurrentControlSet\Services\$service" -Name Environment -ErrorAction SilentlyContinue
Write-Host "服务已卸载：$service" -ForegroundColor Green
