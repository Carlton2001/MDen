use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    thread,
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
pub use mden_fonts::NEW_CM_MATH as FONT;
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

/// Longest formula to convert, in bytes, and stack that lets MiTeX convert any formula this long:
/// its parser and its converter recurse for each group, script and argument.
const LENGTH_LIMIT: usize = 10_000;
const CONVERSION_STACK: usize = 64 << 20;
/// Deepest converted formula to typeset, far beyond any legible one. Typst also recurses.
const NESTING_LIMIT: usize = 64;

/// Formulas typeset between two evictions of the results that Typst memoizes.
const EVICTION_INTERVAL: usize = 64;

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

/// Converts `latex` to Typst math, without macros: MiTeX expands a recursive one forever.
fn convert(latex: &str) -> Result<String, String> {
    if latex.len() > LENGTH_LIMIT {
        return Err("formula too long".into());
    }
    let source = latex.to_owned();
    let converted = thread::Builder::new()
        .stack_size(CONVERSION_STACK)
        .spawn(move || mitex::convert_math_no_macro(&source, None))
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|_| "invalid formula")??;
    if nesting(&converted) > NESTING_LIMIT {
        return Err("formula too deeply nested".into());
    }
    Ok(converted)
}

/// The depth of the tree that Typst builds for `math`: its brackets, and the scripts attached one
/// after the other to the same base.
fn nesting(math: &str) -> usize {
    // The scripts on the current base in each open bracket.
    let mut scripts = vec![0];
    let mut deepest = 0;
    let mut characters = math.chars();
    while let Some(character) = characters.next() {
        let level = scripts.len() - 1;
        match character {
            '(' | '[' | '{' => scripts.push(0),
            ')' | ']' | '}' if level > 0 => {
                scripts.pop();
            }
            '_' | '^' => scripts[level] += 1,
            character if character.is_whitespace() => continue,
            character => {
                if character == '\\' {
                    characters.next();
                }
                scripts[level] = 0;
            }
        }
        deepest = deepest.max(scripts.len() - 1 + scripts.iter().sum::<usize>());
        if deepest > NESTING_LIMIT {
            break;
        }
    }
    deepest
}

/// A Typst code expression typesetting `latex`, which needs [`IMPORT`] and [`LIBRARY`].
pub fn expression(latex: &str, display: bool) -> Result<String, String> {
    let converted = convert(latex)?;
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
    let evict = cache.len().is_multiple_of(EVICTION_INTERVAL);
    drop(cache);
    if evict {
        // Keeps what the formulas since the previous eviction used, such as the library.
        typst::comemo::evict(1);
    }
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
        // MiTeX panics on a label without braces, as while typing it.
        assert!(render(r"\label x", false).is_err());
        assert!(render(r"\frac{a", false).is_err());
        assert!(render(r"\notacommand{x}", false).is_err());
        assert!(render("  ", true).is_err());
    }

    #[test]
    fn rejects_formulas_that_would_exhaust_the_stack() {
        let nested = |open: &str, close: &str, depth| {
            let latex = format!("{}x{}", open.repeat(depth), close.repeat(depth));
            render(&latex, false)
        };
        for (open, close) in [
            (r"\sqrt{", "}"),
            (r"\left(", r"\right)"),
            (r"\frac x", ""),
            (r"\displaystyle ", ""),
            ("x_x^", ""),
        ] {
            assert!(nested(open, close, 5).is_ok(), "{open}");
            for depth in [100, LENGTH_LIMIT / (open.len() + close.len()) - 1] {
                let error = nested(open, close, depth).expect_err(open);
                assert_eq!(&*error, "formula too deeply nested", "{open} {depth}");
            }
        }
        assert!(render(&"x+".repeat(4000), false).is_ok());
        assert_eq!(
            render(&"x".repeat(LENGTH_LIMIT + 1), false)
                .expect_err("long")
                .as_ref(),
            "formula too long"
        );
    }

    /// MiTeX would expand the second one forever.
    #[test]
    fn ignores_macro_definitions() {
        for latex in [r"\newcommand{\a}{x}\a", r"\newcommand{\a}{\a}\a"] {
            let error = convert(latex).expect_err(latex);
            assert!(error.contains("unknown command"), "{error}");
        }
    }

    #[test]
    fn quotes_typst_strings() {
        assert_eq!(quoted("a\"b\\c\nd\u{1}"), r#""a\"b\\c\nd\u{1}""#);
    }
}
