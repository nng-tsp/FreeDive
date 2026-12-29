#![recursion_limit = "256"]

mod cursors;
mod icons;
mod lunar;
mod lunar_art;
mod provider_catalog;
mod wizard;
use eframe::egui::{self, Color32, RichText, Vec2};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// FreeDive Linux Edition — Eye-friendly Twilight Charcoal & Soft Sky Blue palette
const BG_DEEP: Color32 = Color32::from_rgb(13, 18, 26);
const BG_RAIL: Color32 = Color32::from_rgb(17, 24, 36);
const PANEL: Color32 = Color32::from_rgb(22, 32, 46);
const SUBCARD: Color32 = Color32::from_rgb(16, 23, 34);
const BORDER: Color32 = Color32::from_rgb(35, 51, 72);
const SKY: Color32 = Color32::from_rgb(104, 199, 240);
const SKY_SOFT: Color32 = Color32::from_rgb(75, 158, 200);
const SKY_TINT: Color32 = Color32::from_rgb(22, 45, 62);
const TEXT_MAIN: Color32 = Color32::from_rgb(226, 236, 245);
const MUTED: Color32 = Color32::from_rgb(142, 163, 184);
const OK_MINT: Color32 = Color32::from_rgb(111, 214, 168);
const ERR_SOFT: Color32 = Color32::from_rgb(232, 139, 139);
const VERSION_TAG: &str = "v5.15.10 · noob da";
const SPLASH_SECS: f32 = 10.0;

const SPLASH_LOGO_RGBA: &[u8] = include_bytes!("../../../assets/theme/raw/splash_logo_256.rgba");
const EMBLEM_RGBA: &[u8] = include_bytes!("../../../assets/theme/raw/emblem_64.rgba");

// Lightweight static starfield for the 1.35s splash screen (zero runtime allocations)
const SPLASH_STARS: &[(f32, f32, f32, u8)] = &[
    (0.10, 0.14, 1.5, 140),
    (0.18, 0.28, 1.1, 100),
    (0.24, 0.12, 1.3, 120),
    (0.32, 0.22, 1.0, 90),
    (0.72, 0.14, 1.4, 130),
    (0.81, 0.20, 1.8, 165),
    (0.88, 0.32, 1.2, 110),
    (0.14, 0.68, 1.3, 115),
    (0.26, 0.78, 1.1, 95),
    (0.76, 0.72, 1.5, 135),
    (0.86, 0.62, 1.2, 105),
    (0.91, 0.80, 1.4, 120),
    (0.08, 0.48, 1.1, 95),
    (0.64, 0.10, 1.2, 100),
];

struct ThemeTextures {
    lunar_art: lunar_art::LunarArt,
    splash_logo: egui::TextureHandle,
    emblem: egui::TextureHandle,
    icons: icons::IconAtlas,
    cursors: cursors::CursorAtlas,
}

impl ThemeTextures {
    fn load(ctx: &egui::Context) -> Self {
        let load_tex = |name: &str, size: [usize; 2], bytes: &[u8]| {
            ctx.load_texture(
                name,
                egui::ColorImage::from_rgba_unmultiplied(size, bytes),
                egui::TextureOptions::LINEAR,
            )
        };
        Self {
            lunar_art: lunar_art::LunarArt::default(),
            splash_logo: load_tex("freedive_splash_logo", [512, 512], SPLASH_LOGO_RGBA),
            emblem: load_tex("freedive_emblem", [128, 128], EMBLEM_RGBA),
            icons: icons::IconAtlas::load(ctx),
            cursors: cursors::CursorAtlas::new(),
        }
    }
}

fn icon_for_tab(tab: Tab) -> icons::IconKind {
    match tab {
        Tab::Dashboard => icons::IconKind::Home,
        Tab::Models => icons::IconKind::Models,
        Tab::Voice => icons::IconKind::Voice,
        Tab::Saved => icons::IconKind::Saved,
        Tab::Reports => icons::IconKind::Doc,
        Tab::Settings => icons::IconKind::Settings,
        Tab::Lunar => icons::IconKind::Live,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Dashboard,
    Models,
    Voice,
    Saved,
    Reports,
    Settings,
    Lunar,
}

#[derive(Clone, Debug, Default)]
struct SavedInstance {
    id: String,
    name: String,
    created_at: f64,
    created_label: String,
}

#[derive(Clone, Debug, Default)]
struct SavedItem {
    id: String,
    instance_id: String,
    kind: String,
    title: String,
    content: String,
    path: String,
    size: u64,
    created_at: f64,
}

struct SavedState {
    loaded: bool,
    dir: String,
    instances: Vec<SavedInstance>,
    items: Vec<SavedItem>,
    search: String,
    kind_filter: String,
    new_drawer_open: bool,
    new_instance_name: String,
    new_item_instance: String,
    new_item_kind: String,
    new_item_title: String,
    new_item_content: String,
    new_item_path: String,
    new_item_reveal: bool,
    expanded_instances: HashSet<String>,
    editing_instance: Option<String>,
    editing_item: Option<String>,
    draft_titles: HashMap<String, String>,
    draft_contents: HashMap<String, String>,
    revealed_items: HashSet<String>,
    instance_name_drafts: HashMap<String, String>,
    pending_delete_instance: Option<String>,
    move_targets: HashMap<String, String>,
    copied_feedback: Option<(String, Instant)>,
}

impl Default for SavedState {
    fn default() -> Self {
        Self {
            loaded: false,
            dir: String::new(),
            instances: Vec::new(),
            items: Vec::new(),
            search: String::new(),
            kind_filter: "all".into(),
            new_drawer_open: false,
            new_instance_name: String::new(),
            new_item_instance: String::new(),
            new_item_kind: "note".into(),
            new_item_title: String::new(),
            new_item_content: String::new(),
            new_item_path: String::new(),
            new_item_reveal: false,
            expanded_instances: HashSet::new(),
            editing_instance: None,
            editing_item: None,
            draft_titles: HashMap::new(),
            draft_contents: HashMap::new(),
            revealed_items: HashSet::new(),
            instance_name_drafts: HashMap::new(),
            pending_delete_instance: None,
            move_targets: HashMap::new(),
            copied_feedback: None,
        }
    }
}

fn json_str(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(Value::as_str) {
            return s.to_owned();
        }
    }
    String::new()
}

fn json_f64(v: &Value, keys: &[&str]) -> f64 {
    for k in keys {
        if let Some(n) = v.get(*k).and_then(Value::as_f64) {
            return n;
        }
        if let Some(s) = v.get(*k).and_then(Value::as_str)
            && let Ok(n) = s.parse::<f64>()
        {
            return n;
        }
    }
    0.0
}

fn json_u64(v: &Value, keys: &[&str]) -> u64 {
    for k in keys {
        if let Some(n) = v.get(*k).and_then(Value::as_u64) {
            return n;
        }
    }
    0
}

/// Pure-Rust UTC `YYYY-MM-DD HH:MM` formatter from Unix epoch seconds (or ISO fallback).
fn format_timestamp(epoch: f64, iso_fallback: &str) -> String {
    if epoch.is_finite() && epoch > 0.0 {
        let secs = if epoch > 1_000_000_000_000.0 {
            (epoch / 1000.0) as i64
        } else {
            epoch as i64
        };
        let days = secs.div_euclid(86_400);
        let sod = secs.rem_euclid(86_400);
        let hour = sod / 3600;
        let minute = (sod % 3600) / 60;
        // Howard Hinnant's civil_from_days algorithm (UTC Gregorian calendar).
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = if m <= 2 { y + 1 } else { y };
        return format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}");
    }
    let cleaned = iso_fallback.trim().replace('T', " ");
    let shortened: String = cleaned.chars().take(16).collect();
    shortened
}

fn format_human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB * 10.0 {
        format!("{:.0} KB", b / KB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn kind_badge_style(kind: &str) -> (&'static str, Color32, Color32) {
    match kind {
        "note" => ("NOTE", lunar::color(SKY), lunar::color(Color32::from_rgb(16, 52, 64))),
        "password" => ("PASS", lunar::color(Color32::from_rgb(245, 190, 92)), lunar::color(Color32::from_rgb(64, 48, 20))),
        "screenshot" => ("SHOT", lunar::color(Color32::from_rgb(104, 232, 180)), lunar::color(Color32::from_rgb(18, 56, 44))),
        "image" => ("IMG", lunar::color(Color32::from_rgb(186, 158, 255)), lunar::color(Color32::from_rgb(44, 34, 72))),
        "file" => ("FILE", lunar::color(Color32::from_rgb(174, 198, 224)), lunar::color(Color32::from_rgb(36, 48, 64))),
        _ => ("ITEM", lunar::color(MUTED), lunar::color(Color32::from_rgb(36, 48, 64))),
    }
}

fn kind_filter_label(kind: &str) -> &'static str {
    match kind {
        "note" => "Notes",
        "password" => "Passwords",
        "screenshot" => "Screenshots",
        "image" => "Images",
        "file" => "Files",
        _ => "All",
    }
}

fn item_file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_owned())
}

fn note_preview(content: &str) -> String {
    content.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn instance_copy_payload(items: &[&SavedItem]) -> String {
    let mut lines = Vec::new();
    for it in items {
        if it.kind == "password" {
            continue;
        }
        let body = if matches!(it.kind.as_str(), "screenshot" | "image" | "file") {
            it.path.trim()
        } else {
            it.content.trim()
        };
        let title = it.title.trim();
        if !title.is_empty() && !body.is_empty() {
            lines.push(format!("{title}: {body}"));
        } else if !body.is_empty() {
            lines.push(body.to_owned());
        } else if !title.is_empty() {
            lines.push(title.to_owned());
        }
    }
    lines.join("\n")
}

fn compact_btn(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.5)).min_size(Vec2::new(0., 25.))
}

fn compact_primary_btn(label: &str) -> egui::Button<'_> {
    egui::Button::new(
        RichText::new(label)
            .size(12.5)
            .strong()
            .color(lunar::color(Color32::from_rgb(7, 27, 38))),
    )
    .fill(lunar::color(SKY))
    .min_size(Vec2::new(0., 25.))
}

fn compact_danger_btn(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.5).color(lunar::color(Color32::from_rgb(255, 168, 168))))
        .fill(lunar::color(Color32::from_rgb(86, 28, 34)))
        .min_size(Vec2::new(0., 25.))
}

fn card_compact(ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(lunar::color(PANEL))
        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            draw(ui);
        });
}

const LIVE_PROVIDERS: &[(&str, &str, &str)] = &[
    (
        "openai-realtime:gpt-realtime-2.1",
        "OpenAI Realtime · gpt-realtime-2.1",
        "Requires OpenAI API key",
    ),
    (
        "gemini-live:gemini-live-1",
        "Gemini Live · gemini-live-1",
        "Requires Gemini API key",
    ),
    (
        "gemini-live:gemini-4-live",
        "Gemini 4 Live · gemini-4-live",
        "Requires Gemini API key",
    ),
];

fn endpoint(provider: &str) -> &'static str {
    provider_catalog::default_base_url(provider)
}

struct HelperChild {
    child: Child,
    source: String,
    stderr_last: Arc<Mutex<String>>,
    saw_error: Arc<AtomicBool>,
}

fn sanitize_stderr(line: &str) -> String {
    line.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(240)
        .collect()
}

const HUD_POSITIONS: &[(&str, &str)] = &[
    ("top-left", "Top left"),
    ("top-center", "Top center"),
    ("top-right", "Top right"),
    ("bottom-left", "Bottom left"),
    ("bottom-center", "Bottom center"),
    ("bottom-right", "Bottom right"),
];

const KOKORO_VOICES: &[(&str, &str)] = &[
    ("af_heart", "Heart · Warm US Female"),
    ("af_bella", "Bella · Expressive US Female"),
    ("af_nova", "Nova · Crisp US Female"),
    ("af_sky", "Sky · Bright US Female"),
    ("am_adam", "Adam · Deep US Male"),
    ("am_michael", "Michael · Natural US Male"),
    ("bf_emma", "Emma · British Female"),
    ("bm_george", "George · British Male"),
];

const STT_ENGINES: &[(&str, &str, &str)] = &[
    ("auto", "Auto Hybrid (Recommended)", "Fast primary engine with high-accuracy fallback"),
    ("parakeet_v3", "Parakeet-TDT v3 (25 langs)", "NVIDIA Parakeet-TDT 0.6B v3 int8"),
    ("parakeet_v2", "Parakeet-TDT v2 (English)", "NVIDIA Parakeet-TDT 0.6B v2 int8"),
    ("tinyasr", "TinyASR (35 MB · 75 langs)", "Ultra-light INT4 Rust STT with 75-language support & context biasing"),
    ("sensevoice", "SenseVoice", "Fast multilingual transcription"),
    ("moonshine_v2", "Moonshine v2", "Lowest-latency English transcription"),
    ("whisper_small_en", "Whisper small.en", "Higher-accuracy English transcription"),
    ("hex_local", "Hex Local Sidecar", "Use running Hex API with automatic local fallback"),
];

fn format_metric_value(rest: &str) -> String {
    let mut parts = rest.split_whitespace();
    let Some(first) = parts.next() else {
        return String::new();
    };
    if let Some(num) = first.strip_suffix("ms") {
        let num = num.trim();
        if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return format!("{num} ms");
        }
    }
    if first.chars().all(|c| c.is_ascii_digit() || c == '.')
        && let Some(unit) = parts.next()
        && unit.eq_ignore_ascii_case("ms")
    {
        return format!("{first} ms");
    }
    first.to_owned()
}

fn sibling_client_exe() -> std::io::Result<PathBuf> {
    let dir = std::env::current_exe()?.parent().unwrap_or(Path::new(".")).to_owned();
    Ok(dir.join("freedive-linux"))
}

fn helper(req: &Value, tx: Sender<Value>, ctx: egui::Context) -> std::io::Result<HelperChild> {
    let dir = std::env::current_exe()?
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .to_owned();
    let py = std::env::var_os("FREEDIVE_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| dir.join("../../../.venv/bin/python"));
    let client_exe = sibling_client_exe()?;
    let mut child = Command::new(py)
        .args(["-I", "-m", "freedive.desktop"])
        .env("FREEDIVE_CLIENT", client_exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(input) = child.stdin.as_mut()
        && let Err(e) = writeln!(input, "{req}")
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let stderr_last = Arc::new(Mutex::new(String::new()));
    let saw_error = Arc::new(AtomicBool::new(false));
    if let Some(err) = child.stderr.take() {
        let last = Arc::clone(&stderr_last);
        let ctx_err = ctx.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(err);
            let mut buf = Vec::new();
            while let Ok(n) = reader.read_until(b'\n', &mut buf) {
                if n == 0 {
                    break;
                }
                let cleaned = sanitize_stderr(&String::from_utf8_lossy(&buf));
                if !cleaned.is_empty()
                    && let Ok(mut guard) = last.lock()
                {
                    *guard = cleaned;
                }
                buf.clear();
            }
            ctx_err.request_repaint();
        });
    }
    let action = req["action"].clone();
    let source = action.as_str().unwrap_or("runtime").to_owned();
    if let Some(out) = child.stdout.take() {
        let provider = req["provider"].clone();
        let url = req["url"].clone();
        let err_flag = Arc::clone(&saw_error);
        let source_label = source.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(out);
            let mut buf = Vec::new();
            while let Ok(n) = reader.read_until(b'\n', &mut buf) {
                if n == 0 {
                    break;
                }
                let line = String::from_utf8_lossy(&buf);
                let trimmed = line.trim();
                if let Ok(mut event) = serde_json::from_str::<Value>(trimmed)
                    && event.is_object()
                {
                    if event["error"].is_string() {
                        err_flag.store(true, Ordering::Relaxed);
                    }
                    event["source"] = action.clone();
                    event["provider"] = provider.clone();
                    event["url"] = url.clone();
                    if tx.send(event).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                } else if !trimmed.is_empty() {
                    let snippet: String = trimmed.chars().take(200).collect();
                    let diag = json!({
                        "log": format!("[{source_label} stdout] {snippet}"),
                        "source": action.clone(),
                    });
                    if tx.send(diag).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
                buf.clear();
            }
            ctx.request_repaint();
        });
    }
    Ok(HelperChild {
        child,
        source,
        stderr_last,
        saw_error,
    })
}

#[derive(Clone, Debug, Default)]
struct LocalHardwareInfo {
    loaded: bool,
    cpu_model: String,
    avx2: bool,
    ram_total_gb: f64,
    ram_available_gb: f64,
    gpu_name: String,
    vram_gb: f64,
    disk_free_gb: f64,
    llama_server_bin: String,
}

#[derive(Clone, Debug)]
struct LocalModelEntry {
    id: String,
    name: String,
    badge: String,
    description: String,
    size_gb: f64,
    installed: bool,
}

#[derive(Clone, Debug, Default)]
struct LocalDownloadState {
    active: bool,
    model_id: String,
    pct: f32,
    downloaded_mb: f64,
    total_mb: f64,
    speed_mbps: f64,
    file: String,
}

#[derive(Clone, Debug, Default)]
struct UpdateState {
    status: String,
    current_version: String,
    tv_series: String,
    active_patch: String,
    tv_active: bool,
    rolled_back: bool,
    install_mode: String,
    install_label: String,
    can_self_update_appimage: bool,
    aur_command: String,
    releases_url: String,
    message: String,
    tv_available: bool,
    tv_patch_id: String,
    tv_notes: String,
    tv_size: u64,
    release_available: bool,
    latest_version: String,
    release_url: String,
    release_notes: String,
    appimage_size: u64,
    restart_required: bool,
    busy: bool,
    progress_pct: f32,
    progress_label: String,
}

#[derive(Clone, Debug, Default)]
struct ReportReply {
    message: String,
}

#[derive(Clone, Debug, Default)]
struct ReportEntry {
    id: String,
    title: String,
    description: String,
    status: String,
    replies: Vec<ReportReply>,
}

#[derive(Clone, Debug)]
struct ReportState {
    subtab: usize,
    category: String,
    title: String,
    description: String,
    screenshot_path: String,
    include_diag: bool,
    sending: bool,
    refreshing: bool,
    status_msg: String,
    items: Vec<ReportEntry>,
}

impl Default for ReportState {
    fn default() -> Self {
        Self {
            subtab: 0,
            category: String::new(),
            title: String::new(),
            description: String::new(),
            screenshot_path: String::new(),
            include_diag: true,
            sending: false,
            refreshing: false,
            status_msg: String::new(),
            items: Vec::new(),
        }
    }
}

fn parse_report_entries(val: Option<&Value>) -> Option<Vec<ReportEntry>> {
    let arr = val?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(obj) = item.as_object() else { continue };
        let replies = obj
            .get("replies")
            .and_then(Value::as_array)
            .map(|r_arr| {
                r_arr
                    .iter()
                    .filter_map(|r| {
                        let ro = r.as_object()?;
                        Some(ReportReply {
                            message: ro.get("message").and_then(Value::as_str).unwrap_or("").into(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(ReportEntry {
            id: obj.get("id").and_then(Value::as_str).unwrap_or("").into(),
            title: obj.get("title").and_then(Value::as_str).unwrap_or("").into(),
            description: obj.get("description").and_then(Value::as_str).unwrap_or("").into(),
            status: obj.get("status").and_then(Value::as_str).unwrap_or("open").into(),
            replies,
        });
    }
    Some(out)
}

struct Dashboard {
    ctx: egui::Context,
    page: Tab,
    appearance_subtab: usize,
    packs_subtab: usize,
    pack_import_open: bool,
    cursor_style_tab: usize,
    cursor_search: String,
    pack_import_name: String,
    pack_import_path: String,
    pack_import_nearest: bool,
    lunar: lunar::Appearance,
    provider: String,
    provider_filter: Option<provider_catalog::ProviderTier>,
    auto_open_signup: bool,
    codex_status: String,
    provider_statuses: HashMap<String, (String, String)>,
    provider_verified: HashMap<String, (bool, String)>,
    model: String,
    url: String,
    key: String,
    reveal: bool,
    device: String,
    devices: Vec<String>,
    models: Vec<String>,
    threshold: f32,
    ptt: bool,
    normalize: bool,
    cursor: bool,
    include_overlay_in_screenshots: bool,
    hud_position: String,
    stt_engine: String,
    stt_cleanup: bool,
    stt_vocab: String,
    hex_installed: bool,
    hex_running: bool,
    hex_install_hint: String,
    mod_ocr: bool,
    mod_tts: bool,
    tts_voice: String,
    tts_speed: f32,
    tts_installed: bool,
    tts_downloading: bool,
    tts_download_pct: f32,
    tts_download_label: String,
    mod_wakeword: bool,
    mod_denoise: bool,
    mod_fuzzy: bool,
    mod_math: bool,
    mod_units: bool,
    mod_timers: bool,
    mod_docs: bool,
    mod_capture_tools: bool,
    mod_semantic_search: bool,
    mod_smart_turn: bool,
    mod_clipboard: bool,
    mod_privacy_shield: bool,
    mod_file_finder: bool,
    mod_web_reader: bool,
    mod_macros: bool,
    mod_pomodoro: bool,
    mod_sysinfo: bool,
    mod_quicknotes: bool,
    mod_aec: bool,
    mod_atspi: bool,
    mod_local_llm: bool,
    mod_ui_tars: bool,
    diagnostics_text: String,
    updater: UpdateState,
    report: ReportState,
    local_hw: LocalHardwareInfo,
    local_models: Vec<LocalModelEntry>,
    onboarding_done: bool,
    wizard: wizard::WizardState,
    local_download: LocalDownloadState,
    local_download_child: Option<HelperChild>,
    local_server_running: bool,
    local_server_starting: Option<String>,
    local_server_model: String,
    local_server_url: String,
    local_server_child: Option<HelperChild>,
    live_mode: bool,
    live_provider: String,
    live_speak: bool,
    live_overlay: bool,
    live_instant: bool,
    overlay_testing: bool,
    recording: bool,
    session: Option<HelperChild>,
    standby: Option<HelperChild>,
    standby_sig: Option<String>,
    prewarm_pct: f32,
    prewarm_label: String,
    pw_ready: bool,
    brain_ready: bool,
    stt_ready: bool,
    ocr_ready: bool,
    tts_ready: bool,
    workers: Vec<HelperChild>,
    tx: Sender<Value>,
    rx: Receiver<Value>,
    logs: VecDeque<String>,
    status: String,
    error: String,
    heard: String,
    action: String,
    meter: f32,
    timing: [String; 4],
    ready: bool,
    capture: bool,
    stopping: bool,
    key_dirty: bool,
    initialized: bool,
    saved: SavedState,
    saved_dirty: bool,
    textures: ThemeTextures,
    splash_started: Instant,
    splash_done: bool,
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

impl Dashboard {
    fn new(ctx: &egui::Context) -> Self {
        Self::new_with_backend(ctx, true)
    }

    fn new_with_backend(ctx: &egui::Context, connect: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.override_text_color = Some(lunar::color(TEXT_MAIN));
        style.visuals.panel_fill = lunar::color(BG_DEEP);
        style.visuals.window_fill = lunar::color(BG_DEEP);
        style.visuals.extreme_bg_color = lunar::color(SUBCARD);
        style.visuals.faint_bg_color = lunar::color(PANEL);
        style.visuals.widgets.noninteractive.bg_fill = lunar::color(PANEL);
        style.visuals.widgets.noninteractive.weak_bg_fill = lunar::color(PANEL);
        style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, lunar::color(BORDER));
        style.visuals.widgets.inactive.bg_fill = lunar::color(Color32::from_rgb(26, 37, 53));
        style.visuals.widgets.inactive.weak_bg_fill = lunar::color(Color32::from_rgb(26, 37, 53));
        style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, lunar::color(BORDER));
        style.visuals.widgets.hovered.bg_fill = lunar::color(Color32::from_rgb(31, 47, 68));
        style.visuals.widgets.hovered.weak_bg_fill = lunar::color(Color32::from_rgb(31, 47, 68));
        style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, lunar::color(SKY_SOFT));
        style.visuals.widgets.active.bg_fill = lunar::color(SKY_TINT);
        style.visuals.widgets.active.weak_bg_fill = lunar::color(SKY_TINT);
        style.visuals.widgets.active.bg_stroke = egui::Stroke::new(1.2_f32, lunar::color(SKY));
        style.visuals.widgets.open.bg_fill = lunar::color(Color32::from_rgb(26, 37, 53));
        style.visuals.widgets.open.weak_bg_fill = lunar::color(Color32::from_rgb(26, 37, 53));
        style.visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, lunar::color(SKY_SOFT));
        style.visuals.selection.bg_fill = lunar::color(SKY_TINT);
        style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, lunar::color(SKY_SOFT));
        style.spacing.item_spacing = Vec2::new(10., 11.);
        style.spacing.button_padding = Vec2::new(13., 8.);
        style.spacing.interact_size.y = 32.;
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(15.));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
        ctx.set_style(style);
        let textures = ThemeTextures::load(ctx);
        let lunar = lunar::Appearance::load();
        let splash_done = false;
        let mut app = Self {
            ctx: ctx.clone(),
            page: Tab::Dashboard,
            appearance_subtab: 0,
            packs_subtab: 0,
            pack_import_open: false,
            cursor_style_tab: 0,
            cursor_search: String::new(),
            pack_import_name: String::new(),
            pack_import_path: String::new(),
            pack_import_nearest: false,
            lunar,
            provider: "gemini".into(),
            provider_filter: None,
            auto_open_signup: false,
            codex_status: String::new(),
            provider_statuses: HashMap::new(),
            provider_verified: HashMap::new(),
            model: String::new(),
            url: String::new(),
            key: String::new(),
            reveal: false,
            device: String::new(),
            devices: vec![],
            models: vec![],
            threshold: 0.45,
            ptt: true,
            normalize: true,
            cursor: true,
            include_overlay_in_screenshots: true,
            hud_position: "top-center".into(),
            stt_engine: "parakeet_v2".into(),
            stt_cleanup: true,
            stt_vocab: String::new(),
            hex_installed: false,
            hex_running: false,
            hex_install_hint: "yay -S hex-bin".into(),
            mod_ocr: true,
            mod_tts: true,
            tts_voice: "af_heart".into(),
            tts_speed: 1.05,
            tts_installed: false,
            tts_downloading: false,
            tts_download_pct: 0.0,
            tts_download_label: String::new(),
            mod_wakeword: true,
            mod_denoise: true,
            mod_fuzzy: true,
            mod_math: true,
            mod_units: true,
            mod_timers: true,
            mod_docs: true,
            mod_capture_tools: true,
            mod_semantic_search: true,
            mod_smart_turn: true,
            mod_clipboard: true,
            mod_privacy_shield: true,
            mod_file_finder: true,
            mod_web_reader: true,
            mod_macros: true,
            mod_pomodoro: true,
            mod_sysinfo: true,
            mod_quicknotes: true,
            mod_aec: false,
            mod_atspi: false,
            mod_local_llm: false,
            mod_ui_tars: false,
            diagnostics_text: String::new(),
            updater: UpdateState {
                current_version: "5.15.10".into(),
                tv_series: "terminal_velocity-v5.15".into(),
                install_mode: "source".into(),
                install_label: "Local build".into(),
                releases_url: "https://github.com/nng-tsp/FreeDive/releases".into(),
                message: "Running FreeDive v5.15.10".into(),
                ..Default::default()
            },
            report: ReportState::default(),
            local_hw: LocalHardwareInfo::default(),
            local_models: vec![],
            onboarding_done: true,
            wizard: wizard::WizardState::default(),
            local_download: LocalDownloadState::default(),
            local_download_child: None,
            local_server_running: false,
            local_server_starting: None,
            local_server_model: String::new(),
            local_server_url: "http://127.0.0.1:8088/v1".into(),
            local_server_child: None,
            live_mode: false,
            live_provider: LIVE_PROVIDERS[0].0.into(),
            live_speak: false,
            live_overlay: true,
            live_instant: true,
            overlay_testing: false,
            recording: false,
            session: None,
            standby: None,
            standby_sig: None,
            prewarm_pct: 0.08,
            prewarm_label: "Loading preferences & audio devices…".into(),
            pw_ready: false,
            brain_ready: false,
            stt_ready: false,
            ocr_ready: false,
            tts_ready: false,
            workers: vec![],
            tx,
            rx,
            logs: VecDeque::new(),
            status: "Loading preferences…".into(),
            error: String::new(),
            heard: String::new(),
            action: String::new(),
            meter: 0.,
            timing: Default::default(),
            ready: false,
            capture: false,
            stopping: false,
            key_dirty: false,
            initialized: false,
            saved: SavedState::default(),
            saved_dirty: false,
            textures,
            splash_started: Instant::now(),
            splash_done,
        };
        if connect { app.request("init"); }
        app
    }

    fn settings_signature(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{:.2}|{}|{}|{}|{}|{}|{}|{}|{:.2}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.provider,
            self.model.trim(),
            self.url.trim(),
            self.device,
            self.normalize,
            self.cursor,
            self.include_overlay_in_screenshots,
            self.ptt,
            self.threshold,
            self.hud_position,
            self.stt_engine,
            self.stt_cleanup,
            self.stt_vocab.trim(),
            self.mod_ocr,
            self.mod_tts,
            self.tts_voice,
            self.tts_speed,
            self.mod_wakeword,
            self.mod_denoise,
            self.mod_fuzzy,
            self.mod_math,
            self.mod_units,
            self.mod_timers,
            self.mod_docs,
            self.mod_capture_tools,
            self.mod_semantic_search,
            self.mod_smart_turn,
            self.mod_clipboard,
            self.mod_privacy_shield,
            self.mod_file_finder,
            self.mod_web_reader,
            self.mod_macros,
            self.mod_pomodoro,
            self.mod_sysinfo,
            self.mod_quicknotes,
            self.mod_aec,
            self.mod_atspi,
            self.mod_local_llm,
            self.mod_ui_tars,
            self.live_mode,
            self.live_provider,
            self.live_speak,
            self.live_overlay,
            self.live_instant
        )
    }

    fn stop_standby(&mut self) {
        if let Some(mut helper) = self.standby.take() {
            if let Some(stdin) = helper.child.stdin.as_mut() {
                let _ = writeln!(stdin, "stop");
                let _ = stdin.flush();
            }
            shutdown_child(helper.child, Duration::from_millis(600));
        }
        self.standby_sig = None;
        self.brain_ready = false;
        self.stt_ready = false;
        self.ocr_ready = false;
    }

    fn start_standby(&mut self) {
        if self.session.is_some() || self.standby.is_some() {
            return;
        }
        if self.model.trim().is_empty() && self.provider != "chatgpt" {
            self.prewarm_pct = 1.0;
            self.prewarm_label = "Select a model in Models & keys to pre-warm".into();
            return;
        }
        let sig = self.settings_signature();
        let req = json!({
            "action": "standby",
            "provider": self.provider,
            "url": self.url.trim(),
            "key": self.key.trim(),
            "model": self.model.trim(),
            "drive": true,
            "cursor": self.cursor,
            "include_overlay_in_screenshots": self.include_overlay_in_screenshots,
            "device": self.device,
            "normalize": self.normalize,
            "ptt": self.ptt,
            "threshold": self.threshold,
            "hud_position": self.hud_position,
            "stt_engine": self.stt_engine,
            "stt_cleanup": self.stt_cleanup,
            "stt_vocab": self.stt_vocab.trim(),
            "mod_ocr": self.mod_ocr,
            "mod_tts": self.mod_tts,
            "tts_voice": self.tts_voice,
            "tts_speed": self.tts_speed,
            "mod_wakeword": self.mod_wakeword,
            "mod_denoise": self.mod_denoise,
            "mod_fuzzy": self.mod_fuzzy,
            "mod_math": self.mod_math,
            "mod_units": self.mod_units,
            "mod_timers": self.mod_timers,
            "mod_docs": self.mod_docs,
            "mod_capture_tools": self.mod_capture_tools,
            "mod_semantic_search": self.mod_semantic_search,
            "mod_smart_turn": self.mod_smart_turn,
            "mod_clipboard": self.mod_clipboard,
            "mod_privacy_shield": self.mod_privacy_shield,
            "mod_file_finder": self.mod_file_finder,
            "mod_web_reader": self.mod_web_reader,
            "mod_macros": self.mod_macros,
            "mod_pomodoro": self.mod_pomodoro,
            "mod_sysinfo": self.mod_sysinfo,
            "mod_quicknotes": self.mod_quicknotes,
            "mod_aec": self.mod_aec,
            "mod_atspi": self.mod_atspi,
            "mod_local_llm": self.mod_local_llm,
            "mod_ui_tars": self.mod_ui_tars,
            "live_mode": self.live_mode,
            "live_provider": self.live_provider,
            "live_speak": self.live_speak,
            "live_overlay": self.live_overlay,
            "live_instant": self.live_instant,
        });
        match helper(&req, self.tx.clone(), self.ctx.clone()) {
            Ok(child) => {
                self.standby = Some(child);
                self.standby_sig = Some(sig);
                self.prewarm_pct = 0.18;
                self.prewarm_label = "Checking PipeWire audio & Wayland…".into();
            }
            Err(err) => {
                eprintln!("[desktop] standby spawn failed: {err}");
                self.prewarm_label = format!("Standby failed · {err}");
            }
        }
    }

    fn launch_voice(&mut self) {
        if self.session.is_some() {
            return;
        }
        let current_sig = self.settings_signature();
        let can_instant =
            self.standby.is_some() && self.standby_sig.as_deref() == Some(current_sig.as_str()) && !self.key_dirty;
        if can_instant && let Some(mut helper) = self.standby.take() {
            self.standby_sig = None;
            if let Some(stdin) = helper.child.stdin.as_mut() {
                let _ = writeln!(stdin, "activate");
                let _ = stdin.flush();
            }
            self.session = Some(helper);
            self.error.clear();
            self.status = "Launching voice control…".into();
            self.timing = Default::default();
            self.action.clear();
            self.heard.clear();
            self.reveal = false;
            return;
        }
        self.stop_standby();
        self.request("start");
    }

    fn request(&mut self, action: &str) {
        if action == "start" && self.session.is_some() {
            return;
        }
        if matches!(action, "start" | "test") && self.model.trim().is_empty() && self.provider != "chatgpt" {
            self.error = "Choose or enter a model ID first.".into();
            return;
        }
        let key = if matches!(action, "save" | "start" | "test") {
            self.key.trim()
        } else {
            ""
        };
        let req = json!({"action":action,"provider":self.provider,"url":self.url.trim(),"key":key,
            "model":self.model.trim(),"drive":true,"cursor":self.cursor,
            "include_overlay_in_screenshots":self.include_overlay_in_screenshots,"device":self.device,
            "normalize":self.normalize,"ptt":self.ptt,"threshold":self.threshold,
            "hud_position":self.hud_position,"stt_engine":self.stt_engine,
            "onboarding_done":self.onboarding_done,
            "stt_cleanup":self.stt_cleanup,"stt_vocab":self.stt_vocab.trim(),
            "mod_ocr":self.mod_ocr,"mod_tts":self.mod_tts,
            "tts_voice":self.tts_voice,"tts_speed":self.tts_speed,
            "mod_wakeword":self.mod_wakeword,"mod_denoise":self.mod_denoise,
            "mod_fuzzy":self.mod_fuzzy,"mod_math":self.mod_math,
            "mod_units":self.mod_units,"mod_timers":self.mod_timers,
            "mod_docs":self.mod_docs,"mod_capture_tools":self.mod_capture_tools,
            "mod_semantic_search":self.mod_semantic_search,
            "mod_smart_turn":self.mod_smart_turn,"mod_clipboard":self.mod_clipboard,
            "mod_privacy_shield":self.mod_privacy_shield,"mod_file_finder":self.mod_file_finder,
            "mod_web_reader":self.mod_web_reader,"mod_macros":self.mod_macros,
            "mod_pomodoro":self.mod_pomodoro,"mod_sysinfo":self.mod_sysinfo,
            "mod_quicknotes":self.mod_quicknotes,
            "mod_aec":self.mod_aec,"mod_atspi":self.mod_atspi,
            "mod_local_llm":self.mod_local_llm,"mod_ui_tars":self.mod_ui_tars,
            "live_mode":self.live_mode,"live_provider":self.live_provider,
            "live_speak":self.live_speak,"live_overlay":self.live_overlay,
            "live_instant":self.live_instant});
        self.error.clear();
        match helper(&req, self.tx.clone(), self.ctx.clone()) {
            Ok(child) if action == "start" => {
                self.session = Some(child);
                self.status = "Starting voice control…".into();
                self.timing = Default::default();
                self.action.clear();
                self.heard.clear();
                self.logs.clear();
                self.reveal = false;
            }
            Ok(child) if action == "mic" => {
                self.heard.clear();
                self.meter = 0.;
                self.workers.push(child);
                self.status = "Working…".into();
            }
            Ok(child) => {
                self.workers.push(child);
                self.status = "Working…".into();
            }
            Err(e) => self.error = format!("Unable to start runtime · {e}"),
        }
    }

    fn local_request(&mut self, action: &str, extra: Value) {
        let mut req = json!({"action": action, "provider": "embedded_local", "url": self.local_server_url});
        if let (Some(dst), Some(src)) = (req.as_object_mut(), extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        self.error.clear();
        match helper(&req, self.tx.clone(), self.ctx.clone()) {
            Ok(child) if matches!(action, "local_model_download" | "local_engine_install" | "local_ollama_pull") => {
                self.local_download_child = Some(child);
                self.local_download.active = true;
                self.local_download.pct = 0.0;
                self.status = if action == "local_engine_install" {
                    "Installing llama-server (~25 MB)…".into()
                } else if action == "local_ollama_pull" {
                    "Pulling Ollama vision model…".into()
                } else {
                    "Downloading local model…".into()
                };
            }
            Ok(child) if action == "local_server_start" => {
                self.stop_local_server();
                self.local_server_starting = req
                    .get("model_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                self.local_server_child = Some(child);
                self.status = format!(
                    "Loading {} into RAM (10–30s on CPU)…",
                    self.local_server_starting.as_deref().unwrap_or("local model")
                );
            }
            Ok(child) => {
                self.workers.push(child);
                self.status = "Working…".into();
            }
            Err(e) => self.error = format!("Unable to run local runtime · {e}"),
        }
    }

    fn cancel_local_download(&mut self) {
        if let Some(mut helper) = self.local_download_child.take() {
            if let Some(stdin) = helper.child.stdin.as_mut() {
                let _ = writeln!(stdin, "cancel");
                let _ = stdin.flush();
            }
            shutdown_child(helper.child, Duration::from_millis(800));
        }
        self.local_download.active = false;
        self.status = "Local download cancelled".into();
    }

    fn stop_local_server(&mut self) {
        if let Some(mut helper) = self.local_server_child.take() {
            if let Some(stdin) = helper.child.stdin.as_mut() {
                let _ = writeln!(stdin, "stop");
                let _ = stdin.flush();
            }
            shutdown_child(helper.child, Duration::from_millis(1200));
        }
        self.local_server_running = false;
        self.local_server_starting = None;
        self.local_server_model.clear();
    }

    fn test_overlay(&mut self) {
        if self.overlay_testing {
            return;
        }
        let exe = match sibling_client_exe() {
            Ok(path) => path,
            Err(e) => {
                self.error = format!("Unable to locate freedive-linux · {e}");
                self.status = "Check settings".into();
                return;
            }
        };
        self.overlay_testing = true;
        self.error.clear();
        self.status = "Running overlay self-test…".into();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        let hud_position = self.hud_position.clone();
        std::thread::spawn(move || {
            let mut cmd = Command::new(&exe);
            cmd.arg("--overlay-test")
                .env("FREEDIVE_HUD_POS", hud_position)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let event = match cmd.spawn() {
                Err(e) => json!({
                    "source": "overlay_test",
                    "error": format!("Unable to run overlay self-test · {e}"),
                }),
                Ok(mut child) => {
                    let stderr_last = Arc::new(Mutex::new(String::new()));
                    let err_thread = child.stderr.take().map(|err| {
                        let last = Arc::clone(&stderr_last);
                        std::thread::spawn(move || {
                            let mut reader = BufReader::new(err);
                            let mut buf = Vec::new();
                            while let Ok(n) = reader.read_until(b'\n', &mut buf) {
                                if n == 0 {
                                    break;
                                }
                                let cleaned = sanitize_stderr(&String::from_utf8_lossy(&buf));
                                if !cleaned.is_empty()
                                    && let Ok(mut guard) = last.lock()
                                {
                                    *guard = cleaned;
                                }
                                buf.clear();
                            }
                        })
                    });
                    let deadline = Instant::now() + Duration::from_secs(15);
                    let outcome = loop {
                        match child.try_wait() {
                            Ok(Some(status)) => break Some(Ok(status)),
                            Ok(None) if Instant::now() < deadline => {
                                std::thread::sleep(Duration::from_millis(50));
                            }
                            Ok(None) => {
                                let _ = child.kill();
                                let _ = child.wait();
                                break None;
                            }
                            Err(e) => break Some(Err(e)),
                        }
                    };
                    if let Some(handle) = err_thread {
                        let _ = handle.join();
                    }
                    let detail = stderr_last.lock().map(|s| s.clone()).unwrap_or_default();
                    match outcome {
                        None => json!({
                            "source": "overlay_test",
                            "error": "Overlay self-test timed out",
                        }),
                        Some(Ok(status)) if status.success() => json!({
                            "source": "overlay_test",
                            "status": "Overlay self-test completed",
                        }),
                        Some(Ok(status)) => {
                            let msg = if detail.is_empty() {
                                format!("Overlay self-test failed ({status})")
                            } else {
                                format!("Overlay self-test failed · {detail}")
                            };
                            json!({
                                "source": "overlay_test",
                                "error": msg,
                            })
                        }
                        Some(Err(e)) => json!({
                            "source": "overlay_test",
                            "error": format!("Overlay self-test failed · {e}"),
                        }),
                    }
                }
            };
            let _ = tx.send(event);
            ctx.request_repaint();
        });
    }

    fn has_saved_list_worker(&self) -> bool {
        self.workers.iter().any(|w| w.source == "saved_list")
    }

    fn saved_request(&mut self, action: &str, extra: Value) {
        let silent = action == "saved_list";
        if silent && self.has_saved_list_worker() {
            self.saved_dirty = true;
            return;
        }
        let mut req = json!({
            "action": action,
            "provider": self.provider,
            "url": self.url.trim(),
            "key": "",
            "model": self.model.trim(),
            "drive": true,
            "cursor": self.cursor,
            "device": self.device,
            "normalize": self.normalize,
            "ptt": self.ptt,
            "threshold": self.threshold,
            "hud_position": self.hud_position,
        });
        if let (Some(dst), Some(src)) = (req.as_object_mut(), extra.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        if silent {
            self.saved_dirty = false;
        } else {
            self.error.clear();
        }
        match helper(&req, self.tx.clone(), self.ctx.clone()) {
            Ok(child) => {
                self.workers.push(child);
                if !silent {
                    self.status = "Working…".into();
                }
            }
            Err(e) => {
                if !silent || self.error.is_empty() {
                    self.error = format!("Unable to run saved action · {e}");
                }
            }
        }
    }

    fn apply_saved_snapshot(&mut self, saved: &Value) {
        let prev_inst_names: HashMap<String, String> = self
            .saved
            .instances
            .iter()
            .map(|i| (i.id.clone(), i.name.clone()))
            .collect();
        let prev_titles: HashMap<String, String> = self
            .saved
            .items
            .iter()
            .map(|it| (it.id.clone(), it.title.clone()))
            .collect();
        let prev_contents: HashMap<String, String> = self
            .saved
            .items
            .iter()
            .map(|it| (it.id.clone(), it.content.clone()))
            .collect();

        self.saved.dir = json_str(saved, &["dir", "root", "folder"]);

        let mut instances = Vec::new();
        if let Some(arr) = saved.get("instances").and_then(Value::as_array) {
            for (idx, v) in arr.iter().enumerate() {
                let id = json_str(v, &["id", "instance_id"]);
                if id.is_empty() {
                    continue;
                }
                let name = {
                    let raw = json_str(v, &["name", "title", "label"]);
                    if raw.is_empty() { "Untitled".into() } else { raw }
                };
                let created_at = json_f64(v, &["created_at", "created", "ts", "updated_at"]);
                let created_iso = json_str(v, &["created_at", "created", "updated_at"]);
                let created_label = format_timestamp(created_at, &created_iso);
                instances.push(SavedInstance {
                    id,
                    name,
                    created_at: if created_at > 0.0 { created_at } else { -(idx as f64) },
                    created_label,
                });
            }
        }
        instances.sort_by(|a, b| b.created_at.total_cmp(&a.created_at));

        let mut items = Vec::new();
        if let Some(arr) = saved.get("items").and_then(Value::as_array) {
            for v in arr {
                if !v.is_object() {
                    continue;
                }
                let id = json_str(v, &["id", "item_id"]);
                if id.is_empty() {
                    continue;
                }
                let kind = match json_str(v, &["kind", "type"]).to_ascii_lowercase().as_str() {
                    "note" | "secret" | "screenshot" | "file" => json_str(v, &["kind", "type"]).to_ascii_lowercase(),
                    _ => "note".into(),
                };
                let path = json_str(v, &["path", "file_path", "src_path"]);
                items.push(SavedItem {
                    id,
                    instance_id: json_str(v, &["instance_id", "instance"]),
                    kind,
                    title: json_str(v, &["title", "name"]),
                    content: json_str(v, &["content", "value", "text"]),
                    size: json_u64(v, &["size", "size_bytes", "bytes"]),
                    created_at: json_f64(v, &["created_at", "created", "ts", "updated_at"]),
                    path,
                });
            }
        }
        items.sort_by(|a, b| b.created_at.total_cmp(&a.created_at));

        let live_inst_ids: HashSet<String> = instances.iter().map(|i| i.id.clone()).collect();
        self.saved.instance_name_drafts.retain(|k, _| live_inst_ids.contains(k));
        for inst in &instances {
            let old_name = prev_inst_names.get(&inst.id);
            let entry = self
                .saved
                .instance_name_drafts
                .entry(inst.id.clone())
                .or_insert_with(|| inst.name.clone());
            if old_name.is_some_and(|old| entry == old) {
                *entry = inst.name.clone();
            }
        }

        let live_item_ids: HashSet<String> = items.iter().map(|it| it.id.clone()).collect();
        self.saved.draft_titles.retain(|k, _| live_item_ids.contains(k));
        self.saved.draft_contents.retain(|k, _| live_item_ids.contains(k));
        self.saved.revealed_items.retain(|k| live_item_ids.contains(k));
        self.saved.move_targets.retain(|k, _| live_item_ids.contains(k));
        for it in &items {
            let old_title = prev_titles.get(&it.id);
            let title_entry = self
                .saved
                .draft_titles
                .entry(it.id.clone())
                .or_insert_with(|| it.title.clone());
            if old_title.is_some_and(|old| title_entry == old) {
                *title_entry = it.title.clone();
            }
            let old_content = prev_contents.get(&it.id);
            let content_entry = self
                .saved
                .draft_contents
                .entry(it.id.clone())
                .or_insert_with(|| it.content.clone());
            if old_content.is_some_and(|old| content_entry == old) {
                *content_entry = it.content.clone();
            }
            self.saved
                .move_targets
                .entry(it.id.clone())
                .or_insert_with(|| it.instance_id.clone());
        }

        if let Some(pending) = &self.saved.pending_delete_instance
            && !live_inst_ids.contains(pending)
        {
            self.saved.pending_delete_instance = None;
        }
        self.saved.expanded_instances.retain(|id| live_inst_ids.contains(id));
        if let Some(editing) = &self.saved.editing_instance
            && !live_inst_ids.contains(editing)
        {
            self.saved.editing_instance = None;
        }
        if let Some(editing) = &self.saved.editing_item
            && !live_item_ids.contains(editing)
        {
            self.saved.editing_item = None;
        }
        if !live_inst_ids.contains(&self.saved.new_item_instance) {
            self.saved.new_item_instance = instances.first().map(|i| i.id.clone()).unwrap_or_default();
        }

        self.saved.instances = instances;
        self.saved.items = items;
        self.saved.loaded = true;
    }

    fn switch_provider(&mut self, pid: &str) {
        self.provider = pid.to_owned();
        if let Some(meta) = provider_catalog::find(pid) {
            self.model = meta.default_model.to_owned();
            self.url = meta.base_url.to_owned();
        } else {
            self.model.clear();
            self.url.clear();
        }
        self.error.clear();
        self.load_provider();
    }

    fn load_provider(&mut self) {
        self.key.clear();
        self.key_dirty = false;
        self.reveal = false;
        self.models.clear();
        if self.provider == "openrouter" || self.provider == "ollama" {
            self.request("catalog");
        }
        if self.provider != "chatgpt" {
            self.request("load");
        } else {
            self.request("codex_status");
        }
    }

    fn control(&mut self, cmd: &str) {
        if let Some(input) = self.session.as_mut().and_then(|h| h.child.stdin.as_mut()) {
            let _ = writeln!(input, "{cmd}");
            let _ = input.flush();
        }
        if cmd == "stop" {
            self.stopping = true;
            self.status = "Stopping…".into();
        }
    }

    fn log(&mut self, line: &str) {
        if let Some(level) = line.strip_prefix("[level] ") {
            self.meter = level.parse::<f32>().unwrap_or(0.).clamp(0., 1.);
            return;
        }
        if line.contains("local pipeline ready") {
            self.ready = true;
            self.status = "Voice control ready".into();
        }
        if line.contains("session ") && line.contains("connected (mic=") {
            self.capture = true;
        }
        if line.starts_with("[voice] PTT") {
            self.recording = line.contains("started");
        }
        if let Some(action) = line.strip_prefix("[action] ") {
            self.action = action.into();
        }
        if let Some(text) = line.strip_prefix("say: ") {
            self.action = text.into();
        }
        if line.starts_with("[perf]") {
            if let Some((_, text)) = line.split_once("text=") {
                self.action = "Thinking…".into();
                self.timing = Default::default();
                let trimmed = text.trim();
                self.heard = trimmed
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(trimmed)
                    .into();
            }
            let metrics = line.split("text=").next().unwrap_or_default();
            for (i, name) in ["vad=", "stt=", "fast-path ", "planner="].iter().enumerate() {
                if let Some((_, rest)) = metrics.split_once(name) {
                    let formatted = format_metric_value(rest);
                    if !formatted.is_empty() {
                        self.timing[i] = formatted;
                    }
                }
            }
        }
        if line.starts_with("[brain]") || line.starts_with("error:") || line.contains("overlay unavailable") {
            self.error = line.to_owned();
        }
        if self.logs.len() >= 180 {
            self.logs.pop_front();
        }
        self.logs.push_back(line.to_owned());
    }

    fn poll(&mut self) {
        // Drain queued events BEFORE clearing an exited session so final log/error lines are kept.
        while let Ok(ev) = self.rx.try_recv() {
            self.lunar_settings_event(&ev);
            if let Some(pw) = ev["prewarm"].as_object() {
                if let Some(pct) = pw.get("pct").and_then(Value::as_f64) {
                    self.prewarm_pct = (pct as f32).clamp(0.0, 1.0);
                }
                if let Some(label) = pw.get("label").and_then(Value::as_str) {
                    self.prewarm_label = label.into();
                }
                if let Some(b) = pw.get("pipewire").and_then(Value::as_bool) {
                    self.pw_ready = b;
                }
                if let Some(b) = pw.get("brain").and_then(Value::as_bool) {
                    self.brain_ready = b;
                }
                if let Some(b) = pw.get("stt").and_then(Value::as_bool) {
                    self.stt_ready = b;
                }
                if let Some(b) = pw.get("ocr").and_then(Value::as_bool) {
                    self.ocr_ready = b;
                }
                if let Some(b) = pw.get("tts").and_then(Value::as_bool) {
                    self.tts_ready = b;
                }
            }
            if let Some(line) = ev["log"].as_str()
                && (ev["source"] != "start" || self.session.is_some())
                && (ev["source"] != "standby" || self.standby.is_some() || self.session.is_some())
            {
                if line.contains("[saved]") {
                    self.saved_dirty = true;
                }
                self.log(line);
            }
            if let Some(cfg) = ev["settings"].as_object() {
                self.initialized = true;
                self.provider = cfg["provider"].as_str().unwrap_or("gemini").into();
                self.model = cfg["model"].as_str().unwrap_or_default().into();
                self.url = cfg["url"].as_str().unwrap_or_default().into();
                self.threshold = (cfg["threshold"].as_f64().unwrap_or(0.45) as f32).clamp(0.1, 0.95);
                self.device = cfg.get("device").and_then(Value::as_str).unwrap_or_default().into();
                self.devices = strings(&ev["devices"]);
                self.pw_ready = !self.devices.is_empty();
                self.normalize = cfg.get("normalize") != Some(&Value::Bool(false));
                self.cursor = cfg.get("cursor") != Some(&Value::Bool(false));
                self.include_overlay_in_screenshots =
                    cfg.get("include_overlay_in_screenshots") != Some(&Value::Bool(false));
                let ob_done = cfg.get("onboarding_done") != Some(&Value::Bool(false));
                self.onboarding_done = ob_done;
                if !ob_done && !self.wizard.open {
                    self.open_wizard();
                }
                self.ptt = cfg.get("ptt") != Some(&Value::Bool(false));
                self.hud_position = cfg
                    .get("hud_position")
                    .and_then(Value::as_str)
                    .filter(|s| HUD_POSITIONS.iter().any(|&(id, _)| id == *s))
                    .unwrap_or("top-center")
                    .into();
                self.stt_engine = cfg
                    .get("stt_engine")
                    .and_then(Value::as_str)
                    .filter(|s| STT_ENGINES.iter().any(|&(id, _, _)| id == *s))
                    .unwrap_or("auto")
                    .into();
                self.stt_cleanup = cfg.get("stt_cleanup") != Some(&Value::Bool(false));
                self.stt_vocab = cfg
                    .get("stt_vocab")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into();
                self.mod_ocr = cfg.get("mod_ocr") != Some(&Value::Bool(false));
                self.mod_tts = cfg.get("mod_tts") != Some(&Value::Bool(false));
                self.tts_voice = cfg
                    .get("tts_voice")
                    .and_then(Value::as_str)
                    .filter(|s| KOKORO_VOICES.iter().any(|&(id, _)| id == *s))
                    .unwrap_or("af_heart")
                    .into();
                if let Some(sp) = cfg.get("tts_speed").and_then(Value::as_f64) {
                    self.tts_speed = (sp as f32).clamp(0.6, 1.6);
                }
                self.mod_wakeword = cfg.get("mod_wakeword") != Some(&Value::Bool(false));
                self.mod_denoise = cfg.get("mod_denoise") != Some(&Value::Bool(false));
                self.mod_fuzzy = cfg.get("mod_fuzzy") != Some(&Value::Bool(false));
                self.mod_math = cfg.get("mod_math") != Some(&Value::Bool(false));
                self.mod_units = cfg.get("mod_units") != Some(&Value::Bool(false));
                self.mod_timers = cfg.get("mod_timers") != Some(&Value::Bool(false));
                self.mod_docs = cfg.get("mod_docs") != Some(&Value::Bool(false));
                self.mod_capture_tools = cfg.get("mod_capture_tools") != Some(&Value::Bool(false));
                self.mod_semantic_search = cfg.get("mod_semantic_search") != Some(&Value::Bool(false));
                self.mod_smart_turn = cfg.get("mod_smart_turn") != Some(&Value::Bool(false));
                self.mod_clipboard = cfg.get("mod_clipboard") != Some(&Value::Bool(false));
                self.mod_privacy_shield = cfg.get("mod_privacy_shield") != Some(&Value::Bool(false));
                self.mod_file_finder = cfg.get("mod_file_finder") != Some(&Value::Bool(false));
                self.mod_web_reader = cfg.get("mod_web_reader") != Some(&Value::Bool(false));
                self.mod_macros = cfg.get("mod_macros") != Some(&Value::Bool(false));
                self.mod_pomodoro = cfg.get("mod_pomodoro") != Some(&Value::Bool(false));
                self.mod_sysinfo = cfg.get("mod_sysinfo") != Some(&Value::Bool(false));
                self.mod_quicknotes = cfg.get("mod_quicknotes") != Some(&Value::Bool(false));
                self.mod_aec = cfg.get("mod_aec") == Some(&Value::Bool(true));
                self.mod_atspi = cfg.get("mod_atspi") == Some(&Value::Bool(true));
                self.mod_local_llm = cfg.get("mod_local_llm") == Some(&Value::Bool(true));
                self.mod_ui_tars = cfg.get("mod_ui_tars") == Some(&Value::Bool(true));
                self.live_mode = cfg.get("live_mode") == Some(&Value::Bool(true));
                self.live_provider = cfg
                    .get("live_provider")
                    .and_then(Value::as_str)
                    .filter(|s| LIVE_PROVIDERS.iter().any(|&(id, _, _)| id == *s))
                    .unwrap_or(LIVE_PROVIDERS[0].0)
                    .into();
                self.live_speak = cfg.get("live_speak") == Some(&Value::Bool(true));
                self.live_overlay = cfg.get("live_overlay") != Some(&Value::Bool(false));
                self.live_instant = cfg.get("live_instant") != Some(&Value::Bool(false));
                self.load_provider();
                self.saved_request("saved_list", json!({}));
                self.start_standby();
            }
            if let Some(hs) = ev.get("hex_status").and_then(Value::as_object) {
                self.hex_installed = hs.get("installed").and_then(Value::as_bool).unwrap_or(false);
                self.hex_running = hs.get("running").and_then(Value::as_bool).unwrap_or(false);
                if let Some(hint) = hs.get("install_hint").and_then(Value::as_str)
                    && !hint.is_empty()
                {
                    self.hex_install_hint = hint.into();
                }
            }
            if let Some(items) = parse_report_entries(ev.get("my_reports")) {
                self.report.items = items;
            }
            if let Some(rr) = ev.get("report_replies").and_then(Value::as_object) {
                self.report.refreshing = false;
                if let Some(items) = parse_report_entries(rr.get("reports")) {
                    self.report.items = items;
                }
                if let Some(msg) = rr.get("message").and_then(Value::as_str) {
                    self.report.status_msg = msg.into();
                }
            }
            if let Some(sp) = ev.get("report_screenshot").and_then(Value::as_str)
                && !sp.is_empty()
            {
                self.report.screenshot_path = sp.into();
            }
            if let Some(rr) = ev.get("report_result").and_then(Value::as_object) {
                self.report.sending = false;
                if let Some(items) = parse_report_entries(rr.get("reports")) {
                    self.report.items = items;
                }
                if let Some(msg) = rr.get("message").and_then(Value::as_str) {
                    self.report.status_msg = msg.into();
                }
                if rr.get("sent").and_then(Value::as_bool).unwrap_or(false) {
                    self.report.category.clear();
                    self.report.title.clear();
                    self.report.description.clear();
                    self.report.screenshot_path.clear();
                    self.report.subtab = 1;
                }
            }
            if let Some(up) = ev.get("update_progress").and_then(Value::as_object) {
                self.updater.busy = true;
                self.updater.progress_pct = (up.get("percent").and_then(Value::as_f64).unwrap_or(0.0) as f32).clamp(0.0, 100.0);
                if let Some(lbl) = up.get("label").and_then(Value::as_str) {
                    self.updater.progress_label = lbl.into();
                }
            }
            if let Some(us) = ev.get("update_status").and_then(Value::as_object) {
                self.updater.busy = false;
                self.updater.progress_pct = 0.0;
                self.updater.progress_label.clear();
                if let Some(v) = us.get("status").and_then(Value::as_str) {
                    self.updater.status = v.into();
                }
                if let Some(v) = us.get("current_version").and_then(Value::as_str) {
                    self.updater.current_version = v.into();
                }
                if let Some(v) = us.get("tv_series").and_then(Value::as_str) {
                    self.updater.tv_series = v.into();
                }
                if let Some(v) = us.get("active_patch").and_then(Value::as_str) {
                    self.updater.active_patch = v.into();
                }
                if let Some(v) = us.get("tv_active").and_then(Value::as_bool) {
                    self.updater.tv_active = v;
                }
                if let Some(v) = us.get("rolled_back").and_then(Value::as_bool) {
                    self.updater.rolled_back = v;
                }
                if let Some(v) = us.get("install_mode").and_then(Value::as_str) {
                    self.updater.install_mode = v.into();
                }
                if let Some(v) = us.get("install_label").and_then(Value::as_str) {
                    self.updater.install_label = v.into();
                }
                if let Some(v) = us.get("can_self_update_appimage").and_then(Value::as_bool) {
                    self.updater.can_self_update_appimage = v;
                }
                if let Some(v) = us.get("aur_command").and_then(Value::as_str) {
                    self.updater.aur_command = v.into();
                }
                if let Some(v) = us.get("releases_url").and_then(Value::as_str) {
                    self.updater.releases_url = v.into();
                }
                if let Some(v) = us.get("message").and_then(Value::as_str) {
                    self.updater.message = v.into();
                }
                self.updater.tv_available = us.get("tv_available").and_then(Value::as_bool).unwrap_or(false);
                self.updater.tv_patch_id = us.get("tv_patch_id").and_then(Value::as_str).unwrap_or("").into();
                self.updater.tv_notes = us.get("tv_notes").and_then(Value::as_str).unwrap_or("").into();
                self.updater.tv_size = us.get("tv_size").and_then(Value::as_u64).unwrap_or(0);
                self.updater.release_available = us.get("release_available").and_then(Value::as_bool).unwrap_or(false);
                self.updater.latest_version = us.get("latest_version").and_then(Value::as_str).unwrap_or("").into();
                self.updater.release_url = us.get("release_url").and_then(Value::as_str).unwrap_or("").into();
                self.updater.release_notes = us.get("release_notes").and_then(Value::as_str).unwrap_or("").into();
                self.updater.appimage_size = us.get("appimage_size").and_then(Value::as_u64).unwrap_or(0);
                if let Some(v) = us.get("restart_required").and_then(Value::as_bool) {
                    self.updater.restart_required = v;
                }
            }
            if let Some(diag) = ev.get("diagnostics").and_then(Value::as_object)
                && let Some(text) = diag.get("text").and_then(Value::as_str)
            {
                let mut report = String::from(text);
                if !self.error.trim().is_empty() {
                    report.push_str("\n\n=== Active Error ===\n");
                    report.push_str(self.error.trim());
                }
                if !self.logs.is_empty() {
                    report.push_str("\n\n=== Recent Session Log ===\n");
                    let start = self.logs.len().saturating_sub(120);
                    for line in self.logs.iter().skip(start) {
                        report.push_str(line);
                        report.push('\n');
                    }
                }
                self.diagnostics_text = report.clone();
                self.ctx.copy_text(report.clone());
                let saved_path = std::env::var_os("XDG_CACHE_HOME")
                    .map(PathBuf::from)
                    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
                    .map(|p| p.join("freedive/diagnostics-latest.txt"));
                if let Some(path) = saved_path {
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&path, &report);
                    self.status = format!("Diagnostics copied & saved to {}", path.display());
                } else {
                    self.status = "Diagnostics copied to clipboard (secrets redacted)".into();
                }
            }
            if let Some(imported) = ev.get("icon_pack_imported").and_then(Value::as_object)
                && let Some(id) = imported.get("id").and_then(Value::as_str)
            {
                self.textures.icons.reload_custom(&self.ctx);
                self.lunar.icon_pack = icons::normalize_pack_id(id);
                self.pack_import_name.clear();
                self.pack_import_path.clear();
                self.save_appearance();
            }
            if let Some(deleted) = ev.get("icon_pack_deleted").and_then(Value::as_str) {
                self.textures.icons.reload_custom(&self.ctx);
                if self.lunar.icon_pack == deleted || !self.textures.icons.has_pack(&self.lunar.icon_pack) {
                    self.lunar.icon_pack = icons::DEFAULT_PACK_ID.to_owned();
                    self.save_appearance();
                }
            }
            if let Some(cs) = ev.get("codex_status").and_then(Value::as_str) {
                self.codex_status = cs.into();
            }
            if let Some(ts) = ev.get("tts_status").and_then(Value::as_object) {
                if let Some(inst) = ts.get("installed").and_then(Value::as_bool) {
                    self.tts_installed = inst;
                }
                if let Some(rdy) = ts.get("ready").and_then(Value::as_bool) {
                    self.tts_ready = rdy || self.tts_installed;
                }
            }
            if let Some(td) = ev.get("tts_download").and_then(Value::as_object) {
                let active = td.get("active").and_then(Value::as_bool).unwrap_or(false);
                self.tts_downloading = active;
                if let Some(p) = td.get("pct").and_then(Value::as_f64) {
                    self.tts_download_pct = (p as f32).clamp(0.0, 100.0);
                }
                let file = td.get("file").and_then(Value::as_str).unwrap_or("");
                let dl = td.get("downloaded_mb").and_then(Value::as_f64).unwrap_or(0.0);
                let tot = td.get("total_mb").and_then(Value::as_f64).unwrap_or(0.0);
                if active {
                    self.tts_download_label = if tot > 0.0 {
                        format!("{file} · {dl:.1}/{tot:.1} MB ({:.0}%)", self.tts_download_pct)
                    } else {
                        format!("{file} ({:.0}%)", self.tts_download_pct)
                    };
                } else {
                    self.tts_download_label.clear();
                }
            }
            if let Some(ps_map) = ev.get("provider_statuses").and_then(Value::as_object) {
                for (id, entry) in ps_map {
                    if let (Some(state), Some(label)) = (
                        entry.get("state").and_then(Value::as_str),
                        entry.get("label").and_then(Value::as_str),
                    ) {
                        self.provider_statuses
                            .insert(id.clone(), (state.to_owned(), label.to_owned()));
                    }
                }
            }
            if let (Some(pid), Some(entry)) = (
                ev["provider"].as_str(),
                ev.get("auth_state").filter(|v| v.is_object()),
            ) && let (Some(state), Some(label)) = (
                entry.get("state").and_then(Value::as_str),
                entry.get("label").and_then(Value::as_str),
            ) {
                self.provider_statuses
                    .insert(pid.to_owned(), (state.to_owned(), label.to_owned()));
            }
            if ev["source"] == "test"
                && let Some(pid) = ev["provider"].as_str()
            {
                if let Some(err) = ev["error"].as_str() {
                    self.provider_verified
                        .insert(pid.to_owned(), (false, err.to_owned()));
                } else if ev["status"].as_str() == Some("Model responded") {
                    self.provider_verified
                        .insert(pid.to_owned(), (true, "Verified · responded".into()));
                }
            }
            if let Some(hw) = ev.get("local_hardware").and_then(Value::as_object) {
                self.local_hw = LocalHardwareInfo {
                    loaded: true,
                    cpu_model: hw.get("cpu_model").and_then(Value::as_str).unwrap_or("Unknown CPU").into(),
                    avx2: hw.get("avx2").and_then(Value::as_bool).unwrap_or(false),
                    ram_total_gb: hw.get("ram_total_gb").and_then(Value::as_f64).unwrap_or(0.0),
                    ram_available_gb: hw.get("ram_available_gb").and_then(Value::as_f64).unwrap_or(0.0),
                    gpu_name: hw.get("gpu_name").and_then(Value::as_str).unwrap_or("None (CPU-only)").into(),
                    vram_gb: hw.get("vram_gb").and_then(Value::as_f64).unwrap_or(0.0),
                    disk_free_gb: hw.get("disk_free_gb").and_then(Value::as_f64).unwrap_or(0.0),
                    llama_server_bin: hw.get("llama_server_bin").and_then(Value::as_str).unwrap_or_default().into(),
                };
            }
            if let Some(list) = ev.get("local_models").and_then(Value::as_array) {
                self.local_models = list
                    .iter()
                    .filter_map(|m| {
                        let id = m.get("id")?.as_str()?.to_owned();
                        Some(LocalModelEntry {
                            id,
                            name: m.get("name").and_then(Value::as_str).unwrap_or_default().into(),
                            badge: m.get("badge").and_then(Value::as_str).unwrap_or_default().into(),
                            description: m.get("description").and_then(Value::as_str).unwrap_or_default().into(),
                            size_gb: m.get("size_gb").and_then(Value::as_f64).unwrap_or(0.0),
                            installed: m.get("installed").and_then(Value::as_bool).unwrap_or(false),
                        })
                    })
                    .collect();
            }
            if let Some(dl) = ev.get("local_download").and_then(Value::as_object) {
                self.local_download = LocalDownloadState {
                    active: dl.get("active").and_then(Value::as_bool).unwrap_or(false),
                    model_id: dl.get("model_id").and_then(Value::as_str).unwrap_or_default().into(),
                    pct: dl.get("pct").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    downloaded_mb: dl.get("downloaded_mb").and_then(Value::as_f64).unwrap_or(0.0),
                    total_mb: dl.get("total_mb").and_then(Value::as_f64).unwrap_or(0.0),
                    speed_mbps: dl.get("speed_mbps").and_then(Value::as_f64).unwrap_or(0.0),
                    file: dl.get("file").and_then(Value::as_str).unwrap_or_default().into(),
                };
            }
            if let Some(srv) = ev.get("local_server").and_then(Value::as_object) {
                self.local_server_running = srv.get("running").and_then(Value::as_bool).unwrap_or(false);
                self.local_server_starting = None;
                if let Some(m) = srv.get("model_id").and_then(Value::as_str) {
                    self.local_server_model = m.into();
                } else if !self.local_server_running {
                    self.local_server_model.clear();
                }
                if let Some(u) = srv.get("base_url").and_then(Value::as_str)
                    && !u.is_empty()
                {
                    self.local_server_url = u.into();
                }
            }
            if let Some(saved_val) = ev.get("saved").filter(|v| v.is_object()) {
                self.apply_saved_snapshot(saved_val);
            }
            let same_target = ev["provider"] == self.provider && ev["url"] == self.url.trim();
            if same_target {
                if let Some(key) = ev["key"].as_str()
                    && (!self.key_dirty || ev["source"] == "openrouter_login")
                {
                    self.key = key.into();
                    if ev["source"] == "openrouter_login" {
                        self.key_dirty = false;
                    }
                }
                if ev["models"].is_array() {
                    self.models = strings(&ev["models"]);
                }
                if ev["source"] == "remove" && ev["status"].is_string() && ev["error"].is_null() {
                    self.key.clear();
                    self.key_dirty = false;
                }
            }
            let global_event = matches!(
                ev["source"].as_str(),
                Some("mic" | "settings" | "init" | "start" | "standby" | "overlay_test" | "provider_statuses")
            ) || ev["source"]
                .as_str()
                .is_some_and(|s| s.starts_with("saved_") || s.starts_with("local_") || s.starts_with("tts_"));
            if ev["source"] == "overlay_test" {
                self.overlay_testing = false;
            }
            if ev["source"] == "settings" && ev["error"].is_null() && self.session.is_none() {
                let sig = self.settings_signature();
                if self.standby_sig.as_deref() != Some(sig.as_str()) {
                    self.stop_standby();
                    self.start_standby();
                }
            }
            if !same_target && !global_event {
                continue;
            }
            if let Some(text) = ev["heard"].as_str() {
                self.heard = text.into();
            }
            if let Some(text) = ev["status"].as_str() {
                self.status = text.into();
            }
            let silent_saved_list = ev["source"] == "saved_list";
            let is_standby_only = ev["source"] == "standby" && self.session.is_none();
            if let Some(text) = ev["error"].as_str() {
                if !silent_saved_list && !is_standby_only {
                    self.error = text.into();
                    self.status = "Check settings".into();
                } else if is_standby_only {
                    self.prewarm_label = format!("Standby skipped · {text}");
                } else if self.error.is_empty() {
                    self.error = text.into();
                }
            }
        }
        if let Some(mut dl_child) = self.local_download_child.take() {
            match dl_child.child.try_wait() {
                Ok(Some(_)) => self.local_download.active = false,
                Ok(None) => self.local_download_child = Some(dl_child),
                Err(_) => self.local_download.active = false,
            }
        }
        if let Some(mut srv_child) = self.local_server_child.take() {
            match srv_child.child.try_wait() {
                Ok(Some(_)) => {
                    self.local_server_running = false;
                    self.local_server_starting = None;
                    self.local_server_model.clear();
                }
                Ok(None) => self.local_server_child = Some(srv_child),
                Err(_) => {
                    self.local_server_running = false;
                    self.local_server_starting = None;
                    self.local_server_model.clear();
                }
            }
        }
        let mut running = Vec::with_capacity(self.workers.len());
        for mut worker in self.workers.drain(..) {
            match worker.child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() && !worker.saw_error.load(Ordering::Relaxed) {
                        let detail = worker.stderr_last.lock().map(|s| s.clone()).unwrap_or_default();
                        if self.error.is_empty() {
                            self.error = if detail.is_empty() {
                                format!("{} failed ({status})", worker.source)
                            } else {
                                detail
                            };
                        }
                        if worker.source != "saved_list"
                            && matches!(self.status.as_str(), "Loading preferences…" | "Working…")
                        {
                            self.status = "Check settings".into();
                        }
                    }
                }
                Ok(None) => running.push(worker),
                Err(err) => {
                    if self.error.is_empty() && worker.source != "saved_list" {
                        self.error = format!("{} wait error · {err}", worker.source);
                    }
                }
            }
        }
        self.workers = running;
        if self.lunar.pending.is_some() && !self.error.is_empty()
            && !self.workers.iter().any(|w| w.source == "settings") {
            self.lunar_settings_event(&json!({"source":"settings", "error":self.error}));
        }
        if self.saved_dirty && self.workers.is_empty() {
            self.saved_request("saved_list", json!({}));
        }
        if let Some(standby_done) = self.standby.as_mut().map(|h| h.child.try_wait()) {
            match standby_done {
                Ok(None) => {}
                Ok(Some(status)) => {
                    let finished = self.standby.take();
                    self.standby_sig = None;
                    self.brain_ready = false;
                    self.stt_ready = false;
                    self.ocr_ready = false;
                    if let Some(helper) = finished
                        && !status.success()
                        && !helper.saw_error.load(Ordering::Relaxed)
                    {
                        let detail = helper.stderr_last.lock().map(|s| s.clone()).unwrap_or_default();
                        self.prewarm_label = if detail.is_empty() {
                            format!("Standby exited ({status})")
                        } else {
                            format!("Standby failed · {detail}")
                        };
                    }
                }
                Err(err) => {
                    self.standby = None;
                    self.standby_sig = None;
                    self.brain_ready = false;
                    self.stt_ready = false;
                    self.ocr_ready = false;
                    self.prewarm_label = format!("Standby monitor error · {err}");
                }
            }
        }
        if let Some(session_done) = self.session.as_mut().map(|h| h.child.try_wait()) {
            match session_done {
                Ok(None) => {}
                Ok(Some(status)) => {
                    let finished = self.session.take();
                    self.ready = false;
                    self.capture = false;
                    self.meter = 0.;
                    self.recording = false;
                    self.stopping = false;
                    self.brain_ready = false;
                    self.stt_ready = false;
                    if let Some(helper) = finished
                        && !status.success()
                        && !helper.saw_error.load(Ordering::Relaxed)
                        && self.error.is_empty()
                    {
                        let detail = helper.stderr_last.lock().map(|s| s.clone()).unwrap_or_default();
                        self.error = if detail.is_empty() {
                            format!("Session exited ({status})")
                        } else {
                            detail
                        };
                        self.status = "Check settings".into();
                    } else {
                        self.status = "Stopped".into();
                    }
                }
                Err(err) => {
                    self.session = None;
                    self.ready = false;
                    self.capture = false;
                    self.meter = 0.;
                    self.recording = false;
                    self.stopping = false;
                    self.brain_ready = false;
                    self.stt_ready = false;
                    if self.error.is_empty() {
                        self.error = format!("Session monitor error · {err}");
                    }
                    self.status = "Check settings".into();
                }
            }
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let active = self.session.is_some();
        let hot_standby = self.standby.is_some() && self.brain_ready;
        let wayland_up = std::env::var_os("WAYLAND_DISPLAY").is_some();

        // Hero Card with subtle top sky-blue accent hairline
        let hero_resp = egui::Frame::new()
            .fill(lunar::color(PANEL))
            .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
            .corner_radius(14)
            .inner_margin(egui::Margin::symmetric(18, 16))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    ui.add(egui::Image::new((self.textures.emblem.id(), Vec2::splat(52.0))));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.horizontal_wrapped(|ui| {
                            let headline = if self.recording {
                                "Recording"
                            } else if self.ready && self.ptt {
                                "Push to talk ready"
                            } else if self.ready {
                                "Listening"
                            } else if active {
                                "Connecting"
                            } else {
                                "Ready to dive"
                            };
                            ui.label(RichText::new(headline).size(21.0).strong().color(lunar::color(TEXT_MAIN)));
                            ui.add_space(6.0);
                            status_pill(ui, "Drive mode", lunar::color(SKY), lunar::color(SKY_TINT));
                            if hot_standby && !active {
                                status_pill(
                                    ui,
                                    if self.stt_ready { "Instant start" } else { "Brain hot" },
                                    lunar::color(OK_MINT),
                                    lunar::color(Color32::from_rgb(18, 42, 38)),
                                );
                            }
                        });
                        let model_line = if self.model.trim().is_empty() {
                            self.provider.clone()
                        } else {
                            format!("{}  ·  {}", self.provider, self.model)
                        };
                        ui.label(RichText::new(model_line).size(13.5).color(lunar::color(MUTED)));
                    });
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Voice stays 100% local on your machine. Screen frames and transcripts go only to your chosen planner.",
                    )
                    .size(12.5)
                    .color(lunar::color(MUTED)),
                );
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if active {
                        let stop_btn = egui::Button::new(
                            RichText::new("Stop session").size(14.0).strong().color(lunar::color(ERR_SOFT)),
                        )
                        .fill(lunar::color(Color32::from_rgb(56, 26, 30)))
                        .stroke(egui::Stroke::new(1.0_f32, lunar::color(Color32::from_rgb(125, 58, 64))))
                        .corner_radius(10.0)
                        .min_size(Vec2::new(136.0, 36.0));
                        if ui.add_enabled(!self.stopping, stop_btn).clicked() {
                            self.control("stop");
                        }
                    } else {
                        let start_btn = primary("Start voice control").min_size(Vec2::new(168.0, 36.0));
                        if ui
                            .add_enabled(self.initialized && self.workers.is_empty(), start_btn)
                            .clicked()
                        {
                            self.launch_voice();
                        }
                    }
                    let ptt_enabled = self.ready && !self.stopping;
                    let ptt_btn = egui::Button::new(
                        RichText::new(if self.recording { "Finish recording" } else { "Push to talk" })
                            .size(13.5)
                            .strong()
                            .color(if self.recording {
                                lunar::color(SKY)
                            } else if ptt_enabled {
                                lunar::color(TEXT_MAIN)
                            } else {
                                lunar::color(MUTED)
                            }),
                    )
                    .fill(if self.recording { lunar::color(SKY_TINT) } else { lunar::color(SUBCARD) })
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if self.recording { lunar::color(SKY) } else { lunar::color(BORDER) },
                    ))
                    .corner_radius(10.0)
                    .min_size(Vec2::new(124.0, 36.0));
                    if ui.add_enabled(ptt_enabled, ptt_btn).clicked() {
                        self.control("ptt");
                    }
                    let diag_busy = self.workers.iter().any(|w| w.source == "diagnostics");
                    if ui
                        .add_enabled(
                            self.initialized && !diag_busy,
                            secondary_btn("Copy Diagnostics").min_size(Vec2::new(124.0, 36.0)),
                        )
                        .clicked()
                    {
                        self.request("diagnostics");
                    }
                    if ui
                        .add(secondary_btn("Setup Wizard").min_size(Vec2::new(118.0, 36.0)))
                        .clicked()
                    {
                        self.open_wizard();
                    }
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(lunar::color(SUBCARD))
                        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(12, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                ui.label(RichText::new("MIC").size(11.0).strong().color(lunar::color(MUTED)));
                                draw_mic_bars(ui, self.meter, self.recording || self.ready);
                            });
                        });
                });
            });
        let hr = hero_resp.response.rect;
        ui.painter().line_segment(
            [
                egui::pos2(hr.left() + 18.0, hr.top() + 1.0),
                egui::pos2(hr.right() - 18.0, hr.top() + 1.0),
            ],
            egui::Stroke::new(2.0_f32, if active { lunar::color(OK_MINT) } else { lunar::color(SKY_SOFT) }),
        );

        ui.add_space(4.0);
        // System Readiness Strip (PipeWire / Parakeet STT / Wayland)
        let mic_name = if self.device.trim().is_empty() {
            if self.pw_ready {
                "PipeWire default"
            } else {
                "Checking audio…"
            }
        } else {
            self.device.as_str()
        };
        let stt_short = match self.stt_engine.as_str() {
            "tinyasr" => "TinyASR",
            "parakeet_v3" => "Parakeet v3",
            "parakeet_v2" => "Parakeet v2",
            "sensevoice" => "SenseVoice",
            "moonshine_v2" => "Moonshine v2",
            "whisper_small_en" => "Whisper",
            "hex_local" => "Hex",
            _ => "Auto STT",
        };
        let (stt_text, stt_col) = if self.live_mode {
            ("Live Stream · API".to_owned(), lunar::color(SKY))
        } else if self.provider == "chatgpt" {
            ("ChatGPT · Turn-based".to_owned(), lunar::color(OK_MINT))
        } else if self.stt_ready || self.ready {
            (format!("{stt_short} · Hot"), lunar::color(OK_MINT))
        } else if self.standby.is_some() {
            (format!("Warming {stt_short}…"), lunar::color(SKY))
        } else {
            ("Loads on start".to_owned(), lunar::color(MUTED))
        };
        let (wl_text, wl_col) = if self.capture {
            ("ScreenCast live", lunar::color(OK_MINT))
        } else if wayland_up {
            ("Wayland ready", lunar::color(SKY_SOFT))
        } else {
            ("No Wayland", lunar::color(MUTED))
        };
        if ui.available_width() >= 560.0 {
            ui.columns(3, |cols| {
                readiness_tile(
                    &mut cols[0],
                    "AUDIO",
                    mic_name,
                    if self.pw_ready { lunar::color(OK_MINT) } else { lunar::color(MUTED) },
                );
                readiness_tile(&mut cols[1], "SPEECH ENGINE", &stt_text, stt_col);
                readiness_tile(&mut cols[2], "DISPLAY", wl_text, wl_col);
            });
        } else {
            readiness_tile(ui, "AUDIO", mic_name, if self.pw_ready { lunar::color(OK_MINT) } else { lunar::color(MUTED) });
            readiness_tile(ui, "SPEECH ENGINE", &stt_text, stt_col);
            readiness_tile(ui, "DISPLAY", wl_text, wl_col);
        }

        ui.add_space(4.0);
        // Active Offline Modules Strip (links straight to Settings)
        let mut jump_to_settings = false;
        egui::Frame::new()
            .fill(lunar::color(SUBCARD))
            .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(12, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    ui.label(RichText::new("MODULES").size(10.0).strong().color(lunar::color(MUTED)));
                    let mods = [
                        ("Denoise", self.mod_denoise),
                        ("Wake", self.mod_wakeword),
                        ("TTS", self.mod_tts),
                        ("OCR", self.mod_ocr),
                        ("Fuzzy", self.mod_fuzzy),
                        ("Math", self.mod_math),
                        ("Units", self.mod_units),
                        ("Timers", self.mod_timers),
                    ];
                    for (name, on) in mods {
                        let chip = egui::Button::new(RichText::new(name).size(11.5).strong().color(if on {
                            lunar::color(TEXT_MAIN)
                        } else {
                            lunar::color(MUTED)
                        }))
                        .fill(if on { lunar::color(Color32::from_rgb(17, 34, 44)) } else { lunar::color(PANEL) })
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            if on { lunar::color(Color32::from_rgb(44, 118, 126)) } else { lunar::color(BORDER) },
                        ))
                        .corner_radius(7.0)
                        .min_size(Vec2::new(0.0, 22.0));
                        if ui.add(chip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            jump_to_settings = true;
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let cfg_link = egui::Button::new(RichText::new("Configure →").size(11.5).color(lunar::color(SKY_SOFT)))
                            .fill(Color32::TRANSPARENT)
                            .stroke(egui::Stroke::NONE);
                        if ui
                            .add(cfg_link)
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            jump_to_settings = true;
                        }
                    });
                });
            });
        if jump_to_settings {
            self.select_tab(Tab::Settings);
        }

        ui.add_space(4.0);
        // Live HEARD / ACTION cards
        let draw_live = |ui: &mut egui::Ui, title: &str, dot: Color32, text: &str, placeholder: &str| {
            egui::Frame::new()
                .fill(lunar::color(PANEL))
                .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                .corner_radius(12)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(66.0);
                    ui.horizontal(|ui| {
                        let (dr, _) = ui.allocate_exact_size(Vec2::splat(7.0), egui::Sense::hover());
                        ui.painter().circle_filled(dr.center(), 3.5, dot);
                        ui.label(RichText::new(title).size(11.0).strong().color(lunar::color(SKY_SOFT)));
                    });
                    ui.add_space(4.0);
                    if text.is_empty() {
                        ui.label(RichText::new(placeholder).size(13.5).color(lunar::color(MUTED)));
                    } else {
                        ui.label(RichText::new(text).size(16.5).strong().color(lunar::color(TEXT_MAIN)));
                    }
                });
        };
        if ui.available_width() >= 560. {
            ui.columns(2, |cols| {
                draw_live(
                    &mut cols[0],
                    "HEARD",
                    lunar::color(SKY),
                    &self.heard,
                    "Speak a command once voice control is live…",
                );
                draw_live(
                    &mut cols[1],
                    "ACTION",
                    lunar::color(OK_MINT),
                    &self.action,
                    "Executed desktop actions appear here in real time.",
                );
            });
        } else {
            draw_live(
                ui,
                "HEARD",
                lunar::color(SKY),
                &self.heard,
                "Speak a command once voice control is live…",
            );
            draw_live(
                ui,
                "ACTION",
                lunar::color(OK_MINT),
                &self.action,
                "Executed desktop actions appear here in real time.",
            );
        }

        ui.add_space(4.0);
        // 4-column Telemetry Row
        let metrics = [
            ("VAD", "Voice gate"),
            ("STT", "Local speech"),
            ("Fast path", "Instant route"),
            ("Planner", "Vision & LLM"),
        ];
        if ui.available_width() < 560. {
            for row in 0..2 {
                ui.columns(2, |cols| {
                    for (c, col) in cols.iter_mut().enumerate() {
                        let i = row * 2 + c;
                        metric_card(col, metrics[i].0, metrics[i].1, &self.timing[i]);
                    }
                });
            }
        } else {
            ui.columns(4, |cols| {
                for (i, col) in cols.iter_mut().enumerate() {
                    metric_card(col, metrics[i].0, metrics[i].1, &self.timing[i]);
                }
            });
        }

        ui.add_space(4.0);
        // Lower Workspace Row: Voice Quick-Start + Live Engine Activity
        let draw_quick_cmds = |ui: &mut egui::Ui| {
            egui::Frame::new()
                .fill(lunar::color(PANEL))
                .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                .corner_radius(12)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(152.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("TRY SAYING").size(11.0).strong().color(lunar::color(SKY_SOFT)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mode = if self.ptt { "Push-to-talk" } else { "Hands-free VAD" };
                            ui.label(RichText::new(mode).size(11.0).color(lunar::color(MUTED)));
                        });
                    });
                    ui.add_space(6.0);
                    let examples = [
                        ("Open Firefox", "Instant app launch"),
                        ("Calculate 15% of 240", "Offline math · ~1 ms"),
                        ("Convert 5 miles to km", "Offline units · ~1 ms"),
                        ("Set a timer for 5 minutes", "Offline timer · 0% CPU"),
                    ];
                    for (cmd, hint) in examples {
                        egui::Frame::new()
                            .fill(lunar::color(SUBCARD))
                            .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(format!("\"{cmd}\"")).size(12.5).strong().color(lunar::color(TEXT_MAIN)));
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(hint).size(11.0).color(lunar::color(MUTED)));
                                    });
                                });
                            });
                        ui.add_space(2.0);
                    }
                });
        };
        let mut clear_logs = false;
        let mut copy_logs = false;
        let draw_activity = |ui: &mut egui::Ui, clear_logs: &mut bool, copy_logs: &mut bool| {
            egui::Frame::new()
                .fill(lunar::color(PANEL))
                .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                .corner_radius(12)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(152.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("ENGINE ACTIVITY").size(11.0).strong().color(lunar::color(SKY_SOFT)));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !self.logs.is_empty() {
                                let clr = egui::Button::new(RichText::new("Clear").size(10.5).color(lunar::color(MUTED)))
                                    .fill(lunar::color(SUBCARD))
                                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                                    .corner_radius(6.0)
                                    .min_size(Vec2::new(0.0, 20.0));
                                if ui.add(clr).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    *clear_logs = true;
                                }
                                let cpy = egui::Button::new(RichText::new("Copy").size(10.5).color(lunar::color(SKY_SOFT)))
                                    .fill(lunar::color(SUBCARD))
                                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                                    .corner_radius(6.0)
                                    .min_size(Vec2::new(0.0, 20.0));
                                if ui.add(cpy).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    *copy_logs = true;
                                }
                            }
                            ui.label(
                                RichText::new(format!("{} lines", self.logs.len()))
                                    .size(11.0)
                                    .color(lunar::color(MUTED)),
                            );
                        });
                    });
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(lunar::color(SUBCARD))
                        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                        .corner_radius(8)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            egui::ScrollArea::vertical()
                                .id_salt("dash_activity_log")
                                .max_height(126.0)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    if self.logs.is_empty() {
                                        ui.monospace(RichText::new(&self.prewarm_label).size(11.5).color(lunar::color(MUTED)));
                                    } else {
                                        for line in &self.logs {
                                            ui.monospace(RichText::new(line).size(11.5).color(lunar::color(MUTED)));
                                        }
                                    }
                                });
                        });
                });
        };
        if ui.available_width() >= 620. {
            ui.columns(2, |cols| {
                draw_quick_cmds(&mut cols[0]);
                draw_activity(&mut cols[1], &mut clear_logs, &mut copy_logs);
            });
        } else {
            draw_quick_cmds(ui);
            draw_activity(ui, &mut clear_logs, &mut copy_logs);
        }
        if copy_logs {
            let joined = self.logs.iter().cloned().collect::<Vec<_>>().join("\n");
            ui.ctx().copy_text(joined);
            self.status = "Copied activity log".into();
        }
        if clear_logs {
            self.logs.clear();
        }
    }

    fn providers(&mut self, ui: &mut egui::Ui) {
        use provider_catalog::{CATALOG, ProviderTier};

        let idle = self.workers.is_empty();
        let meta = provider_catalog::find(&self.provider);
        let local = provider_catalog::is_local_server(&self.provider);
        let custom_url = meta.is_some_and(|p| p.custom_url) || local;
        let can_catalog = meta.is_some_and(|p| p.cloud_catalog) || local;
        let tier = meta.map_or(ProviderTier::Local, |p| p.tier);
        let tier_color = |t: ProviderTier| match t {
            ProviderTier::Free => lunar::color(OK_MINT),
            ProviderTier::SignIn => lunar::color(SKY),
            ProviderTier::Paid => lunar::color(Color32::from_rgb(232, 198, 128)),
            ProviderTier::Local => lunar::color(SKY_SOFT),
        };
        let statuses = self.provider_statuses.clone();
        let status_badge = |id: &str| -> (&'static str, Color32, String) {
            if let Some((state, label)) = statuses.get(id) {
                match state.as_str() {
                    "signed-in" | "key-saved" | "env" => ("●", lunar::color(OK_MINT), label.clone()),
                    "keyless" => ("◐", lunar::color(SKY_SOFT), label.clone()),
                    "not-installed" | "locked" => ("✕", lunar::color(ERR_SOFT), label.clone()),
                    "missing" => ("○", lunar::color(Color32::from_rgb(232, 198, 128)), label.clone()),
                    _ => ("○", lunar::color(MUTED), label.clone()),
                }
            } else {
                ("○", lunar::color(MUTED), "Status not checked".into())
            }
        };

        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "AI PLANNER",
                    "Model & provider",
                    "Browse free APIs, sign-in providers, paid APIs, and local offline servers.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    status_pill(ui, tier.label(), tier_color(tier), lunar::color(SUBCARD));
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let n_free = CATALOG.iter().filter(|p| p.tier == ProviderTier::Free).count();
                let n_signin = CATALOG.iter().filter(|p| p.supports_signin).count();
                let n_paid = CATALOG.iter().filter(|p| p.tier == ProviderTier::Paid).count();
                let n_local = CATALOG.iter().filter(|p| p.tier == ProviderTier::Local).count();
                let filters: &[(Option<ProviderTier>, String)] = &[
                    (None, format!("All ({})", CATALOG.len())),
                    (Some(ProviderTier::Free), format!("Free API ({n_free})")),
                    (Some(ProviderTier::SignIn), format!("Sign-in ({n_signin})")),
                    (Some(ProviderTier::Paid), format!("Paid / Credits ({n_paid})")),
                    (Some(ProviderTier::Local), format!("Local ({n_local})")),
                ];
                for (value, label) in filters {
                    let active = self.provider_filter == *value;
                    let btn = egui::Button::new(
                        RichText::new(label)
                            .size(12.0)
                            .strong()
                            .color(if active { lunar::color(BG_DEEP) } else { lunar::color(TEXT_MAIN) }),
                    )
                    .fill(if active { lunar::color(SKY) } else { lunar::color(SUBCARD) })
                    .stroke(egui::Stroke::new(1.0_f32, if active { lunar::color(SKY) } else { lunar::color(BORDER) }))
                    .corner_radius(7.0);
                    if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.provider_filter = *value;
                    }
                }
                if ui.add_enabled(idle, secondary_btn("Refresh all statuses")).clicked() {
                    self.request("provider_statuses");
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Provider").size(12.0).color(lunar::color(MUTED)));
            let old = self.provider.clone();
            let active_label = meta.map_or(old.as_str(), |p| p.name);
            let shown_tiers: &[ProviderTier] = match self.provider_filter {
                Some(t) => std::slice::from_ref(match t {
                    ProviderTier::Free => &ProviderTier::Free,
                    ProviderTier::SignIn => &ProviderTier::SignIn,
                    ProviderTier::Paid => &ProviderTier::Paid,
                    ProviderTier::Local => &ProviderTier::Local,
                }),
                None => &[
                    ProviderTier::Free,
                    ProviderTier::SignIn,
                    ProviderTier::Paid,
                    ProviderTier::Local,
                ],
            };
            egui::ComboBox::from_id_salt("provider")
                .width(420.)
                .selected_text({
                    let (dot, _, _) = status_badge(&self.provider);
                    format!("{dot} {active_label}")
                })
                .show_ui(ui, |ui| {
                    if self.provider_filter == Some(ProviderTier::SignIn) {
                        ui.label(
                            RichText::new("── SIGN-IN READY (OAuth / Login) ──")
                                .size(11.0)
                                .strong()
                                .color(lunar::color(SKY)),
                        );
                        for p in CATALOG.iter().filter(|p| p.supports_signin) {
                            let (dot, _, _) = status_badge(p.id);
                            let text = format!("{dot} [{}] {}", p.tier.short(), p.name);
                            if ui.selectable_value(&mut self.provider, p.id.into(), text).changed() {
                                self.model = p.default_model.into();
                            }
                        }
                    } else {
                        for &group in shown_tiers {
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(format!("── {} ──", group.label()))
                                    .size(11.0)
                                    .strong()
                                    .color(tier_color(group)),
                            );
                            for p in CATALOG.iter().filter(|p| p.tier == group) {
                                let (dot, _, _) = status_badge(p.id);
                                let tag = if p.vision_ready {
                                    p.tier.short()
                                } else {
                                    "TEXT"
                                };
                                let text = format!("{dot} [{tag}] {}", p.name);
                                if ui.selectable_value(&mut self.provider, p.id.into(), text).changed() {
                                    self.model = p.default_model.into();
                                }
                            }
                        }
                    }
                });
            if self.provider != old {
                self.url = endpoint(&self.provider).into();
                self.load_provider();
                if self.auto_open_signup
                    && let Some(p) = provider_catalog::find(&self.provider)
                    && !p.signup_url.is_empty()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(p.signup_url));
                }
            }
            if let Some(p) = provider_catalog::find(&self.provider) {
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(11, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            status_pill(ui, p.tier.label(), tier_color(p.tier), lunar::color(PANEL));
                            let (dot, dot_col, status_lbl) = status_badge(p.id);
                            status_pill(ui, &format!("{dot} {status_lbl}"), dot_col, lunar::color(PANEL));
                            if let Some((ok, note)) = self.provider_verified.get(p.id) {
                                status_pill(
                                    ui,
                                    if *ok { "● Verified" } else { "✕ Test failed" },
                                    if *ok { lunar::color(OK_MINT) } else { lunar::color(ERR_SOFT) },
                                    lunar::color(PANEL),
                                );
                                let _ = note;
                            }
                            if p.supports_signin {
                                status_pill(ui, "SIGN-IN READY", lunar::color(SKY), lunar::color(PANEL));
                            }
                            if !p.vision_ready {
                                status_pill(ui, "TEXT ONLY", lunar::color(Color32::from_rgb(232, 198, 128)), lunar::color(PANEL));
                            }
                            if p.supports_keyless {
                                status_pill(ui, "KEY OPTIONAL", lunar::color(OK_MINT), lunar::color(PANEL));
                            }
                        });
                        ui.add_space(3.0);
                        ui.label(RichText::new(p.note).size(12.0).color(lunar::color(MUTED)));
                        if !p.signup_url.is_empty() {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.add(secondary_btn(&format!("{} ↗", p.auth_label))).clicked() {
                                    ui.ctx().open_url(egui::OpenUrl::new_tab(p.signup_url));
                                }
                                ui.checkbox(
                                    &mut self.auto_open_signup,
                                    RichText::new("Auto-open page when switching provider")
                                        .size(11.5)
                                        .color(lunar::color(MUTED)),
                                );
                            });
                        }
                    });
            }
            if custom_url {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(if self.provider == "cloudflare" {
                        "Cloudflare base URL (replace ACCOUNT_ID)"
                    } else {
                        "Server base URL"
                    })
                    .size(12.0)
                    .color(lunar::color(MUTED)),
                );
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.url)
                        .desired_width(420.)
                        .hint_text("OpenAI-compatible endpoint URL"),
                );
                if edit.changed() && local {
                    self.key.clear();
                    self.key_dirty = false;
                    self.models.clear();
                    self.reveal = false;
                }
                if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !self.key_dirty {
                    self.load_provider();
                }
            }
            ui.add_space(2.0);
            ui.label(RichText::new("Model ID").size(12.0).color(lunar::color(MUTED)));
            if meta.is_some_and(|p| !p.vision_ready) {
                ui.label(
                    RichText::new("Screen tasks require a model that accepts images.")
                        .size(12.0)
                        .color(lunar::color(Color32::from_rgb(232, 198, 128))),
                );
            }
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.model)
                        .desired_width(360.)
                        .hint_text("Custom model ID"),
                );
                if can_catalog && ui.add_enabled(idle, secondary_btn("Refresh models")).clicked() {
                    self.request("catalog");
                }
            });
            if !self.models.is_empty() {
                egui::ComboBox::from_id_salt("catalog")
                    .width(420.)
                    .selected_text(if self.provider == "openrouter" {
                        "Free vision models"
                    } else {
                        "Installed / available models"
                    })
                    .show_ui(ui, |ui| {
                        for id in &self.models {
                            ui.selectable_value(&mut self.model, id.clone(), id);
                        }
                    });
            }
            if self.provider == "ollama" {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Ollama Model Library (categorized & matched to your PC)")
                        .size(12.0)
                        .strong()
                        .color(lunar::color(SKY_SOFT)),
                );
                self.render_ollama_catalog(ui);
            }
        });
        card(ui, |ui| {
            if self.provider == "chatgpt" {
                let (badge, badge_col, detail, btn_label) = match self.codex_status.as_str() {
                    "chatgpt" => (
                        "● Signed in · ChatGPT",
                        lunar::color(OK_MINT),
                        "Codex CLI is authenticated and ready to use (turn-based screenshots).",
                        "Re-sign in with Codex",
                    ),
                    "api-key" => (
                        "● Signed in · API key",
                        lunar::color(OK_MINT),
                        "Codex CLI is authenticated using an API key.",
                        "Re-sign in with Codex",
                    ),
                    "not-installed" => (
                        "Codex CLI not found",
                        lunar::color(ERR_SOFT),
                        "Install Codex CLI (`codex login`) to use ChatGPT sign-in mode.",
                        "Sign in with Codex",
                    ),
                    "signed-out" => (
                        "○ Not signed in",
                        lunar::color(Color32::from_rgb(232, 198, 128)),
                        "Click below to sign in with your ChatGPT account in the browser.",
                        "Sign in with Codex",
                    ),
                    _ => (
                        "Checking status…",
                        lunar::color(MUTED),
                        "Uses your existing Codex CLI login. Leave the model blank for the CLI default.",
                        "Sign in with Codex",
                    ),
                };
                ui.horizontal_wrapped(|ui| {
                    section_header(ui, "AUTHENTICATION", "Codex CLI session", detail);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        status_pill(ui, badge, badge_col, lunar::color(SUBCARD));
                    });
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if self.codex_status == "chatgpt" || self.codex_status == "api-key" {
                        if ui.add_enabled(idle, secondary_btn(btn_label)).clicked() {
                            self.request("login");
                        }
                    } else if ui.add_enabled(idle, primary(btn_label)).clicked() {
                        self.request("login");
                    }
                    if ui.add_enabled(idle, secondary_btn("Refresh status")).clicked() {
                        self.request("codex_status");
                    }
                });
            } else {
                let (dot, dot_col, auth_lbl) = status_badge(&self.provider);
                ui.horizontal_wrapped(|ui| {
                    section_header(
                        ui,
                        "CREDENTIALS",
                        if self.provider == "openrouter" {
                            "Sign in or API key"
                        } else {
                            "API key & status"
                        },
                        "Stored in your desktop keyring, or a private 0600 local file if unavailable.",
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        status_pill(ui, &format!("{dot} {auth_lbl}"), dot_col, lunar::color(SUBCARD));
                    });
                });
                if self.provider == "openrouter" {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(idle, primary("Sign in with OpenRouter (OAuth) ↗"))
                            .clicked()
                        {
                            self.request("openrouter_login");
                        }
                        if ui.add_enabled(idle, secondary_btn("Refresh status")).clicked() {
                            self.request("provider_status");
                        }
                    });
                    ui.add_space(2.0);
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.key)
                                .password(!self.reveal)
                                .desired_width(360.)
                                .hint_text(if meta.is_some_and(|p| p.supports_keyless) {
                                    "Optional API key"
                                } else {
                                    "Saved key or environment default"
                                }),
                        )
                        .changed()
                    {
                        self.key_dirty = true;
                    }
                    if ui
                        .add(secondary_btn(if self.reveal { "Hide" } else { "View" }))
                        .clicked()
                    {
                        self.reveal = !self.reveal;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(idle, secondary_btn("Save key")).clicked() {
                        self.request("save");
                        self.reveal = false;
                    }
                    if ui.add_enabled(idle, secondary_btn("Remove")).clicked() {
                        self.request("remove");
                    }
                    if self.provider != "openrouter"
                        && ui.add_enabled(idle, secondary_btn("Refresh status")).clicked()
                    {
                        self.request("provider_status");
                    }
                    if let Some(p) = meta
                        && !p.signup_url.is_empty()
                    {
                        ui.hyperlink_to(p.auth_label, p.signup_url);
                    }
                });
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(idle, primary("Save settings")).clicked() {
                    self.request("settings");
                }
                if ui.add_enabled(idle, secondary_btn("Run Setup Wizard")).clicked() {
                    self.open_wizard();
                }
                if ui.add_enabled(idle, secondary_btn("Test connection")).clicked() {
                    self.request("test");
                }
                if !self.error.is_empty() {
                    ui.label(RichText::new(&self.error).size(12.0).color(lunar::color(ERR_SOFT)));
                } else if !self.status.is_empty() {
                    ui.label(RichText::new(&self.status).size(12.0).color(lunar::color(OK_MINT)));
                }
            });
        });
        self.local_models_card(ui);
    }

    fn local_models_card(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "LOCAL AI MODELS (LLAMA-SERVER)",
                    "Built-in Local Engine",
                    "Optional offline GGUF + mmproj vision models in ~/.cache/freedive/llm/. Zero CPU/RAM cost until started.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if self.local_server_running {
                        status_pill(
                            ui,
                            &format!("● Running · {}", self.local_server_model),
                            lunar::color(OK_MINT),
                            lunar::color(SUBCARD),
                        );
                    } else {
                        status_pill(ui, "○ Stopped · 0% idle CPU", lunar::color(MUTED), lunar::color(SUBCARD));
                    }
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(idle, secondary_btn("Scan PC & models")).clicked() {
                    self.local_request("local_hardware_info", json!({}));
                }
                if self.local_server_running && ui.add(secondary_btn("Stop local server")).clicked() {
                    self.stop_local_server();
                    self.status = "Local server stopped".into();
                }
            });
            if self.local_hw.loaded {
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let avx = if self.local_hw.avx2 { "AVX2" } else { "no AVX2" };
                        let gpu = if self.local_hw.vram_gb > 0.0 {
                            format!("{} ({:.1} GB VRAM)", self.local_hw.gpu_name, self.local_hw.vram_gb)
                        } else {
                            self.local_hw.gpu_name.clone()
                        };
                        ui.label(
                            RichText::new(format!(
                                "CPU: {} ({avx}) · RAM: {:.1}/{:.1} GiB free · GPU: {gpu} · Disk: {:.1} GiB free",
                                self.local_hw.cpu_model,
                                self.local_hw.ram_available_gb,
                                self.local_hw.ram_total_gb,
                                self.local_hw.disk_free_gb,
                            ))
                            .size(11.5)
                            .color(lunar::color(MUTED)),
                        );
                        if self.local_hw.llama_server_bin.is_empty() {
                            ui.add_space(3.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("llama-server auto-installs (~25 MB) on first Start, or install now:")
                                        .size(11.0)
                                        .color(lunar::color(SKY_SOFT)),
                                );
                                if ui
                                    .add_enabled(!self.local_download.active, secondary_btn("Install llama-server"))
                                    .clicked()
                                {
                                    self.local_request("local_engine_install", json!({}));
                                }
                            });
                        } else {
                            ui.label(
                                RichText::new(format!("Engine ready: {}", self.local_hw.llama_server_bin))
                                    .size(11.0)
                                    .color(lunar::color(OK_MINT)),
                            );
                        }
                    });
            }
            if self.local_download.active {
                ui.add_space(4.0);
                egui::Frame::new()
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(SKY_SOFT)))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Downloading {} ({}) — {:.0}% ({:.1}/{:.1} MB · {:.1} MB/s)",
                                    self.local_download.model_id,
                                    self.local_download.file,
                                    self.local_download.pct,
                                    self.local_download.downloaded_mb,
                                    self.local_download.total_mb,
                                    self.local_download.speed_mbps,
                                ))
                                .size(12.0)
                                .color(lunar::color(TEXT_MAIN)),
                            );
                            if ui.add(secondary_btn("Cancel")).clicked() {
                                self.cancel_local_download();
                            }
                        });
                        ui.add(
                            egui::ProgressBar::new((self.local_download.pct / 100.0).clamp(0.0, 1.0))
                                .desired_height(6.0),
                        );
                    });
            }
            if self.local_models.is_empty() {
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Click \"Scan PC & models\" to detect hardware and see recommended vision models.")
                        .size(12.0)
                        .color(lunar::color(MUTED)),
                );
            } else {
                ui.add_space(4.0);
                if lunar::active() {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.lunar.model_search).hint_text("Find a local model...").desired_width(190.0));
                        for (id, label) in ["All models", "Installed", "Recommended"].iter().enumerate() {
                            ui.selectable_value(&mut self.lunar.model_filter, id, *label);
                        }
                    });
                }
                let models_snapshot: Vec<_> = self.local_models.iter().filter(|m| !lunar::active() ||
                    ((self.lunar.model_filter == 0 || (self.lunar.model_filter == 1 && m.installed)
                        || (self.lunar.model_filter == 2 && m.badge == "Recommended for this PC"))
                     && format!("{} {}", m.name, m.description).to_lowercase().contains(&self.lunar.model_search.to_lowercase())))
                    .cloned().collect();
                if models_snapshot.is_empty() {
                    ui.label("No models match these filters.");
                    if ui.button("Clear model filters").clicked() { self.lunar.model_search.clear(); self.lunar.model_filter = 0; }
                }
                let mut dl_id: Option<String> = None;
                let mut del_id: Option<String> = None;
                let mut start_id: Option<String> = None;
                let mut use_id: Option<String> = None;
                let mut stop_srv = false;
                let mut draw_model = |ui: &mut egui::Ui, m: &LocalModelEntry| {
                    let badge_col = match m.badge.as_str() {
                        "Recommended for this PC" => lunar::color(OK_MINT),
                        "Fits GPU" => lunar::color(SKY),
                        "CPU Slow" => lunar::color(Color32::from_rgb(232, 198, 128)),
                        _ => lunar::color(ERR_SOFT),
                    };
                    let running_this = self.local_server_running && self.local_server_model == m.id;
                    egui::Frame::new()
                        .fill(lunar::color(SUBCARD))
                        .stroke(egui::Stroke::new(
                            1.0_f32,
                            if running_this { lunar::color(OK_MINT) } else { lunar::color(BORDER) },
                        ))
                        .corner_radius(9)
                        .inner_margin(egui::Margin::symmetric(11, 8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            if lunar::active() {
                                ui.set_min_height(238.0);
                                lunar::tile_heading(ui, 11, &m.name, &m.description, m.installed, false);
                            }
                            ui.horizontal_wrapped(|ui| {
                                if !lunar::active() { ui.label(RichText::new(&m.name).size(13.5).strong().color(lunar::color(TEXT_MAIN))); }
                                status_pill(ui, &m.badge, badge_col, lunar::color(PANEL));
                                status_pill(
                                    ui,
                                    &format!("{:.1} GB", m.size_gb),
                                    lunar::color(MUTED),
                                    lunar::color(PANEL),
                                );
                                if m.installed {
                                    status_pill(ui, "Installed", lunar::color(OK_MINT), lunar::color(PANEL));
                                }
                            });
                            if !lunar::active() { ui.label(RichText::new(&m.description).size(11.5).color(lunar::color(MUTED))); }
                            ui.add_space(3.0);
                            ui.horizontal_wrapped(|ui| {
                                if !m.installed {
                                    if ui
                                        .add_enabled(!self.local_download.active, secondary_btn("Download"))
                                        .clicked()
                                    {
                                        dl_id = Some(m.id.clone());
                                    }
                                } else {
                                    if running_this {
                                        if ui.add(secondary_btn("Stop")).clicked() {
                                            stop_srv = true;
                                        }
                                        if ui.add_enabled(idle, primary("Use in FreeDive")).clicked() {
                                            use_id = Some(m.id.clone());
                                        }
                                    } else if self.local_server_starting.as_deref() == Some(m.id.as_str()) {
                                        ui.add_enabled(false, primary("Starting…"));
                                    } else if ui
                                        .add_enabled(self.local_server_starting.is_none(), primary("Start"))
                                        .clicked()
                                    {
                                        start_id = Some(m.id.clone());
                                    }
                                    if ui
                                        .add_enabled(idle && !running_this, secondary_btn("Delete"))
                                        .clicked()
                                    {
                                        del_id = Some(m.id.clone());
                                    }
                                }
                            });
                        });
                };
                let columns = if lunar::active() { (ui.available_width() / 310.0).floor().clamp(1.0, 3.0) as usize } else { 1 };
                for row in models_snapshot.chunks(columns) {
                    ui.columns(columns, |cols| {
                        for (col, m) in cols.iter_mut().zip(row) {
                            col.push_id(("local-model", &m.id), |ui| draw_model(ui, m));
                        }
                    });
                }
                if let Some(id) = dl_id {
                    self.local_request("local_model_download", json!({"model_id": id}));
                }
                if let Some(id) = del_id {
                    self.local_request("local_model_delete", json!({"model_id": id}));
                }
                if let Some(id) = start_id {
                    self.mod_local_llm = true;
                    self.local_request("local_server_start", json!({"model_id": id, "port": 8088}));
                }
                if stop_srv {
                    self.stop_local_server();
                    self.status = "Local server stopped".into();
                }
                if let Some(id) = use_id {
                    self.provider = "embedded_local".into();
                    self.model = id;
                    self.url = self.local_server_url.clone();
                    self.mod_local_llm = true;
                    self.request("settings");
                }
            }
        });
    }

    fn audio(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        card(ui, |ui| {
            section_header(
                ui,
                "AUDIO CAPTURE",
                "Microphone & voice gate",
                "Local PipeWire input routed through Silero VAD and your chosen offline speech engine.",
            );
            ui.add_space(4.0);
            ui.label(RichText::new("Input source").size(12.0).color(lunar::color(MUTED)));
            egui::ComboBox::from_id_salt("source")
                .width(340.)
                .selected_text(if self.device.is_empty() {
                    "PipeWire default"
                } else {
                    &self.device
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.device, String::new(), "PipeWire default");
                    for name in &self.devices {
                        ui.selectable_value(&mut self.device, name.clone(), name);
                    }
                });
            ui.add_space(4.0);
            ui.label(RichText::new("Speech recognition engine").size(12.0).color(lunar::color(MUTED)));
            let active_stt = STT_ENGINES
                .iter()
                .find(|s| s.0 == self.stt_engine)
                .copied()
                .unwrap_or(STT_ENGINES[0]);
            egui::ComboBox::from_id_salt("stt_engine_select")
                .width(340.)
                .selected_text(active_stt.1)
                .show_ui(ui, |ui| {
                    for &(id, label, _) in STT_ENGINES {
                        ui.selectable_value(&mut self.stt_engine, id.into(), label);
                    }
                });
            ui.label(RichText::new(active_stt.2).size(11.5).color(lunar::color(MUTED)));
            ui.horizontal_wrapped(|ui| {
                let (hex_label, hex_fg) = if self.hex_running {
                    ("Hex sidecar: Running", lunar::color(OK_MINT))
                } else if self.hex_installed {
                    ("Hex sidecar: Installed (stopped)", lunar::color(SKY))
                } else {
                    ("Hex sidecar: Not installed", lunar::color(MUTED))
                };
                status_pill(ui, hex_label, hex_fg, lunar::color(SUBCARD));
                if !self.hex_installed {
                    ui.label(
                        RichText::new(format!("Install: {}", self.hex_install_hint))
                            .size(11.0)
                            .monospace()
                            .color(lunar::color(MUTED)),
                    );
                }
                if ui.add_enabled(idle, secondary_btn("Check Hex")).clicked() {
                    self.request("hex_status");
                }
            });
            setting_toggle_row(
                ui,
                "Clean filler words & stutters",
                "Strips um/uh/er fillers and accidental repeated words post-transcription.",
                &mut self.stt_cleanup,
            );
            ui.add_space(2.0);
            ui.label(RichText::new("Custom vocabulary").size(12.0).color(lunar::color(MUTED)));
            ui.add(
                egui::TextEdit::singleline(&mut self.stt_vocab)
                    .desired_width(360.0)
                    .hint_text("e.g. Niri, FreeDive, sky dive=SkyDev"),
            );
            setting_toggle_row(
                ui,
                "Push to talk only",
                "Only transcribe while holding or toggling Push-to-Talk (double-tap locks hands-free).",
                &mut self.ptt,
            );
            setting_toggle_row(
                ui,
                "Boost quiet speech automatically",
                "Normalizes soft microphone input before Silero VAD and STT.",
                &mut self.normalize,
            );
            ui.add(
                egui::Slider::new(&mut self.threshold, 0.1..=0.95)
                    .step_by(0.01)
                    .text("Speech threshold"),
            );
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(idle, secondary_btn("Test mic & STT")).clicked() {
                    self.request("mic");
                }
                egui::Frame::new()
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("LEVEL").size(10.5).strong().color(lunar::color(MUTED)));
                            draw_mic_bars(ui, self.meter, self.meter > 0.01 || !idle);
                            ui.label(
                                RichText::new(format!("{:.0}%", (self.meter * 100.0).clamp(0.0, 100.0)))
                                    .size(11.5)
                                    .monospace()
                                    .color(if self.meter > 0.05 { lunar::color(SKY) } else { lunar::color(MUTED) }),
                            );
                        });
                    });
            });
            if !self.heard.is_empty() {
                egui::Frame::new()
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("HEARD").size(10.5).strong().color(lunar::color(OK_MINT)));
                            ui.label(RichText::new(&self.heard).size(13.5).strong().color(lunar::color(TEXT_MAIN)));
                        });
                    });
            }
        });
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "WAYLAND OVERLAY",
                    "HUD & virtual cursor",
                    "Choose where the floating voice HUD bar anchors on your screen.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    let test_btn = egui::Button::new(
                        RichText::new(if self.overlay_testing {
                            "Testing…"
                        } else {
                            "Test overlay"
                        })
                        .size(13.0)
                        .strong()
                        .color(if self.overlay_testing { lunar::color(MUTED) } else { lunar::color(SKY) }),
                    )
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if self.overlay_testing { lunar::color(BORDER) } else { lunar::color(SKY_SOFT) },
                    ))
                    .corner_radius(9.0);
                    if ui
                        .add_enabled(idle && !self.overlay_testing, test_btn)
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.test_overlay();
                    }
                });
            });
            ui.add_space(4.0);
            // Tactile 2x3 mini-screen HUD anchor selector
            egui::Frame::new()
                .fill(lunar::color(BG_DEEP))
                .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                .corner_radius(10)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width().min(440.0));
                    for row in 0..2 {
                        ui.columns(3, |cols| {
                            for col in 0..3 {
                                let (id, label) = HUD_POSITIONS[row * 3 + col];
                                let selected = self.hud_position == id;
                                let btn =
                                    egui::Button::new(RichText::new(label).size(12.0).strong().color(if selected {
                                        lunar::color(SKY)
                                    } else {
                                        lunar::color(MUTED)
                                    }))
                                    .fill(if selected { lunar::color(SKY_TINT) } else { lunar::color(SUBCARD) })
                                    .stroke(egui::Stroke::new(1.0_f32, if selected { lunar::color(SKY) } else { lunar::color(BORDER) }))
                                    .corner_radius(7.0)
                                    .min_size(Vec2::new(cols[col].available_width(), 28.0));
                                if cols[col]
                                    .add(btn)
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    self.hud_position = id.into();
                                }
                            }
                        });
                        if row == 0 {
                            ui.add_space(6.0);
                        }
                    }
                });
            setting_toggle_row(
                ui,
                "FreeDive Virtual Cursor",
                "Show a cyan target, yield to local input, and restore the pointer cleanly.",
                &mut self.cursor,
            );
            setting_toggle_row(
                ui,
                "Include live overlay in screenshots",
                "Alpha-composites active boxes, circles, arrows, and labels directly into captured screenshots.",
                &mut self.include_overlay_in_screenshots,
            );
            if ui.add_enabled(idle, primary("Save settings")).clicked() {
                self.request("settings");
            }
        });
        self.tts_settings_card(ui);
    }

    fn tts_request(&mut self, action: &str) {
        let req = json!({
            "action": action,
            "tts_voice": self.tts_voice,
            "tts_speed": self.tts_speed,
        });
        self.error.clear();
        if action == "tts_install" {
            self.tts_downloading = true;
            self.tts_download_pct = 0.0;
            self.tts_download_label = "Starting Kokoro-82M download…".into();
        }
        match helper(&req, self.tx.clone(), self.ctx.clone()) {
            Ok(child) => {
                self.workers.push(child);
                self.status = if action == "tts_install" {
                    "Downloading Kokoro-82M voice…".into()
                } else {
                    "Testing Kokoro voice…".into()
                };
            }
            Err(err) => {
                self.tts_downloading = false;
                self.error = err.to_string();
            }
        }
    }

    fn tts_settings_controls(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty() && !self.tts_downloading;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Voice").size(12.5).strong().color(lunar::color(TEXT_MAIN)));
            let current_label = KOKORO_VOICES
                .iter()
                .find(|&&(id, _)| id == self.tts_voice)
                .map_or("Heart · Warm US Female", |&(_, lbl)| lbl);
            egui::ComboBox::from_id_salt("kokoro_voice_select")
                .selected_text(current_label)
                .width(230.0)
                .show_ui(ui, |ui| {
                    for &(id, lbl) in KOKORO_VOICES {
                        ui.selectable_value(&mut self.tts_voice, id.to_string(), lbl);
                    }
                });
            ui.add_space(8.0);
            ui.label(RichText::new("Speed").size(12.5).strong().color(lunar::color(TEXT_MAIN)));
            ui.add(
                egui::Slider::new(&mut self.tts_speed, 0.70..=1.50)
                    .step_by(0.05)
                    .suffix("×"),
            );
        });
        if self.tts_downloading {
            ui.add_space(4.0);
            ui.add(
                egui::ProgressBar::new((self.tts_download_pct / 100.0).clamp(0.0, 1.0))
                    .text(self.tts_download_label.clone())
                    .desired_width(ui.available_width().min(380.0)),
            );
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if !self.tts_installed {
                if ui
                    .add_enabled(idle, primary("Download Kokoro Voice (~337 MB)"))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.tts_request("tts_install");
                }
            } else if ui
                .add_enabled(idle, egui::Button::new("Test voice"))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.tts_request("tts_test");
            }
            if ui
                .add_enabled(idle, primary("Save voice settings"))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.request("settings");
            }
        });
    }

    fn tts_settings_card(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "NEURAL SPEECH · KOKORO-82M",
                    "Human Voice Replies (Offline TTS)",
                    "Speaks AI replies with natural punctuation, pauses, and prosody on CPU. Stops immediately when you talk.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    let (lbl, col) = if self.tts_downloading {
                        ("Downloading…", lunar::color(SKY))
                    } else if self.tts_installed && self.mod_tts {
                        ("Installed · Ready", lunar::color(OK_MINT))
                    } else if self.tts_installed {
                        ("Installed · Muted", lunar::color(MUTED))
                    } else {
                        ("Not downloaded", lunar::color(MUTED))
                    };
                    status_pill(ui, lbl, col, lunar::color(SUBCARD));
                });
            });
            module_toggle_row(
                ui,
                "Speak AI replies aloud",
                "kokoro-onnx · Apache-2.0 · FREEDIVE_TTS",
                "Reads assistant answers and local replies using Kokoro-82M (~337 MB offline ONNX).",
                &mut self.mod_tts,
            );
            ui.add_space(2.0);
            self.tts_settings_controls(ui);
        });
    }

    fn resource_packs_classic(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (idx, label) in [(0usize, "Icon Packs"), (1usize, "Cursors"), (2usize, "Colour & theme")] {
                let active = self.packs_subtab == idx;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(12.5)
                        .strong()
                        .color(if active { lunar::color(SKY) } else { lunar::color(MUTED) }),
                )
                .fill(if active { lunar::color(SKY_TINT) } else { lunar::color(SUBCARD) })
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    if active { lunar::color(SKY_SOFT) } else { lunar::color(BORDER) },
                ))
                .corner_radius(8.0);
                if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.packs_subtab = idx;
                }
            }
        });
        ui.add_space(6.0);
        if self.packs_subtab == 2 {
            self.lunar_colour_themes(ui);
            return;
        }
        if self.packs_subtab == 1 {
            self.cursor_packs_classic(ui);
            return;
        }
        let importing = self.workers.iter().any(|w| w.source == "import_icon_pack");
        let packs = self.textures.icons.entries();
        let mut chosen: Option<String> = None;
        let mut to_delete: Option<String> = None;
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "ICON PACKS",
                    "Icon themes",
                    "Switch FreeDive's icon theme instantly across both Classic and Lunar interfaces.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let toggle_lbl = if self.pack_import_open {
                        "Hide import"
                    } else {
                        "+ Import custom pack"
                    };
                    if ui
                        .add(egui::Button::new(toggle_lbl))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.pack_import_open = !self.pack_import_open;
                    }
                });
            });
            if self.pack_import_open {
                ui.add_space(6.0);
                egui::Frame::new()
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                    .corner_radius(10)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new("Supports 7×2, 4×4, or 5×4 sprite sheets (PNG/JPG/WebP), a .zip archive, or a folder of icons.")
                                .size(11.5)
                                .color(lunar::color(MUTED)),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Name").size(12.0).color(lunar::color(MUTED)));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.pack_import_name)
                                    .hint_text("Optional")
                                    .desired_width(150.0),
                            );
                            ui.checkbox(&mut self.pack_import_nearest, "Crisp pixel scaling");
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .add_enabled(!importing, primary(if importing { "Importing…" } else { "Upload Image / ZIP" }))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.saved_request(
                                    "import_icon_pack",
                                    json!({
                                        "path": "",
                                        "folder": false,
                                        "name": self.pack_import_name.trim(),
                                        "nearest": self.pack_import_nearest,
                                    }),
                                );
                            }
                            if ui
                                .add_enabled(!importing, egui::Button::new("Import Folder"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.saved_request(
                                    "import_icon_pack",
                                    json!({
                                        "path": "",
                                        "folder": true,
                                        "name": self.pack_import_name.trim(),
                                        "nearest": self.pack_import_nearest,
                                    }),
                                );
                            }
                            ui.add(
                                egui::TextEdit::singleline(&mut self.pack_import_path)
                                    .hint_text("Or paste file / folder path…")
                                    .desired_width(210.0),
                            );
                            if ui
                                .add_enabled(!importing && !self.pack_import_path.trim().is_empty(), egui::Button::new("Import path"))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.saved_request(
                                    "import_icon_pack",
                                    json!({
                                        "path": self.pack_import_path.trim(),
                                        "folder": false,
                                        "name": self.pack_import_name.trim(),
                                        "nearest": self.pack_import_nearest,
                                    }),
                                );
                            }
                        });
                    });
            }
            ui.add_space(6.0);
            for pack in &packs {
                let is_active = self.lunar.icon_pack == pack.id;
                egui::Frame::new()
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if is_active { lunar::color(SKY_SOFT) } else { lunar::color(BORDER) },
                    ))
                    .corner_radius(10)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(&pack.name)
                                    .size(14.5)
                                    .strong()
                                    .color(lunar::color(TEXT_MAIN)),
                            );
                            if pack.is_default {
                                status_pill(ui, "Default", lunar::color(SKY), lunar::color(SKY_TINT));
                            } else if pack.is_custom {
                                status_pill(ui, "Custom", lunar::color(OK_MINT), lunar::color(PANEL));
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if pack.is_custom
                                    && ui
                                        .add(egui::Button::new("Delete"))
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                {
                                    to_delete = Some(pack.id.clone());
                                }
                                if is_active {
                                    status_pill(ui, "Active", lunar::color(OK_MINT), lunar::color(PANEL));
                                } else if ui
                                    .add(primary("Apply pack"))
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .clicked()
                                {
                                    chosen = Some(pack.id.clone());
                                }
                            });
                        });
                        ui.label(RichText::new(&pack.subtitle).size(12.0).color(lunar::color(MUTED)));
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for kind in icons::IconKind::ALL {
                                let tex = self.textures.icons.id(&pack.id, kind);
                                ui.add(egui::Image::new((tex, Vec2::splat(28.0))));
                            }
                        });
                    });
                ui.add_space(6.0);
            }
        });
        if let Some(id) = chosen {
            self.lunar.icon_pack = id;
            self.save_appearance();
        }
        if let Some(id) = to_delete {
            self.saved_request("delete_icon_pack", json!({ "pack_id": id }));
        }
    }

    fn cursor_packs_classic(&mut self, ui: &mut egui::Ui) {
        let mut chosen: Option<String> = None;
        let active_idx = cursors::index_for_id(&self.lunar.cursor_pack);
        let active_tex = self.textures.cursors.id(&self.ctx, active_idx);
        let active_label = cursors::cursor_display_name(&self.lunar.cursor_pack);
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "CURSORS",
                    "FreeDive virtual cursor",
                    "Pick the pointer shown while FreeDive drives your desktop. Applied on next session start.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    status_pill(ui, &active_label, lunar::color(OK_MINT), lunar::color(PANEL));
                    ui.add(egui::Image::new((active_tex, Vec2::splat(28.0))));
                });
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for (idx, label) in [(0usize, "Dark Lunar (58)"), (1usize, "Vibrant (58)")] {
                    let active = self.cursor_style_tab == idx;
                    let btn = egui::Button::new(
                        RichText::new(label)
                            .size(12.0)
                            .strong()
                            .color(if active { lunar::color(SKY) } else { lunar::color(MUTED) }),
                    )
                    .fill(if active { lunar::color(SKY_TINT) } else { lunar::color(SUBCARD) })
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        if active { lunar::color(SKY_SOFT) } else { lunar::color(BORDER) },
                    ))
                    .corner_radius(8.0);
                    if ui.add(btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.cursor_style_tab = idx;
                    }
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.cursor_search)
                        .hint_text("Search cursors (moon, cat, dragon…)")
                        .desired_width(210.0),
                );
            });
            ui.add_space(8.0);
            let want_style = if self.cursor_style_tab == 0 {
                cursors::CursorStyle::DarkLunar
            } else {
                cursors::CursorStyle::Vibrant
            };
            let q = self.cursor_search.trim().to_ascii_lowercase();
            let filtered: Vec<_> = cursors::all_cursors()
                .into_iter()
                .filter(|c| c.style == want_style && (q.is_empty() || c.name.to_ascii_lowercase().contains(&q)))
                .collect();
            let cols = ((ui.available_width() / 118.0).floor() as usize).clamp(2, 6);
            for row in filtered.chunks(cols) {
                ui.columns(cols, |columns| {
                    for (col, item) in columns.iter_mut().zip(row) {
                        let is_active = self.lunar.cursor_pack == item.id;
                        let tex = self.textures.cursors.id(&self.ctx, item.index);
                        col.push_id(("classic-cursor", item.index), |ui| {
                            let resp = egui::Frame::new()
                                .fill(if is_active { lunar::color(SKY_TINT) } else { lunar::color(SUBCARD) })
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    if is_active { lunar::color(SKY_SOFT) } else { lunar::color(BORDER) },
                                ))
                                .corner_radius(10)
                                .inner_margin(8)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.vertical_centered(|ui| {
                                        ui.add(egui::Image::new((tex, Vec2::splat(44.0))));
                                        ui.add_space(2.0);
                                        ui.label(
                                            RichText::new(item.name)
                                                .size(11.5)
                                                .color(if is_active { lunar::color(SKY) } else { lunar::color(TEXT_MAIN) }),
                                        );
                                    });
                                })
                                .response
                                .interact(egui::Sense::click())
                                .on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.clicked() {
                                chosen = Some(item.id.clone());
                            }
                        });
                    }
                });
                ui.add_space(6.0);
            }
        });
        if let Some(id) = chosen {
            self.select_cursor_pack(&id);
        }
    }

    fn live_settings(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "REALTIME & CHATGPT",
                    "Live Stream Mode (Skydive-style)",
                    "Off by default. Streams voice and screen frames over official realtime WebSocket APIs with server VAD, barge-in, and tool calls.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    status_pill(
                        ui,
                        if self.live_mode {
                            "ON · Live Stream"
                        } else if self.provider == "chatgpt" {
                            "ChatGPT · Turn-based"
                        } else {
                            "OFF · Standard"
                        },
                        if self.live_mode {
                            lunar::color(SKY)
                        } else if self.provider == "chatgpt" {
                            lunar::color(OK_MINT)
                        } else {
                            lunar::color(MUTED)
                        },
                        lunar::color(SUBCARD),
                    );
                });
            });
            ui.add_space(2.0);
            module_toggle_row(
                ui,
                "Enable Live Stream Mode",
                "OFF by default · FREEDIVE_LIVE_MODE",
                "Uses OpenAI Realtime or Gemini Live when an API key is saved; falls back cleanly to local voice if no key is available.",
                &mut self.live_mode,
            );
            egui::Frame::new()
                .fill(lunar::color(SUBCARD))
                .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new("About ChatGPT sign-in vs Live Stream API")
                            .size(12.5)
                            .strong()
                            .color(lunar::color(SKY_SOFT)),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(
                            "OpenAI's built-in Skydive backend has no public API. Signing into ChatGPT via Codex CLI runs FreeDive in turn-based screenshot mode (no API key needed). Live Stream Mode uses the public OpenAI Realtime or Gemini Live WebSocket API and requires a matching API key in Models & keys.",
                        )
                        .size(11.8)
                        .color(lunar::color(MUTED)),
                    );
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add(secondary_btn("Open Models & keys")).clicked() {
                            self.page = Tab::Models;
                        }
                        if ui.add_enabled(idle, primary("Save settings")).clicked() {
                            self.request("settings");
                        }
                    });
                });
            if self.live_mode {
                ui.add_space(4.0);
                ui.label(RichText::new("Live stream engine").size(12.0).color(lunar::color(MUTED)));
                let active_meta = LIVE_PROVIDERS
                    .iter()
                    .find(|p| p.0 == self.live_provider)
                    .copied()
                    .unwrap_or(LIVE_PROVIDERS[0]);
                egui::ComboBox::from_id_salt("live_provider_select")
                    .width(ui.available_width().min(420.0))
                    .selected_text(active_meta.1)
                    .show_ui(ui, |ui| {
                        for &(id, label, note) in LIVE_PROVIDERS {
                            ui.selectable_value(&mut self.live_provider, id.into(), format!("{label} — {note}"));
                        }
                    });
                ui.label(RichText::new(active_meta.2).size(11.5).color(lunar::color(MUTED)));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Optional FreeDive features during Live Stream")
                        .size(12.5)
                        .strong()
                        .color(lunar::color(SKY_SOFT)),
                );
                setting_toggle_row(
                    ui,
                    "Spoken voice replies",
                    "Allow the live model to answer out loud over your speakers (otherwise text/HUD only).",
                    &mut self.live_speak,
                );
                setting_toggle_row(
                    ui,
                    "Live overlay annotations",
                    "Allow circles, arrows, labels, and answer cards on the click-through Wayland overlay.",
                    &mut self.live_overlay,
                );
                setting_toggle_row(
                    ui,
                    "Instant local commands",
                    "Keep sub-2 ms local fast-path shortcuts active for typed commands alongside Live Mode.",
                    &mut self.live_instant,
                );
                setting_toggle_row(
                    ui,
                    "FreeDive virtual cursor",
                    "Show FreeDive's separate cursor overlay while the live agent moves and clicks.",
                    &mut self.cursor,
                );
            }
        });

    }

    fn icon_id(&self, kind: icons::IconKind) -> egui::TextureId {
        self.textures.icons.id(&self.lunar.icon_pack, kind)
    }

    fn submit_issue_report(&mut self) {
        if self.report.description.trim().is_empty() {
            self.report.status_msg = "Please describe what went wrong first.".into();
            return;
        }
        let start = self.logs.len().saturating_sub(60);
        let mut recent_logs = String::new();
        for line in self.logs.iter().skip(start) {
            recent_logs.push_str(line);
            recent_logs.push('\n');
        }
        let raw_title = self.report.title.trim();
        let full_title = if !self.report.category.is_empty() && !raw_title.is_empty() {
            format!("[{}] {}", self.report.category, raw_title)
        } else if !self.report.category.is_empty() {
            format!("[{}]", self.report.category)
        } else {
            raw_title.to_owned()
        };
        let req = json!({
            "action": "report_submit",
            "provider": self.provider,
            "model": self.model.trim(),
            "report_title": full_title,
            "report_description": self.report.description.trim(),
            "report_screenshot": self.report.screenshot_path.trim(),
            "report_include_diag": self.report.include_diag,
            "report_logs": recent_logs,
        });
        self.report.sending = true;
        self.report.status_msg = "Sending report…".into();
        if let Ok(child) = helper(&req, self.tx.clone(), self.ctx.clone()) {
            self.workers.push(child);
        } else {
            self.report.sending = false;
            self.report.status_msg = "Could not start report helper.".into();
        }
    }

    fn restart_self(&mut self) {
        if let Some(mut s) = self.session.take() {
            let _ = s.child.kill();
        }
        self.stop_standby();
        let target = std::env::var_os("APPIMAGE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| std::env::current_exe().ok());
        if let Some(exe) = target
            && Command::new(&exe).spawn().is_ok()
        {
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.status = "Update installed — please close and reopen FreeDive.".into();
    }

    fn reports_tab(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        card(ui, |ui| {
            section_header(
                ui,
                "SEND A REPORT",
                "Direct private bug reports (no account needed)",
                "Describe what went wrong, optionally attach a screenshot, and send it straight to the FreeDive maintainer. Replies appear right below.",
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Topic").size(12.0).color(lunar::color(MUTED)));
                for cat in ["Bug / Crash", "Voice / Mic", "Local AI", "UI / Visual", "Idea"] {
                    let active = self.report.category == cat;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(cat)
                                    .size(11.5)
                                    .color(if active { lunar::color(TEXT_MAIN) } else { lunar::color(MUTED) }),
                            )
                            .fill(if active { lunar::color(SKY_TINT) } else { lunar::color(SUBCARD) })
                            .stroke(egui::Stroke::new(
                                1.0_f32,
                                if active { lunar::color(SKY) } else { lunar::color(BORDER) },
                            ))
                            .corner_radius(14),
                        )
                        .clicked()
                    {
                        self.report.category = if active { String::new() } else { cat.into() };
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Summary").size(12.0).color(lunar::color(MUTED)));
                ui.add(
                    egui::TextEdit::singleline(&mut self.report.title)
                        .hint_text("Short title (optional)")
                        .desired_width(360.0),
                );
            });
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::multiline(&mut self.report.description)
                    .hint_text("What happened? What did you say or click?")
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(idle && !self.report.sending, secondary_btn("+ Attach screenshot")).clicked() {
                    self.request("report_pick_screenshot");
                }
                if !self.report.screenshot_path.is_empty() {
                    let fname = std::path::Path::new(&self.report.screenshot_path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("screenshot");
                    ui.label(RichText::new(format!("Attached: {fname}")).size(12.0).color(lunar::color(SKY_SOFT)));
                    if ui.add(secondary_btn("Remove")).clicked() {
                        self.report.screenshot_path.clear();
                    }
                } else {
                    ui.label(RichText::new("Optional · PNG or JPG").size(11.5).color(lunar::color(MUTED)));
                }
            });
            ui.checkbox(&mut self.report.include_diag, "Attach redacted system diagnostics & recent logs");
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(idle && !self.report.sending, primary("Send report")).clicked() {
                    self.submit_issue_report();
                }
                if !self.report.status_msg.is_empty() {
                    ui.label(RichText::new(&self.report.status_msg).size(12.0).color(lunar::color(SKY_SOFT)));
                }
            });
        });

        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "MY REPORTS & REPLIES",
                    "Track maintainer replies",
                    "Every report you submit from this PC is tracked privately here — click Check for replies anytime.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if ui
                        .add_enabled(idle && !self.report.refreshing, secondary_btn("Check for replies"))
                        .clicked()
                    {
                        self.report.refreshing = true;
                        self.report.status_msg = "Checking for replies…".into();
                        self.request("report_refresh_replies");
                    }
                });
            });
            ui.add_space(6.0);
            if self.report.items.is_empty() {
                ui.label(
                    RichText::new("No reports sent from this PC yet.")
                        .size(12.5)
                        .color(lunar::color(MUTED)),
                );
            } else {
                for entry in &self.report.items {
                    egui::Frame::new()
                        .fill(lunar::color(SUBCARD))
                        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                        .corner_radius(8)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                let heading = if entry.title.is_empty() { "Bug report" } else { &entry.title };
                                ui.label(RichText::new(heading).size(13.5).strong().color(lunar::color(TEXT_MAIN)));
                                status_pill(
                                    ui,
                                    &entry.status.to_uppercase(),
                                    if entry.replies.is_empty() {
                                        lunar::color(MUTED)
                                    } else {
                                        lunar::color(OK_MINT)
                                    },
                                    lunar::color(PANEL),
                                );
                                ui.label(
                                    RichText::new(format!("#{}", entry.id))
                                        .size(11.0)
                                        .monospace()
                                        .color(lunar::color(MUTED)),
                                );
                            });
                            if !entry.description.is_empty() {
                                ui.label(RichText::new(&entry.description).size(12.0).color(lunar::color(MUTED)));
                            }
                            for rep in &entry.replies {
                                ui.add_space(4.0);
                                egui::Frame::new()
                                    .fill(lunar::color(PANEL))
                                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(SKY)))
                                    .corner_radius(6)
                                    .inner_margin(8)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(
                                            RichText::new("Maintainer reply")
                                                .size(11.0)
                                                .strong()
                                                .color(lunar::color(SKY_SOFT)),
                                        );
                                        ui.label(RichText::new(&rep.message).size(12.5).color(lunar::color(TEXT_MAIN)));
                                    });
                            }
                        });
                    ui.add_space(6.0);
                }
            }
        });
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        let enabled_count = [
            self.mod_ocr,
            self.mod_tts,
            self.mod_wakeword,
            self.mod_denoise,
            self.mod_fuzzy,
            self.mod_math,
            self.mod_units,
            self.mod_timers,
            self.mod_docs,
            self.mod_capture_tools,
            self.mod_semantic_search,
            self.mod_smart_turn,
            self.mod_clipboard,
            self.mod_privacy_shield,
            self.mod_file_finder,
            self.mod_web_reader,
            self.mod_macros,
            self.mod_pomodoro,
            self.mod_sysinfo,
            self.mod_quicknotes,
            self.mod_aec,
            self.mod_atspi,
            self.mod_local_llm,
            self.mod_ui_tars,
        ]
        .into_iter()
        .filter(|&v| v)
        .count();
        let pending_sync = self.session.is_none()
            && self.standby_sig.as_deref().is_some()
            && self.standby_sig.as_deref() != Some(self.settings_signature().as_str());

        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "OFFLINE MODULES",
                    "Module controls",
                    "Enable or disable FreeDive's offline modules. Disabled modules skip loading on startup to save RAM and CPU.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    status_pill(
                        ui,
                        &format!("{enabled_count} / 24 enabled"),
                        if enabled_count > 0 { lunar::color(OK_MINT) } else { lunar::color(MUTED) },
                        lunar::color(SUBCARD),
                    );
                    if pending_sync {
                        status_pill(ui, "Unsaved changes", lunar::color(SKY), lunar::color(SKY_TINT));
                    }
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(idle, primary("Save settings")).clicked() {
                    self.request("settings");
                }
                if ui.add_enabled(idle, secondary_btn("Run Setup Wizard")).clicked() {
                    self.open_wizard();
                }
                if ui.add_enabled(idle, secondary_btn("Enable standard")).clicked() {
                    self.mod_ocr = true;
                    self.mod_tts = true;
                    self.mod_wakeword = true;
                    self.mod_denoise = true;
                    self.mod_fuzzy = true;
                    self.mod_math = true;
                    self.mod_units = true;
                    self.mod_timers = true;
                    self.mod_docs = true;
                    self.mod_capture_tools = true;
                    self.mod_semantic_search = true;
                    self.mod_smart_turn = true;
                    self.mod_clipboard = true;
                    self.mod_privacy_shield = true;
                    self.mod_file_finder = true;
                    self.mod_web_reader = true;
                    self.mod_macros = true;
                    self.mod_pomodoro = true;
                    self.mod_sysinfo = true;
                    self.mod_quicknotes = true;
                }
                if ui.add_enabled(idle, secondary_btn("Minimal (low RAM)")).clicked() {
                    self.mod_ocr = false;
                    self.mod_tts = false;
                    self.mod_wakeword = false;
                    self.mod_denoise = false;
                    self.mod_fuzzy = false;
                    self.mod_math = false;
                    self.mod_units = false;
                    self.mod_timers = false;
                    self.mod_docs = false;
                    self.mod_capture_tools = false;
                    self.mod_semantic_search = false;
                    self.mod_smart_turn = false;
                    self.mod_clipboard = false;
                    self.mod_privacy_shield = true;
                    self.mod_file_finder = false;
                    self.mod_web_reader = false;
                    self.mod_macros = false;
                    self.mod_pomodoro = false;
                    self.mod_sysinfo = false;
                    self.mod_quicknotes = false;
                    self.mod_aec = false;
                    self.mod_atspi = false;
                    self.mod_local_llm = false;
                    self.mod_ui_tars = false;
                }
                if ui.add_enabled(idle, secondary_btn("Copy Diagnostics")).clicked() {
                    self.request("diagnostics");
                }
            });
        });

        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                section_header(
                    ui,
                    "UPDATES · TERMINAL VELOCITY",
                    "Hybrid software updates",
                    "Fast Python fixes via Terminal Velocity patches (~500 KB, auto-rollback) and full AppImage / AUR releases.",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    let badge = if self.updater.tv_active && !self.updater.active_patch.is_empty() {
                        format!("v{} · {}", self.updater.current_version, self.updater.active_patch)
                    } else {
                        format!("v{} · {}", self.updater.current_version, self.updater.install_label)
                    };
                    status_pill(
                        ui,
                        &badge,
                        if self.updater.tv_available || self.updater.release_available {
                            lunar::color(SKY)
                        } else {
                            lunar::color(OK_MINT)
                        },
                        lunar::color(SUBCARD),
                    );
                });
            });
            ui.add_space(4.0);
            if !self.updater.message.is_empty() {
                ui.label(RichText::new(&self.updater.message).size(12.5).color(lunar::color(TEXT_MAIN)));
            }
            if self.updater.busy {
                ui.add_space(4.0);
                let frac = (self.updater.progress_pct / 100.0).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(if self.updater.progress_label.is_empty() {
                            format!("{:.0}%", self.updater.progress_pct)
                        } else {
                            format!("{} ({:.0}%)", self.updater.progress_label, self.updater.progress_pct)
                        }),
                );
            }
            if self.updater.tv_available && !self.updater.tv_notes.is_empty() {
                ui.add_space(2.0);
                ui.label(RichText::new(&self.updater.tv_notes).size(12.0).color(lunar::color(MUTED)));
            }
            if self.updater.release_available && !self.updater.release_notes.is_empty() {
                ui.add_space(2.0);
                ui.label(RichText::new(&self.updater.release_notes).size(12.0).color(lunar::color(MUTED)));
            }
            ui.add_space(6.0);
            let can_act = idle && !self.updater.busy;
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(can_act, primary("Check for updates")).clicked() {
                    self.updater.busy = true;
                    self.updater.progress_label = "Checking GitHub Releases…".into();
                    self.request("update_check");
                }
                if self.updater.tv_available {
                    let kb = (self.updater.tv_size / 1024).max(1);
                    let lbl = format!("Install {} ({kb} KB)", self.updater.tv_patch_id);
                    if ui.add_enabled(can_act, primary(&lbl)).clicked() {
                        self.updater.busy = true;
                        self.updater.progress_pct = 0.0;
                        self.updater.progress_label = format!("Downloading {}…", self.updater.tv_patch_id);
                        self.request("update_apply_tv");
                    }
                }
                if self.updater.release_available {
                    if self.updater.can_self_update_appimage {
                        let mb = (self.updater.appimage_size as f64 / (1024.0 * 1024.0)).max(1.0);
                        let lbl = format!("Update FreeDive to v{} ({mb:.0} MB)", self.updater.latest_version);
                        if ui.add_enabled(can_act, primary(&lbl)).clicked() {
                            self.updater.busy = true;
                            self.updater.progress_pct = 0.0;
                            self.updater.progress_label = format!("Downloading v{}…", self.updater.latest_version);
                            self.request("update_apply_appimage");
                        }
                    } else if self.updater.install_mode == "aur" && !self.updater.aur_command.is_empty() {
                        let lbl = format!("Copy: {}", self.updater.aur_command);
                        if ui.add(secondary_btn(&lbl)).clicked() {
                            self.ctx.copy_text(self.updater.aur_command.clone());
                            self.status = format!("Copied `{}` to clipboard", self.updater.aur_command);
                        }
                    } else {
                        let url = if self.updater.release_url.is_empty() {
                            self.updater.releases_url.clone()
                        } else {
                            self.updater.release_url.clone()
                        };
                        if ui.add(secondary_btn("Open GitHub Release")).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                        }
                    }
                }
                if self.updater.tv_active
                    && ui.add_enabled(can_act, secondary_btn("Rollback patch")).clicked()
                {
                    self.request("update_rollback_tv");
                }
                if self.updater.restart_required
                    && ui.add(primary("Restart FreeDive")).clicked()
                {
                    self.restart_self();
                }
            });
        });

        self.live_settings(ui);

        card(ui, |ui| {
            ui.label(
                RichText::new("Audio & Voice Pipeline")
                    .size(15.0)
                    .strong()
                    .color(lunar::color(SKY_SOFT)),
            );
            ui.add_space(2.0);
            module_toggle_row(
                ui,
                "RNNoise Mic Denoising",
                "nnnoiseless · BSD-3-Clause · FREEDIVE_DENOISE",
                "Real-time CPU noise suppression on the 24 kHz PipeWire microphone stream.",
                &mut self.mod_denoise,
            );
            module_toggle_row(
                ui,
                "Offline Wake-word",
                "rustpotter + sherpa-onnx KWS · Apache-2.0 · FREEDIVE_WAKEWORD",
                "Hands-free wake-word detection when local .rpw or KWS ONNX models are installed.",
                &mut self.mod_wakeword,
            );
            module_toggle_row(
                ui,
                "Neural Voice Reply (TTS)",
                "kokoro-onnx · MIT / Apache-2.0 · FREEDIVE_TTS",
                "Offline neural speech responses when Kokoro ONNX voice files are present.",
                &mut self.mod_tts,
            );
        });

        card(ui, |ui| {
            ui.label(
                RichText::new("Vision & Instant Commands")
                    .size(15.0)
                    .strong()
                    .color(lunar::color(SKY_SOFT)),
            );
            ui.add_space(2.0);
            module_toggle_row(
                ui,
                "Local CPU OCR",
                "rapidocr-onnxruntime · Apache-2.0 · FREEDIVE_OCR",
                "Pre-warms offline screen text recognition during splash so OCR commands run locally.",
                &mut self.mod_ocr,
            );
            module_toggle_row(
                ui,
                "Fuzzy Command Recovery",
                "rapidfuzz · MIT · FREEDIVE_FUZZY",
                "Recovers slight speech-to-text typos on safe instant voice commands without an LLM call.",
                &mut self.mod_fuzzy,
            );
            module_toggle_row(
                ui,
                "Offline Safe Math",
                "simpleeval · MIT · FREEDIVE_MATH",
                "Evaluates spoken arithmetic expressions locally in ~1 ms with zero LLM calls.",
                &mut self.mod_math,
            );
            module_toggle_row(
                ui,
                "Offline Unit Converter",
                "stdlib · MIT · FREEDIVE_UNITS",
                "Converts length, mass, volume, temperature, speed, storage, and time in <1 ms locally.",
                &mut self.mod_units,
            );
            module_toggle_row(
                ui,
                "Timers, Reminders & Clock",
                "stdlib + notify-send · MIT · FREEDIVE_TIMERS",
                "Spoken countdown timers, reminders, and local time/date queries with 0% idle CPU.",
                &mut self.mod_timers,
            );
        });

        card(ui, |ui| {
            ui.label(
                RichText::new("Documents, Capture & Offline Search (ON by default)")
                    .size(15.0)
                    .strong()
                    .color(lunar::color(SKY_SOFT)),
            );
            ui.add_space(2.0);
            module_toggle_row(
                ui,
                "Document-to-Markdown (MarkItDown)",
                "markitdown · MIT · FREEDIVE_DOCS",
                "Converts local PDF/DOCX/XLSX/PPTX/HTML files to Markdown with clean stdlib fallback.",
                &mut self.mod_docs,
            );
            module_toggle_row(
                ui,
                "Wayland Region Capture & Annotate",
                "grim + slurp + satty · FREEDIVE_CAPTURE_TOOLS",
                "Optional region capture & blur/annotation handoff; falls back to built-in overlay capture.",
                &mut self.mod_capture_tools,
            );
            module_toggle_row(
                ui,
                "Offline Hybrid Search (SQLite FTS5)",
                "sqlite3 FTS5 + cosine · FREEDIVE_SEMANTIC_SEARCH",
                "Zero-daemon local search across FreeDive memory, clipboard history, and Downloads.",
                &mut self.mod_semantic_search,
            );
            module_toggle_row(
                ui,
                "Smart Turn v3 Endpoint Detection",
                "pipecat-ai/smart-turn · 8 MB ONNX · FREEDIVE_SMART_TURN",
                "Audio-native turn detection so brief mid-sentence pauses aren't cut off (falls back to Silero VAD).",
                &mut self.mod_smart_turn,
            );
            module_toggle_row(
                ui,
                "Wayland Clipboard Intelligence",
                "wl-paste --watch -> SQLite FTS5 · FREEDIVE_CLIPBOARD_INTEL",
                "Event-driven clipboard search (0% idle CPU); redacts secrets and skips password managers.",
                &mut self.mod_clipboard,
            );
            module_toggle_row(
                ui,
                "Sensitive-Window Privacy Shield",
                "Built-in cloud guard · FREEDIVE_PRIVACY_SHIELD",
                "Automatically pauses cloud screenshot uploads when password managers or private windows are focused.",
                &mut self.mod_privacy_shield,
            );
            module_toggle_row(
                ui,
                "Instant Local File Finder",
                "fd / ripgrep + stdlib · MIT/Apache-2.0 · FREEDIVE_FILE_FINDER",
                "Find files and search notes locally by voice in <50 ms with zero LLM calls and 0% idle CPU.",
                &mut self.mod_file_finder,
            );
            module_toggle_row(
                ui,
                "Clean URL / Article Reader",
                "trafilatura + SSRF guard · Apache-2.0 · FREEDIVE_WEB_READER",
                "Extracts clean readable text from public links (blocks private/loopback IPs) to save vision tokens.",
                &mut self.mod_web_reader,
            );
            module_toggle_row(
                ui,
                "Voice Macros & Workflows",
                "Built-in multi-step macros · FREEDIVE_MACROS",
                "Run multi-step routines like 'study mode', 'focus mode', or custom macros by voice.",
                &mut self.mod_macros,
            );
            module_toggle_row(
                ui,
                "Focus Pomodoro & Break Coach",
                "Zero-CPU timer + notify-send · FREEDIVE_POMODORO",
                "Say 'start pomodoro', 'take a 5 minute break', or 'pomodoro status' for study/focus sessions.",
                &mut self.mod_pomodoro,
            );
            module_toggle_row(
                ui,
                "System Health & Quick Controls",
                "Zero-LLM /proc & lock screen · FREEDIVE_SYSINFO",
                "Say 'check RAM', 'check CPU', 'check disk', 'check battery', or 'lock screen' locally.",
                &mut self.mod_sysinfo,
            );
            module_toggle_row(
                ui,
                "Quick Notes & Voice To-Do List",
                "Atomic ~/.config/freedive/saved/todos.json · FREEDIVE_QUICKNOTES",
                "Say 'add to todo ...', 'read my todos', 'complete todo 1', or 'clear todos' with zero LLM calls.",
                &mut self.mod_quicknotes,
            );
        });

        card(ui, |ui| {
            ui.label(
                RichText::new("Optional Local AI & System Integrations (OFF by default · 0% idle overhead)")
                    .size(15.0)
                    .strong()
                    .color(lunar::color(SKY_SOFT)),
            );
            ui.add_space(2.0);
            module_toggle_row(
                ui,
                "PipeWire WebRTC Echo Cancellation (AEC3)",
                "libpipewire-module-echo-cancel · FREEDIVE_AEC",
                "Hardware/PipeWire speaker echo cancellation for barge-in without headphones.",
                &mut self.mod_aec,
            );
            module_toggle_row(
                ui,
                "AT-SPI2 Accessibility UI Tree",
                "Linux AT-SPI2 D-Bus · FREEDIVE_ATSPI",
                "Optional native Linux UI tree inspection for faster button/menu targeting.",
                &mut self.mod_atspi,
            );
            module_toggle_row(
                ui,
                "Built-in Local Engine (llama-server + libmtmd)",
                "llama.cpp · MIT · FREEDIVE_LOCAL_LLM",
                "Run local GGUF + mmproj vision models on 127.0.0.1 with KV prefix caching.",
                &mut self.mod_local_llm,
            );
            module_toggle_row(
                ui,
                "UI-TARS GUI Grounding Preset",
                "UI-TARS-7B · Apache-2.0 · FREEDIVE_UI_TARS",
                "Optional mid-GPU (6–8 GB VRAM) GUI grounding preset managed in Local Models.",
                &mut self.mod_ui_tars,
            );
        });

        card(ui, |ui| {
            section_header(
                ui,
                "NAVIGATION",
                "Keyboard shortcuts",
                "Quick controls when the FreeDive window is focused (disabled while typing in a text box).",
            );
            ui.add_space(4.0);
            let shortcuts = [
                (
                    "Ctrl + 1..5",
                    "Switch between Dashboard, Models, Voice, Saved, and Settings",
                ),
                ("Ctrl + S", "Save Voice or Module settings immediately"),
                ("Esc", "Dismiss an error banner or skip the startup splash"),
            ];
            for (keys, desc) in shortcuts {
                egui::Frame::new()
                    .fill(lunar::color(SUBCARD))
                    .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            status_pill(ui, keys, lunar::color(SKY), lunar::color(PANEL));
                            ui.label(RichText::new(desc).size(12.5).color(lunar::color(MUTED)));
                        });
                    });
            }
        });
    }

    fn saved_tab(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        let mut pending_actions: Vec<(&'static str, Value)> = Vec::new();
        let mut copied_now: Option<(String, String)> = None;
        let tree_guide = lunar::color(Color32::from_rgb(82, 134, 152));
        let divider = lunar::color(Color32::from_rgb(34, 46, 62));

        // Clear transient copy notice after 2 seconds.
        if let Some((_, at)) = &self.saved.copied_feedback {
            if at.elapsed() > Duration::from_secs(2) {
                self.saved.copied_feedback = None;
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(300));
            }
        }

        // Top toolbar: calm left controls + right-pinned Search saved…
        card_compact(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                ui.spacing_mut().button_padding = Vec2::new(9., 4.);
                ui.spacing_mut().interact_size.y = 26.;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.saved.search)
                            .desired_width(190.)
                            .hint_text("Search saved…"),
                    );
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let new_label = if self.saved.new_drawer_open { "× New" } else { "+ New" };
                        let new_btn = if self.saved.new_drawer_open {
                            compact_primary_btn(new_label)
                        } else {
                            egui::Button::new(RichText::new(new_label).size(12.5).strong().color(lunar::color(SKY)))
                                .fill(lunar::color(Color32::from_rgb(16, 52, 64)))
                                .min_size(Vec2::new(0., 25.))
                        };
                        if ui.add(new_btn).clicked() {
                            self.saved.new_drawer_open = !self.saved.new_drawer_open;
                        }
                        egui::ComboBox::from_id_salt("saved_kind_filter")
                            .width(112.)
                            .selected_text(kind_filter_label(&self.saved.kind_filter))
                            .show_ui(ui, |ui| {
                                for (val, label) in [
                                    ("all", "All"),
                                    ("note", "Notes"),
                                    ("password", "Passwords"),
                                    ("screenshot", "Screenshots"),
                                    ("image", "Images"),
                                    ("file", "Files"),
                                ] {
                                    ui.selectable_value(&mut self.saved.kind_filter, val.into(), label);
                                }
                            });
                        if ui.add_enabled(idle, compact_btn("Refresh")).clicked() {
                            pending_actions.push(("saved_list", json!({})));
                        }
                        if ui.add_enabled(idle, compact_btn("Open folder")).clicked() {
                            pending_actions.push(("saved_open_folder", json!({})));
                        }
                    });
                });
            });
            if !self.saved.dir.is_empty() || self.saved.copied_feedback.is_some() {
                ui.add_space(2.);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    if let Some((label, _)) = &self.saved.copied_feedback {
                        ui.colored_label(lunar::color(SKY), RichText::new(label).small().strong());
                        if !self.saved.dir.is_empty() {
                            ui.colored_label(lunar::color(MUTED), RichText::new("·").small());
                        }
                    }
                    if !self.saved.dir.is_empty() {
                        ui.add(egui::Label::new(RichText::new(&self.saved.dir).small().color(lunar::color(MUTED))).truncate());
                    }
                });
            }
        });

        // Inline + New drawer (closed by default, only opens when clicked).
        if self.saved.new_drawer_open {
            card_compact(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6., 8.);
                ui.spacing_mut().button_padding = Vec2::new(9., 4.);
                ui.spacing_mut().interact_size.y = 26.;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Instance").small().color(lunar::color(MUTED)));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.saved.new_instance_name)
                            .desired_width(220.)
                            .hint_text("New instance name"),
                    );
                    if ui.add_enabled(idle, compact_btn("Create instance")).clicked() {
                        let name = self.saved.new_instance_name.trim().to_owned();
                        if name.is_empty() {
                            self.error = "Enter an instance name first.".into();
                        } else {
                            pending_actions.push(("saved_add_instance", json!({ "name": name })));
                            self.saved.new_instance_name.clear();
                        }
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let selected_inst_name = self
                        .saved
                        .instances
                        .iter()
                        .find(|i| i.id == self.saved.new_item_instance)
                        .map_or("Select instance", |i| i.name.as_str());
                    egui::ComboBox::from_id_salt("saved_new_item_inst")
                        .width(170.)
                        .selected_text(selected_inst_name)
                        .show_ui(ui, |ui| {
                            for inst in &self.saved.instances {
                                ui.selectable_value(&mut self.saved.new_item_instance, inst.id.clone(), &inst.name);
                            }
                        });
                    egui::ComboBox::from_id_salt("saved_new_item_kind")
                        .width(105.)
                        .selected_text(self.saved.new_item_kind.as_str())
                        .show_ui(ui, |ui| {
                            for k in ["note", "password", "image", "file"] {
                                ui.selectable_value(&mut self.saved.new_item_kind, k.into(), k);
                            }
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut self.saved.new_item_title)
                            .desired_width(210.)
                            .hint_text("Title"),
                    );
                });
                let is_media = matches!(self.saved.new_item_kind.as_str(), "image" | "file");
                let is_password = self.saved.new_item_kind == "password";
                if is_media {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.saved.new_item_path)
                            .desired_width(ui.available_width())
                            .hint_text("File path to save…"),
                    );
                } else if is_password {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.saved.new_item_content)
                                .password(!self.saved.new_item_reveal)
                                .desired_width((ui.available_width() - 68.).max(180.))
                                .hint_text("Password or secret"),
                        );
                        if ui
                            .add(compact_btn(if self.saved.new_item_reveal { "Hide" } else { "Show" }))
                            .clicked()
                        {
                            self.saved.new_item_reveal = !self.saved.new_item_reveal;
                        }
                    });
                } else {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.saved.new_item_content)
                            .desired_rows(2)
                            .desired_width(ui.available_width())
                            .hint_text("Note content…"),
                    );
                }
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle, compact_primary_btn("Save item")).clicked() {
                        let inst_id = self.saved.new_item_instance.clone();
                        let kind = self.saved.new_item_kind.clone();
                        let title = self.saved.new_item_title.trim().to_owned();
                        let content = self.saved.new_item_content.clone();
                        let src_path = self.saved.new_item_path.trim().to_owned();
                        if inst_id.is_empty() {
                            self.error = "Create or select an instance first.".into();
                        } else if is_media && src_path.is_empty() {
                            self.error = "Enter a file path first.".into();
                        } else if !is_media && title.is_empty() && content.trim().is_empty() {
                            self.error = "Enter a title or content first.".into();
                        } else {
                            pending_actions.push((
                                "saved_add_item",
                                json!({
                                    "instance_id": inst_id,
                                    "kind": kind,
                                    "title": title,
                                    "content": if is_media { "" } else { content.as_str() },
                                    "src_path": if is_media { src_path.as_str() } else { "" },
                                }),
                            ));
                            self.saved.new_item_title.clear();
                            self.saved.new_item_content.clear();
                            self.saved.new_item_path.clear();
                            self.saved.new_item_reveal = false;
                        }
                    }
                    if ui.add(compact_btn("Close")).clicked() {
                        self.saved.new_drawer_open = false;
                    }
                });
            });
        }

        // Loading / empty states.
        if !self.saved.loaded {
            card_compact(ui, |ui| {
                ui.colored_label(lunar::color(MUTED), "Loading saved items…");
            });
        } else if self.saved.instances.is_empty() {
            card_compact(ui, |ui| {
                ui.colored_label(
                    lunar::color(MUTED),
                    "No saved instances yet. Say \"save this\" during a session or click + New.",
                );
            });
        }

        // Collect filtered instance tree (newest first, collapsed by default unless searching).
        let query = self.saved.search.trim().to_ascii_lowercase();
        let kind_filter = self.saved.kind_filter.clone();
        let inst_choices: Vec<(String, String)> = self
            .saved
            .instances
            .iter()
            .map(|i| (i.id.clone(), i.name.clone()))
            .collect();
        let instances_snapshot = self.saved.instances.clone();
        let mut visible_instances: Vec<(usize, SavedInstance, Vec<SavedItem>, usize)> = Vec::new();
        for inst in instances_snapshot {
            let inst_name_match = !query.is_empty() && inst.name.to_ascii_lowercase().contains(&query);
            let total_count = self.saved.items.iter().filter(|it| it.instance_id == inst.id).count();
            let matching_items: Vec<SavedItem> = self
                .saved
                .items
                .iter()
                .filter(|it| it.instance_id == inst.id)
                .filter(|it| kind_filter == "all" || it.kind == kind_filter)
                .filter(|it| {
                    if query.is_empty() || inst_name_match {
                        return true;
                    }
                    it.title.to_ascii_lowercase().contains(&query)
                        || it.content.to_ascii_lowercase().contains(&query)
                        || it.path.to_ascii_lowercase().contains(&query)
                        || it.kind.to_ascii_lowercase().contains(&query)
                })
                .cloned()
                .collect();

            let show_row = (query.is_empty() && kind_filter == "all")
                || !matching_items.is_empty()
                || (inst_name_match && kind_filter == "all");
            if show_row {
                let display_num = visible_instances.len() + 1;
                visible_instances.push((display_num, inst, matching_items, total_count));
            }
        }

        if !visible_instances.is_empty() {
            card_compact(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6., 4.);
                ui.spacing_mut().button_padding = Vec2::new(8., 3.);
                ui.spacing_mut().interact_size.y = 25.;

                for (row_idx, (display_num, inst, matching_items, total_count)) in
                    visible_instances.into_iter().enumerate()
                {
                    if row_idx > 0 {
                        let (sep_rect, _) =
                            ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.), egui::Sense::hover());
                        ui.painter().hline(
                            sep_rect.x_range(),
                            sep_rect.center().y,
                            egui::Stroke::new(1_f32, divider),
                        );
                        ui.add_space(2.);
                    }

                    let searching = !query.is_empty();
                    let is_expanded = searching || self.saved.expanded_instances.contains(&inst.id);
                    let is_renaming = self.saved.editing_instance.as_deref() == Some(inst.id.as_str());
                    let confirming_delete = self.saved.pending_delete_instance.as_deref() == Some(inst.id.as_str());

                    // Instance row: left clickable tree header + right-aligned compact actions.
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if confirming_delete {
                                if ui.add(compact_btn("Cancel")).clicked() {
                                    self.saved.pending_delete_instance = None;
                                }
                                if ui.add_enabled(idle, compact_danger_btn("Confirm")).clicked() {
                                    pending_actions.push(("saved_delete_instance", json!({ "instance_id": inst.id })));
                                    self.saved.pending_delete_instance = None;
                                }
                            } else if ui.add_enabled(idle, compact_btn("Delete")).clicked() {
                                self.saved.pending_delete_instance = Some(inst.id.clone());
                            }
                            if ui.add_enabled(idle, compact_btn("Open")).clicked() {
                                pending_actions.push(("saved_open_folder", json!({})));
                            }
                            if ui
                                .add_enabled(idle, compact_btn(if is_renaming { "Close" } else { "Rename" }))
                                .clicked()
                            {
                                if is_renaming {
                                    self.saved.editing_instance = None;
                                } else {
                                    self.saved
                                        .instance_name_drafts
                                        .insert(inst.id.clone(), inst.name.clone());
                                    self.saved.editing_instance = Some(inst.id.clone());
                                    self.saved.pending_delete_instance = None;
                                }
                            }
                            if ui.add(compact_btn("Copy")).clicked() {
                                let inst_items: Vec<&SavedItem> =
                                    self.saved.items.iter().filter(|it| it.instance_id == inst.id).collect();
                                let payload = instance_copy_payload(&inst_items);
                                if payload.is_empty() {
                                    self.saved.copied_feedback = Some(("No text items to copy".into(), Instant::now()));
                                } else {
                                    copied_now = Some((payload, "Copied instance".into()));
                                }
                            }

                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                let arrow = if is_expanded { "▾" } else { "▸" };
                                let mut job = egui::text::LayoutJob::default();
                                job.append(
                                    &format!("{arrow}  {display_num}. {}", inst.name),
                                    0.0,
                                    egui::TextFormat {
                                        font_id: egui::FontId::proportional(14.5),
                                        color: if is_expanded {
                                            lunar::color(SKY)
                                        } else {
                                            lunar::color(Color32::from_rgb(232, 240, 248))
                                        },
                                        ..Default::default()
                                    },
                                );
                                job.append(
                                    &format!("   ({total_count})"),
                                    0.0,
                                    egui::TextFormat {
                                        font_id: egui::FontId::proportional(12.0),
                                        color: tree_guide,
                                        ..Default::default()
                                    },
                                );
                                if !inst.created_label.is_empty() {
                                    job.append(
                                        &format!("   {}", inst.created_label),
                                        0.0,
                                        egui::TextFormat {
                                            font_id: egui::FontId::proportional(11.5),
                                            color: lunar::color(MUTED),
                                            ..Default::default()
                                        },
                                    );
                                }
                                let resp = ui
                                    .add(
                                        egui::Label::new(job)
                                            .truncate()
                                            .selectable(false)
                                            .sense(egui::Sense::click()),
                                    )
                                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                                if resp.clicked() && !searching {
                                    if self.saved.expanded_instances.contains(&inst.id) {
                                        self.saved.expanded_instances.remove(&inst.id);
                                    } else {
                                        self.saved.expanded_instances.insert(inst.id.clone());
                                    }
                                }
                            });
                        });
                    });

                    // Inline Rename bar right under the instance row.
                    if is_renaming {
                        ui.horizontal(|ui| {
                            ui.add_space(20.);
                            let name_draft = self
                                .saved
                                .instance_name_drafts
                                .entry(inst.id.clone())
                                .or_insert_with(|| inst.name.clone());
                            let edit_resp = ui.add(
                                egui::TextEdit::singleline(name_draft)
                                    .desired_width((ui.available_width() - 135.).clamp(160., 300.))
                                    .hint_text("Instance name"),
                            );
                            let trimmed_draft = name_draft.trim().to_owned();
                            let rename_dirty = !trimmed_draft.is_empty() && trimmed_draft != inst.name;
                            let enter_save = edit_resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                && idle
                                && rename_dirty;
                            if enter_save
                                || ui
                                    .add_enabled(idle && rename_dirty, compact_primary_btn("Save"))
                                    .clicked()
                            {
                                pending_actions.push((
                                    "saved_rename_instance",
                                    json!({ "instance_id": inst.id, "name": trimmed_draft }),
                                ));
                                self.saved.editing_instance = None;
                            }
                            if ui.add(compact_btn("Cancel")).clicked() {
                                self.saved
                                    .instance_name_drafts
                                    .insert(inst.id.clone(), inst.name.clone());
                                self.saved.editing_instance = None;
                            }
                        });
                    }

                    // Expanded tree items with ├─ / └─ branch guides.
                    if is_expanded {
                        if matching_items.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(14.);
                                ui.label(RichText::new("└─").monospace().size(13.).color(tree_guide));
                                ui.colored_label(lunar::color(MUTED), RichText::new("No items in this instance.").small());
                            });
                        }

                        for (item_idx, item) in matching_items.iter().enumerate() {
                            let is_last = item_idx + 1 == matching_items.len();
                            let branch = if is_last { "└─" } else { "├─" };
                            let guide_cont = if is_last { "  " } else { "│ " };
                            let is_file_like = matches!(item.kind.as_str(), "screenshot" | "image" | "file");
                            let is_password = item.kind == "password";
                            let is_editing = self.saved.editing_item.as_deref() == Some(item.id.as_str());
                            let revealed = self.saved.revealed_items.contains(&item.id);
                            let (badge, fg, bg) = kind_badge_style(&item.kind);

                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.;
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.add_enabled(idle, compact_btn("Delete")).clicked() {
                                        pending_actions.push(("saved_delete_item", json!({ "item_id": item.id })));
                                    }
                                    if ui.add(compact_btn(if is_editing { "Close" } else { "Edit" })).clicked() {
                                        if is_editing {
                                            self.saved.editing_item = None;
                                        } else {
                                            self.saved.draft_titles.insert(item.id.clone(), item.title.clone());
                                            self.saved.draft_contents.insert(item.id.clone(), item.content.clone());
                                            self.saved
                                                .move_targets
                                                .insert(item.id.clone(), item.instance_id.clone());
                                            self.saved.editing_item = Some(item.id.clone());
                                        }
                                    }
                                    if is_file_like && ui.add_enabled(idle, compact_btn("Open")).clicked() {
                                        pending_actions.push(("saved_open_item", json!({ "item_id": item.id })));
                                    }
                                    if ui.add(compact_btn("Copy")).clicked() {
                                        let payload = if is_file_like {
                                            item.path.clone()
                                        } else {
                                            item.content.clone()
                                        };
                                        let notice = if is_file_like { "Path copied" } else { "Copied" };
                                        copied_now = Some((payload, notice.into()));
                                    }
                                    if is_password
                                        && ui.add(compact_btn(if revealed { "Hide" } else { "Show" })).clicked()
                                    {
                                        if revealed {
                                            self.saved.revealed_items.remove(&item.id);
                                        } else {
                                            self.saved.revealed_items.insert(item.id.clone());
                                        }
                                    }

                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.add_space(14.);
                                        ui.label(RichText::new(branch).monospace().size(13.).color(tree_guide));
                                        egui::Frame::new()
                                            .fill(bg)
                                            .corner_radius(5)
                                            .inner_margin(egui::Margin::symmetric(6, 1))
                                            .show(ui, |ui| {
                                                ui.label(RichText::new(badge).size(10.5).strong().color(fg));
                                            });

                                        let display_title = if !item.title.trim().is_empty() {
                                            item.title.trim().to_owned()
                                        } else if is_file_like {
                                            item_file_name(&item.path)
                                        } else {
                                            "(untitled)".to_owned()
                                        };
                                        let preview = if is_password {
                                            if revealed {
                                                item.content.clone()
                                            } else {
                                                "••••••••".to_owned()
                                            }
                                        } else if is_file_like {
                                            let fname = item_file_name(&item.path);
                                            if item.size > 0 {
                                                format!("{fname} · {}", format_human_size(item.size))
                                            } else {
                                                fname
                                            }
                                        } else {
                                            note_preview(&item.content)
                                        };

                                        let mut item_job = egui::text::LayoutJob::default();
                                        item_job.append(
                                            &display_title,
                                            0.0,
                                            egui::TextFormat {
                                                font_id: egui::FontId::proportional(13.5),
                                                color: lunar::color(Color32::from_rgb(228, 236, 245)),
                                                ..Default::default()
                                            },
                                        );
                                        if !preview.is_empty() {
                                            item_job.append(
                                                &format!("   {preview}"),
                                                0.0,
                                                egui::TextFormat {
                                                    font_id: if is_password && !revealed {
                                                        egui::FontId::monospace(12.0)
                                                    } else {
                                                        egui::FontId::proportional(12.5)
                                                    },
                                                    color: lunar::color(MUTED),
                                                    ..Default::default()
                                                },
                                            );
                                        }
                                        ui.add(egui::Label::new(item_job).truncate());
                                    });
                                });
                            });

                            // Inline Edit box right beneath the item row.
                            if is_editing {
                                ui.horizontal(|ui| {
                                    ui.add_space(14.);
                                    ui.label(RichText::new(guide_cont).monospace().size(13.).color(tree_guide));
                                    egui::Frame::new()
                                        .fill(lunar::color(SUBCARD))
                                        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                                        .corner_radius(8)
                                        .inner_margin(egui::Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            let title_draft = self
                                                .saved
                                                .draft_titles
                                                .entry(item.id.clone())
                                                .or_insert_with(|| item.title.clone());
                                            let content_draft = self
                                                .saved
                                                .draft_contents
                                                .entry(item.id.clone())
                                                .or_insert_with(|| item.content.clone());
                                            let move_target = self
                                                .saved
                                                .move_targets
                                                .entry(item.id.clone())
                                                .or_insert_with(|| item.instance_id.clone());

                                            ui.add(
                                                egui::TextEdit::singleline(title_draft)
                                                    .desired_width(ui.available_width())
                                                    .hint_text("Title"),
                                            );
                                            if is_file_like {
                                                let meta = if item.size > 0 {
                                                    format!("{} · {}", item.path, format_human_size(item.size))
                                                } else {
                                                    item.path.clone()
                                                };
                                                ui.add(
                                                    egui::Label::new(RichText::new(meta).small().color(lunar::color(MUTED)))
                                                        .truncate(),
                                                );
                                            } else if is_password {
                                                ui.horizontal(|ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(content_draft)
                                                            .password(!revealed)
                                                            .desired_width((ui.available_width() - 62.).max(140.))
                                                            .hint_text("Password"),
                                                    );
                                                    if ui
                                                        .add(compact_btn(if revealed { "Hide" } else { "Show" }))
                                                        .clicked()
                                                    {
                                                        if revealed {
                                                            self.saved.revealed_items.remove(&item.id);
                                                        } else {
                                                            self.saved.revealed_items.insert(item.id.clone());
                                                        }
                                                    }
                                                });
                                            } else {
                                                ui.add(
                                                    egui::TextEdit::multiline(content_draft)
                                                        .desired_rows(2)
                                                        .desired_width(ui.available_width())
                                                        .hint_text("Note content…"),
                                                );
                                            }

                                            let dirty = *title_draft != item.title
                                                || (!is_file_like && *content_draft != item.content)
                                                || *move_target != item.instance_id;

                                            let mut cancel_edit = false;
                                            ui.horizontal_wrapped(|ui| {
                                                if inst_choices.len() > 1 {
                                                    let current_label = inst_choices
                                                        .iter()
                                                        .find(|(id, _)| id == move_target)
                                                        .map_or("Move…", |(_, n)| n.as_str());
                                                    egui::ComboBox::from_id_salt(("saved_move", &item.id))
                                                        .width(150.)
                                                        .selected_text(format!("Move: {current_label}"))
                                                        .show_ui(ui, |ui| {
                                                            for (id, name) in &inst_choices {
                                                                ui.selectable_value(move_target, id.clone(), name);
                                                            }
                                                        });
                                                }
                                                if ui.add_enabled(idle && dirty, compact_primary_btn("Save")).clicked()
                                                {
                                                    pending_actions.push((
                                                        "saved_update_item",
                                                        json!({
                                                            "item_id": item.id,
                                                            "instance_id": move_target.as_str(),
                                                            "title": title_draft.trim(),
                                                            "content": if is_file_like {
                                                                item.content.as_str()
                                                            } else {
                                                                content_draft.as_str()
                                                            },
                                                        }),
                                                    ));
                                                    self.saved.editing_item = None;
                                                }
                                                if ui.add(compact_btn("Cancel")).clicked() {
                                                    cancel_edit = true;
                                                }
                                            });
                                            if cancel_edit {
                                                self.saved.draft_titles.insert(item.id.clone(), item.title.clone());
                                                self.saved.draft_contents.insert(item.id.clone(), item.content.clone());
                                                self.saved
                                                    .move_targets
                                                    .insert(item.id.clone(), item.instance_id.clone());
                                                self.saved.editing_item = None;
                                            }
                                        });
                                });
                            }
                        }
                    }
                }
            });
        } else if self.saved.loaded && !self.saved.instances.is_empty() {
            card_compact(ui, |ui| {
                ui.colored_label(lunar::color(MUTED), "No saved items match the current search or filter.");
            });
        }

        if let Some((text, notice)) = copied_now {
            ui.ctx().copy_text(text);
            self.saved.copied_feedback = Some((notice, Instant::now()));
        }
        for (action, extra) in pending_actions {
            self.saved_request(action, extra);
        }
    }
}

fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).strong().color(lunar::color(Color32::from_rgb(10, 22, 32))))
        .fill(lunar::color(SKY))
        .corner_radius(10.0)
}

fn secondary_btn(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(13.5).color(lunar::color(TEXT_MAIN)))
        .fill(lunar::color(SUBCARD))
        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
        .corner_radius(9.0)
}

fn section_header(ui: &mut egui::Ui, kicker: &str, title: &str, subtitle: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(kicker).size(10.0).strong().color(lunar::color(SKY_SOFT)));
        ui.label(RichText::new(title).size(16.0).strong().color(lunar::color(TEXT_MAIN)));
        if !subtitle.is_empty() {
            ui.label(RichText::new(subtitle).size(12.5).color(lunar::color(MUTED)));
        }
    });
}

fn status_pill(ui: &mut egui::Ui, label: &str, text_color: Color32, fill: Color32) {
    let font_id = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font_id, text_color);
    let pad = Vec2::new(8.0, 3.0);
    let desired = galley.size() + pad * 2.0;
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            8.0,
            fill,
            egui::Stroke::new(1.0_f32, lunar::color(BORDER)),
            egui::StrokeKind::Inside,
        );
        let text_pos = egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, text_color);
    }
}

fn readiness_tile(ui: &mut egui::Ui, label: &str, value: &str, dot: Color32) {
    egui::Frame::new()
        .fill(lunar::color(SUBCARD))
        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(label).size(10.0).strong().color(lunar::color(MUTED)));
            ui.add_space(3.0);
            ui.horizontal(|ui| {
                let (dr, _) = ui.allocate_exact_size(Vec2::splat(7.0), egui::Sense::hover());
                ui.painter().circle_filled(dr.center(), 3.5, dot);
                ui.label(RichText::new(value).size(12.5).strong().color(lunar::color(TEXT_MAIN)));
            });
        });
}

fn draw_mic_bars(ui: &mut egui::Ui, level: f32, active: bool) {
    const BARS: usize = 16;
    let total_w = 126.0_f32;
    let total_h = 16.0_f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, total_h), egui::Sense::hover());
    let painter = ui.painter();
    let gap = 3.0_f32;
    let bar_w = (total_w - gap * (BARS as f32 - 1.0)) / BARS as f32;
    let lit = ((level.clamp(0.0, 1.0) * BARS as f32).ceil() as usize).min(BARS);
    for i in 0..BARS {
        let x = rect.left() + i as f32 * (bar_w + gap);
        let frac = (i as f32 + 1.0) / BARS as f32;
        let h = total_h * (0.42 + 0.58 * frac);
        let bar_rect = egui::Rect::from_min_size(egui::pos2(x, rect.bottom() - h), Vec2::new(bar_w, h));
        let col = if i < lit {
            if i >= BARS - 3 { lunar::color(OK_MINT) } else { lunar::color(SKY) }
        } else if active {
            lunar::color(Color32::from_rgb(31, 46, 66))
        } else {
            lunar::color(Color32::from_rgb(24, 35, 50))
        };
        painter.rect_filled(bar_rect, 2.0, col);
    }
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = Vec2::new(40.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let radius = rect.height() * 0.5;
        let fill = if *on { lunar::color(SKY_TINT) } else { lunar::color(BG_DEEP) };
        let border = if *on {
            lunar::color(SKY)
        } else if response.hovered() {
            lunar::color(SKY_SOFT)
        } else {
            lunar::color(BORDER)
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            radius,
            fill,
            egui::Stroke::new(1.2_f32, border),
            egui::StrokeKind::Inside,
        );
        let thumb_x = if *on {
            rect.right() - radius
        } else {
            rect.left() + radius
        };
        let thumb_center = egui::pos2(thumb_x, rect.center().y);
        if *on {
            painter.circle_filled(
                thumb_center,
                radius - 1.8,
                Color32::from_rgba_unmultiplied(104, 199, 240, 46),
            );
        }
        let thumb_color = if *on { lunar::color(SKY) } else { lunar::color(MUTED) };
        painter.circle_filled(thumb_center, radius - 3.4, thumb_color);
    }
    response
}

fn setting_toggle_row(ui: &mut egui::Ui, title: &str, desc: &str, enabled: &mut bool) {
    egui::Frame::new()
        .fill(lunar::color(SUBCARD))
        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            let row_w = ui.available_width().max(180.0);
            let controls_w = 48.0;
            let gap = 12.0;
            let text_w = (row_w - controls_w - gap).max(100.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(
                    Vec2::new(text_w, 0.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_max_width(text_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(RichText::new(title).size(14.0).strong().color(lunar::color(TEXT_MAIN)));
                        ui.label(RichText::new(desc).size(12.0).color(lunar::color(MUTED)));
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(controls_w, 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        toggle_switch(ui, enabled);
                    },
                );
            });
        });
}

fn module_toggle_row(ui: &mut egui::Ui, title: &str, meta: &str, desc: &str, enabled: &mut bool) {
    egui::Frame::new()
        .fill(lunar::color(SUBCARD))
        .stroke(egui::Stroke::new(
            1.0_f32,
            if *enabled {
                lunar::color(BORDER)
            } else {
                lunar::color(Color32::from_rgb(27, 36, 49))
            },
        ))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            let row_w = ui.available_width().max(220.0);
            let controls_w = 92.0;
            let gap = 12.0;
            let text_w = (row_w - controls_w - gap).max(100.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.allocate_ui_with_layout(
                    Vec2::new(text_w, 0.0),
                    egui::Layout::top_down(egui::Align::LEFT),
                    |ui| {
                        ui.set_max_width(text_w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(title).size(14.5).strong().color(if *enabled {
                                lunar::color(TEXT_MAIN)
                            } else {
                                lunar::color(MUTED)
                            }));
                            ui.label(RichText::new(meta).size(11.5).color(lunar::color(MUTED)));
                        });
                        ui.label(RichText::new(desc).size(12.5).color(lunar::color(MUTED)));
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(controls_w, 24.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        toggle_switch(ui, enabled);
                        status_pill(
                            ui,
                            if *enabled { "ON" } else { "OFF" },
                            if *enabled { lunar::color(OK_MINT) } else { lunar::color(MUTED) },
                            lunar::color(PANEL),
                        );
                    },
                );
            });
        });
}

fn card(ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui)) {
    let resp = egui::Frame::new()
        .fill(lunar::color(PANEL))
        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
        .corner_radius(if lunar::active() { 10 } else { 14 })
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            draw(ui);
        });
    let r = resp.response.rect;
    ui.painter().line_segment(
        [
            egui::pos2(r.left() + 18.0, r.top() + 1.0),
            egui::pos2(r.right() - 18.0, r.top() + 1.0),
        ],
        egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(104, 199, 240, 28)),
    );
}

fn metric_card(ui: &mut egui::Ui, name: &str, subtitle: &str, value: &str) {
    let resp = egui::Frame::new()
        .fill(lunar::color(PANEL))
        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(name).size(11.0).strong().color(lunar::color(SKY_SOFT)));
            ui.add_space(3.0);
            ui.label(
                RichText::new(if value.is_empty() { "—" } else { value })
                    .size(19.0)
                    .strong()
                    .color(if value.is_empty() { lunar::color(MUTED) } else { lunar::color(TEXT_MAIN) }),
            );
            ui.add_space(1.0);
            ui.label(RichText::new(subtitle).size(10.5).color(lunar::color(MUTED)));
        });
    if !value.is_empty() {
        let r = resp.response.rect;
        ui.painter().line_segment(
            [
                egui::pos2(r.left() + 14.0, r.top() + 1.0),
                egui::pos2(r.right() - 14.0, r.top() + 1.0),
            ],
            egui::Stroke::new(1.8_f32, lunar::color(SKY_SOFT)),
        );
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

const NAV_TABS: &[(Tab, &str)] = &[
    (Tab::Dashboard, "Dashboard"),
    (Tab::Models, "Models & keys"),
    (Tab::Voice, "Voice & input"),
    (Tab::Saved, "Saved"),
    (Tab::Reports, "Reports"),
    (Tab::Settings, "Settings"),
    (Tab::Lunar, "Appearance"),
];

impl Dashboard {
    fn select_tab(&mut self, tab: Tab) {
        self.page = tab;
        self.reveal = false;
        if tab == Tab::Saved {
            self.saved_request("saved_list", json!({}));
        }
    }

    fn render_splash(&mut self, ctx: &egui::Context) {
        let _lunar_palette = self.lunar.enabled.then(lunar::PaletteScope::enter);
        let elapsed = self.splash_started.elapsed().as_secs_f32();
        let skip = ctx.input(|i| {
            i.pointer.any_pressed()
                || i.key_pressed(egui::Key::Escape)
                || i.key_pressed(egui::Key::Space)
                || i.key_pressed(egui::Key::Enter)
        });
        if skip || elapsed >= SPLASH_SECS {
            self.splash_done = true;
            ctx.request_repaint();
            return;
        }

        // 10-second 3-act choreography while PipeWire, Brain & Parakeet-TDT warm up:
        // Act 1 (0.0–3.4s): Atmospheric ignition + sonar rings + FreeDive wordmark
        // Act 2 (3.4–6.2s): Smooth transition blooming into the full FreeDive thumbnail
        // Act 3 (6.2–10.0s): Thumbnail lock-in, live subsystem status & smooth fade-out
        let p = (elapsed / SPLASH_SECS).clamp(0.0, 1.0);
        let fade_out = if elapsed > 9.25 {
            1.0 - ((elapsed - 9.25) / 0.75).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let alpha = |a: f32| -> u8 { (a * fade_out).clamp(0.0, 255.0) as u8 };

        let intro_in = ease_out_cubic((elapsed / 1.1).clamp(0.0, 1.0));
        let intro_out = if elapsed > 2.9 {
            1.0 - ease_out_cubic(((elapsed - 2.9) / 0.9).clamp(0.0, 1.0))
        } else {
            1.0
        };
        let intro_alpha = intro_in * intro_out;

        let thumb_t = ease_out_cubic(((elapsed - 3.3) / 1.8).clamp(0.0, 1.0));
        let title_t = ease_out_cubic(((elapsed - 4.1) / 1.1).clamp(0.0, 1.0));
        let pulse = 0.5 + 0.5 * (elapsed * 2.2).sin();

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(lunar::color(BG_DEEP)))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let painter = ui.painter();
                let center = rect.center();

                // Gently drifting starfield (subtle downward-dive illusion, zero allocations)
                for &(sx, sy, sr, sa) in SPLASH_STARS {
                    let drift_y = (sy - elapsed * 0.018).rem_euclid(1.0);
                    let pos = egui::pos2(rect.left() + rect.width() * sx, rect.top() + rect.height() * drift_y);
                    painter.circle_filled(
                        pos,
                        sr,
                        Color32::from_rgba_unmultiplied(195, 228, 248, alpha(f32::from(sa))),
                    );
                }

                // Periodic diagonal sky-blue streaks
                let s_cyc = (elapsed * 0.35).fract();
                let s_fade = (1.0 - (s_cyc - 0.5).abs() * 2.0).clamp(0.0, 1.0);
                let s1_start = egui::pos2(
                    rect.left() + rect.width() * (0.88 - 0.14 * s_cyc),
                    rect.top() + rect.height() * (0.16 + 0.10 * s_cyc),
                );
                painter.line_segment(
                    [s1_start, egui::pos2(s1_start.x + 42.0, s1_start.y - 28.0)],
                    egui::Stroke::new(
                        1.4_f32,
                        Color32::from_rgba_unmultiplied(130, 206, 242, alpha(130.0 * s_fade)),
                    ),
                );
                let s2_cyc = (elapsed * 0.28 + 0.45).fract();
                let s2_fade = (1.0 - (s2_cyc - 0.5).abs() * 2.0).clamp(0.0, 1.0);
                let s2_start = egui::pos2(
                    rect.left() + rect.width() * (0.24 - 0.10 * s2_cyc),
                    rect.top() + rect.height() * (0.22 + 0.08 * s2_cyc),
                );
                painter.line_segment(
                    [s2_start, egui::pos2(s2_start.x + 30.0, s2_start.y - 20.0)],
                    egui::Stroke::new(
                        1.1_f32,
                        Color32::from_rgba_unmultiplied(130, 206, 242, alpha(95.0 * s2_fade)),
                    ),
                );

                // Act 1: Atmospheric ignition wordmark & sonar rings (0.0–3.8s)
                if intro_alpha > 0.01 {
                    let intro_center = egui::pos2(center.x, center.y - 36.0);
                    for ring_idx in 0..3 {
                        let phase = (elapsed * 0.55 + ring_idx as f32 * 0.33).fract();
                        let r = 36.0 + phase * 150.0;
                        let ra = (1.0 - phase) * 110.0 * intro_alpha;
                        painter.circle_stroke(
                            intro_center,
                            r,
                            egui::Stroke::new(1.3_f32, Color32::from_rgba_unmultiplied(104, 199, 240, alpha(ra))),
                        );
                    }
                    painter.text(
                        egui::pos2(center.x, intro_center.y - 20.0),
                        egui::Align2::CENTER_CENTER,
                        "FreeDive",
                        egui::FontId::proportional(38.0),
                        Color32::from_rgba_unmultiplied(226, 236, 245, alpha(255.0 * intro_alpha)),
                    );
                    let rule_w = 130.0 * intro_in;
                    painter.line_segment(
                        [
                            egui::pos2(center.x - rule_w * 0.5, intro_center.y + 10.0),
                            egui::pos2(center.x + rule_w * 0.5, intro_center.y + 10.0),
                        ],
                        egui::Stroke::new(
                            1.5_f32,
                            Color32::from_rgba_unmultiplied(104, 199, 240, alpha(190.0 * intro_alpha)),
                        ),
                    );
                    painter.text(
                        egui::pos2(center.x, intro_center.y + 26.0),
                        egui::Align2::CENTER_CENTER,
                        "INITIALIZING VOICE ENGINE",
                        egui::FontId::proportional(11.5),
                        Color32::from_rgba_unmultiplied(104, 199, 240, alpha(220.0 * intro_alpha)),
                    );
                }

                // Act 2 & 3: Smooth transition into the full FreeDive Linux Edition thumbnail
                let logo_y = center.y - 68.0 - (1.0 - thumb_t) * 28.0;
                let logo_center = egui::pos2(center.x, logo_y);
                if thumb_t > 0.01 {
                    let halo_r1 = 114.0 + pulse * 10.0;
                    let halo_r2 = 134.0 + (1.0 - pulse) * 14.0;
                    painter.circle_stroke(
                        logo_center,
                        halo_r1,
                        egui::Stroke::new(
                            1.5_f32,
                            Color32::from_rgba_unmultiplied(104, 199, 240, alpha(90.0 * thumb_t)),
                        ),
                    );
                    painter.circle_stroke(
                        logo_center,
                        halo_r2,
                        egui::Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(75, 158, 200, alpha(55.0 * thumb_t)),
                        ),
                    );

                    let logo_size = 186.0 + thumb_t * 28.0;
                    let logo_rect = egui::Rect::from_center_size(logo_center, Vec2::splat(logo_size));
                    painter.image(
                        self.textures.splash_logo.id(),
                        logo_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::from_rgba_unmultiplied(255, 255, 255, alpha(255.0 * thumb_t)),
                    );

                    let title_y = logo_rect.bottom() + 18.0;
                    painter.text(
                        egui::pos2(center.x, title_y),
                        egui::Align2::CENTER_TOP,
                        "FreeDive",
                        egui::FontId::proportional(26.0),
                        Color32::from_rgba_unmultiplied(226, 236, 245, alpha(255.0 * title_t)),
                    );
                    painter.text(
                        egui::pos2(center.x, title_y + 32.0),
                        egui::Align2::CENTER_TOP,
                        format!("LINUX EDITION  ·  {VERSION_TAG}"),
                        egui::FontId::proportional(11.5),
                        Color32::from_rgba_unmultiplied(104, 199, 240, alpha(210.0 * title_t)),
                    );
                }

                // Bottom live subsystem warm-up deck (visible throughout all 10s).
                // Ready for future intro video playback in assets/theme/intro.mp4 while these warm up.
                let dock_y = (center.y + 152.0).min(rect.bottom() - 96.0);
                let stt_chip = match self.stt_engine.as_str() {
                    "tinyasr" => "TinyASR STT",
                    "sensevoice" => "SenseVoice STT",
                    "moonshine_v2" => "Moonshine STT",
                    "whisper_small_en" => "Whisper STT",
                    "hex_local" => "Hex STT",
                    "auto" => "Auto STT",
                    _ => "Parakeet STT",
                };
                let chips = [
                    ("PipeWire", self.pw_ready),
                    ("Voice Brain", self.brain_ready),
                    (stt_chip, self.stt_ready),
                    ("RapidOCR", self.ocr_ready),
                ];
                let chip_w = 102.0_f32;
                let chip_gap = 8.0_f32;
                let total_chips_w = chip_w * 4.0 + chip_gap * 3.0;
                let start_x = center.x - total_chips_w * 0.5;
                for (idx, &(label, ok)) in chips.iter().enumerate() {
                    let cr = egui::Rect::from_min_size(
                        egui::pos2(start_x + idx as f32 * (chip_w + chip_gap), dock_y),
                        Vec2::new(chip_w, 24.0),
                    );
                    let fill = if ok {
                        Color32::from_rgba_unmultiplied(18, 42, 38, alpha(220.0))
                    } else {
                        Color32::from_rgba_unmultiplied(16, 23, 34, alpha(210.0))
                    };
                    let stroke_col = if ok {
                        Color32::from_rgba_unmultiplied(111, 214, 168, alpha(160.0))
                    } else {
                        Color32::from_rgba_unmultiplied(35, 51, 72, alpha(210.0))
                    };
                    painter.rect_filled(cr, 8.0, fill);
                    painter.rect_stroke(
                        cr,
                        8.0,
                        egui::Stroke::new(1.0_f32, stroke_col),
                        egui::StrokeKind::Middle,
                    );
                    let dot_col = if ok {
                        Color32::from_rgba_unmultiplied(111, 214, 168, alpha(245.0))
                    } else {
                        Color32::from_rgba_unmultiplied(104, 199, 240, alpha(120.0 + 100.0 * pulse))
                    };
                    painter.circle_filled(egui::pos2(cr.left() + 12.0, cr.center().y), 3.2, dot_col);
                    painter.text(
                        egui::pos2(cr.left() + 21.0, cr.center().y),
                        egui::Align2::LEFT_CENTER,
                        label,
                        egui::FontId::proportional(11.0),
                        Color32::from_rgba_unmultiplied(226, 236, 245, alpha(if ok { 245.0 } else { 175.0 })),
                    );
                }

                // Slim blended progress bar + live stage label
                let bar_w = total_chips_w;
                let bar_rect = egui::Rect::from_center_size(egui::pos2(center.x, dock_y + 40.0), Vec2::new(bar_w, 4.0));
                painter.rect_filled(bar_rect, 2.0, Color32::from_rgba_unmultiplied(35, 51, 72, alpha(200.0)));
                let visual_progress = (p * 0.65 + self.prewarm_pct * 0.35).clamp(0.04, 1.0);
                let fill_rect = egui::Rect::from_min_size(bar_rect.min, Vec2::new(bar_w * visual_progress, 4.0));
                let bar_col = if self.stt_ready && self.brain_ready {
                    Color32::from_rgba_unmultiplied(111, 214, 168, alpha(240.0))
                } else {
                    Color32::from_rgba_unmultiplied(104, 199, 240, alpha(235.0))
                };
                painter.rect_filled(fill_rect, 2.0, bar_col);

                painter.text(
                    egui::pos2(center.x, dock_y + 52.0),
                    egui::Align2::CENTER_TOP,
                    &self.prewarm_label,
                    egui::FontId::proportional(11.5),
                    Color32::from_rgba_unmultiplied(142, 163, 184, alpha(215.0)),
                );
                painter.text(
                    egui::pos2(center.x, rect.bottom() - 22.0),
                    egui::Align2::CENTER_BOTTOM,
                    "Click or press Space to skip",
                    egui::FontId::proportional(10.5),
                    Color32::from_rgba_unmultiplied(142, 163, 184, alpha(115.0)),
                );
            });
    }

    fn draw_nav_rail(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.add(egui::Image::new((self.textures.emblem.id(), Vec2::splat(40.0))));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new("FreeDive").size(18.5).strong().color(lunar::color(TEXT_MAIN)));
                ui.label(RichText::new("LINUX EDITION").size(10.0).strong().color(lunar::color(SKY_SOFT)));
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new(VERSION_TAG).size(11.0).color(lunar::color(MUTED)));
        ui.add_space(8.0);
        let (div_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter().line_segment(
            [div_rect.left_center(), div_rect.right_center()],
            egui::Stroke::new(1.0_f32, lunar::color(BORDER)),
        );
        ui.add_space(10.0);

        for &(tab, label) in NAV_TABS {
            let selected = self.page == tab;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), egui::Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let bg = if selected {
                lunar::color(SKY_TINT)
            } else if resp.hovered() {
                lunar::color(PANEL)
            } else {
                Color32::TRANSPARENT
            };
            let painter = ui.painter();
            painter.rect_filled(rect, 10.0, bg);
            if selected {
                painter.rect_stroke(
                    rect,
                    10.0,
                    egui::Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(104, 199, 240, 72)),
                    egui::StrokeKind::Inside,
                );
                let bar =
                    egui::Rect::from_min_size(egui::pos2(rect.left() + 3.0, rect.top() + 9.0), Vec2::new(3.0, 20.0));
                painter.rect_filled(bar, 1.5, lunar::color(SKY));
            }
            let text_col = if selected { lunar::color(SKY) } else { lunar::color(TEXT_MAIN) };
            let icon_tint = if selected {
                Color32::WHITE
            } else {
                Color32::from_rgba_unmultiplied(210, 224, 240, 210)
            };
            let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(18.0));
            painter.image(
                self.icon_id(icon_for_tab(tab)),
                icon_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                icon_tint,
            );
            painter.text(
                egui::pos2(rect.left() + 36.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(14.0),
                text_col,
            );
            if resp.clicked() {
                self.select_tab(tab);
            }
            ui.add_space(2.0);
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(4.0);
            let active = self.session.is_some();
            if active {
                if ui
                    .add_sized(
                        Vec2::new(ui.available_width(), 34.0),
                        compact_danger_btn("Stop session"),
                    )
                    .clicked()
                    && !self.stopping
                {
                    self.control("stop");
                }
            } else if ui
                .add_enabled(
                    self.initialized && self.workers.is_empty(),
                    primary("Start voice").min_size(Vec2::new(ui.available_width(), 34.0)),
                )
                .clicked()
            {
                self.launch_voice();
            }
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(lunar::color(SUBCARD))
                .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER)))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(11, 9))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    // Force top-down inside the bottom-up rail so state always sits above model name
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        let (dot_col, state_label) = if self.recording {
                            (lunar::color(SKY), "Recording")
                        } else if self.ready {
                            (lunar::color(OK_MINT), "Live")
                        } else if active {
                            (lunar::color(SKY_SOFT), "Connecting")
                        } else if self.standby.is_some() && self.brain_ready {
                            (lunar::color(OK_MINT), "Hot standby")
                        } else if self.standby.is_some() {
                            (lunar::color(SKY_SOFT), "Warming up")
                        } else {
                            (lunar::color(MUTED), "Idle")
                        };
                        ui.horizontal(|ui| {
                            let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                            ui.painter().circle_filled(dot_rect.center(), 4.0, dot_col);
                            ui.label(RichText::new(state_label).size(12.5).strong().color(lunar::color(TEXT_MAIN)));
                        });
                        let model_short = if self.model.trim().is_empty() {
                            self.provider.as_str()
                        } else {
                            self.model.as_str()
                        };
                        ui.label(RichText::new(model_short).size(11.5).color(lunar::color(MUTED)));
                    });
                });
        });
    }
}

impl eframe::App for Dashboard {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll();
        if !self.splash_done {
            self.render_splash(ctx);
            if !self.splash_done {
                ctx.request_repaint_after(Duration::from_millis(33));
            }
            return;
        }
        if self.wizard.open {
            self.render_wizard(ctx);
            return;
        }
        // Global keyboard shortcuts (never steal input while a text box has focus)
        if !ctx.wants_keyboard_input() {
            let (tab_shortcut, save_shortcut, esc_pressed) = ctx.input(|i| {
                let ctrl = i.modifiers.ctrl;
                let tab = if ctrl && i.key_pressed(egui::Key::Num1) {
                    Some(Tab::Dashboard)
                } else if ctrl && i.key_pressed(egui::Key::Num2) {
                    Some(Tab::Models)
                } else if ctrl && i.key_pressed(egui::Key::Num3) {
                    Some(Tab::Voice)
                } else if ctrl && i.key_pressed(egui::Key::Num4) {
                    Some(Tab::Saved)
                } else if ctrl && i.key_pressed(egui::Key::Num6) {
                    Some(Tab::Lunar)
                } else if ctrl && i.key_pressed(egui::Key::Num5) {
                    Some(Tab::Settings)
                } else {
                    None
                };
                (
                    tab,
                    ctrl && i.key_pressed(egui::Key::S),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            if let Some(tab) = tab_shortcut {
                self.select_tab(tab);
            }
            if save_shortcut
                && self.session.is_none()
                && self.workers.is_empty()
                && matches!(self.page, Tab::Voice | Tab::Settings)
            {
                self.request("settings");
            }
            if esc_pressed && !self.error.is_empty() {
                self.error.clear();
            }
        }

        // Potato-PC friendly scheduling: 0% CPU when idle, gentle tick only when active or warming
        if self.session.is_some() {
            ctx.request_repaint_after(Duration::from_millis(125));
        } else if !self.workers.is_empty() || self.overlay_testing || (self.standby.is_some() && !self.stt_ready) {
            ctx.request_repaint_after(Duration::from_millis(150));
        } else if self.saved.copied_feedback.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        if self.lunar.enabled {
            self.lunar_shell(ctx);
            return;
        }

        let wide = ctx.screen_rect().width() >= 720.0;
        if wide {
            egui::SidePanel::left("nav_rail")
                .resizable(false)
                .exact_width(214.0)
                .frame(
                    egui::Frame::new()
                        .fill(lunar::color(BG_RAIL))
                        .inner_margin(egui::Margin::symmetric(14, 16))
                        .stroke(egui::Stroke::new(1.0_f32, lunar::color(BORDER))),
                )
                .show(ctx, |ui| self.draw_nav_rail(ui));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(lunar::color(BG_DEEP)).inner_margin(20))
            .show(ctx, |ui| {
                if !wide {
                    ui.horizontal(|ui| {
                        ui.add(egui::Image::new((self.textures.emblem.id(), Vec2::splat(28.0))));
                        ui.label(RichText::new("FreeDive").size(18.0).strong().color(lunar::color(TEXT_MAIN)));
                        ui.label(RichText::new(VERSION_TAG).size(11.5).color(lunar::color(MUTED)));
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for &(tab, label) in NAV_TABS {
                            let selected = self.page == tab;
                            let btn =
                                egui::Button::new(RichText::new(label).color(if selected { lunar::color(SKY) } else { lunar::color(TEXT_MAIN) }))
                                    .fill(if selected { lunar::color(SKY_TINT) } else { lunar::color(PANEL) })
                                    .stroke(egui::Stroke::new(1.0_f32, if selected { lunar::color(SKY_SOFT) } else { lunar::color(BORDER) }))
                                    .corner_radius(9.0);
                            if ui.add(btn).clicked() {
                                self.select_tab(tab);
                            }
                        }
                    });
                    ui.add_space(6.0);
                }
                let page_title = match self.page {
                    Tab::Dashboard => "Dashboard",
                    Tab::Models => "Models & keys",
                    Tab::Voice => "Voice & input",
                    Tab::Saved => "Saved",
                    Tab::Reports => "Reports",
                    Tab::Settings => "Settings",
                    Tab::Lunar => "Appearance",
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(page_title).size(21.0).strong().color(lunar::color(TEXT_MAIN)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !self.status.is_empty() {
                            status_pill(ui, &self.status, lunar::color(MUTED), lunar::color(SUBCARD));
                        }
                        if self.session.is_none() && self.standby.is_some() && self.brain_ready {
                            status_pill(
                                ui,
                                if self.stt_ready { "Engine hot" } else { "Warming STT" },
                                if self.stt_ready { lunar::color(OK_MINT) } else { lunar::color(SKY) },
                                lunar::color(SUBCARD),
                            );
                        }
                    });
                });
                if !self.error.is_empty() {
                    ui.add_space(6.0);
                    let mut dismiss_error = false;
                    egui::Frame::new()
                        .fill(lunar::color(Color32::from_rgb(56, 26, 30)))
                        .stroke(egui::Stroke::new(1.0_f32, lunar::color(Color32::from_rgb(120, 54, 60))))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let close_btn =
                                        egui::Button::new(RichText::new("×").size(15.0).strong().color(lunar::color(ERR_SOFT)))
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(egui::Stroke::NONE);
                                    if ui
                                        .add(close_btn)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        dismiss_error = true;
                                    }
                                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(&self.error).size(13.0).color(lunar::color(ERR_SOFT)));
                                    });
                                });
                            });
                        });
                    if dismiss_error {
                        self.error.clear();
                    }
                }
                ui.add_space(8.0);
                egui::ScrollArea::vertical().show(ui, |ui| match self.page {
                    Tab::Lunar => self.lunar_preview(ui),
                    Tab::Dashboard => self.controls(ui),
                    Tab::Saved => self.saved_tab(ui),
                    Tab::Reports => self.reports_tab(ui),
                    Tab::Models | Tab::Voice | Tab::Settings => {
                        if self.session.is_some() {
                            ui.colored_label(lunar::color(MUTED), "Stop voice control to change settings.");
                        }
                        ui.add_enabled_ui(self.session.is_none(), |ui| match self.page {
                            Tab::Models => self.providers(ui),
                            Tab::Voice => self.audio(ui),
                            Tab::Settings => self.settings_tab(ui),
                            _ => {}
                        });
                        ui.add_space(8.0);
                        ui.collapsing(RichText::new("Live diagnostics").color(lunar::color(MUTED)), |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(180.)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    for line in &self.logs {
                                        ui.monospace(RichText::new(line).size(12.0).color(lunar::color(MUTED)));
                                    }
                                });
                        });
                    }
                });
            });
    }
}

fn shutdown_child(mut child: Child, timeout: Duration) {
    drop(child.stdin.take());
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        self.control("stop");
        self.stop_standby();
        self.cancel_local_download();
        self.stop_local_server();
        if let Some(helper) = self.session.take() {
            shutdown_child(helper.child, Duration::from_millis(1500));
        }
        for mut worker in self.workers.drain(..) {
            let _ = worker.child.kill();
            let _ = worker.child.wait();
        }
    }
}

fn main() -> eframe::Result {
    #[cfg(debug_assertions)]
    if std::env::args().any(|arg| arg == "--lunar-ui-capture") {
        lunar::capture_preview();
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([920., 680.])
            .with_min_inner_size([620., 500.])
            .with_app_id("freedive")
            .with_icon(egui::IconData {
                rgba: EMBLEM_RGBA.to_vec(),
                width: 64,
                height: 64,
            }),
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        ..Default::default()
    };
    eframe::run_native(
        "FreeDive",
        options,
        Box::new(|cc| Ok(Box::new(Dashboard::new(&cc.egui_ctx)))),
    )
}
