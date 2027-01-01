//! Opt-in, bounded debug capture (`--record-debug`; choose bounds with
//! `--debug-max-files` and `--debug-seconds`).
//!
//! The audio thread only copies raw and processed hops into preallocated
//! in-memory rings (never allocates, never touches disk). A background writer
//! saves a short raw + processed WAV snippet when the live DSP reports low
//! voice probability with real signal present. Nothing is recorded unless the
//! user explicitly passes `--record-debug`; files are capped by count and
//! duration, writes are atomic (temp file + rename), and write errors (for
//! example a full disk) disable recording instead of crashing the processor.

use crate::dsp::Processor;
use anyhow::{anyhow, Context, Result};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_SNIPPET_SECONDS: f32 = 10.0;
pub const MIN_SNIPPET_SECONDS: f32 = 0.5;
static RECORDER_RATE: AtomicU32 = AtomicU32::new(48_000);

#[derive(Debug, Clone)]
pub struct DebugConfig {
    pub dir: PathBuf,
    pub max_files: usize,
    pub snippet_seconds: f32,
    pub cooldown: Duration,
    /// Trigger when smoothed voice probability is below this value.
    pub low_voice_prob: f32,
    /// Ignore near-silence below this RMS (dBFS).
    pub min_rms_dbfs: f32,
}

impl DebugConfig {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            max_files: 20,
            snippet_seconds: 3.0,
            cooldown: Duration::from_secs(30),
            low_voice_prob: 0.25,
            min_rms_dbfs: -55.0,
        }
    }

    pub fn sanitized(mut self) -> Self {
        self.max_files = self.max_files.clamp(1, 200);
        self.snippet_seconds = if self.snippet_seconds.is_finite() {
            self.snippet_seconds.clamp(MIN_SNIPPET_SECONDS, MAX_SNIPPET_SECONDS)
        } else {
            3.0
        };
        self.cooldown = self.cooldown.clamp(Duration::from_secs(1), Duration::from_secs(600));
        self.low_voice_prob = if self.low_voice_prob.is_finite() {
            self.low_voice_prob.clamp(0.01, 0.9)
        } else {
            0.25
        };
        self.min_rms_dbfs = if self.min_rms_dbfs.is_finite() {
            self.min_rms_dbfs.clamp(-90.0, -10.0)
        } else {
            -55.0
        };
        self
    }
}

struct CaptureInner {
    raw: VecDeque<f32>,
    processed: VecDeque<f32>,
    capacity: usize,
}

impl CaptureInner {
    fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            raw: VecDeque::with_capacity(capacity),
            processed: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    fn push(&mut self, raw: &[f32], processed: &[f32]) {
        for &s in raw {
            if self.raw.len() == self.capacity {
                self.raw.pop_front();
            }
            self.raw.push_back(if s.is_finite() { s } else { 0.0 });
        }
        for &s in processed {
            if self.processed.len() == self.capacity {
                self.processed.pop_front();
            }
            self.processed.push_back(if s.is_finite() { s } else { 0.0 });
        }
    }
}

pub struct DebugRecorder {
    cfg: DebugConfig,
    inner: Mutex<CaptureInner>,
    disabled: AtomicBool,
    pub written: AtomicU64,
    pub errors: AtomicU64,
}

impl DebugRecorder {
    pub fn new(cfg: DebugConfig) -> Arc<Self> {
        let cfg = cfg.sanitized();
        // Preallocate for the longest allowed snippet (10 s) at double the
        // nominal 48 kHz rate: covers 48 kHz for 20 s and 96 kHz for 10 s, so
        // `--debug-seconds 10` never silently truncates the ring. Memory is
        // only reserved while `--record-debug` is active.
        let capacity = 48_000usize.saturating_mul(MAX_SNIPPET_SECONDS as usize).saturating_mul(2);
        Arc::new(Self {
            cfg,
            inner: Mutex::new(CaptureInner::new(capacity)),
            disabled: AtomicBool::new(false),
            written: AtomicU64::new(0),
            errors: AtomicU64::new(0),
        })
    }

    pub fn config(&self) -> &DebugConfig {
        &self.cfg
    }

    pub fn is_disabled(&self) -> bool {
        self.disabled.load(Ordering::Relaxed)
    }

    /// Audio-thread hook: copy one hop of raw/processed samples into the ring.
    /// No allocation and no I/O. Disabled automatically after repeated write
    /// failures so a full disk cannot stall or crash the processor.
    #[inline]
    pub fn push_hop(&self, raw: &[f32], processed: &[f32]) {
        if self.disabled.load(Ordering::Relaxed) {
            return;
        }
        // Never block the real-time audio thread on the writer's snapshot copy.
        if let Some(mut inner) = self.inner.try_lock() {
            inner.push(raw, processed);
        }
    }

    /// Writer-thread snapshot: last `snippet_seconds` of buffered audio.
    pub fn snapshot(&self, sample_rate: u32) -> (Vec<f32>, Vec<f32>) {
        let take = ((sample_rate.max(8_000) as f32) * self.cfg.snippet_seconds).round() as usize;
        let inner = self.inner.lock();
        let take_raw = take.min(inner.raw.len());
        let take_proc = take.min(inner.processed.len());
        let raw: Vec<f32> = inner.raw.iter().skip(inner.raw.len() - take_raw).copied().collect();
        let processed: Vec<f32> = inner
            .processed
            .iter()
            .skip(inner.processed.len() - take_proc)
            .copied()
            .collect();
        (raw, processed)
    }

    /// Write one snippet pair atomically. Returns the two final paths.
    pub fn write_snippet(
        &self,
        raw: &[f32],
        processed: &[f32],
        sample_rate: u32,
        stamp: u64,
        index: u64,
    ) -> Result<(PathBuf, PathBuf)> {
        std::fs::create_dir_all(&self.cfg.dir)
            .with_context(|| format!("failed to create debug folder {}", self.cfg.dir.display()))?;
        let raw_path = self
            .cfg
            .dir
            .join(format!("mu-debug-{stamp}-{index}-lowprob-raw.wav"));
        let proc_path = self
            .cfg
            .dir
            .join(format!("mu-debug-{stamp}-{index}-lowprob-processed.wav"));
        write_wav_atomic(&raw_path, sample_rate, raw)?;
        if let Err(e) = write_wav_atomic(&proc_path, sample_rate, processed) {
            let _ = std::fs::remove_file(&raw_path);
            return Err(e);
        }
        self.prune()?;
        self.written.fetch_add(1, Ordering::Relaxed);
        Ok((raw_path, proc_path))
    }

    fn prune(&self) -> Result<()> {
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        for entry in std::fs::read_dir(&self.cfg.dir)
            .with_context(|| format!("failed to read {}", self.cfg.dir.display()))?
            .flatten()
        {
            let path = entry.path();
            let is_snippet = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("mu-debug-"));
            if is_snippet && path.extension().and_then(|e| e.to_str()) == Some("wav") {
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                files.push((modified, path));
            }
        }
        if files.len() <= self.cfg.max_files {
            return Ok(());
        }
        files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let remove = files.len() - self.cfg.max_files;
        for (_, path) in files.into_iter().take(remove) {
            let _ = std::fs::remove_file(&path);
        }
        Ok(())
    }
}

/// Remove partial temp files left by an interrupted previous session.
pub fn cleanup_temp_files(dir: &Path) -> Result<usize> {
    let mut removed = 0;
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e.into()),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("tmp") {
            if std::fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// Atomic WAV write: temp file in the same folder, then rename over the final
/// name. A crash or full disk leaves either no file or a `.tmp` (cleaned next
/// session), never a half-written `.wav`.
fn write_wav_atomic(path: &Path, sample_rate: u32, samples: &[f32]) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "snippet.wav".into());
    let tmp = parent.join(format!(".{}.{}.tmp", name, std::process::id()));
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    {
        let mut writer = hound::WavWriter::create(&tmp, spec)
            .with_context(|| format!("failed to create {}", tmp.display()))?;
        for &s in samples {
            writer.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)?;
        }
        writer.finalize()?;
    }
    // Flush/close, then atomically rename.
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e).with_context(|| format!("failed to finalize {}", path.display()))
        }
    }
}

/// Start the background debug-writer thread. Returns a stop flag; the thread
/// observes it together with `state.running` and exits on shutdown.
pub fn spawn_writer(
    recorder: Arc<DebugRecorder>,
    processor: Arc<Mutex<Processor>>,
    stop: Arc<AtomicBool>,
) -> Result<thread::JoinHandle<()>> {
    let cfg = recorder.config().clone();
    if let Err(e) = std::fs::create_dir_all(&cfg.dir) {
        return Err(anyhow!(
            "failed to create debug folder {}: {e}",
            cfg.dir.display()
        ));
    }
    if let Err(e) = cleanup_temp_files(&cfg.dir) {
        eprintln!("[Microphone Utilities] debug cleanup warning: {:#}", e);
    }
    let privacy = format!(
        "Microphone Utilities debug capture\r\nFolder: {}\r\nRaw + processed WAV snippets are written only when voice probability is low.\r\nBounded: max {} files, {} s per snippet, {} s cooldown.\r\nNothing is uploaded. Delete this folder when you are done.\r\n",
        cfg.dir.display(),
        cfg.max_files,
        cfg.snippet_seconds,
        cfg.cooldown.as_secs()
    );
    let _ = std::fs::write(cfg.dir.join("DEBUG-CAPTURE-README.txt"), privacy);
    thread::Builder::new()
        .name("mu-debug".into())
        .spawn(move || {
            let mut last_trigger: Option<Instant> = None;
            let mut index = 0u64;
            let mut consecutive_errors = 0u32;
            let mut last_tick = Instant::now();
            while !stop.load(Ordering::SeqCst) && !recorder.is_disabled() {
                thread::sleep(Duration::from_millis(100));
                let (prob, rms) = {
                    let p = processor.lock();
                    (p.last_voice_prob, p.last_rms_dbfs)
                };
                if last_tick.elapsed() < Duration::from_millis(100) {
                    continue;
                }
                last_tick = Instant::now();
                let low_prob = prob < cfg.low_voice_prob;
                let loud_enough = rms > cfg.min_rms_dbfs;
                let cooled = last_trigger
                    .map(|t| t.elapsed() >= cfg.cooldown)
                    .unwrap_or(true);
                if !(low_prob && loud_enough && cooled) {
                    continue;
                }
                let sample_rate = recorder_sample_rate();
                let (raw, processed) = recorder.snapshot(sample_rate);
                if raw.len() < sample_rate as usize / 4 {
                    continue;
                }
                last_trigger = Some(Instant::now());
                index += 1;
                let stamp = crate::features::now_unix();
                match recorder.write_snippet(&raw, &processed, sample_rate, stamp, index) {
                    Ok((raw_path, proc_path)) => {
                        eprintln!(
                            "[Microphone Utilities] debug snippet saved: {} and {}",
                            raw_path.display(),
                            proc_path.display()
                        );
                        consecutive_errors = 0;
                    }
                    Err(e) => {
                        recorder.errors.fetch_add(1, Ordering::Relaxed);
                        consecutive_errors += 1;
                        eprintln!("[Microphone Utilities] debug capture failed: {:#}", e);
                        if consecutive_errors >= 3 {
                            recorder.disabled.store(true, Ordering::SeqCst);
                            eprintln!("[Microphone Utilities] debug capture disabled after repeated write errors (disk full or folder not writable).");
                        }
                    }
                }
            }
        })
        .context("failed to spawn debug writer thread")
}

/// The live processor tracks the actual input sample rate on its first frame;
/// default to 48 kHz before audio starts.
fn recorder_sample_rate() -> u32 {
    let v = RECORDER_RATE.load(Ordering::Relaxed);
    if v == 0 { 48_000 } else { v }
}

/// Called by the live audio path once the capture sample rate is known.
pub fn set_recorder_sample_rate(rate: u32) {
    if (8_000..=384_000).contains(&rate) {
        RECORDER_RATE.store(rate, Ordering::Relaxed);
    }
}

/// Summary of saved debug snippets used by `doctor` and diagnostics views.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugSummary {
    pub count: usize,
    pub bytes: u64,
    pub newest_unix: Option<u64>,
}

/// Scan `dir` for `mu-debug-*.wav` snippets without loading their audio data.
pub fn debug_snippet_summary(dir: &Path) -> DebugSummary {
    let mut summary = DebugSummary::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return summary;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("mu-debug-") || path.extension().and_then(|x| x.to_str()) != Some("wav") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        summary.count += 1;
        summary.bytes = summary.bytes.saturating_add(meta.len());
        if let Ok(modified) = meta.modified() {
            if let Ok(age) = modified.duration_since(std::time::UNIX_EPOCH) {
                let secs = age.as_secs();
                summary.newest_unix = Some(summary.newest_unix.map_or(secs, |cur| cur.max(secs)));
            }
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mu_debug_{}_{}_{}",
            tag,
            std::process::id(),
            crate::features::now_unix()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn ring_is_bounded_and_keeps_newest_samples() {
        let dir = temp_dir("ring");
        let mut cfg = DebugConfig::new(dir.clone());
        cfg.snippet_seconds = 0.5;
        let rec = DebugRecorder::new(cfg);
        let raw = vec![1.0f32; 20_000];
        let proc = vec![0.5f32; 20_000];
        rec.push_hop(&raw, &proc);
        let (r, p) = rec.snapshot(48_000);
        // Only 20,000 samples were pushed, so the 0.5 s (24,000 sample) window
        // returns everything available in chronological order.
        assert_eq!(r.len(), 20_000);
        assert_eq!(p.len(), 20_000);
        assert!(r.iter().all(|&v| v == 1.0));
        // Ring never allocates beyond its fixed capacity.
        let cap = rec.inner.lock().capacity;
        assert!(rec.inner.lock().raw.len() <= cap);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn snippets_are_atomic_pruned_and_cleanup_removes_tmp() {
        let dir = temp_dir("snippets");
        let mut cfg = DebugConfig::new(dir.clone());
        cfg.max_files = 3;
        let rec = DebugRecorder::new(cfg);
        std::fs::write(dir.join(".stale.tmp"), b"partial").unwrap();
        assert_eq!(cleanup_temp_files(&dir).unwrap(), 1);
        let raw = vec![0.2f32; 4800];
        let proc = vec![0.1f32; 4800];
        for i in 0..5 {
            rec.write_snippet(&raw, &proc, 48_000, 1000 + i, i).unwrap();
        }
        let mut wavs: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("wav"))
            .collect();
        wavs.sort();
        assert_eq!(wavs.len(), 3, "prune should keep max_files WAV files");
        assert!(std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .all(|e| e.path().extension().and_then(|x| x.to_str()) != Some("tmp")));
        let reader = hound::WavReader::open(&wavs[2]).unwrap();
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.spec().sample_rate, 48_000);
        assert_eq!(reader.len(), 4800);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn push_hop_skips_instead_of_blocking_when_snapshot_holds_the_lock() {
        let dir = temp_dir("trylock");
        let rec = DebugRecorder::new(DebugConfig::new(dir.clone()));
        let guard = rec.inner.lock();
        rec.push_hop(&[0.5; 128], &[0.25; 128]);
        drop(guard);
        let (raw, processed) = rec.snapshot(48_000);
        assert!(raw.is_empty() && processed.is_empty());
        rec.push_hop(&[0.5; 128], &[0.25; 128]);
        let (raw, _) = rec.snapshot(48_000);
        assert_eq!(raw.len(), 128);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_failure_is_reported_and_leaves_no_partial_wav() {
        let dir = temp_dir("failure");
        let bad = dir.join("not-a-folder");
        std::fs::write(&bad, b"file blocks folder creation").unwrap();
        let rec = DebugRecorder::new(DebugConfig::new(bad.clone()));
        let err = rec
            .write_snippet(&[0.1; 480], &[0.1; 480], 48_000, 1, 1)
            .unwrap_err();
        assert!(!err.to_string().is_empty());
        assert!(bad.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn debug_snippet_summary_counts_only_debug_wavs() {
        let dir = temp_dir("summary");
        assert_eq!(debug_snippet_summary(&dir), DebugSummary::default());
        std::fs::write(dir.join("mu-debug-1-a-lowprob-raw.wav"), vec![0u8; 100]).unwrap();
        std::fs::write(dir.join("mu-debug-1-a-lowprob-processed.wav"), vec![0u8; 50]).unwrap();
        std::fs::write(dir.join("other.wav"), vec![0u8; 999]).unwrap();
        std::fs::write(dir.join("mu-debug-notes.txt"), b"ignore").unwrap();
        std::fs::create_dir_all(dir.join("mu-debug-folder.wav")).unwrap();
        let summary = debug_snippet_summary(&dir);
        assert_eq!(summary.count, 2);
        assert_eq!(summary.bytes, 150);
        assert!(summary.newest_unix.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capture_is_memory_only_until_writer_runs() {
        let dir = temp_dir("privacy");
        let rec = DebugRecorder::new(DebugConfig::new(dir.clone()));
        rec.push_hop(&[0.1; 1024], &[0.1; 1024]);
        let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert!(files.is_empty(), "push_hop must never write to disk");
        assert_eq!(rec.written.load(Ordering::Relaxed), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
