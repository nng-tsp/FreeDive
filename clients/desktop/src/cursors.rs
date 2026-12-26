use eframe::egui;
use std::path::PathBuf;

pub(crate) const DEFAULT_CURSOR_ID: &str = "lunar_moon";
pub(crate) const CURSOR_COUNT_PER_STYLE: usize = 58;
pub(crate) const TOTAL_CURSORS: usize = CURSOR_COUNT_PER_STYLE * 2;
const CURSOR_STRIDE: usize = 64 * 64 * 4;

const CURSORS_PACK_RGBA: &[u8] = include_bytes!("../../../assets/theme/raw/cursors_pack.rgba");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CursorStyle {
    DarkLunar,
    Vibrant,
}

impl CursorStyle {
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::DarkLunar => "lunar",
            Self::Vibrant => "vibrant",
        }
    }
}

pub(crate) const CURSOR_SLOTS: [(&str, &str); CURSOR_COUNT_PER_STYLE] = [
    ("moon", "Lunar Moon"),
    ("black_cat", "Black Cat"),
    ("white_cat", "White Cat"),
    ("ginger_cat", "Ginger Cat"),
    ("calico_cat", "Calico Cat"),
    ("cat_paw", "Cat Paw"),
    ("frost_bolt", "Frost Bolt"),
    ("ember_spark", "Ember Spark"),
    ("shadow_scarf", "Shadow Scarf"),
    ("sakura_bow", "Sakura Bow"),
    ("star_wand", "Star Wand"),
    ("mecha_wing", "Mecha Wing"),
    ("fox", "Fox"),
    ("wolf", "Wolf"),
    ("bunny", "Bunny"),
    ("panda", "Panda"),
    ("frog", "Frog"),
    ("dragon", "Dragon"),
    ("ghost", "Ghost"),
    ("bat_wing", "Bat Wing"),
    ("gothic_rose", "Gothic Rose"),
    ("pumpkin", "Pumpkin"),
    ("witch_hat", "Witch Hat"),
    ("skeleton", "Skeleton"),
    ("leaf", "Leaf"),
    ("mushroom", "Mushroom"),
    ("sunflower", "Sunflower"),
    ("sakura_branch", "Sakura Branch"),
    ("ocean_wave", "Ocean Wave"),
    ("ice_crystal", "Ice Crystal"),
    ("fire", "Flame"),
    ("lightning", "Lightning"),
    ("amethyst", "Amethyst"),
    ("emerald", "Emerald"),
    ("sun", "Golden Sun"),
    ("galaxy", "Galaxy"),
    ("astronaut", "Astronaut"),
    ("rocket", "Rocket"),
    ("saturn", "Saturn"),
    ("comet", "Comet"),
    ("ufo", "UFO"),
    ("cyber_holo", "Cyber Holo"),
    ("minimal", "Minimal"),
    ("frosted", "Frosted"),
    ("steel", "Brushed Steel"),
    ("rose_gold", "Rose Gold"),
    ("art_deco", "Art Deco"),
    ("ribbon", "Silk Ribbon"),
    ("pixel", "Retro Pixel"),
    ("retro", "Retro Classic"),
    ("synthwave", "Synthwave"),
    ("steampunk", "Steampunk"),
    ("origami", "Origami"),
    ("ink_brush", "Ink Brush"),
    ("strawberry", "Strawberry"),
    ("watermelon", "Watermelon"),
    ("honeybee", "Honeybee"),
    ("butterfly", "Butterfly"),
];

#[derive(Clone, Debug)]
pub(crate) struct CursorEntry {
    pub id: String,
    pub name: &'static str,
    pub style: CursorStyle,
    pub index: usize,
}

pub(crate) fn all_cursors() -> Vec<CursorEntry> {
    let mut out = Vec::with_capacity(TOTAL_CURSORS);
    for (style, base) in [
        (CursorStyle::DarkLunar, 0usize),
        (CursorStyle::Vibrant, CURSOR_COUNT_PER_STYLE),
    ] {
        for (i, &(slug, name)) in CURSOR_SLOTS.iter().enumerate() {
            out.push(CursorEntry {
                id: format!("{}_{slug}", style.prefix()),
                name,
                style,
                index: base + i,
            });
        }
    }
    out
}

pub(crate) fn index_for_id(raw: &str) -> usize {
    let norm = raw.trim().to_ascii_lowercase();
    if let Some(slug) = norm.strip_prefix("lunar_")
        && let Some(pos) = CURSOR_SLOTS.iter().position(|(s, _)| *s == slug)
    {
        return pos;
    }
    if let Some(slug) = norm.strip_prefix("vibrant_")
        && let Some(pos) = CURSOR_SLOTS.iter().position(|(s, _)| *s == slug)
    {
        return CURSOR_COUNT_PER_STYLE + pos;
    }
    0
}

pub(crate) fn normalize_cursor_id(raw: &str) -> String {
    let idx = index_for_id(raw);
    if idx < CURSOR_COUNT_PER_STYLE {
        format!("lunar_{}", CURSOR_SLOTS[idx].0)
    } else {
        format!("vibrant_{}", CURSOR_SLOTS[idx - CURSOR_COUNT_PER_STYLE].0)
    }
}

pub(crate) fn cursor_display_name(raw: &str) -> String {
    let idx = index_for_id(raw);
    if idx < CURSOR_COUNT_PER_STYLE {
        format!("{} · Dark Lunar", CURSOR_SLOTS[idx].1)
    } else {
        format!("{} · Vibrant", CURSOR_SLOTS[idx - CURSOR_COUNT_PER_STYLE].1)
    }
}

pub(crate) fn active_cursor_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|p| p.join("freedive/active_cursor_64.rgba"))
}

pub(crate) fn write_active_cursor(cursor_id: &str) -> std::io::Result<()> {
    let Some(path) = active_cursor_path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let idx = index_for_id(cursor_id);
    let start = idx * CURSOR_STRIDE;
    let slice = &CURSORS_PACK_RGBA[start..start + CURSOR_STRIDE];
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, slice)?;
    std::fs::rename(tmp, path)
}

/// Lazy-loaded cursor texture cache (0 GPU memory used until Cursors tab is opened).
pub(crate) struct CursorAtlas {
    slots: Vec<Option<egui::TextureHandle>>,
}

impl CursorAtlas {
    pub(crate) fn new() -> Self {
        Self {
            slots: vec![None; TOTAL_CURSORS],
        }
    }

    pub(crate) fn id(&mut self, ctx: &egui::Context, index: usize) -> egui::TextureId {
        let idx = index.min(TOTAL_CURSORS - 1);
        if let Some(ref handle) = self.slots[idx] {
            return handle.id();
        }
        let start = idx * CURSOR_STRIDE;
        let bytes = &CURSORS_PACK_RGBA[start..start + CURSOR_STRIDE];
        let handle = ctx.load_texture(
            format!("freedive_cursor_preview_{idx}"),
            egui::ColorImage::from_rgba_unmultiplied([64, 64], bytes),
            egui::TextureOptions::LINEAR,
        );
        let id = handle.id();
        self.slots[idx] = Some(handle);
        id
    }
}
