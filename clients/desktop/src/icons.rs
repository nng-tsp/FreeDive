use eframe::egui;
use serde_json::Value;
use std::path::PathBuf;

pub(crate) const DEFAULT_PACK_ID: &str = "pixel";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(usize)]
pub(crate) enum BuiltinPack {
    #[default]
    Pixel = 0,
    Lunar = 1,
    Cyber = 2,
    Wireframe = 3,
    NeonLine = 4,
    NeonRing = 5,
    LofiTiles = 6,
    CyberTiles = 7,
}

impl BuiltinPack {
    pub(crate) const ALL: [Self; 8] = [
        Self::Pixel,
        Self::Lunar,
        Self::Cyber,
        Self::Wireframe,
        Self::NeonLine,
        Self::NeonRing,
        Self::LofiTiles,
        Self::CyberTiles,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Pixel => "pixel",
            Self::Lunar => "lunar",
            Self::Cyber => "cyber",
            Self::Wireframe => "wireframe",
            Self::NeonLine => "neon_line",
            Self::NeonRing => "neon_ring",
            Self::LofiTiles => "lofi_tiles",
            Self::CyberTiles => "cyber_tiles",
        }
    }

    pub(crate) fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pixel" => Some(Self::Pixel),
            "lunar" | "steel" => Some(Self::Lunar),
            "cyber" => Some(Self::Cyber),
            "wireframe" => Some(Self::Wireframe),
            "neon_line" => Some(Self::NeonLine),
            "neon_ring" => Some(Self::NeonRing),
            "lofi_tiles" => Some(Self::LofiTiles),
            "cyber_tiles" => Some(Self::CyberTiles),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Pixel => "Lunar Pixel Pack",
            Self::Lunar => "Lunar Steel Pack",
            Self::Cyber => "Cyber Blueprint Pack",
            Self::Wireframe => "Minimal Wireframe Pack",
            Self::NeonLine => "Neon Line Pack",
            Self::NeonRing => "Neon Ring Pack",
            Self::LofiTiles => "Lo-Fi 32-Bit Tiles",
            Self::CyberTiles => "Cyber 32-Bit Tiles",
        }
    }

    pub(crate) fn subtitle(self) -> &'static str {
        match self {
            Self::Pixel => "Default crisp pixel-art icons with bright frost outlines.",
            Self::Lunar => "Optional shaded lunar-steel icons with soft cyan glow.",
            Self::Cyber => "Detailed sci-fi cyan blueprint illustrations.",
            Self::Wireframe => "Clean minimal cyan outline icons.",
            Self::NeonLine => "Glowing electric-cyan line-art icons.",
            Self::NeonRing => "Glowing circular neon badge icons.",
            Self::LofiTiles => "Retro 32-bit pixel-art framed badge tiles.",
            Self::CyberTiles => "Dark cyber 32-bit pixel-art framed badge tiles.",
        }
    }

    fn texture_options(self) -> egui::TextureOptions {
        match self {
            Self::Pixel => egui::TextureOptions::NEAREST,
            _ => egui::TextureOptions::LINEAR,
        }
    }
}

pub(crate) fn normalize_pack_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return DEFAULT_PACK_ID.to_owned();
    }
    if let Some(b) = BuiltinPack::from_id(trimmed) {
        return b.id().to_owned();
    }
    if trimmed.starts_with("custom:") && !trimmed.contains("..") && !trimmed.contains('/') {
        return trimmed.to_owned();
    }
    DEFAULT_PACK_ID.to_owned()
}

#[derive(Clone, Debug)]
pub(crate) struct PackMeta {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub is_default: bool,
    pub is_custom: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub(crate) enum IconKind {
    Home = 0,
    Models = 1,
    Voice = 2,
    Saved = 3,
    Play = 4,
    Stop = 5,
    Ptt = 6,
    Mic = 7,
    Live = 8,
    Key = 9,
    Folder = 10,
    Doc = 11,
    Link = 12,
    Settings = 13,
}

impl IconKind {
    pub(crate) const ALL: [Self; 14] = [
        Self::Home,
        Self::Models,
        Self::Voice,
        Self::Saved,
        Self::Play,
        Self::Stop,
        Self::Ptt,
        Self::Mic,
        Self::Live,
        Self::Key,
        Self::Folder,
        Self::Doc,
        Self::Link,
        Self::Settings,
    ];

    pub(crate) fn file_stem(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Models => "models",
            Self::Voice => "voice",
            Self::Saved => "saved",
            Self::Play => "play",
            Self::Stop => "stop",
            Self::Ptt => "ptt",
            Self::Mic => "mic",
            Self::Live => "live",
            Self::Key => "key",
            Self::Folder => "folder",
            Self::Doc => "doc",
            Self::Link => "link",
            Self::Settings => "settings",
        }
    }
}

macro_rules! include_pack {
    ($dir:literal) => {
        [
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/home_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/models_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/voice_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/saved_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/play_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/stop_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/ptt_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/mic_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/live_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/key_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/folder_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/doc_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/link_64.rgba")),
            include_bytes!(concat!("../../../assets/theme/raw/packs/", $dir, "/settings_64.rgba")),
        ]
    };
}

const PACK_BYTES: [[&[u8]; 14]; 8] = [
    include_pack!("pixel"),
    include_pack!("lunar"),
    include_pack!("cyber"),
    include_pack!("wireframe"),
    include_pack!("neon_line"),
    include_pack!("neon_ring"),
    include_pack!("lofi_tiles"),
    include_pack!("cyber_tiles"),
];

struct CustomPack {
    meta: PackMeta,
    textures: [egui::TextureHandle; 14],
}

fn custom_packs_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))
        .map(|p| p.join("freedive/icon_packs"))
}

fn load_custom_packs(ctx: &egui::Context) -> Vec<CustomPack> {
    let Some(root) = custom_packs_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    let mut loaded = Vec::new();
    for dir in dirs {
        let Some(slug) = dir.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let meta_text = std::fs::read_to_string(dir.join("pack.json")).unwrap_or_default();
        let meta_val: Value = serde_json::from_str(&meta_text).unwrap_or(Value::Null);
        let id = meta_val["id"]
            .as_str()
            .filter(|s| s.starts_with("custom:"))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("custom:{slug}"));
        let name = meta_val["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| slug.replace('_', " "));
        let subtitle = meta_val["subtitle"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| "Custom user icon pack.".to_owned());
        let opts = if meta_val["nearest"].as_bool().unwrap_or(false) {
            egui::TextureOptions::NEAREST
        } else {
            egui::TextureOptions::LINEAR
        };

        let mut raw_slots: Vec<Vec<u8>> = Vec::with_capacity(14);
        let mut valid = true;
        for kind in IconKind::ALL {
            let file = dir.join(format!("{}_64.rgba", kind.file_stem()));
            match std::fs::read(&file) {
                Ok(bytes) if bytes.len() == 64 * 64 * 4 => raw_slots.push(bytes),
                _ => {
                    valid = false;
                    break;
                }
            }
        }
        if !valid {
            continue;
        }
        let textures = std::array::from_fn(|i| {
            ctx.load_texture(
                format!("freedive_custom_icon_{slug}_{i}"),
                egui::ColorImage::from_rgba_unmultiplied([64, 64], &raw_slots[i]),
                opts,
            )
        });
        loaded.push(CustomPack {
            meta: PackMeta {
                id,
                name,
                subtitle,
                is_default: false,
                is_custom: true,
            },
            textures,
        });
    }
    loaded
}

pub(crate) struct IconAtlas {
    builtins: [[egui::TextureHandle; 14]; 8],
    customs: Vec<CustomPack>,
}

impl IconAtlas {
    pub(crate) fn load(ctx: &egui::Context) -> Self {
        let builtins = std::array::from_fn(|p_idx| {
            let pack = BuiltinPack::ALL[p_idx];
            let prefix = pack.id();
            let opts = pack.texture_options();
            let bytes = PACK_BYTES[p_idx];
            std::array::from_fn(|i| {
                ctx.load_texture(
                    format!("freedive_icon_{prefix}_{i}"),
                    egui::ColorImage::from_rgba_unmultiplied([64, 64], bytes[i]),
                    opts,
                )
            })
        });
        let customs = load_custom_packs(ctx);
        Self { builtins, customs }
    }

    pub(crate) fn reload_custom(&mut self, ctx: &egui::Context) {
        self.customs = load_custom_packs(ctx);
    }

    pub(crate) fn entries(&self) -> Vec<PackMeta> {
        let mut out: Vec<PackMeta> = BuiltinPack::ALL
            .iter()
            .map(|&b| PackMeta {
                id: b.id().to_owned(),
                name: b.name().to_owned(),
                subtitle: b.subtitle().to_owned(),
                is_default: b == BuiltinPack::default(),
                is_custom: false,
            })
            .collect();
        for c in &self.customs {
            out.push(c.meta.clone());
        }
        out
    }

    pub(crate) fn has_pack(&self, pack_id: &str) -> bool {
        BuiltinPack::from_id(pack_id).is_some()
            || self.customs.iter().any(|c| c.meta.id == pack_id)
    }

    pub(crate) fn id(&self, pack_id: &str, kind: IconKind) -> egui::TextureId {
        if let Some(b) = BuiltinPack::from_id(pack_id) {
            return self.builtins[b as usize][kind as usize].id();
        }
        if let Some(c) = self.customs.iter().find(|c| c.meta.id == pack_id) {
            return c.textures[kind as usize].id();
        }
        self.builtins[BuiltinPack::default() as usize][kind as usize].id()
    }
}
