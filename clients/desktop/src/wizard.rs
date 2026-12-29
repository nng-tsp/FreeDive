//! First-run Setup Wizard & Categorized Ollama Model Picker.
//!
//! Styled directly in FreeDive's active Lunar dark theme palette (zero loud
//! neon clutter, clickable cards, instant Linux PC hardware scan).

use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};
use serde_json::json;

use crate::{Dashboard, HUD_POSITIONS, lunar, provider_catalog};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WizardAiMode {
    Cloud,
    Local,
}

pub(crate) struct WizardState {
    pub(crate) open: bool,
    pub(crate) step: usize,
    pub(crate) ai_mode: WizardAiMode,
    pub(crate) ollama_cat: String,
    pub(crate) ollama_search: String,
    pub(crate) browse_all_ollama: bool,
}

impl Default for WizardState {
    fn default() -> Self {
        Self {
            open: false,
            step: 0,
            ai_mode: WizardAiMode::Cloud,
            ollama_cat: "Best for PC".into(),
            ollama_search: String::new(),
            browse_all_ollama: false,
        }
    }
}

/// Instant (<1 ms) Linux `/proc/meminfo` & `/proc/cpuinfo` fallback so the
/// Setup Wizard never shows "Scanning..." or "Unknown PC" while Python warms.
fn detect_linux_hw_instant() -> Option<(String, bool, f64, f64)> {
    let mem = std::fs::read_to_string("/proc/meminfo").ok()?;
    let mut total_kb = 0.0_f64;
    let mut avail_kb = 0.0_f64;
    for line in mem.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next()?.parse::<f64>().ok()?;
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest.split_whitespace().next()?.parse::<f64>().ok()?;
        }
    }
    if total_kb <= 0.0 {
        return None;
    }
    let mut cpu = String::from("Linux CPU");
    let mut avx2 = false;
    if let Ok(info) = std::fs::read_to_string("/proc/cpuinfo") {
        for line in info.lines() {
            if cpu == "Linux CPU"
                && let Some(rest) = line.strip_prefix("model name")
                && let Some((_, val)) = rest.split_once(':')
            {
                let v = val.trim();
                if !v.is_empty() {
                    cpu = v.to_owned();
                }
            }
            if !avx2 && line.starts_with("flags") && line.contains("avx2") {
                avx2 = true;
            }
        }
    }
    Some((cpu, avx2, total_kb / (1024.0 * 1024.0), avail_kb / (1024.0 * 1024.0)))
}

fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(10.0).strong().color(lunar::accent()));
}

fn primary_btn(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.5).strong().color(lunar::background()))
        .fill(lunar::accent())
        .stroke(Stroke::NONE)
        .corner_radius(8)
        .min_size(Vec2::new(108.0, 34.0))
}

fn subtle_btn(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(12.0).color(lunar::ink()))
        .fill(lunar::surface())
        .stroke(Stroke::new(1.0_f32, lunar::line()))
        .corner_radius(8)
        .min_size(Vec2::new(82.0, 34.0))
}

fn compact_btn(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).size(11.0).color(lunar::ink()))
        .fill(lunar::surface())
        .stroke(Stroke::new(1.0_f32, lunar::line()))
        .corner_radius(6)
        .min_size(Vec2::new(52.0, 24.0))
}

fn pc_speed_label(m: &provider_catalog::OllamaModelEntry, ram: f32, vram: f32) -> &'static str {
    if vram >= m.min_vram_gb {
        "Fast on GPU (~1–2s/step)"
    } else if ram >= m.min_ram_gb * 1.25 {
        if m.size_gb <= 4.2 {
            "Moderate on CPU (~4–7s/step)"
        } else {
            "Slow on CPU (~8–15s/step)"
        }
    } else if ram >= m.min_ram_gb {
        "Tight on RAM (slow on CPU)"
    } else {
        "Too large for this PC"
    }
}

/// Sleek clickable card matching Lunar UI's Quick Start tiles (no nested boxes).
fn clickable_card(
    ui: &mut egui::Ui,
    selected: bool,
    title: &str,
    tag: Option<&str>,
    subtitle: &str,
) -> bool {
    let fill = if selected { lunar::tint() } else { lunar::surface() };
    let stroke_col = if selected { lunar::accent() } else { lunar::line() };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, stroke_col))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(13.0).strong().color(lunar::ink()));
                if let Some(t) = tag {
                    ui.label(RichText::new(format!("·  {t}")).size(11.0).color(lunar::accent()));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if selected {
                        ui.label(RichText::new("Active").size(10.5).strong().color(lunar::accent()));
                    }
                });
            });
            ui.add_space(3.0);
            ui.label(RichText::new(subtitle).size(11.5).color(lunar::dim()));
        })
        .response;
    let click = ui.interact(resp.rect, resp.id.with("card_click"), Sense::click());
    if click.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    click.clicked()
}

impl Dashboard {
    fn ensure_hw_scanned(&mut self) {
        if !self.local_hw.loaded
            && let Some((cpu, avx2, ram_total, ram_avail)) = detect_linux_hw_instant()
        {
            self.local_hw.loaded = true;
            self.local_hw.cpu_model = cpu;
            self.local_hw.avx2 = avx2;
            self.local_hw.ram_total_gb = ram_total;
            self.local_hw.ram_available_gb = ram_avail;
            if self.local_hw.gpu_name.is_empty() {
                self.local_hw.gpu_name = "CPU-only".into();
            }
        }
    }

    pub(crate) fn open_wizard(&mut self) {
        self.ensure_hw_scanned();
        self.wizard.open = true;
        self.wizard.step = 0;
        self.wizard.ai_mode = if matches!(self.provider.as_str(), "ollama" | "embedded_local" | "lmstudio" | "vllm") {
            WizardAiMode::Local
        } else {
            WizardAiMode::Cloud
        };
        self.local_request("local_status", json!({}));
    }

    fn finish_wizard(&mut self) {
        self.onboarding_done = true;
        self.wizard.open = false;
        self.request("settings");
        self.status = "Setup complete — click Launch voice whenever you're ready.".into();
    }

    pub(crate) fn render_wizard(&mut self, ctx: &egui::Context) {
        self.ensure_hw_scanned();
        let _palette = self.enter_active_palette();

        // Clean top header bar (mirrors Lunar's top bar)
        egui::TopBottomPanel::top("wizard_top_bar")
            .frame(
                egui::Frame::new()
                    .fill(lunar::background())
                    .inner_margin(egui::Margin::symmetric(28, 16)),
            )
            .show(ctx, |ui| {
                lunar::apply_style(ui);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("FREEDIVE").size(15.0).strong().color(lunar::ink()));
                    ui.label(RichText::new("SETUP").size(10.5).strong().color(lunar::accent()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let skip = egui::Button::new(RichText::new("Skip setup").size(12.0).color(lunar::dim()))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE);
                        if ui.add(skip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            self.onboarding_done = true;
                            self.wizard.open = false;
                            self.request("settings");
                        }
                    });
                });
            });

        // Clean bottom navigation bar (always reachable, zero awkward floating)
        egui::TopBottomPanel::bottom("wizard_bottom_bar")
            .frame(
                egui::Frame::new()
                    .fill(lunar::background())
                    .stroke(Stroke::new(1.0_f32, lunar::line()))
                    .inner_margin(egui::Margin::symmetric(28, 14)),
            )
            .show(ctx, |ui| {
                lunar::apply_style(ui);
                let max_w = ui.available_width().min(820.0);
                ui.vertical_centered(|ui| {
                    ui.set_max_width(max_w);
                    ui.horizontal(|ui| {
                        if self.wizard.step > 0 && ui.add(subtle_btn("Back")).clicked() {
                            self.wizard.step -= 1;
                        } else {
                            ui.label(
                                RichText::new(format!("Step {} of 4", self.wizard.step + 1))
                                    .size(11.5)
                                    .color(lunar::dim()),
                            );
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if self.wizard.step < 3 {
                                if ui.add(primary_btn("Continue")).clicked() {
                                    self.wizard.step += 1;
                                    if self.wizard.step == 1 && self.provider == "ollama" && self.models.is_empty() {
                                        self.request("catalog");
                                    }
                                }
                            } else if ui.add(primary_btn("Finish & Launch")).clicked() {
                                self.finish_wizard();
                            }
                        });
                    });
                });
            });

        // Main content with full-width ScrollArea (no vertical line cutting through cards!)
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(lunar::background()).inner_margin(egui::Margin::symmetric(28, 10)))
            .show(ctx, |ui| {
                lunar::apply_style(ui);
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let max_w = ui.available_width().min(820.0);
                    ui.vertical_centered(|ui| {
                        ui.set_max_width(max_w);
                        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                            self.render_step_tabs(ui);
                            ui.add_space(16.0);
                            match self.wizard.step {
                                0 => self.wizard_step_pc_ui(ui),
                                1 => self.wizard_step_ai(ui),
                                2 => self.wizard_step_speech(ui),
                                _ => self.wizard_step_voice(ui),
                            }
                            ui.add_space(20.0);
                        });
                    });
                });
            });
    }

    fn render_step_tabs(&mut self, ui: &mut egui::Ui) {
        let steps = ["01  PC & Interface", "02  AI Brain", "03  Speech Engine", "04  Voice & Mic"];
        ui.columns(4, |cols| {
            for (idx, label) in steps.iter().enumerate() {
                let active = self.wizard.step == idx;
                let done = idx < self.wizard.step;
                let fill = if active { lunar::tint() } else { lunar::surface() };
                let border = if active { lunar::accent() } else { lunar::line() };
                let text_col = if active {
                    lunar::ink()
                } else if done {
                    lunar::accent()
                } else {
                    lunar::dim()
                };
                let btn = egui::Button::new(RichText::new(*label).size(11.5).strong().color(text_col))
                    .fill(fill)
                    .stroke(Stroke::new(1.0_f32, border))
                    .corner_radius(8)
                    .min_size(Vec2::new(cols[idx].available_width(), 32.0));
                if cols[idx].add(btn).clicked() {
                    self.wizard.step = idx;
                }
            }
        });
    }

    fn pc_recommendation_summary(&self) -> (&'static str, String) {
        let ram = self.local_hw.ram_total_gb as f32;
        let vram = self.local_hw.vram_gb as f32;
        let rec_ollama = provider_catalog::recommend_ollama_tag(ram, vram);
        if vram >= 8.0 {
            (
                "GPU ACCELERATED",
                format!(
                    "{:.0} GB VRAM · {:.0} GB RAM — runs local vision ({rec_ollama}) fast, or Cloud AI with any speech engine.",
                    vram, ram
                ),
            )
        } else if ram >= 12.0 {
            (
                "BALANCED CPU",
                format!(
                    "{:.1} GB RAM (CPU-only) — Cloud AI is fastest; for offline AI we recommend {rec_ollama} with TinyASR.",
                    ram
                ),
            )
        } else {
            (
                "LIGHTWEIGHT PC",
                format!(
                    "{:.1} GB RAM — Cloud AI (or {rec_ollama}) + TinyASR (~30 MB, ~45 MB RAM) gives instant startup.",
                    ram
                ),
            )
        }
    }

    fn wizard_step_pc_ui(&mut self, ui: &mut egui::Ui) {
        // Hero card mirroring Lunar's Overview hero
        let (tier, summary) = self.pc_recommendation_summary();
        let hero_resp = egui::Frame::new()
            .fill(lunar::surface())
            .stroke(Stroke::new(1.0_f32, lunar::line()))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(20, 18))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    eyebrow(ui, tier);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let rescan = egui::Button::new(RichText::new("Re-scan").size(11.0).color(lunar::dim()))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0_f32, lunar::line()))
                            .corner_radius(6);
                        if ui.add(rescan).clicked() {
                            self.local_request("local_status", json!({}));
                        }
                    });
                });
                ui.add_space(4.0);
                ui.label(RichText::new("Your PC is ready for FreeDive").size(20.0).strong().color(lunar::ink()));
                ui.add_space(2.0);
                ui.label(RichText::new(&summary).size(12.5).color(lunar::dim()));
                ui.add_space(14.0);

                let gpu_txt = if self.local_hw.vram_gb > 0.0 {
                    format!("{} ({:.1} GB VRAM)", self.local_hw.gpu_name, self.local_hw.vram_gb)
                } else {
                    "CPU-only (no discrete GPU)".into()
                };
                let avx = if self.local_hw.avx2 { "AVX2" } else { "Standard" };
                ui.columns(3, |cols| {
                    cols[0].label(RichText::new("PROCESSOR").size(9.5).strong().color(lunar::dim()));
                    cols[0].label(
                        RichText::new(format!("{} · {avx}", self.local_hw.cpu_model))
                            .size(12.0)
                            .color(lunar::ink()),
                    );
                    cols[1].label(RichText::new("MEMORY").size(9.5).strong().color(lunar::dim()));
                    cols[1].label(
                        RichText::new(format!(
                            "{:.1} GB free of {:.1} GB",
                            self.local_hw.ram_available_gb, self.local_hw.ram_total_gb
                        ))
                        .size(12.0)
                        .color(lunar::ink()),
                    );
                    cols[2].label(RichText::new("GRAPHICS & AUDIO").size(9.5).strong().color(lunar::dim()));
                    cols[2].label(
                        RichText::new(format!("{} · {} mic(s)", gpu_txt, self.devices.len()))
                            .size(12.0)
                            .color(lunar::ink()),
                    );
                });
            })
            .response;
        // Subtle Lunar accent top bar on hero card
        ui.painter().line_segment(
            [
                hero_resp.rect.left_top() + Vec2::new(18.0, 0.0),
                hero_resp.rect.left_top() + Vec2::new(130.0, 0.0),
            ],
            Stroke::new(2.0_f32, lunar::accent()),
        );

        ui.add_space(18.0);
        eyebrow(ui, "INTERFACE STYLE");
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            let lunar_on = self.lunar.enabled;
            if clickable_card(
                &mut cols[0],
                lunar_on,
                "Lunar UI",
                Some("Recommended"),
                "Minimal dark dashboard with sleek drawers and 60+ custom themes.",
            ) {
                self.switch_lunar(true);
            }
            if clickable_card(
                &mut cols[1],
                !lunar_on,
                "Classic UI",
                None,
                "Traditional sidebar layout with all controls immediately visible.",
            ) {
                self.switch_lunar(false);
            }
        });
    }

    fn wizard_step_ai(&mut self, ui: &mut egui::Ui) {
        eyebrow(ui, "AI BRAIN");
        ui.add_space(4.0);
        ui.label(RichText::new("How should FreeDive think?").size(18.0).strong().color(lunar::ink()));
        ui.label(
            RichText::new("Cloud AI is fastest and has free tiers. Local AI runs 100% offline on your machine.")
                .size(12.0)
                .color(lunar::dim()),
        );
        ui.add_space(12.0);

        let local_con = if self.local_hw.vram_gb >= 6.0 {
            format!(
                "100% private & free offline. Fast on your {:.0} GB GPU (~1–2s/step).\nCon: Uses GPU VRAM while running.",
                self.local_hw.vram_gb
            )
        } else {
            "100% private & free offline — zero API keys.\nCon: Slower on CPU-only (~4–7s/step) and less accurate than top Cloud models.".into()
        };

        ui.columns(2, |cols| {
            let is_cloud = self.wizard.ai_mode == WizardAiMode::Cloud;
            if clickable_card(
                &mut cols[0],
                is_cloud,
                "Cloud AI",
                Some("Fastest · ~1s/step"),
                "Best accuracy & free tiers (Gemini, ChatGPT, OpenRouter, Groq).\nCon: Requires internet and an account or API key.",
            ) {
                self.wizard.ai_mode = WizardAiMode::Cloud;
                if matches!(self.provider.as_str(), "ollama" | "embedded_local" | "lmstudio" | "vllm") {
                    self.provider = "gemini".into();
                    self.model = "gemini-2.5-flash".into();
                    self.url = provider_catalog::default_base_url("gemini").into();
                }
            }
            if clickable_card(
                &mut cols[1],
                !is_cloud,
                "Local AI",
                Some("100% Offline"),
                &local_con,
            ) {
                self.wizard.ai_mode = WizardAiMode::Local;
                if !matches!(self.provider.as_str(), "ollama" | "embedded_local") {
                    self.provider = "ollama".into();
                    self.url = provider_catalog::default_base_url("ollama").into();
                    self.model = provider_catalog::recommend_ollama_tag(
                        self.local_hw.ram_total_gb as f32,
                        self.local_hw.vram_gb as f32,
                    )
                    .into();
                    self.request("catalog");
                }
            }
        });

        ui.add_space(14.0);

        if self.wizard.ai_mode == WizardAiMode::Cloud {
            eyebrow(ui, "SELECT PROVIDER");
            ui.add_space(6.0);
            let cloud_picks: &[(&str, &str, &str, &str)] = &[
                ("gemini", "Google Gemini", "gemini-2.5-flash", "Free tier · Great vision"),
                ("chatgpt", "ChatGPT (Codex)", "gpt-5.4-mini", "Sign in with ChatGPT"),
                ("openrouter", "OpenRouter", "openrouter/free", "Free vision models"),
                ("groq", "Groq", "meta-llama/llama-4-scout-17b-16e-instruct", "Ultra-fast cloud"),
                ("openai", "OpenAI API", "gpt-4.1-mini", "Direct API key"),
                ("anthropic", "Anthropic Claude", "claude-sonnet-4-20250514", "Top desktop reasoning"),
            ];
            for row in cloud_picks.chunks(3) {
                ui.columns(3, |cols| {
                    for (col, &(id, name, def_model, note)) in cols.iter_mut().zip(row) {
                        if clickable_card(col, self.provider == id, name, None, note) {
                            self.provider = id.into();
                            self.model = def_model.into();
                            self.url = provider_catalog::default_base_url(id).into();
                            self.request("load");
                        }
                    }
                });
                ui.add_space(8.0);
            }

            ui.add_space(6.0);
            egui::Frame::new()
                .fill(lunar::surface())
                .stroke(Stroke::new(1.0_f32, lunar::line()))
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    if self.provider == "chatgpt" {
                        let signed_in = self.codex_status == "chatgpt";
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(if signed_in {
                                    "Signed in with ChatGPT (Codex)"
                                } else {
                                    "Sign in with your ChatGPT account to continue"
                                })
                                .size(12.5)
                                .color(if signed_in { lunar::accent() } else { lunar::ink() }),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(subtle_btn(if signed_in { "Re-sign in" } else { "Sign in" })).clicked() {
                                    self.request("codex_login");
                                }
                            });
                        });
                    } else {
                        ui.label(
                            RichText::new(format!("API key for {} (optional — stored in your Linux keyring)", self.provider))
                                .size(11.5)
                                .color(lunar::dim()),
                        );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.key)
                                    .password(true)
                                    .hint_text("Paste API key…")
                                    .desired_width(420.0),
                            );
                            if ui.add_enabled(!self.key.trim().is_empty(), subtle_btn("Save key")).clicked() {
                                self.request("save");
                            }
                        });
                    }
                });
        } else {
            ui.horizontal(|ui| {
                let is_ollama = self.provider == "ollama";
                let is_emb = self.provider == "embedded_local";
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Ollama (Full Library)")
                                .size(12.0)
                                .strong()
                                .color(if is_ollama { lunar::background() } else { lunar::ink() }),
                        )
                        .fill(if is_ollama { lunar::accent() } else { lunar::surface() })
                        .stroke(Stroke::new(1.0_f32, if is_ollama { lunar::accent() } else { lunar::line() }))
                        .corner_radius(8),
                    )
                    .clicked()
                {
                    self.provider = "ollama".into();
                    self.url = provider_catalog::default_base_url("ollama").into();
                    if self.model.trim().is_empty() {
                        self.model = provider_catalog::recommend_ollama_tag(
                            self.local_hw.ram_total_gb as f32,
                            self.local_hw.vram_gb as f32,
                        )
                        .into();
                    }
                    self.request("catalog");
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Built-in GGUF Engine")
                                .size(12.0)
                                .strong()
                                .color(if is_emb { lunar::background() } else { lunar::ink() }),
                        )
                        .fill(if is_emb { lunar::accent() } else { lunar::surface() })
                        .stroke(Stroke::new(1.0_f32, if is_emb { lunar::accent() } else { lunar::line() }))
                        .corner_radius(8),
                    )
                    .clicked()
                {
                    self.provider = "embedded_local".into();
                    self.url = provider_catalog::default_base_url("embedded_local").into();
                    if let Some(best) = self
                        .local_models
                        .iter()
                        .find(|m| m.badge.to_ascii_lowercase().contains("recommend"))
                        .or_else(|| self.local_models.first())
                    {
                        self.model = best.id.clone();
                    }
                }
            });
            ui.add_space(10.0);
            if self.provider == "ollama" {
                let ram = self.local_hw.ram_total_gb as f32;
                let vram = self.local_hw.vram_gb as f32;
                let rec_tag = provider_catalog::recommend_ollama_tag(ram, vram);
                if let Some(rec) = provider_catalog::OLLAMA_MODELS.iter().find(|m| m.tag == rec_tag) {
                    let is_sel = self.model.trim() == rec.tag;
                    let is_inst = self.models.iter().any(|t| t == rec.tag || t.starts_with(&format!("{}:", rec.tag)));
                    let speed = pc_speed_label(rec, ram, vram);
                    egui::Frame::new()
                        .fill(lunar::tint())
                        .stroke(Stroke::new(1.0_f32, lunar::accent()))
                        .corner_radius(10)
                        .inner_margin(egui::Margin::symmetric(16, 12))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    eyebrow(ui, "RECOMMENDED FOR YOUR PC");
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(format!("{}  ·  {:.1} GB  ·  {speed}", rec.label, rec.size_gb))
                                            .size(13.0)
                                            .strong()
                                            .color(lunar::ink()),
                                    );
                                    ui.label(RichText::new(rec.note).size(11.5).color(lunar::ink()));
                                    ui.label(RichText::new(format!("Con: {}", rec.con)).size(11.0).color(lunar::dim()));
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if !is_inst && !self.local_download.active && ui.add(compact_btn("Pull")).clicked() {
                                        self.model = rec.tag.into();
                                        let url = self.url.trim().to_owned();
                                        self.local_request("local_ollama_pull", json!({"model_id": rec.tag, "url": url}));
                                    }
                                    if !is_sel && ui.add(compact_btn("Use")).clicked() {
                                        self.model = rec.tag.into();
                                    } else if is_sel {
                                        ui.label(RichText::new("Active").size(11.0).strong().color(lunar::accent()));
                                    }
                                });
                            });
                        });
                }
                ui.add_space(8.0);
                let toggle_lbl = if self.wizard.browse_all_ollama {
                    "Hide full Ollama library"
                } else {
                    "Browse all Ollama models (38) by category"
                };
                if ui.add(subtle_btn(toggle_lbl)).clicked() {
                    self.wizard.browse_all_ollama = !self.wizard.browse_all_ollama;
                }
                if self.wizard.browse_all_ollama {
                    ui.add_space(8.0);
                    self.render_ollama_catalog(ui);
                }
            } else {
                let rec = self
                    .local_models
                    .iter()
                    .find(|m| m.badge.to_ascii_lowercase().contains("recommend"))
                    .or_else(|| self.local_models.first())
                    .cloned();
                egui::Frame::new()
                    .fill(lunar::surface())
                    .stroke(Stroke::new(1.0_f32, lunar::line()))
                    .corner_radius(10)
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if let Some(m) = rec {
                            eyebrow(ui, "RECOMMENDED BUILT-IN MODEL");
                            ui.label(RichText::new(&m.name).size(14.0).strong().color(lunar::ink()));
                            ui.label(RichText::new(&m.description).size(11.5).color(lunar::dim()));
                        } else {
                            ui.label(
                                RichText::new("Built-in llama-server engine will recommend the best vision GGUF under Models.")
                                    .size(12.0)
                                    .color(lunar::dim()),
                            );
                        }
                    });
            }
        }
    }

    fn wizard_step_speech(&mut self, ui: &mut egui::Ui) {
        eyebrow(ui, "SPEECH RECOGNITION");
        ui.add_space(4.0);
        ui.label(RichText::new("Pick your offline voice engine").size(18.0).strong().color(lunar::ink()));
        ui.label(
            RichText::new("Runs locally on your CPU. Downloaded once on first Launch — nothing leaves your PC.")
                .size(12.0)
                .color(lunar::dim()),
        );
        ui.add_space(12.0);

        let engines: &[(&str, &str, &str, &str)] = &[
            (
                "tinyasr",
                "TinyASR (INT4 Rust)",
                "30 MB · 75 langs",
                "Fastest 6-second setup, ~45 MB RAM, native custom-word biasing.",
            ),
            (
                "parakeet_v2",
                "Parakeet-TDT v2",
                "460 MB · Max English",
                "NVIDIA 0.6B English model — highest accuracy for dictation & noisy mics.",
            ),
            (
                "parakeet_v3",
                "Parakeet-TDT v3",
                "460 MB · 25 EU langs",
                "High-accuracy NVIDIA multilingual European speech recognition.",
            ),
            (
                "auto",
                "Auto Hybrid",
                "Smart fallback",
                "Uses your fastest cached engine first and falls back automatically.",
            ),
        ];

        for row in engines.chunks(2) {
            ui.columns(2, |cols| {
                for (col, &(id, name, tag, desc)) in cols.iter_mut().zip(row) {
                    if clickable_card(col, self.stt_engine == id, name, Some(tag), desc) {
                        self.stt_engine = id.into();
                    }
                }
            });
            ui.add_space(8.0);
        }

        ui.add_space(6.0);
        ui.checkbox(&mut self.stt_cleanup, "Remove filler words (um, uh) and stutters automatically");
    }

    fn wizard_step_voice(&mut self, ui: &mut egui::Ui) {
        eyebrow(ui, "VOICE MODE & MICROPHONE");
        ui.add_space(4.0);
        ui.label(RichText::new("How do you want to talk to FreeDive?").size(18.0).strong().color(lunar::ink()));
        ui.add_space(12.0);

        ui.columns(2, |cols| {
            let ptt = self.ptt;
            if clickable_card(
                &mut cols[0],
                ptt,
                "Push-to-Talk",
                Some("Recommended"),
                "Hold your shortcut key to speak — zero accidental triggers.",
            ) {
                self.ptt = true;
            }
            if clickable_card(
                &mut cols[1],
                !ptt,
                "Hands-Free (VAD)",
                None,
                "Always listening with automatic voice activity detection.",
            ) {
                self.ptt = false;
            }
        });

        ui.add_space(14.0);
        egui::Frame::new()
            .fill(lunar::surface())
            .stroke(Stroke::new(1.0_f32, lunar::line()))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                eyebrow(ui, "MICROPHONE & EXTRAS");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let cur_dev = if self.device.is_empty() {
                        "System default microphone".to_owned()
                    } else {
                        self.device.clone()
                    };
                    egui::ComboBox::from_id_salt("wizard_mic_select")
                        .width(340.0)
                        .selected_text(cur_dev)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.device, String::new(), "System default microphone");
                            for dev in &self.devices {
                                ui.selectable_value(&mut self.device, dev.clone(), dev);
                            }
                        });
                    if ui.add(subtle_btn("Refresh")).clicked() {
                        self.request("init");
                    }
                });
                ui.add_space(10.0);
                ui.checkbox(&mut self.mod_tts, "Speak responses aloud (Kokoro local TTS)");
                ui.checkbox(&mut self.mod_privacy_shield, "Privacy Shield — auto-pause when password fields are focused");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("HUD overlay position").size(12.0).color(lunar::dim()));
                    let active_hud = HUD_POSITIONS
                        .iter()
                        .find(|&&(id, _)| id == self.hud_position)
                        .map(|&(_, l)| l)
                        .unwrap_or("Top center");
                    egui::ComboBox::from_id_salt("wizard_hud_pos")
                        .width(180.0)
                        .selected_text(active_hud)
                        .show_ui(ui, |ui| {
                            for &(id, label) in HUD_POSITIONS {
                                ui.selectable_value(&mut self.hud_position, id.into(), label);
                            }
                        });
                });
            });
    }

    /// Clean, categorized Ollama model browser styled in Lunar's native dark palette.
    pub(crate) fn render_ollama_catalog(&mut self, ui: &mut egui::Ui) {
        self.ensure_hw_scanned();
        lunar::apply_style(ui);
        let ram = self.local_hw.ram_total_gb as f32;
        let vram = self.local_hw.vram_gb as f32;
        let rec_tag = provider_catalog::recommend_ollama_tag(ram, vram);

        // 1. Single clean row: 5 category tabs + search + refresh
        ui.horizontal_wrapped(|ui| {
            for &cat in provider_catalog::OLLAMA_CATEGORIES {
                let active = self.wizard.ollama_cat == cat;
                let btn = egui::Button::new(
                    RichText::new(cat)
                        .size(11.0)
                        .strong()
                        .color(if active { lunar::background() } else { lunar::dim() }),
                )
                .fill(if active { lunar::accent() } else { lunar::surface() })
                .stroke(Stroke::new(1.0_f32, if active { lunar::accent() } else { lunar::line() }))
                .corner_radius(6);
                if ui.add(btn).clicked() {
                    self.wizard.ollama_cat = cat.into();
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.wizard.ollama_search)
                    .hint_text("Search models…")
                    .desired_width(170.0),
            );
            if ui.add(compact_btn("Refresh")).clicked() {
                self.request("catalog");
            }
        });
        ui.add_space(8.0);

        let query = self.wizard.ollama_search.trim().to_lowercase();
        let cat = self.wizard.ollama_cat.clone();
        let installed_list = self.models.clone();

        egui::ScrollArea::vertical()
            .id_salt("ollama_catalog_scroll")
            .max_height(260.0)
            .show(ui, |ui| {
                if cat == "Installed" || cat == "All" {
                    let mut shown = false;
                    for tag in &installed_list {
                        let in_catalog = provider_catalog::OLLAMA_MODELS
                            .iter()
                            .any(|m| m.tag == tag || tag.starts_with(&format!("{}:", m.tag)));
                        if in_catalog && cat == "All" {
                            continue;
                        }
                        if !query.is_empty() && !tag.to_lowercase().contains(&query) {
                            continue;
                        }
                        shown = true;
                        if clickable_card(ui, self.model.trim() == tag, tag, Some("Installed"), "Local Ollama model") {
                            self.model = tag.clone();
                        }
                        ui.add_space(6.0);
                    }
                    if cat == "Installed" {
                        if !shown {
                            ui.label(
                                RichText::new("No local Ollama models detected yet — pull one from Best for PC or click Refresh.")
                                    .size(11.5)
                                    .color(lunar::dim()),
                            );
                        }
                        return;
                    }
                }

                let mut matches: Vec<&provider_catalog::OllamaModelEntry> = provider_catalog::OLLAMA_MODELS
                    .iter()
                    .filter(|m| {
                        let cat_ok = match cat.as_str() {
                            "All" => true,
                            "Best for PC" | "Recommended" => {
                                let (_, fits, too_big) = provider_catalog::ollama_fit(m, ram, vram);
                                m.tag == rec_tag || (m.vision && fits && !too_big)
                            }
                            other => m.category == other,
                        };
                        let q_ok = query.is_empty()
                            || m.tag.to_lowercase().contains(&query)
                            || m.label.to_lowercase().contains(&query)
                            || m.note.to_lowercase().contains(&query)
                            || m.con.to_lowercase().contains(&query);
                        cat_ok && q_ok
                    })
                    .collect();

                if matches.is_empty()
                    && (cat == "Best for PC" || cat == "Recommended")
                    && let Some(rec) = provider_catalog::OLLAMA_MODELS.iter().find(|m| m.tag == rec_tag)
                {
                    matches.push(rec);
                }

                if matches.is_empty() {
                    ui.label(RichText::new("No models match your search.").size(12.0).color(lunar::dim()));
                    return;
                }

                let cols_n = (ui.available_width() / 300.0).floor().clamp(1.0, 2.0) as usize;
                for row in matches.chunks(cols_n) {
                    ui.columns(cols_n, |cols| {
                        for (col, m) in cols.iter_mut().zip(row) {
                            let sel = self.model.trim() == m.tag;
                            let is_rec = m.tag == rec_tag;
                            let is_inst = installed_list
                                .iter()
                                .any(|t| t == m.tag || t.starts_with(&format!("{}:", m.tag)));
                            let speed = pc_speed_label(m, ram, vram);
                            let meta = if is_inst {
                                format!("{:.1} GB · Installed · {speed}", m.size_gb)
                            } else if is_rec {
                                format!("{:.1} GB · Best for PC · {speed}", m.size_gb)
                            } else {
                                format!("{:.1} GB · {speed}", m.size_gb)
                            };

                            let fill = if sel { lunar::tint() } else { lunar::surface() };
                            let stroke_col = if sel { lunar::accent() } else { lunar::line() };
                            let resp = egui::Frame::new()
                                .fill(fill)
                                .stroke(Stroke::new(1.0_f32, stroke_col))
                                .corner_radius(10)
                                .inner_margin(egui::Margin::symmetric(12, 10))
                                .show(col, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(m.label).size(12.5).strong().color(lunar::ink()));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            if !is_inst && !self.local_download.active && ui.add(compact_btn("Pull")).clicked() {
                                                self.model = m.tag.into();
                                                let url = self.url.trim().to_owned();
                                                self.local_request("local_ollama_pull", json!({"model_id": m.tag, "url": url}));
                                            }
                                            if sel {
                                                ui.label(RichText::new("Active").size(10.5).strong().color(lunar::accent()));
                                            }
                                        });
                                    });
                                    ui.label(RichText::new(&meta).size(10.5).color(lunar::accent()));
                                    ui.label(RichText::new(m.note).size(11.0).color(lunar::ink()));
                                    ui.label(RichText::new(format!("Con: {}", m.con)).size(10.5).color(lunar::dim()));
                                })
                                .response;
                            let click = col.interact(resp.rect, resp.id.with(("ollama", m.tag)), Sense::click());
                            if click.hovered() {
                                col.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if click.clicked() {
                                self.model = m.tag.into();
                            }
                            col.add_space(6.0);
                        }
                    });
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wizard_all_steps_and_ollama_catalog_render_cleanly() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.local_hw.loaded = true;
        app.local_hw.cpu_model = "Intel Core i7-6700".into();
        app.local_hw.ram_total_gb = 15.5;
        app.local_hw.ram_available_gb = 10.2;
        app.models = vec!["qwen2.5vl:3b".into(), "custom-local:latest".into()];
        app.open_wizard();

        for step in 0..4 {
            app.wizard.step = step;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                app.render_wizard(ctx);
            });
        }

        app.wizard.step = 1;
        app.wizard.ai_mode = WizardAiMode::Local;
        app.provider = "ollama".into();
        for &cat in provider_catalog::OLLAMA_CATEGORIES {
            app.wizard.ollama_cat = cat.into();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                app.render_wizard(ctx);
            });
        }
    }
}
