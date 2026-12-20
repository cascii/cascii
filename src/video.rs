use anyhow::{anyhow, Context, Result};
use std::path::Path;
use std::process::{Command as ProcCommand, Stdio};

use crate::preprocessing::build_frame_extraction_vf;
use crate::{CancelToken, FfmpegConfig, Progress, VideoOptions};

use std::process::Child;
use std::time::Duration;

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(crate) fn check_cancel(token: Option<&CancelToken>) -> Result<()> {
    if token.is_some_and(CancelToken::is_cancelled) {
        return Err(crate::Cancelled.into());
    }
    Ok(())
}

fn run_ffmpeg_cancellable(mut command: ProcCommand, cancel: Option<&CancelToken>, what: &str) -> Result<()> {
    check_cancel(cancel)?;
    let mut child = ChildGuard(command.stdin(Stdio::null()).stdout(Stdio::null()).spawn().with_context(|| format!("spawning {what}"))?);
    loop {
        check_cancel(cancel)?;
        if let Some(status) = child.0.try_wait().with_context(|| format!("waiting for {what}"))? {
            anyhow::ensure!(status.success(), "{what} failed");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// The supervisor owns the child even when the writer is blocked in write_all.
// Dropping the sender on a producer error or panic stops and reaps the encoder.
pub(crate) fn encode(
    mut command: ProcCommand, output: &Path, cancel: Option<&CancelToken>,
    write: impl FnOnce(&mut std::process::ChildStdin) -> Result<()>,
) -> Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    use std::sync::mpsc::{channel, RecvTimeoutError};
    check_cancel(cancel)?;
    let parent = output.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let workspace = tempfile::tempdir_in(parent)?;
    let staged = workspace.path().join(output.file_name().context("missing output file name")?);
    // Keep diagnostics off a bounded pipe. Read only the tail on failure.
    let mut log = tempfile::tempfile()?;
    let mut child = ChildGuard(command.arg(&staged).stdin(Stdio::piped()).stdout(Stdio::null())
        .stderr(log.try_clone()?).spawn().context("spawning ffmpeg encoder")?);
    let mut stdin = child.0.stdin.take().context("opening ffmpeg stdin")?;
    let status = std::thread::scope(|scope| -> Result<_> {
        let (done, receiver) = channel();
        let process = scope.spawn(move || -> Result<_> {
            let mut finishing = false;
            loop {
                check_cancel(cancel)?;
                if let Some(status) = child.0.try_wait()? {
                    return Ok(Some(status));
                }
                if finishing {
                    std::thread::sleep(Duration::from_millis(10));
                } else {
                    match receiver.recv_timeout(Duration::from_millis(10)) {
                        Ok(()) => finishing = true,
                        Err(RecvTimeoutError::Disconnected) => return Ok(None),
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                }
            }
        });
        let result = write(&mut stdin);
        drop(stdin);
        if result.is_ok() {
            let _ = done.send(());
        }
        drop(done);
        let status = process.join().map_err(|_| anyhow!("encoder supervisor panicked"))??;
        check_cancel(cancel)?;
        result?;
        status.context("encoder stopped")
    });
    if !matches!(&status, Ok(exit) if exit.success()) {
        let offset = log.metadata()?.len().saturating_sub(65536);
        log.seek(SeekFrom::Start(offset))?;
        let mut tail = Vec::new();
        log.take(65536).read_to_end(&mut tail)?;
        let message = String::from_utf8_lossy(&tail);
        if let Err(error) = status {
            if message.is_empty() || crate::is_cancelled_error(&error) {return Err(error);}
            return Err(error.context(format!("ffmpeg encoding failed: {message}")));
        }
        return Err(anyhow!("ffmpeg encoding failed: {message}"));
    }
    check_cancel(cancel)?;
    std::fs::rename(&staged, output).with_context(|| format!("publishing {}", output.display()))?;
    Ok(())
}

fn input_args(command: &mut ProcCommand, input: &Path, start: Option<&str>, end: Option<&str>) {
    let start = start.filter(|s| !s.is_empty() && *s != "0");
    if let Some(s) = start {command.arg("-ss").arg(s);}
    command.arg("-i").arg(input);
    if let Some(end) = end.filter(|s| !s.is_empty()) {
        if let Some(start) = start {
            let duration = parse_timestamp(end) - parse_timestamp(start);
            if duration > 0.0 {command.arg("-t").arg(duration.to_string());}
        } else {
            command.arg("-t").arg(end);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn extract_video_frames(input: &Path, out_dir: &Path, columns: u32, fps: u32, start: Option<&str>, end: Option<&str>, preprocess_filter: Option<&str>, ffmpeg_config: &FfmpegConfig, cancel: Option<&CancelToken>) -> Result<()> {
    let options = VideoOptions {columns, fps, start: start.map(str::to_string), end: end.map(str::to_string), extract_audio: false, preprocess_filter: preprocess_filter.map(str::to_string)};
    extract_frames_at_width(input, out_dir, Some(columns), &options, ffmpeg_config, cancel)
}

pub(crate) fn extract_source_frames(input: &Path, out_dir: &Path, options: &VideoOptions, config: &FfmpegConfig, cancel: Option<&CancelToken>) -> Result<()> {
    extract_frames_at_width(input, out_dir, None, options, config, cancel)
}

fn extract_frames_at_width(input: &Path, out_dir: &Path, columns: Option<u32>, options: &VideoOptions, ffmpeg_config: &FfmpegConfig, cancel: Option<&CancelToken>) -> Result<()> {
    let fps = options.fps;
    let start = options.start.as_deref();
    let end = options.end.as_deref();
    let preprocess_filter = options.preprocess_filter.as_deref();
    let out_pattern = out_dir.join("frame_%04d.png");
    anyhow::ensure!(fps > 0 && columns != Some(0), "video width and FPS must be positive");
    let mut command = ProcCommand::new(ffmpeg_config.ffmpeg_cmd());
    command.args(["-loglevel", "error"]);
    input_args(&mut command, input, start, end);

    let vf_option = match columns {
        Some(columns) => build_frame_extraction_vf(columns, fps, preprocess_filter),
        None => match preprocess_filter.map(str::trim).filter(|filter| !filter.is_empty()) {
            Some(filter) => format!("{},fps={}", filter.trim_end_matches(','), fps),
            None => format!("fps={}", fps),
        },
    };
    command.arg("-vf").arg(vf_option);
    if columns.is_none() {
        // Extract one extra frame so an oversized archive is rejected, never truncated.
        command.arg("-frames:v").arg((crate::multisize::MAX_FRAMES + 1).to_string());
    }
    command.arg(out_pattern);
    run_ffmpeg_cancellable(command, cancel, "ffmpeg")
}

/// Extract video frames with progress reporting
pub(crate) fn extract_video_frames_with_progress<F: Fn(Progress) + Send + Sync>(input: &Path, out_dir: &Path, video_opts: &VideoOptions, ffmpeg_config: &FfmpegConfig, progress_callback: &F, cancel: Option<&CancelToken>) -> Result<()> {
    progress_callback(Progress::extracting_frames());
    check_cancel(cancel)?;
    // Preserve the explicit custom-probe hook. The default extractor needs no duration.
    if ffmpeg_config.ffprobe_path.is_some() {
        let mut probe = ProcCommand::new(ffmpeg_config.ffprobe_cmd());
        probe.args(["-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1"]).arg(input).stderr(Stdio::null());
        let _ = run_ffmpeg_cancellable(probe, cancel, "ffprobe");
    }
    extract_frames_at_width(input, out_dir, Some(video_opts.columns), video_opts, ffmpeg_config, cancel)
}

pub(crate) fn extract_audio(input: &Path, out_dir: &Path, start: Option<&str>, end: Option<&str>, ffmpeg_config: &FfmpegConfig, cancel: Option<&CancelToken>) -> Result<()> {
    let out_audio = out_dir.join("audio.mp3");
    let mut command = ProcCommand::new(ffmpeg_config.ffmpeg_cmd());
    command.args(["-loglevel", "error", "-y"]);
    input_args(&mut command, input, start, end);
    command.args(["-vn", "-acodec", "libmp3lame", "-q:a", "2"]).arg(out_audio);
    run_ffmpeg_cancellable(command, cancel, "ffmpeg audio extraction")?;
    Ok(())
}

pub(crate) fn parse_timestamp(s: &str) -> f64 {
    s.split(':').rev().enumerate().fold(0.0, |acc, (i, v)| acc + v.parse::<f64>().unwrap_or(0.0) * 60f64.powi(i as i32))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn cancellation_interrupts_blocked_encoder_and_preserves_output() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("old.mp4");
        std::fs::write(&path, "original")?;
        let token = CancelToken::new();
        let other = token.clone();
        let mut command = ProcCommand::new("sh");
        command.args(["-c", "exec sleep 5"]);
        let start = std::time::Instant::now();
        let cancel = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            other.cancel();
        });
        let result = encode(command, &path, Some(&token), |pipe| {
            pipe.write_all(&vec![0; 4 * 1024 * 1024])?;
            Ok(())
        });
        cancel.join().unwrap();
        assert!(crate::is_cancelled_error(&result.unwrap_err()));
        assert!(start.elapsed() < Duration::from_secs(3));
        assert_eq!(std::fs::read_to_string(path)?, "original");
        Ok(())
    }

    #[test]
    fn noisy_encoder_retains_final_diagnostic() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut command = ProcCommand::new("sh");
        command.args(["-c", "yes error | head -n 65536 >&2; echo final-diagnostic >&2; exit 1"]);
        let error = encode(command, &temp.path().join("out.mp4"), None, |_| Ok(())).unwrap_err();
        assert!(error.to_string().contains("final-diagnostic"));
        Ok(())
    }
}
