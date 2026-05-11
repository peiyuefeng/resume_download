use anyhow::{bail, Context, Result};
use clap::Parser;
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

// ── CLI ─────────────────────────────────────
#[derive(Parser, Debug)]
#[command(name = "resume-download", version, about = "多线程断点续传下载工具")]
struct Args {
    /// 要下载的文件 URL
    url: String,

    /// 输出文件路径
    #[arg(short = 'o', long = "output")]
    output: PathBuf,

    /// 下载线程数（默认: CPU 核心数）
    #[arg(short = 't', long = "threads")]
    threads: Option<usize>,

    /// 强制重新下载（忽略已有分片）
    #[arg(short = 'f', long = "force")]
    force: bool,
}

// ── 分片描述 ──
struct Chunk {
    index: usize,
    start: u64,
    end: u64,   // inclusive
    size: u64,  // end - start + 1
    part_path: PathBuf,
    done: bool,
}

/// 包装 Write，增量更新分片进度条 + 可选总进度条
struct ProgressWriter<'a> {
    inner: &'a mut dyn Write,
    pb: &'a ProgressBar,
    total_pb: Option<&'a ProgressBar>,
}

impl Write for ProgressWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.pb.inc(n as u64);
        if let Some(tb) = self.total_pb {
            tb.inc(n as u64);
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

// ── 工具函数 ──
fn default_threads() -> usize {
    thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

fn part_path(output: &PathBuf, index: usize) -> PathBuf {
    let stem = output.file_stem().unwrap().to_string_lossy();
    let ext = output
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let parent = output.parent().unwrap_or(std::path::Path::new("."));
    parent.join(format!("{}.part.{}{}", stem, index, ext))
}

// ── 进度条样式 ──
const BAR_CHARS: &str = "█▌ ";

fn chunk_style() -> ProgressStyle {
    ProgressStyle::default_bar()
        .template("{spinner:.green} P{prefix} [{bar:30.cyan/blue}] {bytes}/{total_bytes} @ {bytes_per_sec} {msg}")
        .unwrap()
        .progress_chars(BAR_CHARS)
}

fn total_style() -> ProgressStyle {
    ProgressStyle::default_bar()
        .template("  ▶ [{bar:40.green/white}] {bytes}/{total_bytes} @ {bytes_per_sec} ({eta})")
        .unwrap()
        .progress_chars(BAR_CHARS)
}

fn single_style() -> ProgressStyle {
    ProgressStyle::default_bar()
        .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {bytes}/{total_bytes} @ {bytes_per_sec} ({eta})")
        .unwrap()
        .progress_chars(BAR_CHARS)
}

fn assemble_style() -> ProgressStyle {
    ProgressStyle::default_bar()
        .template("  ╰ [{bar:30.green/white}] {pos}/{len}")
        .unwrap()
        .progress_chars(BAR_CHARS)
}

// ── 主流程 ──────────────────────────────────
fn main() -> Result<()> {
    let args = Args::parse();
    let num_threads = args.threads.unwrap_or_else(default_threads).max(1);

    let client = reqwest::blocking::Client::builder()
        .user_agent("resume-download/0.3")
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .context("创建 HTTP 客户端失败")?;

    // ── HEAD ──
    let head = client
        .head(&args.url)
        .send()
        .context("HEAD 请求失败，请检查 URL")?;
    if !head.status().is_success() {
        bail!("服务器返回 {}", head.status());
    }

    let total_size: u64 = head
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .context("无法确定文件大小（服务器未提供 Content-Length）")?;

    let accepts_ranges = head
        .headers()
        .get("accept-ranges")
        .map(|v| v.to_str().unwrap_or("") == "bytes")
        .unwrap_or(false);

    println!(
        " 文件: {} ({:.2} MB)  |  Range: {}  |  线程: {}",
        args.url,
        total_size as f64 / 1_048_576.0,
        if accepts_ranges { "✓" } else { "✗" },
        num_threads
    );

    if !accepts_ranges || num_threads == 1 {
        return download_single(&client, &args, total_size, accepts_ranges);
    }

    // ── 分片 ──
    let chunk_size = total_size / num_threads as u64;
    let mut chunks: Vec<Chunk> = Vec::with_capacity(num_threads);

    for i in 0..num_threads {
        let start = i as u64 * chunk_size;
        let end = if i == num_threads - 1 {
            total_size - 1
        } else {
            start + chunk_size - 1
        };
        let size = end - start + 1;
        let pp = part_path(&args.output, i);

        let done = if args.force {
            let _ = fs::remove_file(&pp);
            false
        } else if pp.exists() {
            if fs::metadata(&pp).map(|m| m.len() == size).unwrap_or(false) {
                true
            } else {
                let _ = fs::remove_file(&pp);
                false
            }
        } else {
            false
        };

        chunks.push(Chunk { index: i, start, end, size, part_path: pp, done });
    }

    let pending_count = chunks.iter().filter(|c| !c.done).count();
    if pending_count == 0 {
        println!("所有分片已就绪，直接组装...");
        return assemble(&args.output, &chunks);
    }

    // ── 多进度条：总条 + 分片条 ──
    let mp = MultiProgress::new();

    // 总进度条
    let total_pb = mp.add(ProgressBar::new(total_size));
    total_pb.set_style(total_style());
    let completed_bytes: u64 = chunks.iter().filter(|c| c.done).map(|c| c.size).sum();
    total_pb.set_position(completed_bytes);
    if pending_count == 0 {
        total_pb.finish_with_message("✓");
    }

    // 分片进度条
    let bars: Vec<ProgressBar> = chunks
        .iter()
        .map(|c| {
            let pb = mp.add(ProgressBar::new(c.size));
            pb.set_style(chunk_style());
            pb.set_prefix(format!("{}/{}", c.index + 1, num_threads));
            if c.done {
                pb.set_position(c.size);
                pb.finish_with_message("✓");
            }
            pb
        })
        .collect();

    // ── 并发下载 ──
    let errors = Arc::new(Mutex::new(Vec::new()));

    thread::scope(|s| {
        for (i, chunk) in chunks.iter().enumerate() {
            if chunk.done {
                continue;
            }
            let client = client.clone();
            let url = args.url.clone();
            let bar = bars[i].clone();
            let tpb = total_pb.clone();
            let errors = Arc::clone(&errors);

            s.spawn(move || {
                if let Err(e) = download_chunk(&client, &url, chunk, &bar, &tpb) {
                    errors
                        .lock()
                        .unwrap()
                        .push(format!("分片 {}: {}", i + 1, e));
                }
            });
        }
    });

    // ── 错误检查 ──
    let errs = Arc::try_unwrap(errors).unwrap().into_inner().unwrap();
    if !errs.is_empty() {
        for e in &errs {
            eprintln!("  {}", e);
        }
        bail!("{} 个分片下载失败，分片已保留，可续传", errs.len());
    }

    total_pb.finish_with_message("✓");
    mp.clear().ok();

    // ── 组装 ──
    assemble(&args.output, &chunks)?;

    // ── 清理 ──
    for chunk in &chunks {
        let _ = fs::remove_file(&chunk.part_path);
    }

    println!("\n ✓ 下载完成: {}", args.output.display());
    Ok(())
}

// ── 单线程回退 ──────────────────────────────
fn download_single(
    client: &reqwest::blocking::Client,
    args: &Args,
    total_size: u64,
    accepts_ranges: bool,
) -> Result<()> {
    let mut downloaded: u64 = 0;

    if !args.force && args.output.exists() {
        let meta = fs::metadata(&args.output)?;
        downloaded = meta.len();
        if downloaded >= total_size {
            println!("文件已完整下载: {}", args.output.display());
            return Ok(());
        }
        if !accepts_ranges {
            println!("服务器不支持 Range，重新下载");
            downloaded = 0;
            fs::remove_file(&args.output)?;
        }
    }

    let pb = ProgressBar::new(total_size);
    pb.set_style(single_style());
    pb.set_position(downloaded);

    let mut req = client.get(&args.url);
    if downloaded > 0 && accepts_ranges {
        req = req.header("Range", format!("bytes={}-", downloaded));
    }

    let mut resp = req.send().context("下载请求失败")?;

    let mut file = match resp.status() {
        s if s == reqwest::StatusCode::PARTIAL_CONTENT => File::options()
            .create(true)
            .append(true)
            .open(&args.output)
            .context("打开文件失败")?,
        s if s == reqwest::StatusCode::OK => {
            if downloaded > 0 {
                println!("服务器返回全文（忽略 Range），从头下载");
                pb.set_position(0);
            }
            File::create(&args.output).context("创建文件失败")?
        }
        s => bail!("意外的响应状态码: {}", s),
    };

    let mut pw = ProgressWriter {
        inner: &mut file,
        pb: &pb,
        total_pb: None,
    };
    resp.copy_to(&mut pw)
        .context("下载中断，部分文件已保留，可续传")?;

    pb.finish_with_message("✓");
    println!(" 文件保存至: {}", args.output.display());
    Ok(())
}

// ── 分片下载 ────────────────────────────────
fn download_chunk(
    client: &reqwest::blocking::Client,
    url: &str,
    chunk: &Chunk,
    pb: &ProgressBar,
    total_pb: &ProgressBar,
) -> Result<()> {
    let range = format!("bytes={}-{}", chunk.start, chunk.end);
    let mut resp = client
        .get(url)
        .header("Range", &range)
        .send()
        .context("分片请求失败")?;

    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        bail!(
            "分片 {}: 服务器返回 {}（期望 206）",
            chunk.index + 1,
            resp.status()
        );
    }

    let mut file = File::create(&chunk.part_path)
        .with_context(|| format!("创建分片文件失败: {}", chunk.part_path.display()))?;

    {
        let mut pw = ProgressWriter {
            inner: &mut file,
            pb,
            total_pb: Some(total_pb),
        };
        resp.copy_to(&mut pw)
            .with_context(|| format!("分片 {} 下载中断", chunk.index + 1))?;
    }

    file.flush()?;
    pb.finish_with_message("✓");
    Ok(())
}

// ── 组装分片 ────────────────────────────────
fn assemble(output: &PathBuf, chunks: &[Chunk]) -> Result<()> {
    println!(" 正在组装 {} 个分片...", chunks.len());
    let pb = ProgressBar::new(chunks.len() as u64);
    pb.set_style(assemble_style());

    let mut out = File::create(output).context("创建输出文件失败")?;

    for chunk in chunks {
        let mut part = File::open(&chunk.part_path)
            .with_context(|| format!("打开分片 {} 失败", chunk.index + 1))?;
        io::copy(&mut part, &mut out)
            .with_context(|| format!("组装分片 {} 失败", chunk.index + 1))?;
        pb.inc(1);
    }

    pb.finish_with_message("✓");
    Ok(())
}
