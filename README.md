# resume-download

多线程断点续传下载工具，基于 Rust + Docker 构建，不在宿主机安装任何工具。

## 前置条件

- Docker（Windows 下推荐 Docker Desktop）

## 快速开始

### 1. 构建镜像

```powershell
.\build.ps1 build
```

### 2. 测试下载（4 线程，140MB）

```powershell
.\build.ps1 test
```

### 3. 测试断点续传

```powershell
.\build.ps1 test-resume
```

### 4. 下载文件

```powershell
# 默认线程数（CPU 核数）
.\build.ps1 run https://example.com/file.zip -o /downloads/file.zip

# 指定 8 线程
.\build.ps1 run https://example.com/file.zip -o /downloads/file.zip -t 8

# 强制重新下载
.\build.ps1 run https://example.com/file.zip -o /downloads/file.zip -f
```

## 多线程断点续传原理

1. HEAD 请求获取 `Content-Length`，确认 `Accept-Ranges: bytes`
2. 将文件等分为 N 片（N = 线程数），每片对应独立的 Range 请求
3. 检查各分片文件 `output.part.0`, `output.part.1` ... 是否已完整
4. 并发下载缺失/不完整的分片（`std::thread::scope` + `indicatif::MultiProgress`）
5. 全部完成 → 按序拼接为最终文件，清理分片
6. 中断保留分片，下次仅补下缺失片

## 参数说明

| 参数 | 说明 |
|------|------|
| `<url>` | 下载 URL（必填，位置参数） |
| `-o, --output` | 输出文件路径（必填） |
| `-t, --threads` | 线程数，默认 CPU 核心数 |
| `-f, --force` | 强制重新下载，忽略已有分片 |

## Docker Compose

```powershell
docker compose build
docker compose run --rm resume-download <url> -o /downloads/file -t 4
```

## 国内镜像

| 层级 | 镜像源 |
|------|--------|
| apt | `mirrors.tuna.tsinghua.edu.cn` |
| crates.io | `sparse+https://rsproxy.cn/index/` |

## 项目结构

```
resume_download/
├── Cargo.toml              # Rust 项目配置
├── src/main.rs             # 主程序（~330 行）
├── Dockerfile              # 多阶段构建
├── docker-compose.yml      # Compose 配置
├── build.ps1               # 构建/测试/运行脚本
├── .dockerignore
└── downloads/              # 下载输出目录
```
