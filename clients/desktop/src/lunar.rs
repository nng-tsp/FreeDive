//! Optional native appearance. No backend settings, assets, timers or extra dependencies.
use super::*;

#[path = "lunar_themes.rs"]
mod themes;
thread_local! {
    static THEME_PALETTE: std::cell::Cell<(u32, u32, u32)> = const {
        std::cell::Cell::new((0x06090e, 0x0c121b, 0x46aaff))
    };
}
fn background() -> Color32 {
    themes::rgb(THEME_PALETTE.get().0)
}
fn surface() -> Color32 {
    themes::rgb(THEME_PALETTE.get().1)
}
fn accent() -> Color32 {
    themes::rgb(THEME_PALETTE.get().2)
}
fn ink() -> Color32 {
    Color32::from_rgb(232, 241, 252)
}
fn dim() -> Color32 {
    Color32::from_rgb(170, 184, 202)
}
fn line() -> Color32 {
    surface().lerp_to_gamma(ink(), 0.16)
}
fn tint() -> Color32 {
    surface().lerp_to_gamma(accent(), 0.15)
}

// One render-thread scope themes shared controls without changing the classic UI or backend.
thread_local! { static LUNAR_PALETTE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
pub(super) struct PaletteScope(bool, (u32, u32, u32));
impl PaletteScope {
    pub(super) fn enter() -> Self {
        Self::with_theme(0)
    }
    fn with_theme(index: usize) -> Self {
        let t = themes::THEMES[index.min(themes::THEMES.len() - 1)];
        Self::with_palette(t.background, t.surface, t.accent)
    }
    fn with_palette(bg: u32, surf: u32, acc: u32) -> Self {
        Self(LUNAR_PALETTE.replace(true), THEME_PALETTE.replace((bg, surf, acc)))
    }
}
impl Drop for PaletteScope {
    fn drop(&mut self) {
        LUNAR_PALETTE.set(self.0);
        THEME_PALETTE.set(self.1);
    }
}
pub(super) fn active() -> bool {
    LUNAR_PALETTE.get()
}

pub(super) fn color(value: Color32) -> Color32 {
    if !active() || value.a() != 255 {
        return value;
    }
    if value == BG_DEEP || value == BG_RAIL {
        return background();
    }
    if value == PANEL || value == SUBCARD {
        return surface();
    }
    if value == BORDER {
        return line();
    }
    if value == TEXT_MAIN {
        return ink();
    }
    if value == MUTED {
        return dim();
    }
    if value == SKY_TINT {
        return tint();
    }
    if value == SKY || value == SKY_SOFT || value == OK_MINT {
        return accent();
    }
    let [r, g, b, _] = value.to_array();
    let max = r.max(g).max(b);
    // Keep errors distinguishable; neutralize legacy green/ochre surfaces and badges.
    if r > 120 && r as u16 > g as u16 * 3 / 2 {
        return Color32::from_rgb(255, 164, 180);
    }
    if max < 40 {
        return background();
    }
    if max < 85 {
        return surface();
    }
    if max < 150 {
        return line();
    }
    if r.abs_diff(g) < 15 && g.abs_diff(b) < 15 {
        return ink();
    }
    accent()
}

fn apply_style(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
    ui.spacing_mut().button_padding = Vec2::new(12.0, 7.0);
    let v = ui.visuals_mut();
    v.override_text_color = Some(ink());
    v.panel_fill = background();
    v.window_fill = surface();
    v.extreme_bg_color = background();
    v.faint_bg_color = surface();
    v.hyperlink_color = accent();
    v.selection.bg_fill = tint();
    v.selection.stroke = egui::Stroke::new(1.0_f32, accent());
    for widget in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        widget.bg_fill = surface();
        widget.weak_bg_fill = surface();
        widget.bg_stroke = egui::Stroke::new(1.0_f32, line());
        widget.fg_stroke = egui::Stroke::new(1.0_f32, ink());
        widget.corner_radius = egui::CornerRadius::same(6);
    }
    v.widgets.hovered.bg_stroke.color = accent();
    v.widgets.active.bg_fill = tint();
    v.widgets.active.bg_stroke.color = accent();
}

fn task_choices(ui: &mut egui::Ui, salt: &str, selected: Option<usize>, items: &[(&str, &str)]) -> Option<usize> {
    let mut choice = None;
    ui.push_id(salt, |ui| {
        let columns = if ui.available_width() >= 680.0 { 2 } else { 1 };
        for (row_idx, row) in items.chunks(columns).enumerate() {
            ui.columns(columns, |cols| {
                for (col, (ui, &(title, description))) in cols.iter_mut().zip(row).enumerate() {
                    let index = row_idx * columns + col;
                    let active = selected == Some(index);
                    let text = format!("{:02}   {}\n{}", index + 1, title, description);
                    if ui.add(egui::Button::new(RichText::new(text).size(13.0).color(ink()))
                        .wrap().fill(if active { tint() } else { surface() })
                        .stroke(egui::Stroke::new(1.0_f32, if active { accent() } else { line() }))
                        .corner_radius(12).min_size(Vec2::new(ui.available_width(), 66.0))).clicked() {
                        choice = Some(index);
                    }
                }
            });
            ui.add_space(6.0);
        }
    });
    choice
}

fn page_header(ui: &mut egui::Ui, tab: Tab) {
    let (section, title, detail) = match tab {
        Tab::Models => (
            "CONNECT",
            "Models & connections",
            "Choose a provider, connect your account and select a model.",
        ),
        Tab::Voice => (
            "VOICE & INPUT",
            "Voice & input",
            "Your microphone, speech engine and desktop controls, together.",
        ),
        Tab::Saved => (
            "YOUR COLLECTION",
            "Saved items",
            "Find notes, captures and files in your saved spaces.",
        ),
        Tab::Reports => (
            "DIRECT FEEDBACK",
            "Reports & replies",
            "Send private bug reports straight to the maintainer and read replies here.",
        ),
        Tab::Settings => (
            "PREFERENCES",
            "Settings",
            "Manage modules and live features for the way you work.",
        ),
        _ => (
            "APPEARANCE",
            "Appearance",
            "Choose your interface, layout and motion preferences.",
        ),
    };
    ui.vertical(|ui| {
        ui.set_min_width(ui.available_width());
        let _ = section;
        ui.label(RichText::new(title).size(24.0).strong().color(ink()));
        ui.label(RichText::new(detail).size(12.0).color(dim()));
    });
    ui.add_space(10.0);
}

#[derive(Default)]
pub(super) struct Appearance {
    pub enabled: bool,
    colour_theme: String,
    custom_themes: Vec<themes::CustomTheme>,
    custom_theme_open: bool,
    custom_theme_name: String,
    custom_bg: [u8; 3],
    custom_surface: [u8; 3],
    custom_accent: [u8; 3],
    theme_group: usize,
    theme_search: String,
    home_modules: bool,
    voice_section: usize,
    settings_section: usize,
    compact: bool,
    category: usize,
    search: String,
    pub(super) model_search: String,
    pub(super) model_filter: usize,
    provider_search: String,
    live_options: bool,
    local_models_open: bool,
    tts_options: bool,
    models_provider_open: bool,
    models_access_open: bool,
    models_catalog_open: bool,
    voice_mic_open: bool,
    voice_stt_open: bool,
    voice_overlay_open: bool,
    settings_live_open: bool,
    settings_system_open: bool,
    expanded: Option<usize>,
    drafts: [Option<bool>; 24],
    pub(super) pending: Option<(usize, bool)>,
    reduced_motion: bool,
    pub(super) icon_pack: String,
    pub(super) cursor_pack: String,
}

fn preference_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .map(|p| p.join("freedive/lunar-ui"))
}

impl Appearance {
    pub fn load() -> Self {
        preference_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_else(Self::with_defaults)
    }

    fn with_defaults() -> Self {
        Self {
            enabled: true,
            icon_pack: icons::DEFAULT_PACK_ID.to_owned(),
            cursor_pack: cursors::DEFAULT_CURSOR_ID.to_owned(),
            custom_bg: [10, 14, 24],
            custom_surface: [20, 28, 44],
            custom_accent: [96, 178, 255],
            ..Self::default()
        }
    }

    fn active_theme(&self) -> (String, String, u32, u32, u32) {
        if let Some(c) = self.custom_themes.iter().find(|t| t.id == self.colour_theme) {
            return (c.id.clone(), c.name.clone(), c.background, c.surface, c.accent);
        }
        let t = themes::THEMES[themes::index(&self.colour_theme)];
        (t.id.to_owned(), t.name.to_owned(), t.background, t.surface, t.accent)
    }

    fn load_from(path: &Path) -> Self {
        if !path.is_file() {
            return Self::with_defaults();
        }
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let custom_themes: Vec<themes::CustomTheme> = value["custom_themes"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        let id = item["id"].as_str()?.trim();
                        let name = item["name"].as_str()?.trim();
                        if id.is_empty() || name.is_empty() {
                            return None;
                        }
                        Some(themes::CustomTheme {
                            id: id.to_owned(),
                            name: name.to_owned(),
                            background: item["background"].as_u64()? as u32 & 0x00ff_ffff,
                            surface: item["surface"].as_u64()? as u32 & 0x00ff_ffff,
                            accent: item["accent"].as_u64()? as u32 & 0x00ff_ffff,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let raw_id = value["colour_theme"].as_str().unwrap_or("lunar");
        let colour_theme = if custom_themes.iter().any(|t| t.id == raw_id) {
            raw_id.to_owned()
        } else {
            themes::THEMES[themes::index(raw_id)].id.to_owned()
        };
        Self {
            enabled: text.trim() == "lunar" || value["theme"] == "lunar",
            colour_theme,
            custom_themes,
            custom_bg: [10, 14, 24],
            custom_surface: [20, 28, 44],
            custom_accent: [96, 178, 255],
            compact: value["compact"].as_bool().unwrap_or(false),
            reduced_motion: value["reduced_motion"].as_bool().unwrap_or(false),
            icon_pack: value["icon_pack"]
                .as_str()
                .map(icons::normalize_pack_id)
                .unwrap_or_else(|| icons::DEFAULT_PACK_ID.to_owned()),
            cursor_pack: value["cursor_pack"]
                .as_str()
                .map(cursors::normalize_cursor_id)
                .unwrap_or_else(|| cursors::DEFAULT_CURSOR_ID.to_owned()),
            ..Self::default()
        }
    }

    fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        let active_id = self.active_theme().0;
        let custom_json: Vec<Value> = self
            .custom_themes
            .iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": c.name,
                    "background": c.background,
                    "surface": c.surface,
                    "accent": c.accent,
                })
            })
            .collect();
        std::fs::write(
            &temp,
            json!({
                "theme": if self.enabled { "lunar" } else { "classic" },
                "colour_theme": active_id,
                "custom_themes": custom_json,
                "compact": self.compact,
                "reduced_motion": self.reduced_motion,
                "icon_pack": icons::normalize_pack_id(&self.icon_pack),
                "cursor_pack": cursors::normalize_cursor_id(&self.cursor_pack),
            })
            .to_string(),
        )?;
        std::fs::rename(temp, path)
    }
}

fn panel() -> egui::Frame {
    egui::Frame::new()
        .fill(surface())
        .stroke(egui::Stroke::new(1.0_f32, line()))
        .corner_radius(12)
        .inner_margin(18)
}

fn button(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).strong().color(background()))
        .fill(accent())
        .corner_radius(8)
        .min_size(Vec2::new(144.0, 36.0))
}

fn eyebrow(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(10.0).strong().color(accent()));
}

impl Dashboard {
    fn switch_lunar(&mut self, enabled: bool) {
        self.lunar.enabled = enabled;
        self.select_tab(Tab::Dashboard);
        self.save_appearance();
    }

    pub(super) fn select_cursor_pack(&mut self, cursor_id: &str) {
        let norm = cursors::normalize_cursor_id(cursor_id);
        self.lunar.cursor_pack = norm.clone();
        self.save_appearance();
        if let Err(err) = cursors::write_active_cursor(&norm) {
            self.error = format!("Cursor selected; could not write active cursor sprite: {err}");
        } else {
            self.status = format!("Cursor set to {}", cursors::cursor_display_name(&norm));
        }
    }

    pub(super) fn save_appearance(&mut self) {
        let saved = preference_path()
            .ok_or_else(|| "No configuration directory".to_owned())
            .and_then(|p| self.lunar.save_to(&p).map_err(|e| e.to_string()));
        if let Err(err) = saved {
            self.error = format!("Appearance changed for this session; could not save preference: {err}");
        }
    }

    pub(super) fn lunar_preview(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (idx, label) in [(0usize, "Interface"), (1usize, "Texture and Resource Packs")] {
                let active = self.appearance_subtab == idx;
                let resp = if self.lunar.enabled {
                    let r = ui.add(
                        egui::Button::new(
                            RichText::new(label)
                                .size(13.0)
                                .color(if active { ink() } else { dim() }),
                        )
                        .fill(if active { tint() } else { Color32::TRANSPARENT })
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(6),
                    );
                    if active {
                        ui.painter().line_segment(
                            [r.rect.left_bottom(), r.rect.right_bottom()],
                            egui::Stroke::new(2.0_f32, accent()),
                        );
                    }
                    r
                } else {
                    ui.add(
                        egui::Button::new(RichText::new(label).size(13.0).strong().color(if active {
                            SKY
                        } else {
                            MUTED
                        }))
                        .fill(if active { SKY_TINT } else { SUBCARD })
                        .stroke(egui::Stroke::new(1.0_f32, if active { SKY_SOFT } else { BORDER }))
                        .corner_radius(8.0),
                    )
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                };
                if resp.clicked() {
                    self.appearance_subtab = idx;
                }
            }
        });
        ui.add_space(10.0);
        if self.appearance_subtab == 1 {
            if self.lunar.enabled {
                self.lunar_resource_packs(ui);
            } else {
                self.resource_packs_classic(ui);
            }
            return;
        }
        eyebrow(ui, "FREEDIVE / LUNAR COLLECTION");
        ui.heading(RichText::new("Make it yours.").size(32.0).color(ink()));
        ui.label("Choose your layout, colours and artwork independently.");
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if self.lunar.enabled {
                if ui.add(button("Use original UI")).clicked() {
                    self.switch_lunar(false);
                }
            } else if ui.add(button("Switch to Lunar UI")).clicked() {
                self.switch_lunar(true);
            }
            ui.label(
                RichText::new("Switch back any time · preference saved locally")
                    .size(12.0)
                    .color(dim()),
            );
        });
        if ui.checkbox(&mut self.lunar.reduced_motion, "Reduce motion").changed() {
            self.save_appearance();
        }
        ui.add_space(12.0);
        egui::Frame::new()
            .fill(background())
            .stroke(egui::Stroke::new(1.0_f32, line()))
            .corner_radius(14)
            .inner_margin(20)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    eyebrow(ui, "F R E E D I V E  /  L U N A R");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("DESIGN PREVIEW").size(10.0).color(dim()));
                    });
                });
                ui.separator();
                self.lunar_hero(ui, true);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for name in ["All modules", "Voice", "Intelligence", "Utilities"] {
                        ui.label(RichText::new(name).size(12.0).color(accent()));
                        ui.add_space(10.0);
                    }
                });
                ui.add_enabled_ui(false, |ui| {
                    ui.columns(2, |cols| {
                        for (i, col) in cols.iter_mut().enumerate() {
                            module_tile(col, i, self.module_enabled(i), false, false, None, false);
                        }
                    });
                });
            });
        ui.add_space(10.0);
        ui.label(
            RichText::new("Native widgets · vector artwork · no continuous effects · no added dependencies")
                .size(12.0)
                .color(dim()),
        );
    }

    pub(super) fn lunar_shell(&mut self, ctx: &egui::Context) {
        let (_, _, bg, surf, acc) = self.lunar.active_theme();
        let _palette = PaletteScope::with_palette(bg, surf, acc);
        egui::TopBottomPanel::top("lunar_header")
            .frame(
                egui::Frame::new()
                    .fill(background())
                    .inner_margin(egui::Margin::symmetric(24, 16)),
            )
            .show(ctx, |ui| {
                apply_style(ui);
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new((self.textures.emblem.id(), Vec2::splat(34.0))));
                    ui.label(RichText::new("FREEDIVE").size(19.0).strong().color(ink()));
                    ui.label(RichText::new("L U N A R").size(10.0).color(accent()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (dot, state_lbl, col) = if self.ready {
                            ("●", "READY", accent())
                        } else if self.session.is_some() {
                            ("◌", "CONNECTING", accent())
                        } else {
                            ("○", "STANDBY", dim())
                        };
                        ui.label(
                            RichText::new(format!("{dot}  {state_lbl}"))
                                .size(10.5)
                                .strong()
                                .color(col),
                        );
                    });
                });
            });
        egui::TopBottomPanel::bottom("lunar_footer")
            .frame(
                egui::Frame::new()
                    .fill(background())
                    .stroke(egui::Stroke::new(1.0_f32, line()))
                    .inner_margin(egui::Margin::symmetric(20, 8)),
            )
            .show(ctx, |ui| {
                apply_style(ui);
                ui.horizontal_wrapped(|ui| {
                    let (dot, state_lbl, col) = if self.ready {
                        ("●", "READY", accent())
                    } else if self.session.is_some() {
                        ("◌", "CONNECTING", accent())
                    } else {
                        ("○", "STANDBY", dim())
                    };
                    ui.label(
                        RichText::new(format!("{dot}  {state_lbl}"))
                            .size(10.5)
                            .strong()
                            .color(col),
                    );
                    ui.add_space(8.0);
                    let friendly_provider =
                        provider_catalog::find(&self.provider).map_or(self.provider.as_str(), |p| p.name);
                    let active_summary = if self.model.trim().is_empty() {
                        friendly_provider.to_owned()
                    } else {
                        format!("{friendly_provider} · {}", self.model.trim())
                    };
                    ui.add(egui::Label::new(RichText::new(active_summary).size(11.0).color(dim())).truncate());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("v5.15.10").size(10.0).color(dim()));
                        if self.session.is_some() {
                            if ui
                                .add_enabled(!self.stopping, egui::Button::new("Stop session"))
                                .clicked()
                            {
                                self.control("stop");
                            }
                        } else if self.page != Tab::Dashboard
                            && ui
                                .add_enabled(
                                    self.initialized && self.workers.is_empty(),
                                    egui::Button::new(RichText::new("Launch voice").size(11.0).color(accent())),
                                )
                                .clicked()
                        {
                            self.launch_voice();
                        }
                    });
                });
            });
        egui::TopBottomPanel::bottom("lunar_dock")
            .frame(egui::Frame::new().fill(background()).inner_margin(egui::Margin::symmetric(14, 8)))
            .show(ctx, |ui| {
                apply_style(ui);
                let width = ui.available_width().min(980.0);
                let inset = ((ui.available_width() - width) / 2.0).max(0.0);
                ui.horizontal(|ui| {
                    ui.add_space(inset);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        egui::Frame::new()
                            .fill(surface())
                            .corner_radius(22)
                            .stroke(egui::Stroke::new(1.0_f32, line()))
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| self.lunar_navigation(ui, false));
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(background()).inner_margin(egui::Margin::symmetric(22, 16)))
            .show(ctx, |ui| {
                apply_style(ui);
                ui.style_mut().animation_time = if self.lunar.reduced_motion { 0.0 } else { 0.16 };
                let avail_w = ui.available_width();
                let width = avail_w.min(1040.0);
                let inset = ((avail_w - width) / 2.0).max(0.0);
                egui::ScrollArea::vertical()
                    .id_salt(("lunar-page", self.page as u8))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            if inset > 0.0 {
                                ui.add_space(inset);
                            }
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                ui.spacing_mut().item_spacing.y = 10.0;
                                if !self.error.is_empty() {
                                    panel().show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(RichText::new(format!("Attention: {}", self.error)).color(ink()));
                                        if ui.small_button("Dismiss").clicked() {
                                            self.error.clear();
                                        }
                                    });
                                }
                                if self.page != Tab::Dashboard {
                                    page_header(ui, self.page);
                                }
                                match self.page {
                                    Tab::Dashboard => self.lunar_home(ui),
                                    Tab::Lunar => self.lunar_preview(ui),
                                    Tab::Saved => self.saved_tab(ui),
                                    Tab::Reports => self.lunar_reports(ui),
                                    tab => {
                                        if self.session.is_some() {
                                            panel().inner_margin(12).show(ui, |ui| {
                                                ui.set_min_width(ui.available_width());
                                                ui.label(
                                                    RichText::new("Stop your active voice session to adjust settings.")
                                                        .size(12.0)
                                                        .color(dim()),
                                                );
                                            });
                                            ui.add_space(6.0);
                                        }
                                        ui.add_enabled_ui(self.session.is_none(), |ui| match tab {
                                            Tab::Models => self.lunar_models(ui),
                                            Tab::Voice => self.lunar_voice(ui),
                                            _ => self.lunar_settings(ui),
                                        });
                                    }
                                }
                                ui.add_space(16.0);
                            });
                        });
                    });
            });
    }

    fn lunar_hero(&mut self, ui: &mut egui::Ui, preview: bool) {
        let width = ui.available_width();
        let response = egui::Frame::new()
            .fill(tint())
            .stroke(egui::Stroke::new(1.0_f32, line()))
            .corner_radius(14)
            .inner_margin(20)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let right = ui.max_rect().right();
                // Static vector scenery, deliberately clipped away from the controls.
                if width > 620.0 {
                    lunar_landscape(
                        ui.painter(),
                        egui::Rect::from_min_size(
                            egui::pos2(right - 270.0, ui.cursor().top()),
                            Vec2::new(270.0, 120.0),
                        ),
                    );
                }
                ui.vertical(|ui| {
                    if width > 620.0 {
                        ui.set_max_width((width - 320.0).max(290.0));
                    }
                    eyebrow(ui, "VOICE SESSION");
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(if self.recording {
                            "Listening to you"
                        } else {
                            "Ready when you are"
                        })
                        .size(if preview { 27.0 } else { 32.0 })
                        .strong()
                        .color(ink()),
                    );
                    ui.label(RichText::new("Speak a command to get started.").size(13.0).color(dim()));
                    ui.add_space(10.0);
                    if !preview {
                        ui.horizontal_wrapped(|ui| {
                            if self.session.is_some() {
                                if ui.add_enabled(!self.stopping, button("Stop session")).clicked() {
                                    self.control("stop");
                                }
                                if self.ready
                                    && self.ptt
                                    && ui
                                        .add_enabled(
                                            !self.stopping,
                                            button(if self.recording {
                                                "Finish speaking"
                                            } else {
                                                "Push to talk"
                                            }),
                                        )
                                        .clicked()
                                {
                                    self.control("ptt");
                                }
                            } else if ui
                                .add_enabled(self.initialized && self.workers.is_empty(), button("Launch voice"))
                                .clicked()
                            {
                                self.launch_voice();
                            }
                            if ui.button("Voice setup").clicked() {
                                self.select_tab(Tab::Voice);
                            }
                            let diag_busy = self.workers.iter().any(|w| w.source == "diagnostics");
                            if ui
                                .add_enabled(
                                    self.initialized && !diag_busy,
                                    egui::Button::new(RichText::new("Copy Diagnostics").size(12.0).color(ink())),
                                )
                                .clicked()
                            {
                                self.request("diagnostics");
                            }
                            if ui
                                .add(egui::Button::new(RichText::new("Report issue").size(12.0).color(ink())))
                                .clicked()
                            {
                                self.select_tab(Tab::Reports);
                            }
                        });
                    } else {
                        ui.add_enabled(false, button("Launch voice"));
                    }
                });
            });
        ui.painter().line_segment(
            [
                response.response.rect.left_top() + Vec2::new(18.0, 0.0),
                response.response.rect.left_top() + Vec2::new(140.0, 0.0),
            ],
            egui::Stroke::new(2.0_f32, accent()),
        );
    }

    fn module_enabled(&self, index: usize) -> bool {
        [
            self.mod_denoise,
            self.mod_wakeword,
            self.mod_tts,
            self.mod_ocr,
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
        ][index]
    }

    fn set_module(&mut self, index: usize, value: bool) {
        let target = match index {
            0 => &mut self.mod_denoise,
            1 => &mut self.mod_wakeword,
            2 => &mut self.mod_tts,
            3 => &mut self.mod_ocr,
            4 => &mut self.mod_fuzzy,
            5 => &mut self.mod_math,
            6 => &mut self.mod_units,
            7 => &mut self.mod_timers,
            8 => &mut self.mod_docs,
            9 => &mut self.mod_capture_tools,
            10 => &mut self.mod_semantic_search,
            11 => &mut self.mod_smart_turn,
            12 => &mut self.mod_clipboard,
            13 => &mut self.mod_privacy_shield,
            14 => &mut self.mod_file_finder,
            15 => &mut self.mod_web_reader,
            16 => &mut self.mod_macros,
            17 => &mut self.mod_pomodoro,
            18 => &mut self.mod_sysinfo,
            19 => &mut self.mod_quicknotes,
            20 => &mut self.mod_aec,
            21 => &mut self.mod_atspi,
            22 => &mut self.mod_local_llm,
            _ => &mut self.mod_ui_tars,
        };
        *target = value;
    }

    pub(super) fn lunar_settings_event(&mut self, event: &Value) {
        if event["source"] != "settings" {
            return;
        }
        if let Some((i, previous)) = self.lunar.pending {
            if event["error"].is_string() {
                self.set_module(i, previous);
                self.lunar.pending = None;
            } else if event["status"] == "Settings saved" {
                self.lunar.drafts[i] = None;
                self.lunar.pending = None;
            }
        }
    }

    pub(super) fn lunar_ollama_picker(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Browse Ollama vision models")
            .id_salt("lunar-ollama-library")
            .show(ui, |ui| {
                let columns = (ui.available_width() / 270.0).floor().clamp(1.0, 3.0) as usize;
                for row in provider_catalog::OLLAMA_VISION_MODELS.chunks(columns) {
                    ui.columns(columns, |cols| {
                        for (col, &(tag, label, note)) in cols.iter_mut().zip(row) {
                            col.push_id(tag, |ui| {
                                panel().show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(RichText::new(label).strong().color(ink()));
                                    ui.label(RichText::new(note).size(11.0).color(dim()));
                                    let selected = self.model == tag;
                                    if ui
                                        .selectable_label(selected, if selected { "Selected" } else { "Select model" })
                                        .clicked()
                                    {
                                        self.model = tag.into();
                                    }
                                });
                            });
                        }
                    });
                }
            });
    }

    fn lunar_feature_tile(&mut self, ui: &mut egui::Ui, feature: usize, editable: bool) {
        let (title, detail, _, icon) = FEATURES[feature];
        let (on, status, open) = match feature {
            0 => (
                self.live_mode,
                if self.live_mode {
                    "LIVE ENABLED".into()
                } else {
                    "STANDARD MODE".into()
                },
                self.lunar.live_options,
            ),
            1 => (
                self.local_server_running || self.local_server_starting.is_some(),
                if self.local_download.active {
                    format!("DOWNLOADING {:.0}%", self.local_download.pct)
                } else if self.local_server_running {
                    "SERVER RUNNING".into()
                } else if self.local_server_starting.is_some() {
                    "LOADING MODEL…".into()
                } else {
                    "SERVER STOPPED".into()
                },
                self.lunar.local_models_open,
            ),
            _ => (
                self.mod_tts && self.tts_installed,
                if self.tts_downloading {
                    format!("DOWNLOADING {:.0}%", self.tts_download_pct)
                } else if self.tts_installed && self.mod_tts {
                    format!("READY / {}", self.tts_voice)
                } else if self.tts_installed {
                    "INSTALLED / MUTED".into()
                } else {
                    "VOICE NOT INSTALLED".into()
                },
                self.lunar.tts_options,
            ),
        };
        panel()
            .corner_radius(10)
            .inner_margin(16)
            .stroke(egui::Stroke::new(1.0_f32, if open { accent() } else { line() }))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 5.0;
                tile_heading(ui, icon, title, detail, on, self.lunar.compact);
                let label = match feature {
                    0 => {
                        if self.live_mode {
                            "Disable live mode"
                        } else {
                            "Enable live mode"
                        }
                    }
                    1 => "Manage Local Models",
                    _ => {
                        if self.mod_tts {
                            "Mute voice replies"
                        } else {
                            "Enable voice replies"
                        }
                    }
                };
                if ui
                    .add_enabled(
                        feature == 1 || editable,
                        egui::Button::new(RichText::new(label).size(11.5).color(accent()))
                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                    )
                    .clicked()
                {
                    match feature {
                        0 => {
                            self.live_mode = !self.live_mode;
                            self.request("settings");
                        }
                        1 => {
                            self.lunar.local_models_open = !self.lunar.local_models_open;
                        }
                        _ => {
                            self.mod_tts = !self.mod_tts;
                            self.request("settings");
                        }
                    }
                }
                if options_button(ui, open).clicked() {
                    match feature {
                        0 => self.lunar.live_options = !open,
                        1 => self.lunar.local_models_open = !open,
                        _ => self.lunar.tts_options = !open,
                    }
                    ui.ctx().request_repaint();
                }
                status_bar(ui, &status, on);
            });
    }

    fn lunar_home(&mut self, ui: &mut egui::Ui) {
        self.lunar_hero(ui, false);
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for (name, on) in [
                ("AUDIO", self.pw_ready),
                ("SPEECH", self.stt_ready),
                ("PLANNER", self.brain_ready),
            ] {
                ui.label(
                    RichText::new(format!("{}  {name}", if on { "●" } else { "○" }))
                        .size(10.0)
                        .color(if on { accent() } else { dim() }),
                );
                ui.add_space(12.0);
                ui.add_space(12.0);
            }
            ui.label(
                RichText::new(format!(
                    "{} / {} MODULES ENABLED",
                    (0..MODULES.len()).filter(|&i| self.module_enabled(i)).count(),
                    MODULES.len()
                ))
                .size(10.0)
                .color(dim()),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.lunar.home_modules, false, "Overview");
            ui.selectable_value(&mut self.lunar.home_modules, true, "Manage modules");
        });
        if !self.lunar.home_modules {
            ui.add_space(8.0);
            eyebrow(ui, "QUICK START");
            let current_provider = provider_catalog::find(&self.provider).map_or(self.provider.as_str(), |p| p.name);
            let model_hint = format!("Active: {current_provider} · Pick cloud or private offline AI.");
            let theme_name = self.lunar.active_theme().1;
            let theme_hint = format!("Active: {theme_name} · 60+ dark & custom themes, icon packs & 116 cursors.");
            if let Some(choice) = task_choices(
                ui,
                "lunar_home_launchpad",
                None,
                &[
                    ("Choose a model", model_hint.as_str()),
                    ("Set up microphone", "Test your mic, speech engine, and natural Kokoro voice."),
                    ("Open saved items", "Browse notes, screenshots, and files saved by voice."),
                    ("Personalize Lunar", theme_hint.as_str()),
                ],
            ) {
                match choice {
                    0 => self.select_tab(Tab::Models),
                    1 => self.select_tab(Tab::Voice),
                    2 => self.select_tab(Tab::Saved),
                    _ => {
                        self.packs_subtab = 2;
                        self.select_tab(Tab::Lunar);
                    }
                }
            }
            ui.add_space(4.0);
            panel().inner_margin(14).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                eyebrow(ui, "TRY SAYING");
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for sample in [
                        "\"Open Firefox\"",
                        "\"Circle the logo\"",
                        "\"Calculate 15% of 240\"",
                        "\"Set a timer for 5 minutes\"",
                        "\"Save this note\"",
                    ] {
                        egui::Frame::new()
                            .fill(tint())
                            .corner_radius(10)
                            .stroke(egui::Stroke::new(1.0_f32, line()))
                            .inner_margin(egui::Margin::symmetric(10, 5))
                            .show(ui, |ui| {
                                ui.label(RichText::new(sample).size(11.5).color(ink()));
                            });
                    }
                });
            });
        }
        if self.lunar.home_modules {
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                eyebrow(ui, "MODULE LOCKER");
                ui.add(
                    egui::TextEdit::singleline(&mut self.lunar.search)
                        .hint_text("Find a module…")
                        .desired_width(170.0),
                );
                let changed = ui.selectable_value(&mut self.lunar.compact, false, "Cards").changed()
                    | ui.selectable_value(&mut self.lunar.compact, true, "Compact").changed();
                if changed {
                    self.save_appearance();
                }
            });
            ui.horizontal_wrapped(|ui| {
                for (i, name) in ["All", "Voice", "Intelligence", "Utilities"].iter().enumerate() {
                    ui.selectable_value(&mut self.lunar.category, i, *name);
                }
            });
            let query = self.lunar.search.to_lowercase();
            let mut filtered: Vec<usize> = MODULES
                .iter()
                .enumerate()
                .filter(|(_, m)| {
                    (self.lunar.category == 0 || self.lunar.category == m.category)
                        && (m.name.to_lowercase().contains(&query) || m.detail.to_lowercase().contains(&query))
                })
                .map(|(i, _)| i)
                .collect();
            for (i, &(name, detail, category, _)) in FEATURES.iter().enumerate() {
                if (self.lunar.category == 0 || self.lunar.category == category)
                    && (name.to_lowercase().contains(&query) || detail.to_lowercase().contains(&query))
                {
                    filtered.push(MODULES.len() + i);
                }
            }
            if filtered.is_empty() {
                panel().show(ui, |ui| {
                    ui.label("No modules match your search.");
                    if ui.button("Clear filters").clicked() {
                        self.lunar.search.clear();
                        self.lunar.category = 0;
                    }
                });
            }
            let columns = if self.lunar.compact {
                1
            } else {
                (ui.available_width() / 250.0).floor().clamp(1.0, 4.0) as usize
            };
            let editable =
                self.initialized && self.session.is_none() && self.workers.is_empty() && self.lunar.pending.is_none();
            for row in filtered.chunks(columns) {
                ui.columns(columns, |cols| {
                    for (col, &i) in cols.iter_mut().zip(row) {
                        col.push_id(("module", i), |ui| {
                            if i >= MODULES.len() {
                                self.lunar_feature_tile(ui, i - MODULES.len(), editable);
                                return;
                            }
                            let result = module_tile(
                                ui,
                                i,
                                self.module_enabled(i),
                                self.lunar.compact,
                                self.lunar.expanded == Some(i),
                                self.lunar.drafts[i],
                                editable,
                            );
                            if result.options {
                                ui.ctx().request_repaint();
                                self.lunar.expanded = if self.lunar.expanded == Some(i) { None } else { Some(i) };
                            }
                            if let Some(value) = result.draft {
                                self.lunar.drafts[i] = Some(value);
                            }
                            if result.cancel {
                                self.lunar.drafts[i] = None;
                            }
                            if result.save
                                && editable
                                && let Some(value) = self.lunar.drafts[i]
                            {
                                let previous = self.module_enabled(i);
                                self.lunar.pending = Some((i, previous));
                                self.set_module(i, value);
                                self.request("settings");
                                if !self.workers.iter().any(|w| w.source == "settings") {
                                    self.set_module(i, previous);
                                    self.lunar.pending = None;
                                }
                            }
                        });
                    }
                });
                ui.add_space(2.0);
            }
        }
        // Expanded service controls use the full row, keeping model catalogs usable on small windows.
        show_drawer(
            ui,
            "live-service",
            self.lunar.live_options,
            self.lunar.reduced_motion,
            |ui| {
                ui.add_enabled_ui(
                    self.initialized && self.session.is_none() && self.workers.is_empty(),
                    |ui| self.live_settings(ui),
                );
            },
        );
        show_drawer(
            ui,
            "local-service",
            self.lunar.local_models_open,
            self.lunar.reduced_motion,
            |ui| {
                self.local_models_card(ui);
            },
        );
        show_drawer(
            ui,
            "tts-service",
            self.lunar.tts_options || self.tts_downloading,
            self.lunar.reduced_motion,
            |ui| {
                self.tts_settings_card(ui);
            },
        );
        ui.add_space(8.0);
        panel().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            eyebrow(ui, "SESSION ACTIVITY");
            ui.label(if self.heard.is_empty() {
                "Your next command starts here."
            } else {
                &self.heard
            });
            if !self.action.is_empty() {
                ui.label(RichText::new(&self.action).color(accent()));
            }
        });
    }

    fn lunar_models(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        let meta = provider_catalog::find(&self.provider);
        let provider_name = meta.map_or_else(|| self.provider.clone(), |p| p.name.to_owned());
        let tier_lbl = meta.map_or("CUSTOM", |p| p.tier.short());
        let is_local = meta.is_some_and(|p| p.tier == provider_catalog::ProviderTier::Local);
        let is_chatgpt = self.provider == "chatgpt";
        let is_openrouter = self.provider == "openrouter";
        let auth_entry = self.provider_statuses.get(&self.provider).cloned();
        let auth_ok = auth_entry
            .as_ref()
            .is_some_and(|(st, _)| matches!(st.as_str(), "signed-in" | "key-saved" | "env" | "keyless"))
            || is_local;
        let auth_status_text = if is_local {
            "PRIVATE · NO ACCOUNT NEEDED".to_owned()
        } else if let Some((_, lbl)) = &auth_entry {
            lbl.to_uppercase()
        } else if !self.key.trim().is_empty() {
            "KEY READY".to_owned()
        } else {
            "NEEDS SETUP".to_owned()
        };
        let verified = self.provider_verified.get(&self.provider).cloned();
        let model_status = match verified {
            Some((true, _)) => format!("{tier_lbl} · VERIFIED"),
            Some((false, _)) => format!("{tier_lbl} · CHECK CONNECTION"),
            None => format!(
                "{tier_lbl} · {}",
                if self.model.trim().is_empty() {
                    "DEFAULT"
                } else {
                    self.model.trim()
                }
            ),
        };

        // Keep the active setup visible; reveal task-specific controls on demand.
        panel().inner_margin(16).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            eyebrow(ui, "CURRENT SETUP");
            ui.label(RichText::new(&provider_name).size(20.0).strong().color(ink()));
            ui.label(
                RichText::new(if self.model.trim().is_empty() {
                    "Default model"
                } else {
                    self.model.trim()
                })
                .size(13.0)
                .color(dim()),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&model_status).size(10.5).color(
                    if verified.as_ref().is_some_and(|(ok, _)| !ok) {
                        ink()
                    } else {
                        accent()
                    },
                ));
                ui.separator();
                ui.label(RichText::new(&auth_status_text).size(10.5).color(dim()));
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(idle, button("Test connection")).clicked() {
                    self.request("test");
                }
                if ui.add_enabled(idle, egui::Button::new("Save configuration")).clicked() {
                    self.request("settings");
                }
            });
        });
        ui.add_space(10.0);
        eyebrow(ui, "WHAT WOULD YOU LIKE TO DO?");
        let selected = if self.lunar.models_provider_open { Some(0) }
            else if self.lunar.models_access_open { Some(1) }
            else if self.lunar.local_models_open { Some(2) }
            else if self.lunar.models_catalog_open { Some(3) } else { None };
        if let Some(choice) = task_choices(ui, "model-tasks", selected, &[
            ("Choose a model", "Change the model ID or refresh the available models."),
            ("Connect an account", "Sign in, manage an API key or set a server address."),
            ("Run AI on this PC", "Download and manage private, offline models."),
            ("Explore providers", "Compare all providers, with search and filters."),
        ]) {
            let open = selected != Some(choice);
            self.lunar.models_provider_open = open && choice == 0;
            self.lunar.models_access_open = open && choice == 1;
            self.lunar.local_models_open = open && choice == 2;
            self.lunar.models_catalog_open = open && choice == 3;
        }
        if selected.is_none() {
            ui.add_space(12.0);
            ui.label(RichText::new("New to models?").strong().color(ink()));
            ui.label(RichText::new("A provider runs the AI; a model is the AI you choose. Local models run on this PC. Cloud providers may need a sign-in or API key.").color(dim()));
            ui.label(RichText::new("Already configured? Test the connection above, then start voice from Home.").color(dim()));
        }
        if self.local_download.active || self.local_server_running || self.local_server_starting.is_some() {
            let status = if self.local_download.active {
                format!("Local model download: {:.0}%", self.local_download.pct)
            } else if self.local_server_running {
                "Local server running".to_owned()
            } else {
                "Local model loading…".to_owned()
            };
            ui.label(RichText::new(status).size(11.0).color(accent()));
        }
        ui.add_space(6.0);

        show_drawer(
            ui,
            "lunar-models-provider-drawer",
            self.lunar.models_provider_open,
            self.lunar.reduced_motion,
            |ui| {
                panel().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    eyebrow(ui, "CHOOSE PROVIDER & MODEL");
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        let tiers: &[(Option<provider_catalog::ProviderTier>, &str)] = &[
                            (None, "All"),
                            (Some(provider_catalog::ProviderTier::Free), "Free"),
                            (Some(provider_catalog::ProviderTier::SignIn), "Sign-in"),
                            (Some(provider_catalog::ProviderTier::Paid), "Paid"),
                            (Some(provider_catalog::ProviderTier::Local), "Local"),
                        ];
                        for &(tier, label) in tiers {
                            ui.selectable_value(&mut self.provider_filter, tier, label);
                        }
                    });
                    ui.add_space(4.0);
                    let mut picked = self.provider.clone();
                    let selected_name = provider_catalog::find(&picked).map_or(picked.as_str(), |p| p.name);
                    egui::ComboBox::from_id_salt("lunar_provider_select")
                        .width(340.0)
                        .selected_text(selected_name)
                        .show_ui(ui, |ui| {
                            for p in provider_catalog::CATALOG {
                                if let Some(filter) = self.provider_filter
                                    && p.tier != filter
                                {
                                    continue;
                                }
                                ui.selectable_value(&mut picked, p.id.to_owned(), p.name);
                            }
                        });
                    if picked != self.provider {
                        self.switch_provider(&picked);
                    }
                    if let Some(m) = provider_catalog::find(&self.provider) {
                        ui.label(RichText::new(m.note).size(11.5).color(dim()));
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Model").size(12.0).color(dim()));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.model)
                                .hint_text("Model ID")
                                .desired_width(280.0),
                        );
                        if !self.models.is_empty() {
                            egui::ComboBox::from_id_salt("lunar_model_list")
                                .selected_text("Browse list")
                                .width(150.0)
                                .show_ui(ui, |ui| {
                                    for item in &self.models {
                                        ui.selectable_value(&mut self.model, item.clone(), item);
                                    }
                                });
                        }
                        if ui.add_enabled(idle, egui::Button::new("Refresh list")).clicked() {
                            self.request("catalog");
                        }
                    });
                    if self.provider == "ollama" {
                        ui.add_space(4.0);
                        self.lunar_ollama_picker(ui);
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(idle, button("Save & apply")).clicked() {
                            self.request("settings");
                        }
                        if ui.add_enabled(idle, egui::Button::new("Test connection")).clicked() {
                            self.request("test");
                        }
                    });
                });
            },
        );

        show_drawer(
            ui,
            "lunar-models-access-drawer",
            self.lunar.models_access_open,
            self.lunar.reduced_motion,
            |ui| {
                panel().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    eyebrow(ui, "ACCOUNT & CREDENTIALS");
                    ui.label(
                        RichText::new(&auth_status_text)
                            .size(11.0)
                            .color(if auth_ok { accent() } else { dim() }),
                    );
                    if is_openrouter {
                        if ui.add_enabled(idle, button("Sign in with OpenRouter")).clicked() {
                            self.request("openrouter_login");
                        }
                    } else if !is_local && !is_chatgpt {
                        let label = meta.map_or("Get API key", |p| p.auth_label);
                        if ui.button(format!("{label} ↗")).clicked()
                            && let Some(url) = meta.map(|p| p.signup_url).filter(|u| !u.is_empty())
                        {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                        }
                    }
                    ui.add_space(4.0);
                    if meta.is_some_and(|p| p.custom_url) {
                        ui.label(RichText::new("Server address").size(12.0).color(dim()));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.url)
                                .hint_text("http://127.0.0.1:8088/v1")
                                .desired_width(340.0),
                        );
                        ui.add_space(4.0);
                    }
                    if !is_chatgpt {
                        ui.label(RichText::new("API key").size(12.0).color(dim()));
                        ui.horizontal_wrapped(|ui| {
                            let res = ui.add(
                                egui::TextEdit::singleline(&mut self.key)
                                    .password(!self.reveal)
                                    .hint_text(if is_local { "Optional" } else { "Paste your API key" })
                                    .desired_width(300.0),
                            );
                            if res.changed() {
                                self.key_dirty = true;
                            }
                            if ui.button(if self.reveal { "Hide" } else { "Show" }).clicked() {
                                self.reveal = !self.reveal;
                            }
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui.add_enabled(idle, button("Save key")).clicked() {
                                self.request("save");
                            }
                            if ui.add_enabled(idle, egui::Button::new("Remove key")).clicked() {
                                self.request("remove");
                            }
                            if ui.add_enabled(idle, egui::Button::new("Refresh status")).clicked() {
                                self.request("provider_status");
                            }
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            if ui.add_enabled(idle, button("Sign in with ChatGPT")).clicked() {
                                self.request("login");
                            }
                            if ui.add_enabled(idle, egui::Button::new("Refresh status")).clicked() {
                                self.request("codex_status");
                            }
                        });
                    }
                });
            },
        );

        show_drawer(
            ui,
            "lunar-models-local-drawer",
            self.lunar.local_models_open,
            self.lunar.reduced_motion,
            |ui| {
                self.local_models_card(ui);
            },
        );

        show_drawer(
            ui,
            "lunar-models-catalog-drawer",
            self.lunar.models_catalog_open,
            self.lunar.reduced_motion,
            |ui| {
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    eyebrow(ui, "ALL PROVIDERS");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.lunar.provider_search)
                            .hint_text("Find a provider…")
                            .desired_width(180.0),
                    );
                    let tiers: &[(Option<provider_catalog::ProviderTier>, &str)] = &[
                        (None, "All"),
                        (Some(provider_catalog::ProviderTier::Free), "Free"),
                        (Some(provider_catalog::ProviderTier::SignIn), "Sign-in"),
                        (Some(provider_catalog::ProviderTier::Paid), "Paid"),
                        (Some(provider_catalog::ProviderTier::Local), "Local"),
                    ];
                    for &(tier, label) in tiers {
                        ui.selectable_value(&mut self.provider_filter, tier, label);
                    }
                });
                ui.add_space(6.0);

                let pq = self.lunar.provider_search.trim().to_lowercase();
                let filtered_providers: Vec<&provider_catalog::ProviderMeta> = provider_catalog::CATALOG
                    .iter()
                    .filter(|p| {
                        self.provider_filter.is_none_or(|f| p.tier == f)
                            && (pq.is_empty()
                                || p.name.to_lowercase().contains(&pq)
                                || p.id.to_lowercase().contains(&pq)
                                || p.default_model.to_lowercase().contains(&pq))
                    })
                    .collect();

                if filtered_providers.is_empty() {
                    panel().show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label("No providers match your filter.");
                        if ui.button("Show all providers").clicked() {
                            self.lunar.provider_search.clear();
                            self.provider_filter = None;
                        }
                    });
                } else {
                    let pcols = if self.lunar.compact {
                        1
                    } else {
                        (ui.available_width() / 260.0).floor().clamp(1.0, 4.0) as usize
                    };
                    let mut next_provider: Option<String> = None;
                    for row in filtered_providers.chunks(pcols) {
                        ui.columns(pcols, |cols| {
                            for (col, p) in cols.iter_mut().zip(row) {
                                col.push_id(("lunar-prov", p.id), |ui| {
                                    let is_active = self.provider == p.id;
                                    let ready_state = self.provider_statuses.get(p.id).is_some_and(|(st, _)| {
                                        matches!(st.as_str(), "signed-in" | "key-saved" | "env" | "keyless")
                                    }) || p.tier == provider_catalog::ProviderTier::Local;
                                    panel()
                                        .corner_radius(10)
                                        .inner_margin(14)
                                        .stroke(egui::Stroke::new(1.0_f32, if is_active { accent() } else { line() }))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.spacing_mut().item_spacing.y = 4.0;
                                            if !self.lunar.compact {
                                                ui.set_min_height(100.0);
                                            }
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(p.tier.short())
                                                        .size(9.5)
                                                        .strong()
                                                        .color(if is_active || ready_state { accent() } else { dim() }),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        ui.label(
                                                            RichText::new(if ready_state { "●" } else { "○" })
                                                                .size(10.0)
                                                                .color(if ready_state { accent() } else { dim() }),
                                                        );
                                                    },
                                                );
                                            });
                                            ui.label(RichText::new(p.name).size(13.5).strong().color(ink()));
                                            let model_hint = if is_active && !self.model.trim().is_empty() {
                                                self.model.trim()
                                            } else if p.default_model.is_empty() {
                                                "Custom / sign-in model"
                                            } else {
                                                p.default_model
                                            };
                                            ui.label(RichText::new(model_hint).size(11.0).color(dim()));
                                            ui.add_space(4.0);
                                            if ui
                                                .add_enabled(
                                                    !is_active,
                                                    egui::Button::new(
                                                        RichText::new(if is_active { "Active" } else { "Select" })
                                                            .size(11.5)
                                                            .color(if is_active { dim() } else { accent() }),
                                                    )
                                                    .min_size(Vec2::new(ui.available_width(), 26.0)),
                                                )
                                                .clicked()
                                            {
                                                next_provider = Some(p.id.to_owned());
                                            }
                                        });
                                });
                            }
                        });
                        ui.add_space(4.0);
                    }
                    if let Some(pid) = next_provider {
                        self.switch_provider(&pid);
                    }
                }
            },
        );
    }

    fn lunar_voice(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        let mic_name = if self.device.is_empty() {
            "System default microphone".to_owned()
        } else {
            self.device.clone()
        };
        let stt_label = STT_ENGINES
            .iter()
            .find(|s| s.0 == self.stt_engine)
            .map_or("Auto Hybrid", |s| s.1);
        let hud_label = HUD_POSITIONS
            .iter()
            .find(|&&(id, _)| id == self.hud_position)
            .map_or("Top center", |&(_, lbl)| lbl);

        if let Some(choice) = task_choices(ui, "lunar_voice-tasks", Some(self.lunar.voice_section), &[
            ("Microphone", "Choose your input and how speaking starts."),
            ("Speech recognition", "Select the speech engine and custom vocabulary."),
            ("Voice replies", "Choose and download a speaking voice."),
            ("Screen & cursor", "Position the floating bar and preview the overlay.")
        ]) {
            self.lunar.voice_section = choice;
            self.lunar.voice_mic_open = choice == 0;
            self.lunar.voice_stt_open = choice == 1;
            self.lunar.tts_options = choice == 2;
            self.lunar.voice_overlay_open = choice == 3;
        }
        ui.add_space(10.0);
        let columns = 1;
        let cards = [self.lunar.voice_section.min(3)];
        for row in cards.chunks(columns) {
            ui.columns(columns, |cols| {
                for (col, &idx) in cols.iter_mut().zip(row) {
                    col.push_id(("lunar-voice-card", idx), |ui| match idx {
                        0 => {
                            let open = self.lunar.voice_mic_open;
                            panel()
                                .corner_radius(10)
                                .inner_margin(16)
                                .stroke(egui::Stroke::new(1.0_f32, if open { accent() } else { line() }))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    tile_heading(ui, 1, "Microphone", &mic_name, true, true);
                                    if ui
                                        .add_enabled(
                                            idle,
                                            egui::Button::new(
                                                RichText::new("Test microphone").size(11.5).color(accent()),
                                            )
                                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                                        )
                                        .clicked()
                                    {
                                        self.request("mic");
                                    }
                                    if options_button(ui, open).clicked() {
                                        self.lunar.voice_mic_open = !open;
                                        ui.ctx().request_repaint();
                                    }
                                    let status = if self.ptt { "PUSH-TO-TALK" } else { "HANDS-FREE READY" };
                                    status_bar(ui, status, true);
                                });
                        }
                        1 => {
                            let open = self.lunar.voice_stt_open;
                            panel()
                                .corner_radius(10)
                                .inner_margin(16)
                                .stroke(egui::Stroke::new(1.0_f32, if open { accent() } else { line() }))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    tile_heading(ui, 0, "Speech engine", stt_label, true, true);
                                    let filler_lbl = if self.stt_cleanup {
                                        "Filler cleanup: On"
                                    } else {
                                        "Filler cleanup: Off"
                                    };
                                    if ui
                                        .add_enabled(
                                            idle,
                                            egui::Button::new(RichText::new(filler_lbl).size(11.5).color(accent()))
                                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                                        )
                                        .clicked()
                                    {
                                        self.stt_cleanup = !self.stt_cleanup;
                                        self.request("settings");
                                    }
                                    if options_button(ui, open).clicked() {
                                        self.lunar.voice_stt_open = !open;
                                        ui.ctx().request_repaint();
                                    }
                                    status_bar(ui, "OFFLINE · ON-DEVICE", true);
                                });
                        }
                        2 => {
                            self.lunar_feature_tile(ui, 2, idle);
                        }
                        _ => {
                            let open = self.lunar.voice_overlay_open;
                            panel()
                                .corner_radius(10)
                                .inner_margin(16)
                                .stroke(egui::Stroke::new(1.0_f32, if open { accent() } else { line() }))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    let detail = format!("Floating bar · {hud_label}");
                                    tile_heading(ui, 9, "Screen & cursor", &detail, self.cursor, true);
                                    if ui
                                        .add_enabled(
                                            idle && !self.overlay_testing,
                                            egui::Button::new(
                                                RichText::new(if self.overlay_testing {
                                                    "Previewing…"
                                                } else {
                                                    "Preview overlay"
                                                })
                                                .size(11.5)
                                                .color(accent()),
                                            )
                                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                                        )
                                        .clicked()
                                    {
                                        self.test_overlay();
                                    }
                                    if options_button(ui, open).clicked() {
                                        self.lunar.voice_overlay_open = !open;
                                        ui.ctx().request_repaint();
                                    }
                                    status_bar(
                                        ui,
                                        if self.cursor { "DUAL CURSOR ON" } else { "CURSOR HIDDEN" },
                                        self.cursor,
                                    );
                                });
                        }
                    });
                }
            });
            ui.add_space(4.0);
        }

        if !self.heard.is_empty() || self.meter > 0.01 {
            panel().inner_margin(12).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    eyebrow(ui, "LIVE LEVEL");
                    draw_mic_bars(ui, self.meter, self.meter > 0.01 || !idle);
                    if !self.heard.is_empty() {
                        ui.add_space(12.0);
                        eyebrow(ui, "HEARD");
                        ui.label(RichText::new(&self.heard).color(ink()));
                    }
                });
            });
            ui.add_space(4.0);
        }

        show_drawer(
            ui,
            "lunar-voice-mic-drawer",
            self.lunar.voice_mic_open && self.lunar.voice_section == 0,
            self.lunar.reduced_motion,
            |ui| {
                panel().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    eyebrow(ui, "MICROPHONE OPTIONS");
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Input device").size(12.0).color(dim()));
                        egui::ComboBox::from_id_salt("lunar_mic_select")
                            .width(300.0)
                            .selected_text(if self.device.is_empty() {
                                "System default"
                            } else {
                                &self.device
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.device, String::new(), "System default");
                                for name in &self.devices {
                                    ui.selectable_value(&mut self.device, name.clone(), name);
                                }
                            });
                    });
                    ui.checkbox(&mut self.ptt, "Push to talk only (double-tap locks hands-free)");
                    ui.checkbox(&mut self.normalize, "Automatically boost quiet speech");
                    let sens_hint = if self.threshold < 0.35 {
                        "High sensitivity"
                    } else if self.threshold <= 0.60 {
                        "Balanced"
                    } else {
                        "Strict (noisy rooms)"
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Voice gate").size(12.0).color(dim()));
                        ui.add(egui::Slider::new(&mut self.threshold, 0.1..=0.95).step_by(0.01));
                        ui.label(RichText::new(sens_hint).size(11.5).color(accent()));
                    });
                    ui.add_space(4.0);
                    if ui.add_enabled(idle, button("Save settings")).clicked() {
                        self.request("settings");
                    }
                });
            },
        );

        show_drawer(
            ui,
            "lunar-voice-stt-drawer",
            self.lunar.voice_stt_open && self.lunar.voice_section == 1,
            self.lunar.reduced_motion,
            |ui| {
                panel().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    eyebrow(ui, "SPEECH RECOGNITION");
                    ui.add_space(4.0);
                    egui::ComboBox::from_id_salt("lunar_stt_select")
                        .width(320.0)
                        .selected_text(stt_label)
                        .show_ui(ui, |ui| {
                            for &(id, label, _) in STT_ENGINES {
                                ui.selectable_value(&mut self.stt_engine, id.into(), label);
                            }
                        });
                    if let Some(&(_, _, desc)) = STT_ENGINES.iter().find(|s| s.0 == self.stt_engine) {
                        ui.label(RichText::new(desc).size(11.5).color(dim()));
                    }
                    ui.add_space(4.0);
                    ui.checkbox(&mut self.stt_cleanup, "Remove filler words (um, uh) and stutters");
                    ui.label(RichText::new("Custom words & pronunciations").size(12.0).color(dim()));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.stt_vocab)
                            .hint_text("e.g. Niri, FreeDive, sky dive=SkyDev")
                            .desired_width(340.0),
                    );
                    ui.add_space(4.0);
                    if ui.add_enabled(idle, button("Save settings")).clicked() {
                        self.request("settings");
                    }
                });
            },
        );

        show_drawer(
            ui,
            "lunar-voice-tts-drawer",
            (self.lunar.tts_options || self.tts_downloading) && self.lunar.voice_section == 2,
            self.lunar.reduced_motion,
            |ui| {
                self.tts_settings_card(ui);
            },
        );

        show_drawer(
            ui,
            "lunar-voice-overlay-drawer",
            self.lunar.voice_overlay_open && self.lunar.voice_section == 3,
            self.lunar.reduced_motion,
            |ui| {
                panel().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    eyebrow(ui, "FLOATING BAR POSITION");
                    ui.add_space(4.0);
                    for row in 0..2 {
                        ui.columns(3, |cols| {
                            for col in 0..3 {
                                let (id, label) = HUD_POSITIONS[row * 3 + col];
                                let selected = self.hud_position == id;
                                if cols[col].selectable_label(selected, label).clicked() {
                                    self.hud_position = id.into();
                                }
                            }
                        });
                    }
                    ui.add_space(6.0);
                    ui.checkbox(&mut self.cursor, "Show dedicated FreeDive cursor");
                    ui.checkbox(
                        &mut self.include_overlay_in_screenshots,
                        "Include on-screen drawings in screenshots",
                    );
                    ui.add_space(4.0);
                    if ui.add_enabled(idle, button("Save settings")).clicked() {
                        self.request("settings");
                    }
                });
            },
        );
    }

    fn lunar_settings(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        let enabled_count = (0..MODULES.len()).filter(|&i| self.module_enabled(i)).count();
        if let Some(choice) = task_choices(ui, "lunar_settings-tasks", Some(self.lunar.settings_section), &[
            ("Quick profiles", "Choose a preset or customize individual modules."),
            ("Live mode", "Configure continuous voice and screen interaction."),
            ("Comfort & system", "Adjust motion, layout and view diagnostics."),
            ("Updates", "Terminal Velocity fast patches and full releases.")
        ]) {
            self.lunar.settings_section = choice;
            self.lunar.settings_live_open = choice == 1;
            self.lunar.settings_system_open = choice == 2;
        }
        ui.add_space(10.0);
        let columns = 1;
        let cards = [self.lunar.settings_section.min(3)];
        for row in cards.chunks(columns) {
            ui.columns(columns, |cols| {
                for (col, &idx) in cols.iter_mut().zip(row) {
                    col.push_id(("lunar-settings-card", idx), |ui| match idx {
                        0 => {
                            panel()
                                .corner_radius(10)
                                .inner_margin(16)
                                .stroke(egui::Stroke::new(1.0_f32, line()))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    tile_heading(
                                        ui,
                                        4,
                                        "Quick profiles",
                                        "Tune all modules in a single click.",
                                        enabled_count > 0,
                                        true,
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.add_enabled(idle, egui::Button::new("Balanced")).clicked() {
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
                                            self.mod_atspi = true;
                                            self.request("settings");
                                        }
                                        if ui.add_enabled(idle, egui::Button::new("Minimal")).clicked() {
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
                                            self.request("settings");
                                        }
                                    });
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Customize in Module locker").size(11.5).color(accent()),
                                            )
                                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                                        )
                                        .clicked()
                                    {
                                        self.select_tab(Tab::Dashboard);
                                    }
                                    status_bar(
                                        ui,
                                        &format!("{enabled_count} / {} MODULES ACTIVE", MODULES.len()),
                                        enabled_count > 0,
                                    );
                                });
                        }
                        1 => {
                            let open = self.lunar.settings_live_open;
                            panel()
                                .corner_radius(10)
                                .inner_margin(16)
                                .stroke(egui::Stroke::new(1.0_f32, if open { accent() } else { line() }))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    tile_heading(
                                        ui,
                                        13,
                                        "Live stream mode",
                                        "Continuous real-time voice and screen.",
                                        self.live_mode,
                                        true,
                                    );
                                    let toggle_lbl = if self.live_mode {
                                        "Disable live mode"
                                    } else {
                                        "Enable live mode"
                                    };
                                    if ui
                                        .add_enabled(
                                            idle,
                                            egui::Button::new(RichText::new(toggle_lbl).size(11.5).color(accent()))
                                                .min_size(Vec2::new(ui.available_width(), 28.0)),
                                        )
                                        .clicked()
                                    {
                                        self.live_mode = !self.live_mode;
                                        self.request("settings");
                                    }
                                    if options_button(ui, open).clicked() {
                                        self.lunar.settings_live_open = !open;
                                        ui.ctx().request_repaint();
                                    }
                                    status_bar(
                                        ui,
                                        if self.live_mode {
                                            "LIVE ENABLED"
                                        } else {
                                            "STANDARD MODE"
                                        },
                                        self.live_mode,
                                    );
                                });
                        }
                        2 => {
                            let open = self.lunar.settings_system_open;
                            panel()
                                .corner_radius(10)
                                .inner_margin(16)
                                .stroke(egui::Stroke::new(1.0_f32, if open { accent() } else { line() }))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 5.0;
                                    tile_heading(
                                        ui,
                                        11,
                                        "Comfort & system",
                                        "Layout density, motion and health.",
                                        true,
                                        true,
                                    );
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Open Appearance").size(11.5).color(accent()),
                                            )
                                            .min_size(Vec2::new(ui.available_width(), 28.0)),
                                        )
                                        .clicked()
                                    {
                                        self.select_tab(Tab::Lunar);
                                    }
                                    if options_button(ui, open).clicked() {
                                        self.lunar.settings_system_open = !open;
                                        ui.ctx().request_repaint();
                                    }
                                    status_bar(
                                        ui,
                                        if self.lunar.compact {
                                            "COMPACT LAYOUT"
                                        } else {
                                            "CARD LAYOUT"
                                        },
                                        true,
                                    );
                                });
                        }
                        _ => {
                            panel()
                                .corner_radius(10)
                                .inner_margin(16)
                                .stroke(egui::Stroke::new(1.0_f32, line()))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.spacing_mut().item_spacing.y = 6.0;
                                    tile_heading(
                                        ui,
                                        11,
                                        "Updates · Terminal Velocity",
                                        "Fast Python patches (~500 KB) and full AppImage / Arch releases.",
                                        self.updater.tv_available || self.updater.release_available,
                                        true,
                                    );
                                    let ver_line = if self.updater.tv_active && !self.updater.active_patch.is_empty() {
                                        format!(
                                            "v{} · {} ({})",
                                            self.updater.current_version,
                                            self.updater.active_patch,
                                            self.updater.install_label
                                        )
                                    } else {
                                        format!("v{} · {}", self.updater.current_version, self.updater.install_label)
                                    };
                                    ui.label(RichText::new(ver_line).size(12.0).color(dim()));
                                    if !self.updater.message.is_empty() {
                                        ui.label(RichText::new(&self.updater.message).size(12.0).color(ink()));
                                    }
                                    if self.updater.busy {
                                        let frac = (self.updater.progress_pct / 100.0).clamp(0.0, 1.0);
                                        ui.add(
                                            egui::ProgressBar::new(frac).text(if self.updater.progress_label.is_empty() {
                                                format!("{:.0}%", self.updater.progress_pct)
                                            } else {
                                                format!("{} ({:.0}%)", self.updater.progress_label, self.updater.progress_pct)
                                            }),
                                        );
                                    }
                                    if self.updater.tv_available && !self.updater.tv_notes.is_empty() {
                                        ui.label(RichText::new(&self.updater.tv_notes).size(11.5).color(dim()));
                                    }
                                    if self.updater.release_available && !self.updater.release_notes.is_empty() {
                                        ui.label(RichText::new(&self.updater.release_notes).size(11.5).color(dim()));
                                    }
                                    ui.add_space(4.0);
                                    let can_act = idle && !self.updater.busy;
                                    ui.horizontal_wrapped(|ui| {
                                        if ui
                                            .add_enabled(
                                                can_act,
                                                egui::Button::new(
                                                    RichText::new("Check for updates").size(11.5).color(accent()),
                                                ),
                                            )
                                            .clicked()
                                        {
                                            self.updater.busy = true;
                                            self.updater.progress_label = "Checking GitHub Releases…".into();
                                            self.request("update_check");
                                        }
                                        if self.updater.tv_available {
                                            let kb = (self.updater.tv_size / 1024).max(1);
                                            let lbl = format!("Install {} ({kb} KB)", self.updater.tv_patch_id);
                                            if ui
                                                .add_enabled(
                                                    can_act,
                                                    egui::Button::new(RichText::new(lbl).size(11.5).color(accent())),
                                                )
                                                .clicked()
                                            {
                                                self.updater.busy = true;
                                                self.updater.progress_pct = 0.0;
                                                self.updater.progress_label =
                                                    format!("Downloading {}…", self.updater.tv_patch_id);
                                                self.request("update_apply_tv");
                                            }
                                        }
                                        if self.updater.release_available {
                                            if self.updater.can_self_update_appimage {
                                                let mb = (self.updater.appimage_size as f64 / (1024.0 * 1024.0)).max(1.0);
                                                let lbl = format!("Update to v{} ({mb:.0} MB)", self.updater.latest_version);
                                                if ui
                                                    .add_enabled(
                                                        can_act,
                                                        egui::Button::new(RichText::new(lbl).size(11.5).color(accent())),
                                                    )
                                                    .clicked()
                                                {
                                                    self.updater.busy = true;
                                                    self.updater.progress_pct = 0.0;
                                                    self.updater.progress_label =
                                                        format!("Downloading v{}…", self.updater.latest_version);
                                                    self.request("update_apply_appimage");
                                                }
                                            } else if self.updater.install_mode == "aur"
                                                && !self.updater.aur_command.is_empty()
                                            {
                                                let lbl = format!("Copy: {}", self.updater.aur_command);
                                                if ui
                                                    .add(egui::Button::new(RichText::new(lbl).size(11.5)))
                                                    .clicked()
                                                {
                                                    self.ctx.copy_text(self.updater.aur_command.clone());
                                                    self.status = format!(
                                                        "Copied `{}` to clipboard",
                                                        self.updater.aur_command
                                                    );
                                                }
                                            } else {
                                                let url = if self.updater.release_url.is_empty() {
                                                    self.updater.releases_url.clone()
                                                } else {
                                                    self.updater.release_url.clone()
                                                };
                                                if ui
                                                    .add(egui::Button::new(RichText::new("Open release").size(11.5)))
                                                    .clicked()
                                                {
                                                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                                                }
                                            }
                                        }
                                        if self.updater.tv_active
                                            && ui
                                                .add_enabled(
                                                    can_act,
                                                    egui::Button::new(RichText::new("Rollback patch").size(11.5)),
                                                )
                                                .clicked()
                                        {
                                            self.request("update_rollback_tv");
                                        }
                                        if self.updater.restart_required
                                            && ui
                                                .add(egui::Button::new(
                                                    RichText::new("Restart FreeDive").size(11.5).color(accent()),
                                                ))
                                                .clicked()
                                        {
                                            self.restart_self();
                                        }
                                    });
                                    status_bar(
                                        ui,
                                        if self.updater.release_available {
                                            "NEW RELEASE AVAILABLE"
                                        } else if self.updater.tv_available {
                                            "TERMINAL VELOCITY READY"
                                        } else {
                                            "CHANNEL: TERMINAL VELOCITY"
                                        },
                                        self.updater.tv_available || self.updater.release_available || self.updater.tv_active,
                                    );
                                });
                        }
                    });
                }
            });
            ui.add_space(4.0);
        }

        show_drawer(
            ui,
            "lunar-settings-live-drawer",
            self.lunar.settings_live_open && self.lunar.settings_section == 1,
            self.lunar.reduced_motion,
            |ui| {
                self.live_settings(ui);
            },
        );

        show_drawer(
            ui,
            "lunar-settings-system-drawer",
            self.lunar.settings_system_open && self.lunar.settings_section == 2,
            self.lunar.reduced_motion,
            |ui| {
                panel().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    eyebrow(ui, "INTERFACE & HEALTH");
                    ui.add_space(4.0);
                    let mut changed = false;
                    changed |= ui
                        .checkbox(&mut self.lunar.compact, "Compact single-column cards")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.lunar.reduced_motion, "Reduce interface animations")
                        .changed();
                    if changed {
                        self.save_appearance();
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(idle, egui::Button::new("Copy health report")).clicked() {
                            self.request("diagnostics");
                        }
                        if !self.diagnostics_text.is_empty() {
                            ui.label(RichText::new("Health report ready").size(11.5).color(accent()));
                        }
                    });
                });
            },
        );
    }

    fn lunar_reports(&mut self, ui: &mut egui::Ui) {
        let idle = self.workers.is_empty();
        let total = self.report.items.len();
        let replied_count = self.report.items.iter().filter(|r| !r.replies.is_empty()).count();

        // Clean 2-pill switcher matching Home's Overview | Manage modules style
        ui.horizontal_wrapped(|ui| {
            let new_sel = self.report.subtab == 0;
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("New report")
                            .size(13.0)
                            .color(if new_sel { ink() } else { dim() }),
                    )
                    .fill(if new_sel { tint() } else { Color32::TRANSPARENT })
                    .stroke(egui::Stroke::new(1.0_f32, if new_sel { accent() } else { line() }))
                    .corner_radius(10)
                    .min_size(Vec2::new(112.0, 32.0)),
                )
                .clicked()
            {
                self.report.subtab = 0;
            }
            let list_sel = self.report.subtab == 1;
            let list_lbl = if replied_count > 0 {
                format!("My reports ({total} · {replied_count} replied)")
            } else if total > 0 {
                format!("My reports ({total})")
            } else {
                "My reports".into()
            };
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(list_lbl)
                            .size(13.0)
                            .color(if list_sel { ink() } else { dim() }),
                    )
                    .fill(if list_sel { tint() } else { Color32::TRANSPARENT })
                    .stroke(egui::Stroke::new(1.0_f32, if list_sel { accent() } else { line() }))
                    .corner_radius(10)
                    .min_size(Vec2::new(124.0, 32.0)),
                )
                .clicked()
            {
                self.report.subtab = 1;
            }
        });
        ui.add_space(12.0);

        if self.report.subtab == 0 {
            panel().corner_radius(14).inner_margin(22).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.0;
                eyebrow(ui, "TOPIC");
                ui.horizontal_wrapped(|ui| {
                    for cat in ["Bug / Crash", "Voice / Mic", "Local AI", "UI / Visual", "Idea"] {
                        let active = self.report.category == cat;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(cat)
                                        .size(12.0)
                                        .color(if active { ink() } else { dim() }),
                                )
                                .fill(if active { tint() } else { Color32::TRANSPARENT })
                                .stroke(egui::Stroke::new(1.0_f32, if active { accent() } else { line() }))
                                .corner_radius(16)
                                .min_size(Vec2::new(0.0, 28.0)),
                            )
                            .clicked()
                        {
                            self.report.category = if active { String::new() } else { cat.into() };
                        }
                    }
                });

                ui.add_space(2.0);
                eyebrow(ui, "SUMMARY");
                ui.add(
                    egui::TextEdit::singleline(&mut self.report.title)
                        .hint_text("One-line title (optional)")
                        .margin(egui::Margin::symmetric(12, 9))
                        .desired_width(f32::INFINITY),
                );

                eyebrow(ui, "DETAILS");
                ui.add(
                    egui::TextEdit::multiline(&mut self.report.description)
                        .hint_text("Tell us what happened, what you said or clicked, and what you expected…")
                        .margin(egui::Margin::symmetric(12, 10))
                        .desired_rows(5)
                        .desired_width(f32::INFINITY),
                );

                // Clean screenshot attachment pill (no raw path box)
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            idle && !self.report.sending,
                            egui::Button::new(RichText::new("+ Attach screenshot").size(12.0).color(ink()))
                                .corner_radius(10)
                                .min_size(Vec2::new(0.0, 30.0)),
                        )
                        .clicked()
                    {
                        self.request("report_pick_screenshot");
                    }
                    if !self.report.screenshot_path.is_empty() {
                        let fname = std::path::Path::new(&self.report.screenshot_path)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("screenshot");
                        ui.label(RichText::new(format!("Attached: {fname}")).size(12.0).color(accent()));
                        if ui
                            .add(egui::Button::new(RichText::new("Remove").size(11.5).color(dim())).corner_radius(8))
                            .clicked()
                        {
                            self.report.screenshot_path.clear();
                        }
                    } else {
                        ui.label(RichText::new("Optional · PNG or JPG").size(11.5).color(dim()));
                    }
                });

                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.report.include_diag, "Include redacted system diagnostics & logs");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let lbl = if self.report.sending { "Sending…" } else { "Send report" };
                        if ui
                            .add_enabled(
                                idle && !self.report.sending && !self.report.description.trim().is_empty(),
                                button(lbl),
                            )
                            .clicked()
                        {
                            self.submit_issue_report();
                        }
                    });
                });
                if !self.report.status_msg.is_empty() {
                    ui.label(RichText::new(&self.report.status_msg).size(12.0).color(accent()));
                }
            });
        } else {
            panel().corner_radius(14).inner_margin(22).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    eyebrow(ui, "SUBMITTED REPORTS & REPLIES");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let lbl = if self.report.refreshing {
                            "Checking…"
                        } else {
                            "Check for replies"
                        };
                        if ui
                            .add_enabled(
                                idle && !self.report.refreshing,
                                egui::Button::new(RichText::new(lbl).size(12.0).color(accent()))
                                    .corner_radius(10)
                                    .min_size(Vec2::new(0.0, 30.0)),
                            )
                            .clicked()
                        {
                            self.report.refreshing = true;
                            self.report.status_msg = "Checking for replies…".into();
                            self.request("report_refresh_replies");
                        }
                    });
                });
                if !self.report.status_msg.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&self.report.status_msg).size(12.0).color(accent()));
                }
                ui.add_space(8.0);
                if self.report.items.is_empty() {
                    ui.label(
                        RichText::new("No reports sent from this PC yet. Submit one under New report and replies will appear here.")
                            .size(12.5)
                            .color(dim()),
                    );
                } else {
                    for entry in &self.report.items {
                        panel()
                            .corner_radius(12)
                            .inner_margin(14)
                            .stroke(egui::Stroke::new(1.0_f32, line()))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    let heading = if entry.title.is_empty() { "Bug report" } else { &entry.title };
                                    ui.label(RichText::new(heading).size(13.5).strong().color(ink()));
                                    ui.label(
                                        RichText::new(format!("· {} · #{}", entry.status.to_uppercase(), entry.id))
                                            .size(11.0)
                                            .color(if entry.replies.is_empty() { dim() } else { accent() }),
                                    );
                                });
                                if !entry.description.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(&entry.description).size(12.5).color(dim()));
                                }
                                for rep in &entry.replies {
                                    ui.add_space(8.0);
                                    panel()
                                        .corner_radius(10)
                                        .inner_margin(12)
                                        .stroke(egui::Stroke::new(1.0_f32, accent()))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.label(
                                                RichText::new("MAINTAINER REPLY")
                                                    .size(10.0)
                                                    .strong()
                                                    .color(accent()),
                                            );
                                            ui.add_space(2.0);
                                            ui.label(RichText::new(&rep.message).size(12.5).color(ink()));
                                        });
                                }
                            });
                        ui.add_space(8.0);
                    }
                }
            });
        }
    }

    pub(super) fn lunar_colour_themes(&mut self, ui: &mut egui::Ui) {
        let (current_id, current_name, _, _, _) = self.lunar.active_theme();
        ui.horizontal_wrapped(|ui| {
            ui.heading("Colour & theme");
            ui.add_space(8.0);
            let btn_lbl = if self.lunar.custom_theme_open {
                "Close theme creator"
            } else {
                "+ Create custom theme"
            };
            if ui
                .add(egui::Button::new(RichText::new(btn_lbl).size(12.0).color(accent())).corner_radius(8))
                .clicked()
            {
                self.lunar.custom_theme_open = !self.lunar.custom_theme_open;
            }
        });
        ui.label(format!(
            "{} dark palettes{} · Colours change independently of your icons and cursor.",
            themes::THEMES.len(),
            if self.lunar.custom_themes.is_empty() {
                String::new()
            } else {
                format!(" + {} custom", self.lunar.custom_themes.len())
            }
        ));
        ui.label(format!("Selected: {current_name}"));
        if !self.lunar.enabled {
            ui.label("Your selection will be used when you switch to Lunar UI.");
        }
        if self.lunar.custom_theme_open {
            ui.add_space(8.0);
            let bg_hex = themes::pack_rgb(self.lunar.custom_bg);
            let surf_hex = themes::pack_rgb(self.lunar.custom_surface);
            let acc_hex = themes::pack_rgb(self.lunar.custom_accent);
            panel()
                .corner_radius(10)
                .inner_margin(14)
                .stroke(egui::Stroke::new(1.0_f32, accent()))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    eyebrow(ui, "CUSTOM THEME CREATOR");
                    ui.label(
                        RichText::new("Pick your own background, card surface, and accent colours.")
                            .size(12.0)
                            .color(dim()),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Theme name").size(12.0).color(dim()));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.lunar.custom_theme_name)
                                .hint_text("e.g. Midnight Neon")
                                .desired_width(200.0),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Background").size(12.0).color(dim()));
                        ui.color_edit_button_srgb(&mut self.lunar.custom_bg);
                        ui.label(RichText::new(themes::format_hex(bg_hex)).size(11.0).monospace().color(dim()));
                        ui.add_space(10.0);
                        ui.label(RichText::new("Card surface").size(12.0).color(dim()));
                        ui.color_edit_button_srgb(&mut self.lunar.custom_surface);
                        ui.label(RichText::new(themes::format_hex(surf_hex)).size(11.0).monospace().color(dim()));
                        ui.add_space(10.0);
                        ui.label(RichText::new("Accent").size(12.0).color(dim()));
                        ui.color_edit_button_srgb(&mut self.lunar.custom_accent);
                        ui.label(RichText::new(themes::format_hex(acc_hex)).size(11.0).monospace().color(dim()));
                    });
                    ui.add_space(8.0);
                    let (r, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width().min(320.0), 34.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, 8, themes::rgb(bg_hex));
                    ui.painter()
                        .rect_stroke(r, 8, egui::Stroke::new(1.0_f32, themes::rgb(acc_hex)), egui::StrokeKind::Inside);
                    for (i, c) in [surf_hex, acc_hex, 0xe8f1fc].iter().enumerate() {
                        ui.painter().circle_filled(
                            r.left_center() + Vec2::new(18.0 + i as f32 * 24.0, 0.0),
                            7.0,
                            themes::rgb(*c),
                        );
                    }
                    ui.add_space(6.0);
                    let can_save = !self.lunar.custom_theme_name.trim().is_empty();
                    if ui
                        .add_enabled(can_save, button("Save & apply custom theme"))
                        .clicked()
                    {
                        let name = self.lunar.custom_theme_name.trim().to_owned();
                        let id = themes::custom_id_from_name(&name);
                        let entry = themes::CustomTheme {
                            id: id.clone(),
                            name: name.clone(),
                            background: bg_hex,
                            surface: surf_hex,
                            accent: acc_hex,
                        };
                        if let Some(existing) = self.lunar.custom_themes.iter_mut().find(|t| t.id == id) {
                            *existing = entry;
                        } else {
                            self.lunar.custom_themes.push(entry);
                        }
                        self.lunar.colour_theme = id;
                        self.lunar.custom_theme_name.clear();
                        self.lunar.custom_theme_open = false;
                        self.save_appearance();
                        self.status = format!("Saved custom theme '{name}'");
                        ui.ctx().request_repaint();
                    }
                });
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.lunar.theme_search)
                    .hint_text("Find a theme…")
                    .desired_width(180.0),
            );
            for (i, label) in ["All", "Night", "Nature", "Soft", "Warm", "Neutral", "Custom"]
                .iter()
                .enumerate()
            {
                ui.selectable_value(&mut self.lunar.theme_group, i, *label);
            }
        });
        let group = ["All", "Night", "Nature", "Soft", "Warm", "Neutral", "Custom"][self.lunar.theme_group.min(6)];
        let query = self.lunar.theme_search.trim().to_lowercase();
        let mut visible: Vec<(String, String, &'static str, u32, u32, u32, bool)> = Vec::new();
        for c in &self.lunar.custom_themes {
            if (group == "All" || group == "Custom") && c.name.to_lowercase().contains(&query) {
                visible.push((c.id.clone(), c.name.clone(), "Custom", c.background, c.surface, c.accent, true));
            }
        }
        for t in &themes::THEMES {
            if (group == "All" || group == t.group) && t.name.to_lowercase().contains(&query) {
                visible.push((
                    t.id.to_owned(),
                    t.name.to_owned(),
                    t.group,
                    t.background,
                    t.surface,
                    t.accent,
                    false,
                ));
            }
        }
        ui.add_space(10.0);
        let columns = (ui.available_width() / 230.0).floor().clamp(1.0, 4.0) as usize;
        let mut chosen: Option<String> = None;
        let mut to_delete: Option<String> = None;
        for row in visible.chunks(columns) {
            ui.columns(columns, |cols| {
                for (ui, (id, name, grp, bg, surf, acc, is_custom)) in cols.iter_mut().zip(row) {
                    ui.push_id(id.as_str(), |ui| {
                        let selected = current_id == *id;
                        egui::Frame::new()
                            .fill(themes::rgb(*surf))
                            .stroke(egui::Stroke::new(
                                if selected { 2.0_f32 } else { 1.0_f32 },
                                themes::rgb(*acc),
                            ))
                            .corner_radius(10)
                            .inner_margin(14)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(name.as_str()).size(15.0).strong().color(ink()));
                                    if *is_custom
                                        && ui
                                            .small_button(RichText::new("Delete").size(10.5).color(dim()))
                                            .clicked()
                                    {
                                        to_delete = Some(id.clone());
                                    }
                                });
                                ui.label(RichText::new(*grp).size(11.0).color(dim()));
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), egui::Sense::hover());
                                ui.painter().rect_filled(r, 6, themes::rgb(*bg));
                                for (i, c) in [*surf, *acc, 0xe8f1fc].iter().enumerate() {
                                    ui.painter().circle_filled(
                                        r.left_center() + Vec2::new(17.0 + i as f32 * 24.0, 0.0),
                                        7.0,
                                        themes::rgb(*c),
                                    );
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(if selected { "Selected" } else { "Apply theme" })
                                                .color(themes::rgb(*bg)),
                                        )
                                        .fill(themes::rgb(*acc))
                                        .min_size(Vec2::new(ui.available_width(), 30.0)),
                                    )
                                    .clicked()
                                {
                                    chosen = Some(id.clone());
                                }
                            });
                    });
                }
            });
            ui.add_space(8.0);
        }
        if visible.is_empty() {
            ui.label("No themes match this search.");
            if ui.button("Clear filters").clicked() {
                self.lunar.theme_search.clear();
                self.lunar.theme_group = 0;
            }
        }
        ui.add_space(8.0);
        if ui.button("Restore Lunar colours").clicked() {
            chosen = Some("lunar".to_owned());
        }
        if let Some(del_id) = to_delete {
            self.lunar.custom_themes.retain(|t| t.id != del_id);
            if self.lunar.colour_theme == del_id {
                self.lunar.colour_theme = "lunar".to_owned();
            }
            self.save_appearance();
            self.status = "Removed custom theme".into();
            ui.ctx().request_repaint();
        } else if let Some(id) = chosen {
            self.lunar.colour_theme = id;
            self.save_appearance();
            ui.ctx().request_repaint();
        }
    }

    fn lunar_navigation(&mut self, ui: &mut egui::Ui, _vertical: bool) {
        let columns = if ui.available_width() >= 760.0 { NAV_TABS.len() } else { 4 };
        for row in NAV_TABS.chunks(columns) {
            ui.columns(row.len(), |cols| {
                for (ui, &(tab, _)) in cols.iter_mut().zip(row) {
                    let label = match tab {
                        Tab::Dashboard => "Home",
                        Tab::Models => "Models",
                        Tab::Voice => "Voice",
                        Tab::Saved => "Saved",
                        Tab::Reports => "Reports",
                        Tab::Settings => "Settings",
                        Tab::Lunar => "Appearance",
                    };
                    let selected = self.page == tab;
                    let icon = egui::Image::new((self.icon_id(icon_for_tab(tab)), Vec2::splat(18.0)));
                    if ui
                        .add(
                            egui::Button::image_and_text(
                                icon,
                                RichText::new(label)
                                    .size(12.5)
                                    .color(if selected { ink() } else { dim() }),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend)
                            .fill(if selected { tint() } else { Color32::TRANSPARENT })
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(14)
                            .min_size(Vec2::new(ui.available_width(), 42.0)),
                        )
                        .clicked()
                    {
                        self.select_tab(tab);
                    }
                }
            });
        }
    }

    fn lunar_resource_packs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (idx, label) in [(0usize, "Icon Packs"), (1usize, "Cursors"), (2usize, "Colour & theme")] {
                let active = self.packs_subtab == idx;
                let resp = ui.add(
                    egui::Button::new(
                        RichText::new(label)
                            .size(12.5)
                            .color(if active { ink() } else { dim() }),
                    )
                    .fill(if active { tint() } else { Color32::TRANSPARENT })
                    .stroke(egui::Stroke::new(1.0_f32, if active { accent() } else { line() }))
                    .corner_radius(8),
                );
                if resp.clicked() {
                    self.packs_subtab = idx;
                }
            }
        });
        if self.packs_subtab == 0 {
            ui.horizontal(|ui| {
                let toggle_lbl = if self.pack_import_open {
                    "Hide import"
                } else {
                    "+ Import custom pack"
                };
                if ui
                    .add(egui::Button::new(RichText::new(toggle_lbl).size(12.0).color(accent())).corner_radius(8))
                    .clicked()
                {
                    self.pack_import_open = !self.pack_import_open;
                }
            });
        }
        ui.add_space(10.0);

        if self.packs_subtab == 2 {
            self.lunar_colour_themes(ui);
            return;
        }
        if self.packs_subtab == 1 {
            self.lunar_cursor_packs(ui);
            return;
        }

        let importing = self.workers.iter().any(|w| w.source == "import_icon_pack");
        if self.pack_import_open {
            panel()
                .corner_radius(10)
                .inner_margin(14)
                .stroke(egui::Stroke::new(1.0_f32, line()))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    eyebrow(ui, "IMPORT CUSTOM ICON PACK");
                    ui.label(
                        RichText::new("Supports 7×2, 4×4, or 5×4 sprite sheets (PNG/JPG/WebP), a .zip archive, or a folder of icons.")
                            .size(12.0)
                            .color(dim()),
                    );
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Pack name").size(12.0).color(dim()));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.pack_import_name)
                                .hint_text("Optional")
                                .desired_width(160.0),
                        );
                        ui.checkbox(&mut self.pack_import_nearest, "Crisp pixel scaling");
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !importing,
                                button(if importing { "Importing…" } else { "Upload Image / ZIP" }),
                            )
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
                            .add_enabled(
                                !importing,
                                egui::Button::new(RichText::new("Import Folder").size(12.5).color(ink()))
                                    .min_size(Vec2::new(112.0, 36.0)),
                            )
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
                            .add_enabled(
                                !importing && !self.pack_import_path.trim().is_empty(),
                                egui::Button::new(RichText::new("Import path").size(12.0).color(accent()))
                                    .min_size(Vec2::new(92.0, 32.0)),
                            )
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
            ui.add_space(10.0);
        }

        let packs = self.textures.icons.entries();
        let columns = if self.lunar.compact {
            1
        } else {
            (ui.available_width() / 360.0).floor().clamp(1.0, 2.0) as usize
        };
        let mut chosen: Option<String> = None;
        let mut to_delete: Option<String> = None;
        for row in packs.chunks(columns) {
            ui.columns(columns, |cols| {
                for (col, pack) in cols.iter_mut().zip(row) {
                    col.push_id(("lunar-pack", pack.id.as_str()), |ui| {
                        let active = self.lunar.icon_pack == pack.id;
                        panel()
                            .corner_radius(10)
                            .inner_margin(14)
                            .stroke(egui::Stroke::new(1.0_f32, if active { accent() } else { line() }))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 6.0;
                                ui.horizontal(|ui| {
                                    eyebrow(
                                        ui,
                                        if pack.is_default {
                                            "DEFAULT"
                                        } else if pack.is_custom {
                                            "CUSTOM"
                                        } else {
                                            "ICON PACK"
                                        },
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(if active { "● ACTIVE" } else { "○ READY" })
                                                .size(10.0)
                                                .strong()
                                                .color(if active { accent() } else { dim() }),
                                        );
                                    });
                                });
                                ui.label(RichText::new(&pack.name).size(15.5).strong().color(ink()));
                                ui.label(RichText::new(&pack.subtitle).size(11.5).color(dim()));
                                egui::Frame::new()
                                    .fill(background())
                                    .stroke(egui::Stroke::new(1.0_f32, line()))
                                    .corner_radius(8)
                                    .inner_margin(8)
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            for kind in icons::IconKind::ALL {
                                                let tex = self.textures.icons.id(&pack.id, kind);
                                                ui.add(egui::Image::new((tex, Vec2::splat(26.0))));
                                            }
                                        });
                                    });
                                ui.horizontal(|ui| {
                                    let btn_w = if pack.is_custom {
                                        (ui.available_width() - 80.0).max(110.0)
                                    } else {
                                        ui.available_width()
                                    };
                                    if ui
                                        .add_enabled(
                                            !active,
                                            egui::Button::new(
                                                RichText::new(if active { "Active" } else { "Apply pack" })
                                                    .size(11.5)
                                                    .color(if active { dim() } else { accent() }),
                                            )
                                            .min_size(Vec2::new(btn_w, 28.0)),
                                        )
                                        .clicked()
                                    {
                                        chosen = Some(pack.id.clone());
                                    }
                                    if pack.is_custom
                                        && ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("Delete")
                                                        .size(11.5)
                                                        .color(Color32::from_rgb(255, 164, 180)),
                                                )
                                                .min_size(Vec2::new(72.0, 28.0)),
                                            )
                                            .clicked()
                                    {
                                        to_delete = Some(pack.id.clone());
                                    }
                                });
                            });
                    });
                }
            });
            ui.add_space(6.0);
        }
        if let Some(id) = chosen {
            self.lunar.icon_pack = id;
            self.save_appearance();
        }
        if let Some(id) = to_delete {
            self.saved_request("delete_icon_pack", json!({ "pack_id": id }));
        }
    }

    fn lunar_cursor_packs(&mut self, ui: &mut egui::Ui) {
        let mut chosen: Option<String> = None;
        let active_idx = cursors::index_for_id(&self.lunar.cursor_pack);
        let active_tex = self.textures.cursors.id(&self.ctx, active_idx);
        let active_label = cursors::cursor_display_name(&self.lunar.cursor_pack);
        panel()
            .corner_radius(10)
            .inner_margin(14)
            .stroke(egui::Stroke::new(1.0_f32, line()))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Image::new((active_tex, Vec2::splat(34.0))));
                    ui.vertical(|ui| {
                        eyebrow(ui, "ACTIVE CURSOR");
                        ui.label(RichText::new(&active_label).size(14.5).strong().color(ink()));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.cursor_search)
                                .hint_text("Search cursors…")
                                .desired_width(175.0),
                        );
                        for (idx, label) in [(1usize, "Vibrant (58)"), (0usize, "Dark Lunar (58)")] {
                            let active = self.cursor_style_tab == idx;
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(label).size(11.5).color(if active {
                                        ink()
                                    } else {
                                        dim()
                                    }))
                                    .fill(if active { tint() } else { background() })
                                    .stroke(egui::Stroke::new(1.0_f32, if active { accent() } else { line() }))
                                    .corner_radius(8),
                                )
                                .clicked()
                            {
                                self.cursor_style_tab = idx;
                            }
                        }
                    });
                });
            });
        ui.add_space(10.0);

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
        let cols = if self.lunar.compact {
            3
        } else {
            ((ui.available_width() / 128.0).floor() as usize).clamp(3, 6)
        };
        for row in filtered.chunks(cols) {
            ui.columns(cols, |columns| {
                for (col, item) in columns.iter_mut().zip(row) {
                    let is_active = self.lunar.cursor_pack == item.id;
                    let tex = self.textures.cursors.id(&self.ctx, item.index);
                    col.push_id(("lunar-cursor", item.index), |ui| {
                        let resp = panel()
                            .corner_radius(10)
                            .inner_margin(10)
                            .fill(if is_active { tint() } else { surface() })
                            .stroke(egui::Stroke::new(1.0_f32, if is_active { accent() } else { line() }))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.vertical_centered(|ui| {
                                    ui.add(egui::Image::new((tex, Vec2::splat(44.0))));
                                    ui.add_space(3.0);
                                    ui.label(RichText::new(item.name).size(11.5).color(if is_active {
                                        accent()
                                    } else {
                                        ink()
                                    }));
                                });
                            })
                            .response
                            .interact(egui::Sense::click());
                        if resp.clicked() {
                            chosen = Some(item.id.clone());
                        }
                    });
                }
            });
            ui.add_space(6.0);
        }
        if let Some(id) = chosen {
            self.select_cursor_pack(&id);
        }
    }
}

// New features use the same tile anatomy as modules, with shared controls in drawers.
const FEATURES: [(&str, &str, usize, usize); 3] = [
    ("Live stream", "Voice and screen, in real time.", 2, 13),
    ("Local model library", "Download, run and manage offline AI.", 2, 11),
    ("Neural voice", "Choose how your assistant sounds.", 1, 2),
];

fn show_drawer(ui: &mut egui::Ui, id: &str, open: bool, reduced: bool, body: impl FnOnce(&mut egui::Ui)) {
    ui.push_id(id, |ui| {
        if reduced {
            if open {
                body(ui);
            }
        } else {
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), ui.id(), false);
            state.set_open(open);
            state.show_body_unindented(ui, body);
        }
    });
}

pub(super) fn tile_heading(ui: &mut egui::Ui, icon: usize, title: &str, detail: &str, on: bool, compact: bool) {
    if compact {
        ui.horizontal(|ui| {
            module_icon(ui, icon, 30.0, on);
            ui.label(RichText::new(title).size(15.0).strong().color(ink()));
        });
        ui.label(RichText::new(detail).size(12.0).color(dim()));
    } else {
        ui.vertical_centered(|ui| {
            ui.add_space(5.0);
            module_icon(ui, icon, 28.0, on);
            ui.add_space(7.0);
            ui.label(RichText::new(title).size(16.0).strong().color(ink()));
            ui.label(RichText::new(detail).size(11.0).color(dim()));
            ui.add_space(8.0);
        });
    }
}

fn options_button(ui: &mut egui::Ui, open: bool) -> egui::Response {
    ui.add_sized(
        Vec2::new(ui.available_width(), 28.0),
        egui::Button::new(
            RichText::new(if open { "Hide settings" } else { "Configure" })
                .size(10.5)
                .strong()
                .color(if open { accent() } else { dim() }),
        )
        .fill(surface())
        .stroke(egui::Stroke::new(1.0_f32, line()))
        .corner_radius(4),
    )
}

pub(super) fn status_bar(ui: &mut egui::Ui, text: &str, on: bool) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 23.0), egui::Sense::hover());
    ui.painter().rect_filled(
        r,
        4.0,
        if on {
            Color32::from_rgb(14, 49, 77)
        } else {
            Color32::from_rgb(19, 24, 32)
        },
    );
    let label = ui.painter().layout(
        text.to_owned(),
        egui::FontId::proportional(10.0),
        if on { accent() } else { dim() },
        r.width() - 8.0,
    );
    ui.painter()
        .with_clip_rect(r)
        .galley(r.center() - label.size() * 0.5, label, ink());
}

struct Module {
    name: &'static str,
    detail: &'static str,
    category: usize,
    description: &'static str,
    example: &'static str,
    requirement: &'static str,
}
const MODULES: [Module; 24] = [
    Module {
        name: "Voice cleanup",
        detail: "Keep the voice. Lose the noise.",
        category: 1,
        description: "Suppress background noise on the microphone stream before speech recognition.",
        example: "Useful with fans, keyboard noise or a busy room.",
        requirement: "Local CPU noise suppression",
    },
    Module {
        name: "Wake word",
        detail: "One phrase. Ready to listen.",
        category: 1,
        description: "Enable hands-free wake-word detection. Wake-word model files must already be installed; enabling this does not install them.",
        example: "Use your installed model's wake phrase.",
        requirement: "Requires local wake-word models",
    },
    Module {
        name: "Spoken replies",
        detail: "Give your assistant a voice.",
        category: 1,
        description: "Speak responses using the local voice engine. Kokoro voice files must be installed separately.",
        example: "Hear replies without switching windows.",
        requirement: "Requires Kokoro voice files",
    },
    Module {
        name: "Screen reader",
        detail: "Turn pixels into understanding.",
        category: 2,
        description: "Load local text recognition for screen-reading commands. Disabling it avoids loading the OCR model.",
        example: "Try: read this screen",
        requirement: "Local OCR model",
    },
    Module {
        name: "Smart matching",
        detail: "A little typo. Still understood.",
        category: 2,
        description: "Recover small transcription errors when matching safe instant commands.",
        example: "Useful when app names are transcribed imperfectly.",
        requirement: "Local command matching",
    },
    Module {
        name: "Quick math",
        detail: "Think it. Say it. Solve it.",
        category: 3,
        description: "Evaluate spoken arithmetic locally without sending it to a planner.",
        example: "Try: calculate 15% of 240",
        requirement: "No model required",
    },
    Module {
        name: "Unit converter",
        detail: "Different units. Same flow.",
        category: 3,
        description: "Convert everyday measurements including length, mass, temperature, storage and time.",
        example: "Try: convert 5 miles to km",
        requirement: "No model required",
    },
    Module {
        name: "Timers",
        detail: "Make room for your next moment.",
        category: 3,
        description: "Enable local countdowns, reminders and time queries.",
        example: "Try: set a timer for 5 minutes",
        requirement: "Desktop notifications",
    },
    Module {
        name: "Document reader",
        detail: "Local PDF & Office to Markdown.",
        category: 2,
        description: "Convert PDF, DOCX, XLSX, PPTX, and HTML files locally via MarkItDown (with stdlib fallback).",
        example: "Read downloaded documents locally.",
        requirement: "MarkItDown (MIT) or stdlib fallback",
    },
    Module {
        name: "Region capture",
        detail: "Select, capture and annotate.",
        category: 3,
        description: "Optional Wayland region capture & blur/annotation via grim + slurp + Satty; falls back to built-in overlay capture.",
        example: "Captures a chosen screen region.",
        requirement: "Optional grim / slurp / satty",
    },
    Module {
        name: "Offline search",
        detail: "Instant local FTS5 hybrid search.",
        category: 2,
        description: "Zero-daemon SQLite FTS5 + cosine search across FreeDive memory, clipboard history, and Downloads.",
        example: "0% idle CPU · no Docker or server.",
        requirement: "Built-in SQLite FTS5",
    },
    Module {
        name: "Smart Turn v3",
        detail: "Pause naturally without cutoffs.",
        category: 1,
        description: "Audio-native semantic turn detector (8 MB int8 ONNX) that avoids cutting off mid-sentence pauses.",
        example: "Falls back gracefully to Silero VAD when model is absent.",
        requirement: "Optional 8 MB ONNX · 0% idle CPU",
    },
    Module {
        name: "Clipboard memory",
        detail: "Search what you copied by voice.",
        category: 3,
        description: "Event-driven Wayland clipboard listener into SQLite FTS5. Redacts secrets and skips password managers.",
        example: "Try: what did I copy, or search my clipboard for invoice",
        requirement: "wl-paste · 0% idle CPU",
    },
    Module {
        name: "Privacy Shield",
        detail: "Keep passwords off the cloud.",
        category: 3,
        description: "Automatically blocks cloud screenshot uploads when password managers or private windows are focused.",
        example: "Protects KeePassXC, Bitwarden, 1Password & Incognito.",
        requirement: "Built-in · 0% idle CPU",
    },
    Module {
        name: "Local file finder",
        detail: "Find files & notes in <50 ms.",
        category: 3,
        description: "Zero-LLM local file and content search powered by fd / ripgrep with an automatic stdlib fallback.",
        example: "Try: find my physics notes, or find latest PDF in Downloads",
        requirement: "Optional fd / rg · 0% idle CPU",
    },
    Module {
        name: "Clean web reader",
        detail: "Read links without burning vision tokens.",
        category: 2,
        description: "Fetches public links with strict SSRF protection and extracts clean readable text.",
        example: "Blocks loopback/private IPs automatically.",
        requirement: "Optional trafilatura · stdlib fallback",
    },
    Module {
        name: "Voice macros",
        detail: "Multi-step routines in one phrase.",
        category: 3,
        description: "Trigger multi-step routines like 'study mode', 'focus mode', or custom saved workflows.",
        example: "Try: study mode, or list my macros",
        requirement: "Built-in · 0% idle CPU",
    },
    Module {
        name: "Focus Pomodoro",
        detail: "Study sprints & break coach.",
        category: 3,
        description: "Zero-CPU Pomodoro focus and break timers with desktop notifications.",
        example: "Try: start pomodoro, or take a 5 minute break",
        requirement: "Built-in · notify-send",
    },
    Module {
        name: "System health",
        detail: "Instant CPU, RAM, disk & lock.",
        category: 3,
        description: "Check CPU load, RAM, disk space, battery status, or lock your screen locally in <2 ms.",
        example: "Try: check RAM, system status, or lock screen",
        requirement: "Built-in · 0% idle CPU",
    },
    Module {
        name: "Voice to-dos",
        detail: "Hands-free tasks & quick notes.",
        category: 3,
        description: "Capture, list, complete, and clear quick to-do items offline with secret redaction.",
        example: "Try: add to todo revise calculus, or read my todos",
        requirement: "Built-in · 0% idle CPU",
    },
    Module {
        name: "WebRTC echo cancel",
        detail: "Speak freely over speakers.",
        category: 1,
        description: "Optional PipeWire WebRTC AEC3 echo cancellation for clean barge-in without headphones.",
        example: "Requires PipeWire echo-cancel module.",
        requirement: "Optional · libpipewire-module-echo-cancel",
    },
    Module {
        name: "AT-SPI2 UI tree",
        detail: "Native Linux accessibility targeting.",
        category: 2,
        description: "Optional AT-SPI2 D-Bus UI tree inspection for faster button and menu targeting on Linux.",
        example: "Off by default · 0% idle overhead.",
        requirement: "Optional · Linux AT-SPI2 D-Bus",
    },
    Module {
        name: "Built-in local AI",
        detail: "Optional llama-server vision engine.",
        category: 2,
        description: "Run local GGUF + mmproj vision models on 127.0.0.1 with KV prefix caching. Off by default for 0% idle overhead.",
        example: "Manage models in Local Models drawer.",
        requirement: "Optional · llama-server + GGUF",
    },
    Module {
        name: "UI-TARS grounding",
        detail: "Optional 7B GUI grounding preset.",
        category: 2,
        description: "Apache-2.0 GUI grounding preset (mid-GPU 6–8 GB VRAM). Off by default until downloaded and enabled.",
        example: "Best on 6–8 GB+ VRAM GPUs.",
        requirement: "Optional · 6–8 GB VRAM recommended",
    },
];

#[derive(Default)]
struct TileResult {
    options: bool,
    draft: Option<bool>,
    save: bool,
    cancel: bool,
}

fn module_tile(
    ui: &mut egui::Ui,
    index: usize,
    enabled: bool,
    compact: bool,
    open: bool,
    draft: Option<bool>,
    editable: bool,
) -> TileResult {
    let m = &MODULES[index];
    let mut result = TileResult::default();
    let border = if open { accent() } else { line() };
    egui::Frame::new()
        .fill(surface())
        .stroke(egui::Stroke::new(1.0_f32, border))
        .corner_radius(10)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            ui.set_min_width(ui.available_width());
            if !compact {
                ui.set_min_height(224.0);
            }
            tile_heading(ui, index, m.name, m.detail, enabled, compact);
            result.options = options_button(ui, open).clicked();
            status_bar(ui, if enabled { "ENABLED" } else { "DISABLED" }, enabled);
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                ui.id().with("options"),
                false,
            );
            state.set_open(open);
            let mut controls = |ui: &mut egui::Ui| {
                ui.add_space(8.0);
                ui.separator();
                eyebrow(ui, "MODULE OPTIONS");
                ui.label(RichText::new(m.description).size(12.0).color(ink()));
                ui.label(RichText::new(m.requirement).size(11.0).color(accent()));
                let mut next = draft.unwrap_or(enabled);
                ui.add_enabled_ui(editable, |ui| {
                    if ui
                        .checkbox(&mut next, format!("Enable {}", m.name.to_lowercase()))
                        .changed()
                    {
                        result.draft = Some(next);
                    }
                    ui.horizontal_wrapped(|ui| {
                        result.save = ui
                            .add_enabled(
                                draft.is_some_and(|v| v != enabled),
                                button("Apply change").min_size(Vec2::new(100.0, 28.0)),
                            )
                            .clicked();
                        if draft.is_some() {
                            result.cancel = ui.small_button("Reset").clicked();
                        }
                    });
                });
                if !editable {
                    ui.label(
                        RichText::new("Available when voice is stopped and setup is complete.")
                            .size(10.0)
                            .color(dim()),
                    );
                } else if draft.is_some_and(|v| v != enabled) {
                    ui.label(
                        RichText::new("Unsaved · applies to the next session")
                            .size(10.0)
                            .color(accent()),
                    );
                }
                ui.add_space(4.0);
                ui.label(RichText::new(m.example).size(11.0).italics().color(dim()));
            };
            if ui.style().animation_time == 0.0 {
                if open {
                    controls(ui);
                }
            } else {
                state.show_body_unindented(ui, controls);
            }
        });
    result
}

fn module_icon(ui: &mut egui::Ui, index: usize, size: f32, enabled: bool) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter();
    let c = r.center();
    let s = size * 0.29;
    let color = if enabled { accent() } else { dim() };
    let stroke = egui::Stroke::new(1.7_f32, color);
    p.rect_filled(r, 12.0, Color32::from_rgb(14, 30, 46));
    let point = |x: f32, y: f32| c + Vec2::new(x * s, y * s);
    let line = |a, b| {
        p.line_segment([a, b], stroke);
    };
    match index {
        0 => {
            for (i, h) in [0.35, 0.7, 1.0, 0.55, 0.3].iter().enumerate() {
                let x = (i as f32 - 2.0) * 0.42;
                line(point(x, -*h), point(x, *h));
            }
        }
        1 => {
            p.rect_stroke(
                egui::Rect::from_center_size(point(0.0, -0.2), Vec2::new(s * 0.6, s * 1.25)),
                6.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            line(point(-0.65, 0.0), point(-0.65, 0.5));
            line(point(-0.65, 0.5), point(0.0, 0.8));
            line(point(0.0, 0.8), point(0.65, 0.5));
            line(point(0.65, 0.5), point(0.65, 0.0));
            line(point(0.0, 0.8), point(0.0, 1.1));
        }
        2 => {
            p.add(egui::Shape::closed_line(
                vec![
                    point(-0.9, -0.3),
                    point(-0.3, -0.3),
                    point(0.3, -0.9),
                    point(0.3, 0.9),
                    point(-0.3, 0.3),
                    point(-0.9, 0.3),
                ],
                stroke,
            ));
            line(point(0.65, -0.5), point(0.95, 0.0));
            line(point(0.95, 0.0), point(0.65, 0.5));
        }
        3 => {
            p.rect_stroke(
                egui::Rect::from_center_size(c, Vec2::new(s * 1.7, s * 1.4)),
                3.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            line(point(-0.5, -0.3), point(0.5, -0.3));
            line(point(0.0, -0.3), point(0.0, 0.4));
        }
        4 => {
            p.add(egui::Shape::closed_line(
                vec![
                    point(0.0, -1.0),
                    point(0.3, -0.3),
                    point(1.0, 0.0),
                    point(0.3, 0.3),
                    point(0.0, 1.0),
                    point(-0.3, 0.3),
                    point(-1.0, 0.0),
                    point(-0.3, -0.3),
                ],
                stroke,
            ));
        }
        5 => {
            line(point(-0.8, -0.5), point(-0.1, -0.5));
            line(point(-0.45, -0.85), point(-0.45, -0.15));
            line(point(0.3, 0.2), point(0.95, 0.2));
            line(point(0.3, 0.65), point(0.95, 0.65));
        }
        6 => {
            line(point(-1.0, -0.4), point(0.9, -0.4));
            line(point(0.9, -0.4), point(0.4, -0.9));
            line(point(1.0, 0.4), point(-0.9, 0.4));
            line(point(-0.9, 0.4), point(-0.4, 0.9));
        }
        8 => {
            p.rect_stroke(
                egui::Rect::from_center_size(c, Vec2::new(s * 1.4, s * 1.8)),
                2.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            for y in [-0.4, 0.0, 0.4] {
                line(point(-0.4, y), point(0.4, y));
            }
        }
        9 => {
            p.rect_stroke(
                egui::Rect::from_center_size(c, Vec2::new(s * 1.8, s * 1.3)),
                3.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            p.circle_stroke(c, s * 0.35, stroke);
            line(point(-0.4, -0.7), point(-0.2, -1.0));
            line(point(-0.2, -1.0), point(0.5, -1.0));
        }
        10 => {
            p.circle_stroke(point(-0.2, -0.2), s * 0.65, stroke);
            line(point(0.3, 0.3), point(0.95, 0.95));
        }
        11 => {
            p.rect_stroke(
                egui::Rect::from_center_size(c, Vec2::splat(s * 1.2)),
                2.0,
                stroke,
                egui::StrokeKind::Inside,
            );
            for n in [-0.4, 0.0, 0.4] {
                line(point(n, -0.6), point(n, -1.0));
                line(point(n, 0.6), point(n, 1.0));
                line(point(-0.6, n), point(-1.0, n));
                line(point(0.6, n), point(1.0, n));
            }
        }
        12 => {
            p.circle_stroke(c, s, stroke);
            p.circle_stroke(c, s * 0.45, stroke);
            line(point(-1.2, 0.0), point(-0.6, 0.0));
            line(point(0.0, 0.6), point(0.0, 1.2));
        }
        13 => {
            for radius in [0.35, 0.65, 1.0] {
                p.circle_stroke(c, s * radius, stroke);
            }
            p.circle_filled(c, s * 0.15, color);
        }
        _ => {
            p.circle_stroke(c, s, stroke);
            line(c, point(0.0, -0.65));
            line(c, point(0.5, 0.2));
        }
    }
}

fn lunar_landscape(p: &egui::Painter, r: egui::Rect) {
    let p = p.with_clip_rect(r);
    let center = r.center();
    for radius in [34.0, 49.0, 66.0] {
        p.circle_stroke(center, radius, egui::Stroke::new(1.0_f32, line()));
    }
    p.circle_filled(center, 25.0, accent());
    p.circle_filled(center + Vec2::new(12.0, -8.0), 23.0, tint());
    for (offset, radius) in [(Vec2::new(-45.0, -20.0), 4.0), (Vec2::new(54.0, 36.0), 3.0), (Vec2::new(5.0, -65.0), 2.0)] {
        p.circle_filled(center + offset, radius, accent());
    }
}


// Run explicitly to capture the real native renderer, without starting any backend.
#[cfg(debug_assertions)]
pub(super) fn capture_preview() {
    struct Preview {
        app: Dashboard,
        frame: usize,
    }
    impl eframe::App for Preview {
        fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
            if std::env::var_os("FREEDIVE_CAPTURE_SECTION").is_some() {
                let _palette = PaletteScope::enter();
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(background()).inner_margin(20))
                    .show(ctx, |ui| {
                        apply_style(ui);
                        ui.heading("Lunar layout preview");
                        ui.columns(3, |cols| {
                            for (i, col) in cols.iter_mut().enumerate() {
                                col.push_id(i, |ui| self.app.lunar_feature_tile(ui, i, false));
                            }
                        });
                        self.app.local_models_card(ui);
                    });
            } else {
                self.app.lunar_shell(ctx);
            }

            self.frame += 1;
            if self.frame == 3 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            let screenshot = ctx.input(|i| {
                i.events.iter().find_map(|event| {
                    if let egui::Event::Screenshot { image, .. } = event {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(image) = screenshot {
                let mut file = std::fs::File::create("/tmp/freedive-lunar-preview.ppm").unwrap();
                write!(file, "P6\n{} {}\n255\n", image.size[0], image.size[1]).unwrap();
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                file.write_all(&bytes).unwrap();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if self.frame > 120 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 900.0])
            .with_app_id("freedive-ui-preview"),
        ..Default::default()
    };
    eframe::run_native(
        "FreeDive · UI preview",
        options,
        Box::new(|cc| {
            let mut app = Dashboard::new_with_backend(&cc.egui_ctx, false);
            app.lunar.enabled = true;
            app.page = match std::env::var("FREEDIVE_CAPTURE_TAB").as_deref() {
                Ok("models") => Tab::Models,
                Ok("voice") => Tab::Voice,
                Ok("saved") => Tab::Saved,
                Ok("reports") => Tab::Reports,
                Ok("settings") => Tab::Settings,
                Ok("appearance") => Tab::Lunar,
                _ => Tab::Dashboard,
            };
            app.lunar.compact = false;
            if std::env::var_os("FREEDIVE_CAPTURE_MODELS").is_some() {
                app.lunar.local_models_open = true;
                app.local_models = [
                    "SmolVLM-500M",
                    "SmolVLM2 2.2B",
                    "Qwen2.5-VL-3B",
                    "InternVL2.5-4B",
                    "Gemma 3 4B IT",
                    "MiniCPM-V 2.6",
                ]
                .iter()
                .enumerate()
                .map(|(i, name)| LocalModelEntry {
                    id: format!("preview-{i}"),
                    name: (*name).into(),
                    badge: "Recommended for this PC".into(),
                    description: "Offline vision model. Preview data for layout verification.".into(),
                    size_gb: 0.5 + i as f64,
                    installed: i % 2 == 0,
                })
                .collect();
            }

            app.lunar.expanded = if std::env::var_os("FREEDIVE_CAPTURE_EXPANDED").is_some() {
                Some(0)
            } else {
                None
            };
            app.lunar.reduced_motion = true;
            Ok(Box::new(Preview { app, frame: 0 }))
        }),
    )
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_are_unique_readable_and_scoped() {
        fn luminance(c: Color32) -> f32 {
            let linear = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
        }
        fn contrast(a: Color32, b: Color32) -> f32 {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }
        let mut ids = std::collections::HashSet::new();
        assert_eq!(themes::THEMES.len(), 60);
        for (i, t) in themes::THEMES.iter().enumerate() {
            assert!(ids.insert(t.id));
            let previous = background();
            {
                let _scope = PaletteScope::with_theme(i);
                assert_eq!(color(PANEL), themes::rgb(t.surface));
                assert_eq!(color(SKY), themes::rgb(t.accent));
                for fg in [ink(), dim(), accent()] {
                    assert!(contrast(fg, surface()) >= 4.5, "unreadable {}", t.name);
                }
                assert!(contrast(background(), accent()) >= 4.5);
            }
            assert!(!active());
            assert_eq!(background(), previous);
            assert_eq!(color(PANEL), PANEL);
        }
        assert_eq!(themes::index("unknown-theme"), 0);
    }

    #[test]
    fn redesigned_sections_render_without_mutating_settings() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.lunar.enabled = true;
        app.lunar.reduced_motion = true;
        app.lunar.voice_mic_open = true;
        app.lunar.voice_stt_open = true;
        app.lunar.voice_overlay_open = true;
        app.lunar.tts_options = true;
        app.lunar.settings_live_open = true;
        app.lunar.settings_system_open = true;
        let before = (app.model.clone(), app.key.clone(), app.ptt, app.mod_tts);
        for width in [620.0, 1100.0, 1650.0] {
            for t in themes::THEMES {
                app.lunar.colour_theme = t.id.into();
                for (page, sections) in [(Tab::Voice, 4), (Tab::Settings, 4), (Tab::Lunar, 1)] {
                    app.page = page;
                    app.appearance_subtab = 1;
                    app.packs_subtab = 2;
                    for section in 0..sections {
                        app.lunar.voice_section = section;
                        app.lunar.settings_section = section;
                        let out = ctx.run(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    Vec2::new(width, 1600.0),
                                )),
                                ..Default::default()
                            },
                            |ctx| app.lunar_shell(ctx),
                        );
                        assert!(!out.shapes.is_empty());
                        assert!(app.workers.is_empty());
                        assert!(!active());
                    }
                }
            }
        }
        assert_eq!((app.model.clone(), app.key.clone(), app.ptt, app.mod_tts), before);
    }

    #[test]
    fn models_sections_preserve_configuration_and_hide_catalog_until_requested() {
        for provider in ["embedded_local", "gemini", "openrouter", "chatgpt", "ollama"] {
            let ctx = egui::Context::default();
            let mut app = Dashboard::new_with_backend(&ctx, false);
            app.switch_provider(provider);
            app.model = "my-selected-model".into();
            app.key = "test-unsaved-key".into();
            app.key_dirty = true;
            app.lunar.reduced_motion = true;
            let original_url = app.url.clone();
            for expanded in [false, true, false] {
                app.lunar.models_provider_open = expanded;
                app.lunar.models_access_open = expanded;
                app.lunar.local_models_open = expanded;
                app.lunar.models_catalog_open = expanded;
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(920.0, 5000.0))),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| app.lunar_models(ui));
                    },
                );
                let texts: Vec<_> = out
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                        _ => None,
                    })
                    .collect();
                assert!(texts.contains(&"CURRENT SETUP"));
                assert_eq!(texts.contains(&"ALL PROVIDERS"), expanded);
                assert_eq!(texts.contains(&"ACCOUNT & CREDENTIALS"), expanded);
                assert_eq!(texts.contains(&"CHOOSE PROVIDER & MODEL"), expanded);
                assert_eq!(app.provider, provider);
                assert_eq!(app.model, "my-selected-model");
                assert_eq!(app.key, "test-unsaved-key");
                assert!(app.key_dirty);
                assert_eq!(app.url, original_url);
                assert!(app.workers.is_empty());
            }
        }
    }

    #[test]
    fn model_grid_filters_without_changing_configuration_or_starting_workers() {
        for width in [620.0, 1100.0, 1650.0] {
            let ctx = egui::Context::default();
            let mut app = Dashboard::new_with_backend(&ctx, false);
            app.model = "existing-selection".into();
            app.local_models = [("Installed model", true), ("Available model", false)]
                .into_iter()
                .map(|(name, installed)| LocalModelEntry {
                    id: name.into(),
                    name: name.into(),
                    installed,
                    size_gb: 0.5,
                    badge: "Recommended for this PC".into(),
                    description: "Offline vision model".into(),
                })
                .collect();
            for (filter, query, expected) in [(0, "", 2), (1, "", 1), (0, "missing", 0)] {
                app.lunar.model_filter = filter;
                app.lunar.model_search = query.into();
                let out = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 1600.0))),
                        ..Default::default()
                    },
                    |ctx| {
                        let _p = PaletteScope::enter();
                        egui::CentralPanel::default().show(ctx, |ui| {
                            apply_style(ui);
                            let width = ui.available_width();
                            app.local_models_card(ui);
                            assert!(ui.min_rect().width() <= width + 1.0);
                        });
                    },
                );
                let count = out
                    .shapes
                    .iter()
                    .filter(|shape| {
                        matches!(&shape.shape,
                    egui::epaint::Shape::Text(t) if ["Installed model", "Available model"].contains(&t.galley.text()))
                    })
                    .count();
                assert_eq!(count, expected);
                assert_eq!(app.model, "existing-selection");
                assert_eq!(app.local_models.len(), 2);
                assert!(app.workers.is_empty());
            }
        }
    }

    #[test]
    fn local_library_tile_opens_drawer_without_switching_tabs() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 700.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.lunar_feature_tile(ui, 1, false));
                },
            )
        };
        let out = draw(vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == "Manage Local Models" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        draw(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
        ]);
        draw(vec![egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        assert!(app.lunar.local_models_open);
        assert!(app.page == Tab::Dashboard);
        assert!(app.workers.is_empty());
    }

    #[test]
    fn local_models_and_new_modules_render_in_classic_and_lunar() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.lunar.home_modules = true;
        assert!(app.include_overlay_in_screenshots);
        assert!(app.mod_docs && app.mod_capture_tools && app.mod_semantic_search);
        assert!(!app.mod_local_llm && !app.mod_ui_tars);
        app.local_hw = LocalHardwareInfo {
            loaded: true,
            cpu_model: "Intel Core i7-6700".into(),
            avx2: true,
            ram_total_gb: 15.5,
            ram_available_gb: 11.2,
            gpu_name: "Intel HD 530 (CPU-only)".into(),
            vram_gb: 0.0,
            disk_free_gb: 80.0,
            llama_server_bin: String::new(),
        };
        app.local_models = vec![LocalModelEntry {
            id: "smolvlm-500m".into(),
            name: "SmolVLM-500M".into(),
            badge: "Recommended for this PC".into(),
            description: "Compact vision model for CPU-only PCs.".into(),
            size_gb: 0.5,
            installed: false,
        }];
        app.lunar.local_models_open = true;

        // Render in Lunar UI
        app.lunar.enabled = true;
        let lunar_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 3600.0))),
                ..Default::default()
            },
            |ctx| {
                let _p = PaletteScope::enter();
                egui::CentralPanel::default().show(ctx, |ui| {
                    apply_style(ui);
                    ui.style_mut().animation_time = 0.0;
                    app.lunar_home(ui);
                });
            },
        );
        let lunar_texts: Vec<_> = lunar_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(lunar_texts.contains(&"Built-in Local Engine"));
        assert!(lunar_texts.contains(&"SmolVLM-500M"));
        assert!(lunar_texts.contains(&"Recommended for this PC"));
        assert!(lunar_texts.contains(&"Document reader"));
        assert!(lunar_texts.contains(&"Offline search"));

        // Render in Classic UI
        app.lunar.enabled = false;
        let classic_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 3600.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.providers(ui);
                });
            },
        );
        let classic_texts: Vec<_> = classic_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(classic_texts.contains(&"Built-in Local Engine"));
        assert!(classic_texts.contains(&"SmolVLM-500M"));
        assert!(app.workers.is_empty());
    }

    #[test]
    fn lunar_startup_shows_loading_splash_with_same_warmup_deck() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.lunar.enabled = true;
        assert!(!app.splash_done, "Lunar default UI should show startup loading screen");
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 800.0))),
                ..Default::default()
            },
            |ctx| app.render_splash(ctx),
        );
        assert!(!app.splash_done);
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        for expected in ["PipeWire", "Voice Brain", "Parakeet STT", "RapidOCR"] {
            assert!(texts.contains(&expected), "missing splash subsystem chip {expected}");
        }
        assert_eq!(color(PANEL), PANEL, "palette must restore after splash render");
        // Pressing Space skips the splash just like classic UI.
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 800.0))),
                events: vec![egui::Event::Key {
                    key: egui::Key::Space,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            },
            |ctx| app.render_splash(ctx),
        );
        assert!(app.splash_done, "Space should skip Lunar loading screen");
    }

    #[test]
    fn every_tab_uses_lunar_surfaces_without_changing_classic() {
        assert_eq!(color(PANEL), PANEL);
        for width in [620.0, 1100.0] {
            let ctx = egui::Context::default();
            let mut app = Dashboard::new_with_backend(&ctx, false);
            app.lunar.enabled = true;
            for page in [
                Tab::Dashboard,
                Tab::Models,
                Tab::Voice,
                Tab::Saved,
                Tab::Reports,
                Tab::Settings,
                Tab::Lunar,
            ] {
                app.page = page;
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 1000.0))),
                        ..Default::default()
                    },
                    |ctx| app.lunar_shell(ctx),
                );
                assert!(!output.shapes.is_empty());
                for shape in output.shapes {
                    if let egui::epaint::Shape::Rect(rect) = shape.shape {
                        assert_ne!(rect.fill, PANEL, "classic panel on Lunar tab {}", page as u8);
                    }
                }
                assert!(app.workers.is_empty(), "rendering must not start backend requests");
                assert_eq!(color(PANEL), PANEL, "palette must restore after rendering");
            }
        }
    }

    #[test]
    fn live_options_render_engine_and_features_inline() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.live_mode = true;
        app.lunar.live_options = true;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 4000.0))),
                ..Default::default()
            },
            |ctx| {
                let _palette = PaletteScope::enter();
                egui::CentralPanel::default().show(ctx, |ui| {
                    apply_style(ui);
                    ui.style_mut().animation_time = 0.0;
                    app.lunar_home(ui);
                });
            },
        );
        let text: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(text.contains(&"Live stream engine"));
        assert!(text.contains(&"Spoken voice replies"));
        assert!(app.page == Tab::Dashboard);
        assert!(app.workers.is_empty());
    }

    #[test]
    fn preference_roundtrip_and_legacy_migration() {
        let dir = std::env::temp_dir().join(format!("freedive-lunar-test-{}", std::process::id()));
        let path = dir.join("appearance");
        let mut appearance = Appearance {
            enabled: true,
            compact: true,
            reduced_motion: true,
            ..Default::default()
        };
        appearance.colour_theme = "forest".to_owned();
        appearance.save_to(&path).unwrap();
        let restored = Appearance::load_from(&path);
        assert!(restored.enabled && restored.compact && restored.reduced_motion);
        assert_eq!(restored.colour_theme, "forest");
        appearance.enabled = false;
        appearance.save_to(&path).unwrap();
        assert!(!Appearance::load_from(&path).enabled);
        std::fs::write(&path, "lunar").unwrap();
        assert!(Appearance::load_from(&path).enabled);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn module_save_failure_rolls_back_without_discarding_draft() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.mod_ocr = true;
        app.lunar.drafts[3] = Some(false);
        app.lunar.pending = Some((3, true));
        app.mod_ocr = false;
        app.lunar_settings_event(&json!({"source":"settings","error":"Disk full"}));
        assert!(app.mod_ocr);
        assert_eq!(app.lunar.drafts[3], Some(false));
        assert!(app.lunar.pending.is_none());
        app.lunar.pending = Some((3, true));
        app.mod_ocr = false;
        app.lunar_settings_event(&json!({"source":"settings","status":"Settings saved"}));
        assert!(!app.mod_ocr);
        assert!(app.lunar.drafts[3].is_none());
        assert!(app.mod_tts); // The neighbouring module remains untouched.
    }

    #[test]
    fn options_click_opens_only_that_module_without_navigation() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.lunar.home_modules = true;
        app.lunar.reduced_motion = true;
        let mut draw = |events: Vec<egui::Event>, time: f64| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(920.0, 1600.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.lunar_home(ui));
                },
            )
        };
        let out = draw(vec![], 0.0);
        let pos = out
            .shapes
            .iter()
            .find_map(|shape| {
                if let egui::epaint::Shape::Text(text) = &shape.shape
                    && text.galley.text() == "Configure"
                {
                    return Some(text.pos + text.galley.size() * 0.5);
                }
                None
            })
            .expect("Options button is rendered");
        draw(
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
            0.1,
        );
        draw(
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
            0.2,
        );
        assert_eq!(app.lunar.expanded, Some(0));
        assert!(app.page == Tab::Dashboard);
        assert!(app.workers.is_empty());
    }

    #[test]
    fn locker_and_expanded_options_fit_supported_widths() {
        for width in [620.0, 920.0, 1650.0] {
            let ctx = egui::Context::default();
            let mut app = Dashboard::new_with_backend(&ctx, false);
            app.lunar.reduced_motion = true;
            for compact in [false, true] {
                app.lunar.compact = compact;
                for index in 0..8 {
                    app.lunar.home_modules = true;
                    app.lunar.expanded = Some(index);
                    for frame in 0..3 {
                        let input = egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(width, 1000.0))),
                            time: Some((index * 3 + frame) as f64),
                            ..Default::default()
                        };
                        let out = ctx.run(input, |ctx| {
                            egui::CentralPanel::default().show(ctx, |ui| {
                                let available = ui.available_width();
                                app.lunar_home(ui);
                                assert!(
                                    ui.min_rect().width() <= available + 1.0,
                                    "overflow at {width}, module {index}"
                                );
                            });
                        });
                        assert!(!out.shapes.is_empty());
                        assert_eq!(app.page as u8, Tab::Dashboard as u8);
                        assert!(app.workers.is_empty());
                    }
                }
            }
        }
    }

    #[test]
    fn lunar_modular_tabs_and_clean_footer_render_without_original_ui_button() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.lunar.enabled = true;
        app.lunar.reduced_motion = true;
        app.lunar.models_provider_open = true;
        app.lunar.voice_mic_open = true;
        app.lunar.settings_system_open = true;

        for page in [Tab::Dashboard, Tab::Models, Tab::Voice, Tab::Settings] {
            app.page = page;
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 1400.0))),
                    ..Default::default()
                },
                |ctx| app.lunar_shell(ctx),
            );
            let texts: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect();
            assert!(
                !texts.contains(&"Original UI"),
                "footer must not show Original UI button"
            );
            assert!(app.workers.is_empty());
        }
    }

    #[test]
    fn resource_and_texture_packs_default_pixel_and_switch_cleanly() {
        let dir = std::env::temp_dir().join(format!("freedive-pack-test-{}", std::process::id()));
        let path = dir.join("appearance");
        let mut appearance = Appearance::with_defaults();
        assert_eq!(appearance.icon_pack, "pixel");
        appearance.icon_pack = "lunar".to_owned();
        appearance.save_to(&path).unwrap();
        assert_eq!(Appearance::load_from(&path).icon_pack, "lunar");
        std::fs::remove_dir_all(dir).unwrap();

        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.lunar = Appearance::with_defaults();
        assert_eq!(app.lunar.icon_pack, "pixel");

        // Settings must NOT show Texture and Resource Packs anymore
        app.page = Tab::Settings;
        app.lunar.enabled = true;
        let settings_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 1000.0))),
                ..Default::default()
            },
            |ctx| app.lunar_shell(ctx),
        );
        let settings_texts: Vec<_> = settings_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(!settings_texts.contains(&"Texture and Resource Packs"));

        // Switching providers must update model & URL to that provider's default (never keep stale model IDs)
        app.provider = "embedded_local".into();
        app.model = "gemma-3-4b-it".into();
        app.switch_provider("groq");
        assert_eq!(app.provider, "groq");
        assert_eq!(app.model, "qwen/qwen3.8-27b");
        app.switch_provider("gemini");
        assert_eq!(app.provider, "gemini");
        assert_eq!(app.model, "gemini-3.5-flash-lite");

        // Appearance -> Texture and Resource Packs -> Icon Packs in Lunar UI
        app.page = Tab::Lunar;
        app.appearance_subtab = 1;
        app.packs_subtab = 0;
        let lunar_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 2600.0))),
                ..Default::default()
            },
            |ctx| app.lunar_shell(ctx),
        );
        let lunar_texts: Vec<_> = lunar_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(lunar_texts.contains(&"Texture and Resource Packs"), "{lunar_texts:?}");
        assert!(lunar_texts.contains(&"Icon Packs"));
        assert!(lunar_texts.contains(&"Cursors"));
        assert!(lunar_texts.contains(&"+ Import custom pack"), "{lunar_texts:?}");
        for pack in icons::BuiltinPack::ALL {
            assert!(
                lunar_texts.contains(&pack.name()),
                "missing pack in Lunar UI: {}",
                pack.name()
            );
        }

        // Appearance -> Texture and Resource Packs -> Cursors in Lunar UI
        assert_eq!(app.lunar.cursor_pack, "lunar_moon");
        app.packs_subtab = 1;
        let cursor_lunar_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 1400.0))),
                ..Default::default()
            },
            |ctx| app.lunar_shell(ctx),
        );
        let cursor_lunar_texts: Vec<_> = cursor_lunar_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(cursor_lunar_texts.contains(&"Dark Lunar (58)"));
        assert!(cursor_lunar_texts.contains(&"Vibrant (58)"));
        assert!(cursor_lunar_texts.contains(&"Lunar Moon"));

        // Appearance -> Texture and Resource Packs -> Icon Packs & Cursors in Classic UI
        app.lunar.enabled = false;
        app.page = Tab::Lunar;
        app.appearance_subtab = 1;
        app.packs_subtab = 0;
        let classic_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 2800.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.lunar_preview(ui));
            },
        );
        let classic_texts: Vec<_> = classic_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(classic_texts.contains(&"Texture and Resource Packs"));
        assert!(classic_texts.contains(&"Icon Packs"));
        assert!(classic_texts.contains(&"Cursors"));
        for pack in icons::BuiltinPack::ALL {
            assert!(
                classic_texts.contains(&pack.name()),
                "missing pack in Classic UI: {}",
                pack.name()
            );
        }
        app.packs_subtab = 1;
        let cursor_classic_out = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 1400.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.lunar_preview(ui));
            },
        );
        let cursor_classic_texts: Vec<_> = cursor_classic_out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(cursor_classic_texts.contains(&"Dark Lunar (58)"));
        assert!(cursor_classic_texts.contains(&"Lunar Moon"));
    }

    #[test]
    fn exhaustive_all_tabs_drawers_and_providers_render_cleanly_in_both_uis() {
        let ctx = egui::Context::default();
        let mut app = Dashboard::new_with_backend(&ctx, false);
        app.splash_done = true;
        // Open all drawers & sub-panels to verify zero panics or clipping glitches across every state
        app.lunar.models_provider_open = true;
        app.lunar.models_access_open = true;
        app.lunar.models_catalog_open = true;
        app.lunar.local_models_open = true;
        app.lunar.voice_mic_open = true;
        app.lunar.voice_stt_open = true;
        app.lunar.voice_overlay_open = true;
        app.lunar.tts_options = true;
        app.lunar.settings_live_open = true;
        app.lunar.settings_system_open = true;
        app.pack_import_open = true;

        for &pid in &["gemini", "groq", "openrouter", "chatgpt", "ollama", "embedded_local"] {
            app.switch_provider(pid);
            assert_eq!(app.provider, pid);
        }

        let tabs = [
            Tab::Dashboard,
            Tab::Models,
            Tab::Voice,
            Tab::Saved,
            Tab::Reports,
            Tab::Settings,
            Tab::Lunar,
        ];
        for &lunar_on in &[true, false] {
            app.lunar.enabled = lunar_on;
            for tab in tabs {
                app.page = tab;
                for sub in [0usize, 1usize] {
                    app.appearance_subtab = sub;
                    app.packs_subtab = sub;
                    app.cursor_style_tab = sub;
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 900.0))),
                            ..Default::default()
                        },
                        |ctx| {
                            if app.lunar.enabled {
                                app.lunar_shell(ctx);
                            } else {
                                egui::CentralPanel::default().show(ctx, |ui| match app.page {
                                    Tab::Dashboard => app.controls(ui),
                                    Tab::Models => app.providers(ui),
                                    Tab::Voice => app.audio(ui),
                                    Tab::Saved => app.saved_tab(ui),
                                    Tab::Reports => app.reports_tab(ui),
                                    Tab::Settings => app.settings_tab(ui),
                                    Tab::Lunar => app.lunar_preview(ui),
                                });
                            }
                        },
                    );
                }
            }
        }
    }
}
