# Build and test script for resume-download
# Usage: .\build.ps1 [build|test|run]

param(
    [Parameter(Position = 0)]
    [ValidateSet("build", "test", "test-resume", "run", "help")]
    [string]$Action = "build",

    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$RunArgs
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path "downloads")) {
    New-Item -ItemType Directory -Path "downloads" | Out-Null
}

function Invoke-Build {
    Write-Host "=== 构建 Docker 镜像 ===" -ForegroundColor Cyan
    docker build -t resume-download:latest .
    Write-Host "=== 构建完成 ===" -ForegroundColor Green
}

function Invoke-Test {
    Write-Host "=== 测试：多线程下载 Linux 内核源码 (140MB, 4 线程) ===" -ForegroundColor Cyan

    Remove-Item -Path "downloads\linux-kernel*" -Force -ErrorAction SilentlyContinue

    $url  = "https://mirrors.tuna.tsinghua.edu.cn/kernel/v6.x/linux-6.11.tar.xz"
    $out  = "/downloads/linux-kernel.tar.xz"

    Write-Host "URL: $url"
    Write-Host "输出: downloads/linux-kernel.tar.xz"
    Write-Host "线程: 4"

    docker run --rm -v "${PWD}/downloads:/downloads" resume-download:latest `
        $url -o $out -t 4
}

function Invoke-TestResume {
    Write-Host "=== 测试断点续传 ===" -ForegroundColor Cyan

    # 先完整下载
    Invoke-Test

    # 截断文件到 50MB 模拟中断
    $f = "${PWD}/downloads/linux-kernel.tar.xz"
    $fs = [System.IO.File]::OpenWrite($f)
    $fs.SetLength(50MB)
    $fs.Close()
    Write-Host "已截断到 50MB，开始续传..."

    $url = "https://mirrors.tuna.tsinghua.edu.cn/kernel/v6.x/linux-6.11.tar.xz"
    docker run --rm -v "${PWD}/downloads:/downloads" resume-download:latest `
        $url -o /downloads/linux-kernel.tar.xz -t 4
}

function Invoke-Run {
    if ($RunArgs.Count -eq 0) {
        Write-Host "用法: .\build.ps1 run <url> -o /downloads/<filename> [-t N] [-f]" -ForegroundColor Yellow
        return
    }
    docker run --rm -v "${PWD}/downloads:/downloads" resume-download:latest @RunArgs
}

function Invoke-Help {
    Write-Host @"
resume-download — 多线程断点续传下载工具

用法:
  .\build.ps1 build          构建 Docker 镜像
  .\build.ps1 test           多线程下载测试 (140MB, 4 线程)
  .\build.ps1 test-resume    断点续传测试（截断后恢复）
  .\build.ps1 run <args>     运行下载（参数直接传给程序）
  .\build.ps1 help           显示此帮助

程序参数:
  <url>               要下载的文件 URL
  -o, --output        输出文件路径（容器内 /downloads/ 路径）
  -t, --threads N     下载线程数（默认: CPU 核心数）
  -f, --force         强制重新下载

示例:
  .\build.ps1 run https://example.com/file.zip -o /downloads/file.zip
  .\build.ps1 run https://example.com/file.zip -o /downloads/file.zip -t 8
  .\build.ps1 run https://example.com/file.zip -o /downloads/file.zip -f
"@
}

switch ($Action) {
    "build"         { Invoke-Build }
    "test"          { Invoke-Test }
    "test-resume"   { Invoke-TestResume }
    "run"           { Invoke-Run }
    "help"          { Invoke-Help }
}
