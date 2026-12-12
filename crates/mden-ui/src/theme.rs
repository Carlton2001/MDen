use std::borrow::Cow;

use serde::Deserialize;

#[derive(Clone, Copy, Deserialize)]
pub(crate) struct Palette {
    pub background: u32,
    pub surface: u32,
    pub raised: u32,
    pub border: u32,
    pub foreground: u32,
    pub muted: u32,
    pub line_number: u32,
    pub accent: u32,
    pub selection: u32,
    pub danger: u32,
    /// Blocks rewritten since the last reload.
    pub modified: u32,
    pub keyword: u32,
    pub string: u32,
    pub comment: u32,
    pub number: u32,
    pub function: u32,
}

impl Palette {
    pub fn active_line(self) -> gpui::Rgba {
        let opacity = if self.is_dark() { 0.07 } else { 0.10 };
        gpui::rgb(self.background).blend(gpui::rgb(self.accent).opacity(opacity))
    }

    pub fn is_dark(self) -> bool {
        gpui::Hsla::from(gpui::rgb(self.background)).l < 0.5
    }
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

pub(crate) const INTERFACE_FONT: &str = "Inter";
pub(crate) const MONOSPACE: &str = "JetBrains Mono";

pub(crate) fn load_fonts(cx: &mut gpui::App) -> gpui::Result<()> {
    struct FontsLoaded;
    impl gpui::Global for FontsLoaded {}

    if !cx.has_global::<FontsLoaded>() {
        let faces: &[&[u8]] = &[
            include_bytes!("../../../assets/fonts/inter/Inter-Regular.ttf"),
            include_bytes!("../../../assets/fonts/inter/Inter-Italic.ttf"),
            // GPUI's Linux text system only uses the default instance of each variable font.
            #[cfg(target_os = "linux")]
            include_bytes!("../../../assets/fonts/inter/Inter-Medium.ttf"),
            #[cfg(target_os = "linux")]
            include_bytes!("../../../assets/fonts/inter/Inter-SemiBold.ttf"),
            include_bytes!("../../../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf"),
            include_bytes!("../../../assets/fonts/jetbrains-mono/JetBrainsMono-Italic.ttf"),
        ];
        cx.text_system()
            .add_fonts(faces.iter().copied().map(Cow::Borrowed).collect())?;
        cx.set_global(FontsLoaded);
    }
    Ok(())
}
