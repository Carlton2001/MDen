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
    /// Matches of the find bar, and the selected match.
    pub search: u32,
    pub search_current: u32,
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

/// Gives every digit of the interface font the same width, so that counters keep their width.
pub(crate) fn tabular_figures() -> gpui::FontFeatures {
    gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]))
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl Themes {
    pub(crate) fn resolve(
        &self,
        mode: ThemeMode,
        appearance: gpui::WindowAppearance,
        accent: Option<u32>,
    ) -> Palette {
        use gpui::WindowAppearance::{Dark, VibrantDark};
        let dark = match mode {
            ThemeMode::System => matches!(appearance, Dark | VibrantDark),
            ThemeMode::Light => false,
            ThemeMode::Dark => true,
        };
        let mut palette = if dark { self.dark } else { self.light };
        if let Some(color) = accent {
            palette.accent = color;
        }
        palette
    }
}

#[cfg(target_os = "linux")]
pub(crate) async fn watch_accent(mut changed: impl FnMut(Option<u32>)) {
    use ashpd::desktop::{Color, settings::Settings};
    use futures_lite::StreamExt;

    fn rgb(color: Color) -> Option<u32> {
        let channels = [color.red(), color.green(), color.blue()];
        // The portal uses out-of-range components when there is no preferred accent.
        if !channels.iter().all(|value| (0.0..=1.0).contains(value)) {
            return None;
        }
        let [r, g, b] = channels.map(|value| (value * 255.).round() as u8);
        Some(u32::from_be_bytes([0, r, g, b]))
    }

    let Ok(settings) = Settings::new().await else {
        return;
    };
    let changes = settings.receive_accent_color_changed().await;
    if let Ok(color) = settings.accent_color().await {
        changed(rgb(color));
    }
    if let Ok(stream) = changes {
        let mut stream = std::pin::pin!(stream);
        while let Some(color) = stream.next().await {
            changed(rgb(color));
        }
    }
}

#[cfg(windows)]
pub(crate) async fn watch_accent(mut changed: impl FnMut(Option<u32>)) {
    use windows::{
        Foundation::TypedEventHandler,
        UI::ViewManagement::{UIColorType, UISettings},
    };

    struct Listener(UISettings, i64);
    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = self.0.RemoveColorValuesChanged(self.1);
        }
    }

    let Ok(settings) = UISettings::new() else {
        return;
    };
    let (sender, receiver) = async_channel::bounded(1);
    let handler = TypedEventHandler::new(move |_, _| {
        let _ = sender.try_send(());
        Ok(())
    });
    let listener = settings
        .ColorValuesChanged(&handler)
        .ok()
        .map(|token| Listener(settings.clone(), token));
    loop {
        let accent = settings
            .GetColorValue(UIColorType::Accent)
            .ok()
            .map(|color| u32::from_be_bytes([0, color.R, color.G, color.B]));
        changed(accent);
        if listener.is_none() || receiver.recv().await.is_err() {
            break;
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) async fn watch_accent(_: impl FnMut(Option<u32>)) {}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::WindowAppearance;

    #[test]
    fn system_follows_appearance_and_every_mode_uses_the_desktop_accent() {
        let themes = Themes::load().unwrap();
        for (appearance, dark) in [
            (WindowAppearance::Light, false),
            (WindowAppearance::VibrantLight, false),
            (WindowAppearance::Dark, true),
            (WindowAppearance::VibrantDark, true),
        ] {
            for (mode, expected) in [
                (ThemeMode::System, dark),
                (ThemeMode::Light, false),
                (ThemeMode::Dark, true),
            ] {
                let built_in = if expected { themes.dark } else { themes.light };
                let original = themes.resolve(mode, appearance, None);
                assert_eq!(original.accent, built_in.accent);
                let resolved = themes.resolve(mode, appearance, Some(0x2190a4));
                assert_eq!(resolved.is_dark(), expected);
                assert_eq!(resolved.accent, 0x2190a4);
                assert_ne!(resolved.active_line(), original.active_line());
            }
        }
    }
}
