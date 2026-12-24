use mden_core::{
    BlockKind, Document, DocumentAst, EditError, FrontmatterKind,
    html::{HtmlImage, ImageWidth, InlineHtml, InlineStyle, tagfilter},
};
use pulldown_cmark::{Alignment, BlockQuoteKind, Event, Tag};

#[test]
fn parses_markdown_extensions_with_source_ranges() {
    let source = "---\r\ntitle: Été\r\n---\r\n\r\n# **Été** `2026`\r\n\r\n- [ ] tâche\r\n- [x] terminée\r\n\r\n| a | b |\r\n| :- | -: |\r\n| x | y |\r\n\r\n> [!NOTE]\r\n> note\r\n\r\n<!-- pagebreak -->\r\n\r\n\\newpage\r\n\r\n<div>texte</div>\r\n\r\n~~mot~~[^1]\r\n\r\n[^1]: note\r\n";
    let ast = DocumentAst::parse(source);
    assert_eq!(
        ast.frontmatter.as_ref().map(|value| value.kind),
        Some(FrontmatterKind::Yaml)
    );
    assert!(
        ast.frontmatter
            .as_ref()
            .is_some_and(|value| value.contents.contains("title: Été"))
    );
    assert_eq!(ast.outline.len(), 1);
    assert_eq!(ast.outline[0].title, "Été 2026");
    assert_eq!(ast.outline[0].line, 4);
    assert_eq!(ast.blocks[0].line_range, 4..5);
    assert!(source[ast.blocks[0].byte_range.clone()].starts_with("# **Été**"));

    let events: Vec<_> = ast.blocks.iter().flat_map(|block| block.events()).collect();
    let markers: Vec<_> = events
        .iter()
        .filter_map(|span| match span.event {
            Event::TaskListMarker(checked) => Some((*checked, &source[span.byte_range.clone()])),
            _ => None,
        })
        .collect();
    assert_eq!(markers, [(false, "[ ]"), (true, "[x]")]);
    assert!(events.iter().any(|span| matches!(&span.event, Event::Start(Tag::Table(alignments)) if alignments == &[Alignment::Left, Alignment::Right])));
    assert!(
        events
            .iter()
            .any(|span| matches!(span.event, Event::Start(Tag::Strikethrough)))
    );
    assert!(
        events
            .iter()
            .any(|span| matches!(span.event, Event::FootnoteReference(_)))
    );
    assert!(
        events
            .iter()
            .any(|span| matches!(&span.event, Event::Html(html) if html.starts_with("<div>texte")))
    );
    assert!(
        ast.blocks
            .iter()
            .any(|block| block.kind == BlockKind::Callout(BlockQuoteKind::Note))
    );
    assert_eq!(
        ast.blocks
            .iter()
            .filter(|block| block.kind == BlockKind::PageBreak)
            .count(),
        2
    );
    assert_eq!(
        DocumentAst::parse("+++\nname = 'note'\n+++\n")
            .frontmatter
            .map(|value| value.kind),
        Some(FrontmatterKind::Toml)
    );
}

#[test]
fn indexes_nested_disclosures_without_interpreting_tags_in_code() {
    let source = concat!(
        "<details>\r\n<summary>Licences</summary>\r\n\r\n",
        "<details open>\r\n\r\n",
        "````text\r\n</details>\r\n````\r\n",
        "</details>\r\n</details>\r\n\r\n",
        "<details>\r\n\r\nAn unclosed section.\r\n",
    );
    let ast = DocumentAst::parse(source);
    let code = ast
        .blocks
        .iter()
        .position(|block| block.kind == BlockKind::CodeBlock)
        .unwrap();
    let sections = ast.disclosures.at(code).collect::<Vec<_>>();
    assert_eq!(sections.len(), 2);
    assert!(sections[0].open);
    assert!(!sections[1].open);
    let (summary, label) = sections[1].summary.as_ref().unwrap();
    assert_eq!(label, "Licences");
    assert_eq!(ast.blocks[*summary].line_range, 1..2);
    assert!(ast.disclosures.at(ast.blocks.len() - 1).next().is_none());
}

#[test]
fn shifts_duplicate_blocks_without_merging_their_identity() -> Result<(), EditError> {
    let mut document = Document::new("same\n\nsame\n\n# Heading\n", None);
    let ids: Vec<_> = document.ast().blocks.iter().map(|block| block.id).collect();
    document.apply_edit(0..0, "same\n\n")?;
    let blocks = &document.ast().blocks;
    assert_ne!(blocks[0].id, ids[0]);
    assert_ne!(blocks[0].id, ids[1]);
    assert_eq!(
        blocks[1..].iter().map(|block| block.id).collect::<Vec<_>>(),
        ids
    );
    assert_eq!(document.ast().outline[0].line, 6);
    assert_eq!(blocks[1].byte_range, 6..11);
    Ok(())
}

#[test]
fn a_fence_that_loses_its_indentation_is_parsed_again() -> Result<(), EditError> {
    let mut document = Document::new("Text\n\n    ~~~", None);
    document.apply_edit(6..10, "a\n\n\n")?;
    let fresh = DocumentAst::parse("Text\n\na\n\n\n~~~");
    let events = |ast: &DocumentAst| format!("{:?}", ast.blocks.last().unwrap().events());
    assert_eq!(events(document.ast()), events(&fresh));
    Ok(())
}

#[test]
fn referenced_destination_changes_without_changing_the_source_block() -> Result<(), EditError> {
    let prefix = "[Jump][ref]\n\nMore text\n\n[ref]: ";
    let source = format!("{prefix}/old\n");
    let previous = DocumentAst::parse(&source);
    let mut document = Document::new(&source, None);
    document.apply_edit(prefix.len()..prefix.len() + 4, "/new")?;
    let old = &previous.blocks[0];
    let new = &document.ast().blocks[0];
    assert_eq!(old.id, new.id);
    assert_eq!(old.content_hash, new.content_hash);
    assert!(new.events().iter().any(|span| matches!(&span.event, Event::Start(Tag::Link { dest_url, .. }) if dest_url.as_ref() == "/new")));
    Ok(())
}

#[test]
fn extended_autolinks_preserve_ranges_and_skip_code_and_link_text() {
    let source = "Été (https://example.com/a(b)). www.example.com, me@site.org. `https://ignore.org` [www.in-link.net](/manual)\n\n```\nwww.in-code.test\n```\n";
    let ast = DocumentAst::parse(source);
    let links: Vec<_> = ast
        .blocks
        .iter()
        .flat_map(|block| block.events())
        .filter_map(|span| match &span.event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                Some((&source[span.byte_range.clone()], dest_url.as_ref()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        [
            ("https://example.com/a(b)", "https://example.com/a(b)"),
            ("www.example.com", "http://www.example.com"),
            ("me@site.org", "mailto:me@site.org"),
            ("[www.in-link.net](/manual)", "/manual"),
        ]
    );
}

#[test]
fn extended_autolinks_handle_protocols_and_reject_invalid_domains() {
    let ast = DocumentAst::parse(
        "www.short mailto:hello@example.org xmpp:hello@example.org/work. bad@example.org- ftp://files.example.org. www.invalidhost.example._bad",
    );
    let links: Vec<_> = ast.blocks[0]
        .events()
        .iter()
        .filter_map(|span| match &span.event {
            Event::Start(Tag::Link { dest_url, .. }) => Some(dest_url.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        [
            "mailto:hello@example.org",
            "xmpp:hello@example.org/work",
            "ftp://files.example.org"
        ]
    );
}

fn links(source: &str) -> Vec<(String, String)> {
    let ast = DocumentAst::parse(source);
    let events = ast.blocks.iter().flat_map(|block| block.events());
    events
        .filter_map(|span| match span.event {
            Event::Start(Tag::Link { dest_url, .. }) => {
                Some((source[span.byte_range].to_owned(), dest_url.to_string()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn extended_autolinks_start_next_to_marks() {
    for source in [
        "|a|\n|-|\n|https://a.org|\n",
        ">https://a.org\n",
        "<b>https://a.org</b>",
        "`x`https://a.org",
    ] {
        assert_eq!(
            links(source),
            [("https://a.org".into(), "https://a.org".into())],
            "{source:?}"
        );
    }
    for source in ["Site:https://a.org", "a&amp;www.a.org", "[https://a.org]"] {
        assert!(links(source).is_empty(), "{source:?}");
    }
}

#[test]
fn extended_autolinks_ignore_case_and_final_unicode_punctuation() {
    for (source, label, destination) in [
        ("HTTPS://a.org", "HTTPS://a.org", "HTTPS://a.org"),
        ("Www.a.org", "Www.a.org", "http://Www.a.org"),
        ("Mailto:me@a.org", "Mailto:me@a.org", "Mailto:me@a.org"),
        (
            "www.a.org/url?q=https://b.org",
            "www.a.org/url?q=https://b.org",
            "http://www.a.org/url?q=https://b.org",
        ),
        (
            "voir https://a.org/é».",
            "https://a.org/é",
            "https://a.org/é",
        ),
        ("https://a.org…", "https://a.org", "https://a.org"),
        ("(https://a.org”)", "https://a.org", "https://a.org"),
        ("https://a.org’", "https://a.org", "https://a.org"),
    ] {
        assert_eq!(
            links(source),
            [(label.into(), destination.into())],
            "{source:?}"
        );
    }
}

#[test]
fn raw_html_annotations_keep_the_source_and_index_named_anchors() {
    let source = "# Heading\n\nH<sub>2</sub>O<br/>x<sup>2</sup>, <ins>added</ins>.\n\n<a name=\"custom\"></a>\n\n`<a name=\"code\"></a>`\n";
    let ast = DocumentAst::parse(source);
    assert_eq!(ast.anchor_line("custom"), Some(4));
    assert_eq!(ast.anchor_line("code"), None);
    assert_eq!(ast.anchor_line("heading"), Some(0));
    assert_eq!(ast.outline.len(), 1);
    let rendered: Vec<_> = ast.blocks[1]
        .events()
        .iter()
        .filter_map(|span| Some((span.html?, &source[span.byte_range.clone()])))
        .collect();
    assert_eq!(
        rendered,
        [
            (&InlineHtml::Start(InlineStyle::Subscript), "<sub>"),
            (&InlineHtml::End(InlineStyle::Subscript), "</sub>"),
            (&InlineHtml::Break, "<br/>"),
            (&InlineHtml::Start(InlineStyle::Superscript), "<sup>"),
            (&InlineHtml::End(InlineStyle::Superscript), "</sup>"),
            (&InlineHtml::Start(InlineStyle::Underline), "<ins>"),
            (&InlineHtml::End(InlineStyle::Underline), "</ins>"),
        ]
    );
    assert_eq!(
        tagfilter("<strong><XMP>text</xmp><scripture></strong>"),
        "<strong>&lt;XMP>text&lt;/xmp><scripture></strong>"
    );
}

#[test]
fn footnotes_keep_their_number_and_follow_edits() {
    let mut doc = Document::new("One[^b] two[^a] again[^b].\n\n[^a]: A\n\n[^b]: B", None);
    for line in [4, 6] {
        let ast = doc.ast();
        assert_eq!(ast.footnote("b").unwrap().number, 1);
        assert_eq!(ast.footnote("a").unwrap().number, 2);
        assert_eq!(
            ast.blocks[ast.footnote("b").unwrap().definition.unwrap()]
                .line_range
                .start,
            line
        );
        doc.apply_edit(0..0, "Intro\n\n").unwrap();
    }
}

#[test]
fn footnote_labels_ignore_case_and_the_first_definition_wins() {
    let ast = DocumentAst::parse("x[^Note] y[^NOTE]\n\n[^note]: first\n\n[^Note]: second\n");
    let note = ast.footnote("nOTE").unwrap();
    assert_eq!((note.number, note.definition), (1, Some(1)));
    assert_eq!(note.label, "Note");
}

#[test]
fn renaming_the_case_of_a_definition_updates_its_suggested_label() {
    let mut document = Document::new("[Ref]\n\n[Ref]: /a\n\nx\n\ny\n", None);
    document.apply_edit(8..9, "r").unwrap();
    assert_eq!(document.ast().link_references, ["ref"]);
}

#[test]
fn content_hashes_ignore_line_endings_and_final_line_breaks() {
    let hash = |source| DocumentAst::parse(source).blocks[0].content_hash;
    assert_eq!(hash("a\nb"), hash("a\r\nb\r\n"));
    assert_eq!(hash("- a\n- b"), hash("- a\n- b\n\nNext\n"));
    assert_ne!(hash("a\nb"), hash("a b"));
    assert_ne!(hash("a\nb"), hash("ab"));
}

/// The displayed text of `source`, without the HTML that the annotations hide or interpret.
fn literal_html(source: &str) -> String {
    let ast = DocumentAst::parse(source);
    let events = ast.blocks.iter().flat_map(|block| block.events());
    events
        .filter(|span| span.html.is_none())
        .filter_map(|span| match span.event {
            Event::Html(raw) | Event::InlineHtml(raw) => Some(raw.as_ref()),
            _ => None,
        })
        .collect()
}

#[test]
fn comments_are_hidden_across_lines() {
    for comment in [
        "<!-- a -->\r\n",
        "<!-- a\nb -->\n",
        "<!--\r\nTODO\r\n\r\n<hr>\r\n-->\r\n\r\nText\r\n",
        "- x\n\n  <!-- a\n  b -->\n",
    ] {
        assert_eq!(literal_html(comment), "", "{comment:?}");
    }
    assert_eq!(
        literal_html("<div>\n<!-- a\nb -->\n</div>\n"),
        "<div>\n</div>\n"
    );
    // Text after a comment and an unclosed comment stay visible.
    assert_eq!(literal_html("<!-- a\nb --> c\n"), "b --> c\n");
    assert_eq!(literal_html("<!-- a\nb\n"), "<!-- a\nb\n");
}

#[test]
fn html_images_accept_bare_ampersands_and_pixel_units() {
    let image = |source| HtmlImage::from_block(&DocumentAst::parse(source).blocks[0]).unwrap();
    let badge = image(
        "<img src=\"https://img.org/x?a=1&logo=rust&amp;b=&#50;&bad;\" alt=\"Tom & J&eacute;r\" width=\"200px\">\n",
    );
    assert_eq!(badge.src, "https://img.org/x?a=1&logo=rust&b=2&bad;");
    assert_eq!(badge.alt, "Tom & Jér");
    assert_eq!(badge.width, Some(ImageWidth::Pixels(200)));
}

#[test]
fn anchors_can_be_named_by_their_id() {
    let ast = DocumentAst::parse("Text\n\n<a id=\"spot\"></a>\n");
    assert_eq!(ast.anchor_line("spot"), Some(2));
}

#[test]
fn parses_inline_and_display_math_but_leaves_prices_as_text() {
    let source = "# Aire $\\pi r^2$\n\nPrix : 5 $ ou 10 $, et $a+b$.\n\n$$\\sum_i x_i$$\n";
    let ast = DocumentAst::parse(source);
    assert_eq!(ast.outline[0].title, "Aire \\pi r^2");
    let math: Vec<_> = ast
        .blocks
        .iter()
        .flat_map(|block| block.events())
        .filter_map(|span| match &span.event {
            Event::InlineMath(text) => {
                Some((false, text.to_string(), &source[span.byte_range.clone()]))
            }
            Event::DisplayMath(text) => {
                Some((true, text.to_string(), &source[span.byte_range.clone()]))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        math,
        [
            (false, "\\pi r^2".into(), "$\\pi r^2$"),
            (false, "a+b".into(), "$a+b$"),
            (true, "\\sum_i x_i".into(), "$$\\sum_i x_i$$"),
        ]
    );
}
