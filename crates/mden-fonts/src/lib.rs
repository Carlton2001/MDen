//! Fonts bundled with MDen, embedded once for the interface, the exporters and formulas.
//! Statics rather than constants: each use of a constant would embed its own copy.
//! Their licences are in `assets/fonts`.

pub static INTER_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-Regular.ttf");
pub static INTER_ITALIC: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-Italic.ttf");
pub static INTER_MEDIUM: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-Medium.ttf");
pub static INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/inter/Inter-SemiBold.ttf");
pub static JETBRAINS_MONO_REGULAR: &[u8] =
    include_bytes!("../../../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf");
pub static JETBRAINS_MONO_ITALIC: &[u8] =
    include_bytes!("../../../assets/fonts/jetbrains-mono/JetBrainsMono-Italic.ttf");
/// The font of formulas.
pub static NEW_CM_MATH: &[u8] = include_bytes!("../../../assets/fonts/newcm/NewCMMath-Regular.otf");
