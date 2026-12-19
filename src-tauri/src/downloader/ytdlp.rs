//! Runs the yt-dlp process safely: argument-vector spawning (no shell),
//! line-based progress parsing, cooperative cancellation and error capture.

use std::path::Path;
use std::time::Duration;

use nova_core::progress::{parse_phase, parse_ytdlp_final_file, parse_ytdlp_progress, Phase, ProgressSample};
use nova_core::{NovaError, Result};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::system::NoWindow;

/// Stream of updates from the running engine.
#[derive(Debug, Clone)]
pub enum YtUpdate {
    Progress(ProgressSample),
    Phase(Phase),
}

pub struct YtOutcome {
    pub final_path: Option<std::path::PathBuf>,
}

/// Spawn yt-dlp with `args` and drive it until completion, cancellation or
/// failure. The URL is inside `args` as a single argument — it never touches
/// a shell.
pub async fn run_ytdlp(
    engine: &Path,
    args: &[String],
    token: nova_core::downloader::CancelToken,
    mut on_update: impl FnMut(YtUpdate) + Send,
) -> Result<YtOutcome> {
    use std::process::Stdio;

    let mut child = Command::new(engine)
        .args(args)
        .no_window()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                NovaError::EngineMissing(engine.display().to_string())
            } else {
                NovaError::Engine(format!("spawn: {e}"))
            }
        })?;

    let stdout = child.stdout.take().ok_or_else(|| NovaError::Engine("no stdout".into()))?;
    let stderr = child.stderr.take().ok_or_else(|| NovaError::Engine("no stderr".into()))?;

    // Collect the tail of stderr for error reporting (secrets scrubbed later).
    let stderr_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
        let mut line = String::new();
        loop {
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let l = line.trim_end().to_string();
                    line.clear();
                    if !l.is_empty() {
                        if tail.len() >= 40 {
                            tail.pop_front();
                        }
                        tail.push_back(l);
                    }
                }
            }
        }
        tail
    });

    let mut reader = BufReader::new(stdout).lines();
    let mut final_path: Option<std::path::PathBuf> = None;
    let mut cancelled = false;
    let mut stdout_tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();

    loop {
        tokio::select! {
            _ = token.cancelled() => {
                cancelled = true;
                // kill_on_drop handles the child when we drop it, but be
                // explicit so yt-dlp sees termination immediately.
                let _ = child.kill().await;
                break;
            }
            line = reader.next_line() => {
                match line {
                    Ok(None) => break,
                    Ok(Some(l)) => {
                        if let Some(s) = parse_ytdlp_progress(&l) {
                            on_update(YtUpdate::Progress(s));
                        } else if let Some(p) = parse_phase(&l) {
                            on_update(YtUpdate::Phase(p));
                        } else if let Some(f) = parse_ytdlp_final_file(&l) {
                            final_path = Some(std::path::PathBuf::from(f));
                        } else if !l.trim().is_empty() {
                            if stdout_tail.len() >= 20 {
                                stdout_tail.pop_front();
                            }
                            stdout_tail.push_back(l);
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }

    let status = child.wait().await.ok();
    let tail: Vec<String> = stderr_task
        .await
        .unwrap_or_default()
        .into_iter()
        .collect();

    if cancelled {
        return Err(NovaError::Cancelled);
    }

    // Treat any `ERROR:` line (stderr or stdout) as a failure.
    let err_line = tail
        .iter()
        .rev()
        .find(|l| l.contains("ERROR:"))
        .cloned()
        .or_else(|| {
            stdout_tail
                .iter()
                .rev()
                .find(|l| l.contains("ERROR:"))
                .cloned()
        });
    if let Some(err_line) = err_line {
        let idx = err_line.find("ERROR:").map(|i| i + "ERROR:".len()).unwrap_or(0);
        let msg = err_line[idx..].trim().to_string();
        return Err(nova_core::error::map_engine_error(&msg));
    }

    // Non-zero exit without an `ERROR:` marker: report the last useful line
    // instead of pretending the download succeeded.
    if let Some(st) = status {
        if !st.success() {
            let last = tail
                .last()
                .cloned()
                .or_else(|| stdout_tail.back().cloned())
                .unwrap_or_else(|| format!("yt-dlp exited with {st}"));
            return Err(nova_core::error::map_engine_error(&last));
        }
    }

    if final_path.is_none() {
        // Fallback: yt-dlp printed the file path in the last log lines
        // ("has already been downloaded" / "Destination:" patterns).
        final_path = tail
            .iter()
            .rev()
            .find_map(|l| l.strip_prefix("[Merger] Merging formats into "))
            .map(|s| s.trim_matches('"').to_string())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                stdout_tail.iter().rev().find_map(|l| {
                    l.strip_prefix("[download] ")
                        .and_then(|s| s.strip_suffix(" has already been downloaded"))
                        .map(|s| std::path::PathBuf::from(s.trim()))
                })
            });
    }

    Ok(YtOutcome { final_path })
}

/// Run `yt-dlp -J` for analysis with a hard timeout. Returns raw JSON text.
pub async fn analyze_with_ytdlp(
    engine: &Path,
    url: &str,
    timeout_secs: u64,
    js_runtime: Option<&Path>,
    cache_dir: Option<&Path>,
) -> Result<String> {
    use std::process::Stdio;

    let mut args: Vec<String> = vec![
        "-J".into(),
        "--no-playlist".into(),
        "--no-warnings".into(),
        "--ignore-config".into(),
        "--no-color".into(),
        "--socket-timeout".into(),
        "15".into(),
        "--retries".into(),
        "3".into(),
        "--extractor-retries".into(),
        "2".into(),
        // Analysis only needs the format list: skip the extra requests that
        // exist purely to list auto-translated subtitle tracks.
        "--extractor-args".into(),
        "youtube:skip=translated_subs".into(),
        // Never pick up a stray playlist/ratelimit config, never write files.
        "--no-write-comments".into(),
        "--no-write-subs".into(),
    ];
    if let Some(dir) = cache_dir {
        // A persistent, writable cache keeps the solved YouTube player
        // signature, so the second analysis is dramatically faster.
        args.push("--cache-dir".into());
        args.push(dir.display().to_string());
    }
    if let Some(rt) = js_runtime {
        args.push("--js-runtimes".into());
        args.push(format!("quickjs:{}", rt.display()));
    }
    args.push(url.to_string());

    let mut child = Command::new(engine)
        .args(&args)
        .no_window()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| NovaError::EngineMissing(format!("{}: {e}", engine.display())))?;

    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();

    let out_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut stdout, &mut buf)
            .await
            .map(|_| buf)
            .map_err(|e| NovaError::Io(e))
    });
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut stderr, &mut buf)
            .await
            .map(|_| buf)
            .map_err(|e| NovaError::Io(e))
    });

    let timeout = tokio::time::timeout(Duration::from_secs(timeout_secs), async {
        let out = out_task
            .await
            .map_err(|e| NovaError::Other(format!("join: {e}")))??;
        let err = err_task
            .await
            .map_err(|e| NovaError::Other(format!("join: {e}")))??;
        let status = child.wait().await;
        Ok::<_, NovaError>((out, err, status))
    })
    .await;

    match timeout {
        Err(_) => {
            let _ = child.kill().await;
            Err(NovaError::Engine("analysis timed out".into()))
        }
        Ok(Err(e)) => Err(e),
        Ok(Ok((bytes, err_bytes, status))) => {
            let ok_exit = status.map(|s| s.success()).unwrap_or(true);
            if !bytes.is_empty() && ok_exit {
                return Ok(String::from_utf8_lossy(&bytes).into_owned());
            }
            // Surface yt-dlp's own error (private video, login required,
            // unsupported site, …) instead of a generic message.
            let err_text = String::from_utf8_lossy(&err_bytes);
            let msg = err_text
                .lines()
                .rev()
                .find(|l| l.contains("ERROR:"))
                .map(|l| {
                    l.split_once("ERROR:")
                        .map(|(_, rest)| rest.trim().to_string())
                        .unwrap_or_else(|| l.trim().to_string())
                })
                .filter(|s| !s.is_empty());
            match msg {
                Some(m) => Err(nova_core::error::map_engine_error(&m)),
                None if bytes.is_empty() => Err(NovaError::UnsupportedUrl),
                None => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            }
        }
    }
}

/// Start the engine once in the background so its first real use is fast:
/// a PyInstaller one-file binary unpacks itself and gets scanned by the
/// antivirus on first launch, which can cost several seconds.
pub async fn warm_up(engine: &Path) {
    use std::process::Stdio;
    let started = std::time::Instant::now();
    let res = tokio::time::timeout(
        Duration::from_secs(40),
        Command::new(engine)
            .arg("--version")
            .no_window()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await;
    tracing::info!(
        "engine warm-up finished in {} ms ({})",
        started.elapsed().as_millis(),
        if matches!(res, Ok(Ok(_))) { "ok" } else { "skipped" }
    );
}
