# net-tray 一键构建·部署·重启脚本
# 改完代码后运行本脚本：cargo build → 把 exe 部署到 C:\Users\lzhiy\Tools\net-tray → 重启托盘。
#
# 为什么要部署到 Tools 而不是直接跑工作区产物：
#   DSH 工作区带 Low 完整性标签，在工作区编译的 exe 会继承它，进程以 Low 完整性
#   运行时会被 Windows UIPI 拦截、无法向资源管理器注册托盘图标（Shell_NotifyIconW 返回 err=5）。
#   Tools 目录没有完整性标签，从那里启动进程跑在 Medium，托盘即可正常注册。
#   （详见记忆 lesson：DSH 工作区 Low 完整性 → UIPI → 托盘注册失败）
#
# 运行方式：
#   终端里：  powershell -NoProfile -ExecutionPolicy Bypass -File deploy.ps1
#   或：     右键本文件 → 使用 PowerShell 运行
#
# 注意：本脚本只部署 exe，不会碰 Tools 里的 net-tray.json（那是你的运行时配置）。

$ToolsDir = "C:\Users\lzhiy\Tools\net-tray"
$ProjDir  = $PSScriptRoot
$ExeSrc   = Join-Path $ProjDir "target\release\net-tray.exe"
$ExeDst   = Join-Path $ToolsDir "net-tray.exe"

if (-not (Test-Path $ExeSrc)) {
    Write-Host "[错误] 找不到编译产物 $ExeSrc，请先确认项目能构建。" -ForegroundColor Red
    exit 1
}

Write-Host "[1/4] 编译中（cargo build --release）..." -ForegroundColor Cyan
Push-Location $ProjDir
cargo build --release
$buildCode = $LASTEXITCODE
Pop-Location
if ($buildCode -ne 0) {
    Write-Host "[错误] 编译失败（退出码 $buildCode），已中止部署。请修复代码后重试。" -ForegroundColor Red
    exit 1
}
Write-Host "      编译成功。" -ForegroundColor Green

Write-Host "[2/4] 停止正在运行的 net-tray..." -ForegroundColor Cyan
Get-Process net-tray -ErrorAction SilentlyContinue | Stop-Process -Force
# 等待进程完全退出并释放 exe 文件锁（最多 10 秒），避免下一步复制时撞锁
$deadline = (Get-Date).AddSeconds(10)
while ((Get-Process net-tray -ErrorAction SilentlyContinue) -and ((Get-Date) -lt $deadline)) {
    Start-Sleep -Milliseconds 200
}

Write-Host "[3/4] 部署 exe 到 $ToolsDir ..." -ForegroundColor Cyan
if (-not (Test-Path $ToolsDir)) {
    New-Item -ItemType Directory -Path $ToolsDir -Force | Out-Null
}
try {
    Copy-Item -Path $ExeSrc -Destination $ExeDst -Force -ErrorAction Stop
} catch {
    Write-Host "[错误] 复制失败：$_" -ForegroundColor Red
    Write-Host "       常见原因：net-tray 仍在运行锁住了文件，请稍后重试。" -ForegroundColor Yellow
    exit 1
}

Write-Host "[4/4] 启动托盘..." -ForegroundColor Cyan
Start-Process -FilePath $ExeDst -WorkingDirectory $ToolsDir
Start-Sleep -Seconds 2

$proc = Get-Process net-tray -ErrorAction SilentlyContinue
if ($proc) {
    Write-Host ""
    Write-Host "[完成] 已部署并启动（PID $($proc.Id)）。请看任务栏右下角通知区的图标（可能藏在 ^ 溢出区里）。" -ForegroundColor Green
} else {
    Write-Host ""
    Write-Host "[警告] 未检测到 net-tray 进程，可能启动失败，请手动检查。" -ForegroundColor Yellow
}