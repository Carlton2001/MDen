use mden_core::{
    BlockKind, Document, DocumentAst, EditError, FrontmatterKind, SearchQuery,
    html::{InlineHtml, InlineStyle, tagfilter},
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
    assert!(!old.same_rendered_content(new));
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
fn searches_unicode_words_and_maps_matches_back_to_the_document() -> Result<(), regex::Error> {
    let source = "# ÉTÉ\n\néternel été! [link][ÉTÉ]\n\n[ÉTÉ]: /uri\n";
    let document = Document::new(source, None);
    let query = SearchQuery {
        pattern: "été".into(),
        whole_word: true,
        ..SearchQuery::default()
    };
    let matches = query.find_all(&document)?;
    assert_eq!(
        matches
            .iter()
            .map(|found| &source[found.byte_range.clone()])
            .collect::<Vec<_>>(),
        ["ÉTÉ", "été", "ÉTÉ", "ÉTÉ"]
    );
    assert_eq!(matches[0].block_id, Some(document.ast().blocks[0].id));
    assert_eq!(matches[1].block_id, Some(document.ast().blocks[1].id));
    assert_eq!(matches[3].block_id, None);

    let query = SearchQuery {
        pattern: "! \\[".into(),
        is_regex: true,
        ..SearchQuery::default()
    };
    assert_eq!(query.find_all(&document)?.len(), 1);
    let query = SearchQuery {
        pattern: "[".into(),
        is_regex: true,
        ..SearchQuery::default()
    };
    assert!(query.find_all(&document).is_err());
    Ok(())
}

#[test]
fn footnotes_keep_their_number_and_follow_edits() {
    let mut doc = Document::new("One[^b] two[^a] again[^b].\n\n[^a]: A\n\n[^b]: B", None);
    for line in [4, 6] {
        let ast = doc.ast();
        assert_eq!(ast.footnotes["b"].number, 1);
        assert_eq!(ast.footnotes["a"].number, 2);
        assert_eq!(
            ast.blocks[ast.footnotes["b"].definition.unwrap()]
                .line_range
                .start,
            line
        );
        doc.apply_edit(0..0, "Intro\n\n").unwrap();
    }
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
