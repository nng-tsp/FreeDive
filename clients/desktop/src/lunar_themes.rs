//! Curated dark palettes. Stable IDs are persisted independently of interface/asset packs.
use super::Color32;
#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub group: &'static str,
    pub background: u32,
    pub surface: u32,
    pub accent: u32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CustomTheme {
    pub id: String,
    pub name: String,
    pub background: u32,
    pub surface: u32,
    pub accent: u32,
}
pub(super) fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub(super) fn pack_rgb([r, g, b]: [u8; 3]) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}
pub(super) fn format_hex(v: u32) -> String {
    format!("#{:06X}", v & 0x00ff_ffff)
}
pub(super) fn custom_id_from_name(name: &str) -> String {
    let mut slug = String::from("custom:");
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && slug.len() > 7 {
            slug.push('-');
            prev_dash = true;
        }
    }
    let trimmed = slug.trim_end_matches('-').to_owned();
    if trimmed.len() <= 7 {
        "custom:my-theme".to_owned()
    } else {
        trimmed
    }
}
pub(super) fn index(id: &str) -> usize {
    THEMES.iter().position(|t| t.id == id).unwrap_or(0)
}
pub(super) const THEMES: [Theme; 60] = [
    Theme {
        id: "lunar",
        name: "Lunar",
        group: "Night",
        background: 0x06090e,
        surface: 0x0c121b,
        accent: 0x46aaff,
    },
    Theme {
        id: "midnight",
        name: "Midnight",
        group: "Night",
        background: 0x080b18,
        surface: 0x11182b,
        accent: 0x91b5ff,
    },
    Theme {
        id: "deep-ocean",
        name: "Deep Ocean",
        group: "Nature",
        background: 0x061419,
        surface: 0x0c222a,
        accent: 0x65d2e8,
    },
    Theme {
        id: "nord",
        name: "Nord",
        group: "Night",
        background: 0x202632,
        surface: 0x2a3342,
        accent: 0x88c0d0,
    },
    Theme {
        id: "dracula",
        name: "Dracula",
        group: "Night",
        background: 0x17151f,
        surface: 0x252332,
        accent: 0xbd93f9,
    },
    Theme {
        id: "tokyo-night",
        name: "Tokyo Night",
        group: "Night",
        background: 0x12131e,
        surface: 0x1d2032,
        accent: 0x9aafff,
    },
    Theme {
        id: "catppuccin",
        name: "Catppuccin",
        group: "Soft",
        background: 0x171722,
        surface: 0x252536,
        accent: 0xcba6f7,
    },
    Theme {
        id: "rose-pine",
        name: "Rose Pine",
        group: "Soft",
        background: 0x191520,
        surface: 0x292235,
        accent: 0xebbcba,
    },
    Theme {
        id: "gruvbox",
        name: "Gruvbox",
        group: "Warm",
        background: 0x191713,
        surface: 0x29251f,
        accent: 0xebbd74,
    },
    Theme {
        id: "solarized-night",
        name: "Solarized Night",
        group: "Night",
        background: 0x041820,
        surface: 0x0b2831,
        accent: 0x64c7ce,
    },
    Theme {
        id: "forest",
        name: "Forest",
        group: "Nature",
        background: 0x08150f,
        surface: 0x12251b,
        accent: 0x8bd5a0,
    },
    Theme {
        id: "moss",
        name: "Moss",
        group: "Nature",
        background: 0x12160d,
        surface: 0x20291a,
        accent: 0xb4d481,
    },
    Theme {
        id: "sage",
        name: "Sage",
        group: "Nature",
        background: 0x101715,
        surface: 0x202a25,
        accent: 0xa8c8b0,
    },
    Theme {
        id: "mint",
        name: "Mint",
        group: "Nature",
        background: 0x091714,
        surface: 0x132923,
        accent: 0x7de2be,
    },
    Theme {
        id: "teal",
        name: "Teal",
        group: "Nature",
        background: 0x071719,
        surface: 0x10292c,
        accent: 0x76dbdc,
    },
    Theme {
        id: "sakura",
        name: "Sakura",
        group: "Soft",
        background: 0x1a1119,
        surface: 0x2c202a,
        accent: 0xf2b4cf,
    },
    Theme {
        id: "lavender",
        name: "Lavender",
        group: "Soft",
        background: 0x15121d,
        surface: 0x252032,
        accent: 0xc6b5f2,
    },
    Theme {
        id: "lilac",
        name: "Lilac",
        group: "Soft",
        background: 0x17131c,
        surface: 0x292131,
        accent: 0xd9b5e8,
    },
    Theme {
        id: "peach",
        name: "Peach",
        group: "Warm",
        background: 0x1a1411,
        surface: 0x2c231e,
        accent: 0xf3c5a5,
    },
    Theme {
        id: "honey",
        name: "Honey",
        group: "Warm",
        background: 0x17140b,
        surface: 0x292217,
        accent: 0xe8cb7a,
    },
    Theme {
        id: "amber",
        name: "Amber",
        group: "Warm",
        background: 0x1b130b,
        surface: 0x2c2116,
        accent: 0xf2be71,
    },
    Theme {
        id: "ember",
        name: "Ember",
        group: "Warm",
        background: 0x1c1010,
        surface: 0x30201c,
        accent: 0xf2a38a,
    },
    Theme {
        id: "terracotta",
        name: "Terracotta",
        group: "Warm",
        background: 0x1b1412,
        surface: 0x302320,
        accent: 0xe9b09b,
    },
    Theme {
        id: "coffee",
        name: "Coffee",
        group: "Warm",
        background: 0x171311,
        surface: 0x29221e,
        accent: 0xd7bea0,
    },
    Theme {
        id: "cocoa",
        name: "Cocoa",
        group: "Warm",
        background: 0x1c1417,
        surface: 0x2e2226,
        accent: 0xd9b4bc,
    },
    Theme {
        id: "slate",
        name: "Slate",
        group: "Neutral",
        background: 0x11161c,
        surface: 0x222a34,
        accent: 0xb8cee2,
    },
    Theme {
        id: "graphite",
        name: "Graphite",
        group: "Neutral",
        background: 0x111113,
        surface: 0x232326,
        accent: 0xc9c9d3,
    },
    Theme {
        id: "obsidian",
        name: "Obsidian",
        group: "Neutral",
        background: 0x030405,
        surface: 0x111419,
        accent: 0xb4c5d5,
    },
    Theme {
        id: "silver",
        name: "Silver",
        group: "Neutral",
        background: 0x13171b,
        surface: 0x252c32,
        accent: 0xd3dce4,
    },
    Theme {
        id: "aurora",
        name: "Aurora",
        group: "Nature",
        background: 0x0c1420,
        surface: 0x182638,
        accent: 0x96e4cf,
    },
    Theme { id: "blue-hour", name: "Blue Hour", group: "Night", background: 0x080e19, surface: 0x132236, accent: 0x8ebdf0 },
    Theme { id: "moonstone", name: "Moonstone", group: "Neutral", background: 0x10121a, surface: 0x212735, accent: 0xc3cee8 },
    Theme { id: "ink-wash", name: "Ink Wash", group: "Neutral", background: 0x070b0d, surface: 0x182025, accent: 0xb7d2d8 },
    Theme { id: "rainy-window", name: "Rainy Window", group: "Night", background: 0x0b141c, surface: 0x1a2a36, accent: 0x99c5df },
    Theme { id: "deep-space", name: "Deep Space", group: "Night", background: 0x080711, surface: 0x1b172b, accent: 0xb7b0f8 },
    Theme { id: "indigo", name: "Indigo", group: "Night", background: 0x0d1021, surface: 0x1e2540, accent: 0xa8b8ff },
    Theme { id: "plum", name: "Plum", group: "Soft", background: 0x1c0f1d, surface: 0x2b1e30, accent: 0xdeafdd },
    Theme { id: "dusty-rose", name: "Dusty Rose", group: "Soft", background: 0x1b1218, surface: 0x30232c, accent: 0xeab4c9 },
    Theme { id: "wisteria", name: "Wisteria", group: "Soft", background: 0x171222, surface: 0x2a2339, accent: 0xcdb8f3 },
    Theme { id: "mulberry", name: "Mulberry", group: "Soft", background: 0x1d1017, surface: 0x32212c, accent: 0xf0adc8 },
    Theme { id: "pine", name: "Pine", group: "Nature", background: 0x061511, surface: 0x112a23, accent: 0x94cfba },
    Theme { id: "eucalyptus", name: "Eucalyptus", group: "Nature", background: 0x0e1716, surface: 0x20322f, accent: 0xacd4cb },
    Theme { id: "sea-glass", name: "Sea Glass", group: "Nature", background: 0x0a1419, surface: 0x192d35, accent: 0x9ddfe1 },
    Theme { id: "firefly", name: "Firefly", group: "Nature", background: 0x11160a, surface: 0x25301a, accent: 0xd0de9a },
    Theme { id: "monsoon", name: "Monsoon", group: "Nature", background: 0x0c1416, surface: 0x1a292c, accent: 0x94cbd1 },
    Theme { id: "candlelight", name: "Candlelight", group: "Warm", background: 0x19120b, surface: 0x2d2317, accent: 0xf0d19a },
    Theme { id: "burnt-sienna", name: "Burnt Sienna", group: "Warm", background: 0x1d100c, surface: 0x33211a, accent: 0xf1baa0 },
    Theme { id: "copper-night", name: "Copper Night", group: "Warm", background: 0x17110e, surface: 0x2b211b, accent: 0xe7bd9e },
    Theme { id: "velvet-wine", name: "Velvet Wine", group: "Warm", background: 0x1b0d12, surface: 0x301c25, accent: 0xe7a9bf },
    Theme { id: "black-pearl", name: "Black Pearl", group: "Neutral", background: 0x05090c, surface: 0x141e26, accent: 0xa7c2d7 },
    Theme { id: "amoled", name: "AMOLED Black", group: "Neutral", background: 0x000000, surface: 0x0e1117, accent: 0x6cb8ff },
    Theme { id: "one-dark", name: "One Dark", group: "Night", background: 0x161920, surface: 0x222732, accent: 0x78b7ff },
    Theme { id: "kanagawa", name: "Kanagawa", group: "Night", background: 0x14141d, surface: 0x222230, accent: 0x8fb4f4 },
    Theme { id: "everforest", name: "Everforest", group: "Nature", background: 0x141b17, surface: 0x232e28, accent: 0xa7d49b },
    Theme { id: "ayu-mirage", name: "Ayu Mirage", group: "Warm", background: 0x151a24, surface: 0x212938, accent: 0xf2c97d },
    Theme { id: "synthwave", name: "Synthwave", group: "Soft", background: 0x170f24, surface: 0x271b3b, accent: 0xf590d6 },
    Theme { id: "cyber-ice", name: "Cyber Ice", group: "Night", background: 0x061118, surface: 0x102330, accent: 0x6ee7f9 },
    Theme { id: "emerald-dusk", name: "Emerald Dusk", group: "Nature", background: 0x061611, surface: 0x102820, accent: 0x6ee7b7 },
    Theme { id: "crimson-dusk", name: "Crimson Dusk", group: "Warm", background: 0x1b0e12, surface: 0x2d1820, accent: 0xf498aa },
    Theme { id: "solar-slate", name: "Solar Slate", group: "Neutral", background: 0x0e1418, surface: 0x1c262d, accent: 0x9ad1e0 },
];
