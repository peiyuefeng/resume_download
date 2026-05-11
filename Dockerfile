# ── 阶段 1：编译 ──
FROM rust:1.85-slim-bookworm AS builder

# 配置 apt 国内镜像（清华源）
RUN sed -i 's|http://deb.debian.org|http://mirrors.tuna.tsinghua.edu.cn|g' /etc/apt/sources.list.d/debian.sources && \
    sed -i 's|http://security.debian.org|http://mirrors.tuna.tsinghua.edu.cn|g' /etc/apt/sources.list.d/debian.sources && \
    apt-get update && apt-get install -y --no-install-recommends binutils && \
    rm -rf /var/lib/apt/lists/*

# 配置 Cargo 国内镜像（rsproxy.cn）
RUN mkdir -p /root/.cargo && \
    echo '[source.crates-io]'           >  /root/.cargo/config.toml && \
    echo 'replace-with = "rsproxy"'     >> /root/.cargo/config.toml && \
    echo ''                             >> /root/.cargo/config.toml && \
    echo '[source.rsproxy]'             >> /root/.cargo/config.toml && \
    echo 'registry = "sparse+https://rsproxy.cn/index/"' >> /root/.cargo/config.toml

WORKDIR /app

# 先复制清单文件，利用 Docker 层缓存加速依赖下载
COPY Cargo.toml Cargo.lock* ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && \
    cargo fetch && \
    rm -rf src

# 复制源码并编译
COPY src/ ./src/
RUN cargo build --release && \
    strip /app/target/release/resume-download

# ── 阶段 2：运行（极小镜像）──
FROM debian:bookworm-slim

# 配置 apt 国内镜像
RUN sed -i 's|http://deb.debian.org|http://mirrors.tuna.tsinghua.edu.cn|g' /etc/apt/sources.list.d/debian.sources && \
    sed -i 's|http://security.debian.org|http://mirrors.tuna.tsinghua.edu.cn|g' /etc/apt/sources.list.d/debian.sources && \
    apt-get update && apt-get install -y --no-install-recommends ca-certificates && \
    rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/resume-download /usr/local/bin/resume-download

WORKDIR /downloads
ENTRYPOINT ["resume-download"]
CMD ["--help"]