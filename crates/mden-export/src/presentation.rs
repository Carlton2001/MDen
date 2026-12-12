//! Presentation rules shared by the reader and standalone exports.
use pulldown_cmark::BlockQuoteKind;

pub const BORDER: u32 = 0xb6c4d5;
pub const SURFACE: u32 = 0xf5f7fa;
pub const QUOTE_RULE: u32 = 0x607995;
pub const QUOTE_BACKGROUND: u32 = 0xfafbfd;
pub const TABLE_HEADER: u32 = 0xdce9f8;
pub const TABLE_TEXT: u32 = 0x193d66;

pub struct Alert {
    pub kind: BlockQuoteKind,
    pub label: &'static str,
    pub accent: u32,
    pub tint: u32,
    pub dark_accent: u32,
    pub dark_tint: u32,
    pub svg: &'static str,
}

impl Alert {
    pub fn colored_svg(&self) -> String {
        self.svg
            .replace("currentColor", &format!("#{:06x}", self.accent))
    }
}

pub const ALERTS: [Alert; 5] = [
    Alert {
        kind: BlockQuoteKind::Note,
        label: "Note",
        accent: 0x245592,
        tint: 0xf1f6fd,
        dark_accent: 0x88bcff,
        dark_tint: 0x172b42,
        svg: include_str!("../../../assets/icons/lucide/info.svg"),
    },
    Alert {
        kind: BlockQuoteKind::Tip,
        label: "Tip",
        accent: 0x14674b,
        tint: 0xeff9f4,
        dark_accent: 0x74dfb1,
        dark_tint: 0x14342b,
        svg: include_str!("../../../assets/icons/lucide/lightbulb.svg"),
    },
    Alert {
        kind: BlockQuoteKind::Important,
        label: "Important",
        accent: 0x70419b,
        tint: 0xf7f3fc,
        dark_accent: 0xcba5ff,
        dark_tint: 0x302341,
        svg: include_str!("../../../assets/icons/lucide/message-square-more.svg"),
    },
    Alert {
        kind: BlockQuoteKind::Warning,
        label: "Warning",
        accent: 0x915609,
        tint: 0xfff8e9,
        dark_accent: 0xffcc73,
        dark_tint: 0x392c17,
        svg: include_str!("../../../assets/icons/lucide/triangle-alert.svg"),
    },
    Alert {
        kind: BlockQuoteKind::Caution,
        label: "Caution",
        accent: 0xa12e42,
        tint: 0xfff3f4,
        dark_accent: 0xff9baa,
        dark_tint: 0x40222b,
        svg: include_str!("../../../assets/icons/lucide/octagon-alert.svg"),
    },
];

pub fn alert(kind: BlockQuoteKind) -> &'static Alert {
    ALERTS
        .iter()
        .find(|style| style.kind == kind)
        .expect("all GitHub alert kinds have a style")
}
