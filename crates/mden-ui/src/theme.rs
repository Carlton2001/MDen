use serde::Deserialize;

#[derive(Clone, Copy, Deserialize)]
pub(crate) struct Palette {
    pub background: u32,
    pub surface: u32,
    pub raised: u32,
    pub active_line: u32,
    pub border: u32,
    pub foreground: u32,
    pub muted: u32,
    pub accent: u32,
    pub selection: u32,
    pub danger: u32,
    pub keyword: u32,
    pub string: u32,
    pub comment: u32,
    pub number: u32,
    pub function: u32,
}

pub struct Themes {
    pub(crate) dark: Palette,
    pub(crate) light: Palette,
}

impl Themes {
    pub fn load() -> Result<Self, toml::de::Error> {
        Ok(Self {
            dark: toml::from_str(include_str!("../../../assets/themes/dark.toml"))?,
            light: toml::from_str(include_str!("../../../assets/themes/light.toml"))?,
        })
    }
}

pub(crate) const MONOSPACE: &str = if cfg!(target_os = "windows") {
    "Consolas"
} else {
    "monospace"
};
