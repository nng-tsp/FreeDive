//! Continuous microphone capture and energy-based VAD for FreeDive's voice
//! loop. Captures raw 24 kHz mono PCM16 via `pw-record --raw` (PipeWire
//! native on Arch/CachyOS), falling back to `parecord --raw` if needed.
//!
//! Pure VAD logic is tested on any OS.

use std::collections::VecDeque;

/// 24 kHz mono signed 16-bit LE (matches `src/freedive/server/session.py`).
pub const SAMPLE_RATE: u32 = 24_000;
/// Bytes per 40 ms chunk: 960 samples * 2 bytes.
pub const CHUNK_BYTES: usize = 1_920;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    /// RMS threshold (0..32768) that starts speech.
    pub start_rms: f64,
    /// RMS threshold (0..32768) below which a frame counts as silence.
    pub end_rms: f64,
    /// Consecutive loud frames required to start an utterance.
    pub start_frames: usize,
    /// Consecutive silent frames required to end an utterance.
    pub end_silence_frames: usize,
    /// Leading silent frames preserved so the first syllable is not clipped.
    pub preroll_frames: usize,
    /// Hard cap on utterance length in frames (prevents runaway recording).
    pub max_frames: usize,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            start_rms: 500.0,
            end_rms: 320.0,
            start_frames: 2,
            end_silence_frames: 13, // ~520 ms pause ends an utterance cleanly
            preroll_frames: 5,     // ~300 ms lead-in before trigger frames (no clipped consonants)
            max_frames: 300,       // 30 s cap
        }
    }
}

/// Output produced by the VAD for the session loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceEvent {
    SpeechStart,
    Audio(Vec<u8>),
    UtteranceEnd,
}

/// Compute RMS energy of a little-endian signed 16-bit PCM slice.
pub fn rms_s16le(pcm: &[u8]) -> f64 {
    let samples = pcm.len() / 2;
    if samples == 0 {
        return 0.0;
    }
    let sum_sq: f64 = pcm
        .chunks_exact(2)
        .map(|b| {
            let s = i16::from_le_bytes([b[0], b[1]]) as f64;
            s * s
        })
        .sum();
    (sum_sq / samples as f64).sqrt()
}

/// Simple hysteresis energy-based VAD with pre-roll buffering.
pub struct Vad {
    cfg: VadConfig,
    preroll: VecDeque<Vec<u8>>,
    active: bool,
    loud_streak: usize,
    silence_streak: usize,
    utterance_frames: usize,
    noise_floor: f64,
}

impl Vad {
    pub fn new(cfg: VadConfig) -> Self {
        Self {
            cfg,
            preroll: VecDeque::new(),
            active: false,
            loud_streak: 0,
            silence_streak: 0,
            utterance_frames: 0,
            noise_floor: 0.0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Feed one PCM16 chunk and return any voice events triggered.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<VoiceEvent> {
        let rms = rms_s16le(chunk);
        let start_thresh = self.cfg.start_rms.max(self.noise_floor * 2.2);
        let end_thresh = self.cfg.end_rms.max(self.noise_floor * 1.4);
        let mut out = Vec::new();
        if !self.active {
            if rms >= start_thresh {
                self.loud_streak += 1;
            } else {
                self.loud_streak = 0;
                // Track ambient noise floor gently while idle.
                if self.noise_floor == 0.0 {
                    self.noise_floor = rms.min(1200.0);
                } else {
                    self.noise_floor = (self.noise_floor * 0.94 + rms * 0.06).clamp(0.0, 1200.0);
                }
            }
            self.preroll.push_back(chunk.to_vec());
            while self.preroll.len() > self.cfg.preroll_frames.max(1) {
                self.preroll.pop_front();
            }
            if self.loud_streak >= self.cfg.start_frames.max(1) {
                self.active = true;
                self.silence_streak = 0;
                self.utterance_frames = 0;
                out.push(VoiceEvent::SpeechStart);
                while let Some(buf) = self.preroll.pop_front() {
                    self.utterance_frames += 1;
                    out.push(VoiceEvent::Audio(buf));
                }
            }
            return out;
        }

        self.utterance_frames += 1;
        out.push(VoiceEvent::Audio(chunk.to_vec()));
        if rms < end_thresh {
            self.silence_streak += 1;
        } else {
            self.silence_streak = 0;
        }
        if self.silence_streak >= self.cfg.end_silence_frames.max(1) || self.utterance_frames >= self.cfg.max_frames {
            self.active = false;
            self.loud_streak = 0;
            self.silence_streak = 0;
            self.utterance_frames = 0;
            out.push(VoiceEvent::UtteranceEnd);
        }
        out
    }
}

/// Pure-Rust always-on wake-word spotter powered by `rustpotter` (Apache-2.0).
///
/// Auto-loads any `.rpw` wakeword model files from `FREEDIVE_WAKEWORD` (path or
/// colon-separated list) or `~/.config/freedive/wakewords/*.rpw`. When no `.rpw`
/// models are present, `is_active()` returns `false` and the mic stream runs in
/// normal VAD/PTT mode with zero overhead.
#[cfg(target_os = "linux")]
pub struct WakewordSpotter {
    detector: rustpotter::Rustpotter,
    frame_bytes: usize,
    pending: Vec<u8>,
    loaded: Vec<String>,
}

#[cfg(target_os = "linux")]
impl WakewordSpotter {
    /// Discover `.rpw` wakeword files from `FREEDIVE_WAKEWORD` or
    /// `~/.config/freedive/wakewords/`. Returns empty immediately when
    /// `FREEDIVE_WAKEWORD` is explicitly disabled (`0`, `false`, `no`, `off`).
    pub fn discover_files() -> Vec<std::path::PathBuf> {
        let env_val = std::env::var("FREEDIVE_WAKEWORD").ok();
        let home_dir = std::env::var("HOME").ok().map(std::path::PathBuf::from);
        Self::discover_files_with(env_val.as_deref(), home_dir.as_deref())
    }

    pub(crate) fn discover_files_with(
        env_val: Option<&str>,
        home_dir: Option<&std::path::Path>,
    ) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        if let Some(raw) = env_val {
            let trimmed = raw.trim();
            let lower = trimmed.to_ascii_lowercase();
            if matches!(lower.as_str(), "0" | "false" | "no" | "off") {
                return files;
            }
            if !matches!(lower.as_str(), "" | "1" | "true" | "yes" | "on") {
                for entry in trimmed.split(':').map(str::trim).filter(|s| !s.is_empty()) {
                    let p = std::path::PathBuf::from(entry);
                    if p.is_file() {
                        files.push(p);
                    }
                }
            }
        }
        if let Some(home) = home_dir {
            let dir = home.join(".config/freedive/wakewords");
            if let Ok(rd) = std::fs::read_dir(dir) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("rpw") {
                        files.push(p);
                    }
                }
            }
        }
        files.sort();
        files.dedup();
        files
    }

    /// Build a configured `Rustpotter` instance matching FreeDive's 24 kHz mono
    /// signed 16-bit LE PipeWire stream and load all provided `.rpw` files.
    pub fn from_files(paths: &[std::path::PathBuf]) -> Result<Self, String> {
        let mut cfg = rustpotter::RustpotterConfig::default();
        cfg.fmt.sample_rate = SAMPLE_RATE as usize;
        cfg.fmt.sample_format = rustpotter::SampleFormat::I16;
        cfg.fmt.channels = 1;
        cfg.fmt.endianness = rustpotter::Endianness::Little;
        let mut detector = rustpotter::Rustpotter::new(&cfg)?;
        let frame_bytes = detector.get_bytes_per_frame().max(2);
        let mut loaded = Vec::new();
        for path in paths {
            let key = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("freedive")
                .to_string();
            match path.to_str() {
                Some(path_str) => match detector.add_wakeword_from_file(&key, path_str) {
                    Ok(()) => loaded.push(key),
                    Err(err) => eprintln!("[wakeword] failed to load {}: {err}", path.display()),
                },
                None => eprintln!("[wakeword] skipping non-UTF-8 path: {}", path.display()),
            }
        }
        Ok(Self {
            detector,
            frame_bytes,
            pending: Vec::with_capacity(frame_bytes * 2),
            loaded,
        })
    }

    /// Load default wakeword files if present. Never fails when no models exist.
    pub fn load_default() -> Option<Self> {
        let files = Self::discover_files();
        Self::from_files(&files).ok().filter(|s| s.is_active())
    }

    pub fn is_active(&self) -> bool {
        !self.loaded.is_empty()
    }

    pub fn loaded_names(&self) -> &[String] {
        &self.loaded
    }

    /// Feed raw 24 kHz mono s16le PCM bytes and return the detected wakeword name if triggered.
    pub fn process_s16le(&mut self, pcm: &[u8]) -> Option<String> {
        if !self.is_active() || pcm.is_empty() {
            return None;
        }
        self.pending.extend_from_slice(pcm);
        let mut hit = None;
        while self.pending.len() >= self.frame_bytes {
            let frame: Vec<u8> = self.pending.drain(..self.frame_bytes).collect();
            if let Some(det) = self.detector.process_bytes(&frame) {
                hit = Some(det.name);
            }
        }
        hit
    }
}

/// Pure-Rust real-time neural noise suppressor powered by `nnnoiseless` (BSD-3-Clause,
/// RNNoise port). Suppresses fan hum, HVAC, and keyboard clicks on CPU in 10 ms frames.
///
/// FreeDive captures 24 kHz mono s16le PCM while RNNoise operates on 480-sample 48 kHz
/// frames (10 ms). Each 240-sample 24 kHz frame is linearly upsampled 2x, denoised,
/// and 2-tap box-filtered back to 24 kHz.
///
/// Disable via `FREEDIVE_DENOISE=0` (ready for the Settings module toggles).
#[cfg(target_os = "linux")]
pub struct NoiseSuppressor {
    state: Box<nnnoiseless::DenoiseState<'static>>,
    pending_24k: Vec<i16>,
    last_sample: f32,
}

#[cfg(target_os = "linux")]
impl NoiseSuppressor {
    /// 240 samples at 24 kHz == 10 ms == 480 samples at 48 kHz (`DenoiseState::FRAME_SIZE`).
    pub const FRAME_24K: usize = nnnoiseless::DenoiseState::FRAME_SIZE / 2;

    pub fn is_enabled() -> bool {
        match std::env::var("FREEDIVE_DENOISE") {
            Ok(v) => !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off"),
            Err(_) => true,
        }
    }

    pub fn new() -> Self {
        Self {
            state: nnnoiseless::DenoiseState::new(),
            pending_24k: Vec::with_capacity(Self::FRAME_24K * 2),
            last_sample: 0.0,
        }
    }

    /// Denoise a 24 kHz mono s16le PCM buffer and return denoised s16le bytes.
    pub fn process_s16le(&mut self, pcm: &[u8]) -> Vec<u8> {
        let even = pcm.len() & !1;
        if even == 0 {
            return Vec::new();
        }
        self.pending_24k.reserve(even / 2);
        for b in pcm[..even].chunks_exact(2) {
            self.pending_24k.push(i16::from_le_bytes([b[0], b[1]]));
        }
        let mut out = Vec::with_capacity(self.pending_24k.len() * 2);
        let mut in_48k = [0.0f32; nnnoiseless::DenoiseState::FRAME_SIZE];
        let mut out_48k = [0.0f32; nnnoiseless::DenoiseState::FRAME_SIZE];
        while self.pending_24k.len() >= Self::FRAME_24K {
            let mut prev = self.last_sample;
            for (i, &s) in self.pending_24k[..Self::FRAME_24K].iter().enumerate() {
                let cur = s as f32;
                in_48k[i * 2] = 0.5 * (prev + cur);
                in_48k[i * 2 + 1] = cur;
                prev = cur;
            }
            self.last_sample = prev;
            self.pending_24k.drain(..Self::FRAME_24K);

            let _vad_prob = self.state.process_frame(&mut out_48k, &in_48k);
            for pair in out_48k.chunks_exact(2) {
                let avg = (0.5 * (pair[0] + pair[1]))
                    .round()
                    .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
                out.extend_from_slice(&avg.to_le_bytes());
            }
        }
        out
    }
}

#[cfg(target_os = "linux")]
impl Default for NoiseSuppressor {
    fn default() -> Self {
        Self::new()
    }
}

/// Handle to the background microphone capture thread. Kills the recorder
/// child and joins the reader thread cleanly on `Drop`.
#[cfg(target_os = "linux")]
pub struct MicStream {
    pub rx: std::sync::mpsc::Receiver<VoiceEvent>,
    pub backend: &'static str,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    child: Option<std::process::Child>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(target_os = "linux")]
impl MicStream {
    /// Start capturing from the default system microphone via `pw-record`
    /// (falling back to `parecord`).
    pub fn start(cfg: VadConfig) -> Result<Self, String> {
        use std::io::Read;
        use std::process::{Command, Stdio};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, mpsc};

        let attempts: [(&'static str, &[&str]); 2] = [
            (
                "pw-record",
                &[
                    "--raw",
                    "--rate",
                    "24000",
                    "--channels",
                    "1",
                    "--format",
                    "s16",
                    "--latency",
                    "32ms",
                    "-",
                ],
            ),
            (
                "parecord",
                &[
                    "--raw",
                    "--rate=24000",
                    "--channels=1",
                    "--format=s16le",
                    "--latency-msec=32",
                ],
            ),
        ];
        let mut spawned = None;
        let mut last_err = String::new();
        for (bin, args) in attempts {
            match Command::new(bin)
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    std::thread::sleep(std::time::Duration::from_millis(40));
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            last_err = format!("{bin}: exited immediately ({status})");
                            continue;
                        }
                        Ok(None) => {
                            spawned = Some((bin, child));
                            break;
                        }
                        Err(err) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            last_err = format!("{bin}: try_wait failed: {err}");
                            continue;
                        }
                    }
                }
                Err(err) => last_err = format!("{bin}: {err}"),
            }
        }
        let Some((backend, mut child)) = spawned else {
            return Err(format!(
                "no microphone recorder available (install pipewire or libpulse): {last_err}"
            ));
        };
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("mic recorder has no stdout".into());
        };
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();

        let spawned = std::thread::Builder::new().name("freedive-mic".into()).spawn(move || {
            let mut vad = Vad::new(cfg);
            let mut denoiser = NoiseSuppressor::is_enabled().then(NoiseSuppressor::new);
            if denoiser.is_some() {
                eprintln!("[voice] nnnoiseless RNNoise suppression active");
            }
            let mut wakeword = WakewordSpotter::load_default();
            if let Some(ref spotter) = wakeword {
                eprintln!("[wakeword] rustpotter active: {}", spotter.loaded_names().join(", "));
            }
            let mut wake_until: Option<std::time::Instant> = None;
            let mut buf = vec![0u8; CHUNK_BYTES];
            while !stop_bg.load(Ordering::Relaxed) {
                let mut filled = 0;
                while filled < CHUNK_BYTES && !stop_bg.load(Ordering::Relaxed) {
                    match stdout.read(&mut buf[filled..]) {
                        Ok(0) => return,
                        Ok(n) => filled += n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => return,
                    }
                }
                if stop_bg.load(Ordering::Relaxed) {
                    return;
                }
                // Keep even byte count for s16le PCM.
                let even = filled & !1;
                if even == 0 {
                    continue;
                }
                let denoised_buf;
                let slice: &[u8] = if let Some(ref mut ns) = denoiser {
                    denoised_buf = ns.process_s16le(&buf[..even]);
                    if denoised_buf.is_empty() {
                        continue;
                    }
                    &denoised_buf
                } else {
                    &buf[..even]
                };
                if let Some(ref mut spotter) = wakeword {
                    if let Some(name) = spotter.process_s16le(slice) {
                        eprintln!("[wakeword] detected '{name}'");
                        wake_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(12));
                    }
                    let awake = wake_until.is_some_and(|t| std::time::Instant::now() <= t) || vad.is_active();
                    if !awake {
                        continue;
                    }
                }
                for ev in vad.push(slice) {
                    if matches!(ev, VoiceEvent::UtteranceEnd) && wakeword.is_some() {
                        wake_until = None;
                    }
                    if tx.send(ev).is_err() {
                        return;
                    }
                }
            }
        });
        let thread = match spawned {
            Ok(handle) => handle,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("mic thread: {err}"));
            }
        };

        Ok(Self {
            rx,
            backend,
            stop,
            child: Some(child),
            thread: Some(thread),
        })
    }
}

#[cfg(target_os = "linux")]
impl Drop for MicStream {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: i16, samples: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(samples * 2);
        for _ in 0..samples {
            out.extend_from_slice(&amp.to_le_bytes());
        }
        out
    }

    #[test]
    fn rms_measures_silence_and_tone() {
        assert_eq!(rms_s16le(&[]), 0.0);
        assert_eq!(rms_s16le(&tone(0, 100)), 0.0);
        assert!((rms_s16le(&tone(1000, 100)) - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn vad_buffers_preroll_and_ends_on_silence() {
        let cfg = VadConfig {
            start_rms: 500.0,
            end_rms: 300.0,
            start_frames: 2,
            end_silence_frames: 2,
            preroll_frames: 3,
            max_frames: 20,
        };
        let mut vad = Vad::new(cfg);
        let quiet = tone(100, 10);
        let loud = tone(1200, 10);

        assert!(vad.push(&quiet).is_empty());
        assert!(vad.push(&loud).is_empty()); // 1 loud frame: not started yet
        let start = vad.push(&loud);
        assert_eq!(start[0], VoiceEvent::SpeechStart);
        // 3 preroll frames (quiet, loud, loud) flushed on start.
        assert_eq!(start.len(), 4);
        assert!(vad.is_active());

        // One silent frame does not end yet; second ends the utterance.
        assert_eq!(vad.push(&quiet), vec![VoiceEvent::Audio(quiet.clone())]);
        let end = vad.push(&quiet);
        assert_eq!(end, vec![VoiceEvent::Audio(quiet), VoiceEvent::UtteranceEnd]);
        assert!(!vad.is_active());
    }

    #[test]
    fn vad_caps_runaway_utterances() {
        let cfg = VadConfig {
            start_rms: 100.0,
            end_rms: 50.0,
            start_frames: 1,
            end_silence_frames: 10,
            preroll_frames: 1,
            max_frames: 3,
        };
        let mut vad = Vad::new(cfg);
        let loud = tone(500, 10);
        let first = vad.push(&loud);
        assert_eq!(first[0], VoiceEvent::SpeechStart);
        assert!(vad.is_active());
        assert_eq!(vad.push(&loud), vec![VoiceEvent::Audio(loud.clone())]);
        let capped = vad.push(&loud);
        assert_eq!(capped.last(), Some(&VoiceEvent::UtteranceEnd));
        assert!(!vad.is_active());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rustpotter_spotter_initializes_cleanly_at_24khz() {
        let mut spotter = WakewordSpotter::from_files(&[]).expect("rustpotter init");
        assert!(!spotter.is_active());
        assert!(spotter.loaded_names().is_empty());
        // Silence produces no wakeword detection and never panics.
        let silence = vec![0u8; CHUNK_BYTES];
        assert_eq!(spotter.process_s16le(&silence), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn nnnoiseless_denoiser_processes_24khz_chunks_and_partial_frames() {
        let mut ns = NoiseSuppressor::new();
        // Full 100 ms chunk (2400 samples = 10 x 240-sample frames) -> exact same byte length.
        let silence = vec![0u8; CHUNK_BYTES];
        let out_silence = ns.process_s16le(&silence);
        assert_eq!(out_silence.len(), CHUNK_BYTES);
        assert!(rms_s16le(&out_silence) < 5.0);

        // Partial frame (< 240 samples) buffers cleanly until the remainder arrives.
        let half_frame_bytes = NoiseSuppressor::FRAME_24K; // 120 samples * 2 bytes
        let part1 = ns.process_s16le(&tone(600, half_frame_bytes / 2));
        assert!(part1.is_empty());
        let part2 = ns.process_s16le(&tone(600, half_frame_bytes / 2));
        assert_eq!(part2.len(), NoiseSuppressor::FRAME_24K * 2);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wakeword_discover_respects_disable_flag() {
        let tmp = std::env::temp_dir().join(format!("freedive_ww_test_{}", std::process::id()));
        let ww_dir = tmp.join(".config/freedive/wakewords");
        let _ = std::fs::create_dir_all(&ww_dir);
        let sample = ww_dir.join("hey_freedive.rpw");
        let _ = std::fs::write(&sample, b"stub");

        // Disabled via "0" / "false" / "off" skips home wakewords directory completely.
        assert!(WakewordSpotter::discover_files_with(Some("0"), Some(&tmp)).is_empty());
        assert!(WakewordSpotter::discover_files_with(Some("false"), Some(&tmp)).is_empty());
        assert!(WakewordSpotter::discover_files_with(Some("off"), Some(&tmp)).is_empty());

        // Enabled via "1" or unset discovers the .rpw file in ~/.config/freedive/wakewords.
        assert_eq!(
            WakewordSpotter::discover_files_with(Some("1"), Some(&tmp)),
            vec![sample.clone()]
        );
        assert_eq!(
            WakewordSpotter::discover_files_with(None, Some(&tmp)),
            vec![sample.clone()]
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
