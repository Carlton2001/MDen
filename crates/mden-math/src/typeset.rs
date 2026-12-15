use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

use super::{Formula, Rendered};
use typst::{
    Library, World,
    diag::{FileError, FileResult},
    foundations::{Bytes, Datetime},
    layout::{Abs, PagedDocument},
    syntax::{FileId, Source, VirtualPath},
    text::{Font, FontBook},
    utils::LazyHash,
};

/// The font of formulas, with its license in `assets/fonts/newcm`.
pub const FONT: &[u8] = include_bytes!("../../../assets/fonts/newcm/NewCMMath-Regular.otf");
pub const FONT_FAMILY: &str = "New Computer Modern Math";

/// Typst files defining the functions that converted formulas call, by absolute virtual path.
pub const LIBRARY: [(&str, &str); 3] = [
    (
        "/mitex/mod.typ",
        include_str!("../../../assets/math/mitex/mod.typ"),
    ),
    (
        "/mitex/prelude.typ",
        include_str!("../../../assets/math/mitex/prelude.typ"),
    ),
    (
        "/mitex/latex/standard.typ",
        include_str!("../../../assets/math/mitex/latex/standard.typ"),
    ),
];

/// Typst markup that brings `mitex-scope`, used by [`expression`], into scope.
pub const IMPORT: &str = "#import \"/mitex/mod.typ\": mitex-scope\n";

/// Typst size of the text in rendered formulas; measures are returned relative to it.
const SIZE: f64 = 10.;
const CACHE_LIMIT: usize = 1024;

/// The Typst file for a library file, if it is one of [`LIBRARY`].
///
/// Paths are compared as virtual paths, whose separator is `\` on Windows.
pub fn library_source(id: FileId) -> Option<&'static str> {
    if id.package().is_some() {
        return None;
    }
    LIBRARY
        .iter()
        .find(|(name, _)| VirtualPath::new(name) == *id.vpath())
        .map(|(_, text)| *text)
}

/// A Typst code expression typesetting `latex`, which needs [`IMPORT`] and [`LIBRARY`].
pub fn expression(latex: &str, display: bool) -> Result<String, String> {
    let converted = mitex::convert_math(latex, None)?;
    Ok(format!(
        "math.equation(block: {display}, eval({}, scope: mitex-scope))",
        quoted(&format!("${converted}$"))
    ))
}

/// A Typst string literal.
pub fn quoted(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            control if control.is_control() => {
                quoted.push_str(&format!("\\u{{{:x}}}", control as u32));
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

static CACHE: LazyLock<Mutex<HashMap<(String, bool), Rendered>>> = LazyLock::new(Mutex::default);

/// Typesets `latex` as an inline or a display formula, or explains why it cannot.
pub fn render(latex: &str, display: bool) -> Rendered {
    let key = (latex.to_owned(), display);
    if let Some(rendered) = CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return rendered.clone();
    }
    let rendered = typeset(latex, display).map_err(Arc::from);
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    // Editing a formula leaves one entry per keystroke behind.
    if cache.len() >= CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, rendered.clone());
    rendered
}

fn typeset(latex: &str, display: bool) -> Result<Arc<Formula>, String> {
    if latex.trim().is_empty() {
        return Err("empty formula".into());
    }
    let expression = expression(latex, display)?;
    // A second page ends at the baseline of the first line, which gives the ascent.
    let source = format!(
        "{IMPORT}#set page(width: auto, height: auto, margin: 0pt, fill: none)\n\
         #set text(font: {}, size: {SIZE}pt, top-edge: \"bounds\", bottom-edge: \"bounds\")\n\
         #{expression}\n\
         #pagebreak()\n\
         #set text(bottom-edge: \"baseline\")\n\
         #{expression}\n",
        quoted(FONT_FAMILY),
    );
    let world = MathWorld {
        main: Source::new(FileId::new(None, VirtualPath::new("/formula.typ")), source),
    };
    let document = typst::compile::<PagedDocument>(&world)
        .output
        .map_err(|errors| {
            errors.first().map_or_else(
                || "invalid formula".into(),
                |error| error.message.to_string(),
            )
        })?;
    let [page, baseline] = document.pages.as_slice() else {
        return Err("invalid formula".into());
    };
    let size = page.frame.size();
    if size.x <= Abs::zero() || size.y <= Abs::zero() {
        return Err("empty formula".into());
    }
    let ascent = if display {
        size.y
    } else {
        baseline.frame.height().min(size.y)
    };
    let svg = typst_svg::svg(page);
    let mut hasher = DefaultHasher::new();
    svg.hash(&mut hasher);
    let em = |length: Abs| (length.to_pt() / SIZE) as f32;
    Ok(Arc::new(Formula {
        width: em(size.x),
        height: em(size.y),
        ascent: em(ascent),
        key: hasher.finish(),
        svg: svg.into_bytes().into(),
    }))
}

static TYPST: LazyLock<LazyHash<Library>> = LazyLock::new(|| LazyHash::new(Library::default()));
static FONTS: LazyLock<(LazyHash<FontBook>, Vec<Font>)> = LazyLock::new(|| {
    let fonts: Vec<_> = Font::iter(Bytes::new(FONT)).collect();
    (LazyHash::new(FontBook::from_fonts(&fonts)), fonts)
});

struct MathWorld {
    main: Source,
}

impl World for MathWorld {
    fn library(&self) -> &LazyHash<Library> {
        &TYPST
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &FONTS.0
    }

    fn main(&self) -> FileId {
        self.main.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            return Ok(self.main.clone());
        }
        library_source(id)
            .map(|text| Source::new(id, text.into()))
            .ok_or_else(|| FileError::NotFound(id.vpath().as_rooted_path().into()))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        Err(FileError::NotFound(id.vpath().as_rooted_path().into()))
    }

    fn font(&self, index: usize) -> Option<Font> {
        FONTS.1.get(index).cloned()
    }

    fn today(&self, _: Option<i64>) -> Option<Datetime> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typesets_common_latex() {
        for latex in [
            r"E = mc^2",
            r"\frac{a}{b} + \sqrt{x^2+1}",
            r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
            r"\int_0^\infty e^{-x^2}\,dx",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\mathbb{R} \alpha \leq \beta \text{ si } x",
            r"A \xrightarrow{f} B",
            r"\begin{aligned} a &= b \\ c &= d \end{aligned}",
        ] {
            let formula = render(latex, false).unwrap_or_else(|error| panic!("{latex}: {error}"));
            assert!(formula.width > 0. && formula.height > 0., "{latex}");
            assert!(
                0. < formula.ascent && formula.ascent <= formula.height,
                "{latex}"
            );
            assert!(render(latex, true).is_ok(), "{latex}");
        }
    }

    #[test]
    fn places_the_baseline_above_descenders() {
        let formula = render("x", false).expect("formula");
        let deep = render("y_{i}", false).expect("formula");
        assert!(formula.height - formula.ascent < 0.05);
        assert!(deep.height - deep.ascent > 0.15);
        assert!((formula.ascent - deep.ascent).abs() < 0.05);
    }

    #[test]
    fn reports_invalid_formulas() {
        assert!(render(r"\frac{a", false).is_err());
        assert!(render(r"\notacommand{x}", false).is_err());
        assert!(render("  ", true).is_err());
    }

    #[test]
    fn quotes_typst_strings() {
        assert_eq!(quoted("a\"b\\c\nd\u{1}"), r#""a\"b\\c\nd\u{1}""#);
    }
}
