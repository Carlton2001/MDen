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
    pub line_number: u32,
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
    "Source Code Pro"
};

#[cfg(not(target_os = "windows"))]
pub(crate) fn load_code_font(cx: &mut gpui::App) -> gpui::Result<()> {
    use std::borrow::Cow;

    struct CodeFontLoaded;
    impl gpui::Global for CodeFontLoaded {}

    if !cx.has_global::<CodeFontLoaded>() {
        let faces: [&[u8]; 4] = [
            include_bytes!("../../../assets/fonts/source-code-pro/SourceCodePro-Regular.otf"),
            include_bytes!("../../../assets/fonts/source-code-pro/SourceCodePro-It.otf"),
            include_bytes!("../../../assets/fonts/source-code-pro/SourceCodePro-Semibold.otf"),
            include_bytes!("../../../assets/fonts/source-code-pro/SourceCodePro-SemiboldIt.otf"),
        ];
        cx.text_system()
            .add_fonts(faces.into_iter().map(Cow::Borrowed).collect())?;
        cx.set_global(CodeFontLoaded);
    }
    Ok(())
}
