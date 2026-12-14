use std::sync::{LazyLock, OnceLock};

use fontdb::Database;
use ttf_parser::{Face, Permissions};
use typst::{
    foundations::Bytes,
    text::{Font, FontBook, FontFlags, FontInfo},
    utils::LazyHash,
};

pub(super) const TEXT: &str = "Inter";
pub(super) const CODE: &str = "JetBrains Mono";

pub(super) static FONTS: LazyLock<Catalog> = LazyLock::new(|| {
    let mut system = Database::new();
    system.load_system_fonts();
    Catalog::new(system)
});

enum Slot {
    Bundled(Font),
    System(fontdb::ID, OnceLock<Option<Font>>),
}

pub(super) struct Catalog {
    pub book: LazyHash<FontBook>,
    pub text: Vec<String>,
    pub code: Vec<String>,
    system: Database,
    slots: Vec<Slot>,
}

fn embeddable(face: &Face<'_>) -> bool {
    matches!(
        face.permissions(),
        Some(Permissions::Installable | Permissions::Editable | Permissions::PreviewAndPrint)
    ) && face.is_subsetting_allowed()
        && face.is_outline_embedding_allowed()
        && (face.tables().glyf.is_some() || face.tables().cff.is_some())
}

fn metadata(data: &[u8], index: u32) -> Option<FontInfo> {
    let face = Face::parse(data, index).ok()?;
    if !embeddable(&face) {
        return None;
    }
    let info = FontInfo::new(data, index)?;
    // Locally installed versions must not change the bundled defaults.
    if [TEXT, CODE, mden_math::FONT_FAMILY]
        .iter()
        .any(|family| info.family.eq_ignore_ascii_case(family))
    {
        return None;
    }
    Some(info)
}

impl Catalog {
    fn new(system: Database) -> Self {
        let bundled: &[&[u8]] = &[
            include_bytes!("../../../../assets/fonts/inter/Inter-Regular.ttf"),
            include_bytes!("../../../../assets/fonts/inter/Inter-Italic.ttf"),
            include_bytes!("../../../../assets/fonts/inter/Inter-SemiBold.ttf"),
            include_bytes!("../../../../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf"),
            include_bytes!("../../../../assets/fonts/jetbrains-mono/JetBrainsMono-Italic.ttf"),
            mden_math::FONT,
        ];
        let mut book = FontBook::new();
        let mut slots = Vec::new();
        for font in bundled
            .iter()
            .flat_map(|data| Font::iter(Bytes::new(*data)))
        {
            book.push(font.info().clone());
            slots.push(Slot::Bundled(font));
        }
        for face in system.faces() {
            if let Some(info) = system.with_face_data(face.id, metadata).flatten() {
                book.push(info);
                slots.push(Slot::System(face.id, OnceLock::new()));
            }
        }
        let mut text = vec![TEXT.to_owned()];
        let mut code = vec![CODE.to_owned()];
        for (name, mut faces) in book.families() {
            if name != TEXT && name != CODE && name != mden_math::FONT_FAMILY {
                text.push(name.to_owned());
                if faces.all(|face| face.flags.contains(FontFlags::MONOSPACE)) {
                    code.push(name.to_owned());
                }
            }
        }
        Self {
            book: LazyHash::new(book),
            text,
            code,
            system,
            slots,
        }
    }

    pub fn font(&self, index: usize) -> Option<Font> {
        match self.slots.get(index)? {
            Slot::Bundled(font) => Some(font.clone()),
            Slot::System(id, cached) => cached
                .get_or_init(|| {
                    self.system
                        .with_face_data(*id, |data, face| {
                            let font = Font::new(Bytes::new(data.to_vec()), face)?;
                            // A font file may have changed since discovery.
                            (embeddable(font.ttf()) && Some(font.info()) == self.book.info(index))
                                .then_some(font)
                        })
                        .flatten()
                })
                .clone(),
        }
    }

    pub fn resolve<'a>(&self, family: &'a str, fallback: &'a str) -> &'a str {
        let families = if fallback == CODE {
            &self.code
        } else {
            &self.text
        };
        if families.iter().any(|name| name == family)
            && self
                .book
                .select_family(&family.to_lowercase())
                .all(|index| self.font(index).is_some())
        {
            family
        } else {
            fallback
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_font_database_keeps_both_defaults() {
        let catalog = Catalog::new(Database::new());
        assert_eq!(catalog.text, [TEXT]);
        assert_eq!(catalog.code, [CODE]);
        assert_eq!(catalog.resolve("missing", CODE), CODE);
    }

    #[test]
    fn system_font_embedding_restrictions_are_respected() -> Result<(), ttf_parser::FaceParsingError>
    {
        let mut bytes = include_bytes!("../../../../assets/fonts/inter/Inter-Regular.ttf").to_vec();
        let face = Face::parse(&bytes, 0)?;
        assert!(embeddable(&face));
        let offset = face
            .raw_face()
            .table_records
            .into_iter()
            .find(|table| table.tag == ttf_parser::Tag::from_bytes(b"OS/2"))
            .ok_or(ttf_parser::FaceParsingError::MalformedFont)?
            .offset as usize
            + 8;
        for flags in [2u16, 0x100, 0x200] {
            bytes[offset..offset + 2].copy_from_slice(&flags.to_be_bytes());
            assert!(!embeddable(&Face::parse(&bytes, 0)?));
        }
        Ok(())
    }
}
