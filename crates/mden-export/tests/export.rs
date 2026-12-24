use std::{fs, io};

use mden_core::Document;
use mden_export::Format;

const MARKDOWN: &str = r#"# Export & example

Read **this** [reference][mden] and <b>inline HTML</b>.

H<sub>2</sub>O, x<sup>2</sup><br><ins>Added</ins> and [a custom link](#point).
<a name="point"></a>

- [x] Finished
- [ ] Pending

| Left | Right |
| :--- | ---: |
| a | 1 |

> [!NOTE]
> A note with a footnote.[^note]

![Diagram](diagram%201.svg)

<details>
<summary>Additional terms</summary>

**Examples** may include `#literal[]`.

</details>

<!-- pagebreak -->

## Second page

The same reference.[^note] A [disabled link](javascript:alert%281%29). [Back to top](#export--example).

~~Old~~ and `#inject[]`.

[mden]: https://example.com
[^note]: The footnote text.
"#;

fn fixture() -> io::Result<(tempfile::TempDir, Document)> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("source.md");
    fs::write(&path, MARKDOWN)?;
    fs::write(
        temp.path().join("diagram 1.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="70"><rect width="100" height="70" fill="navy"/></svg>"#,
    )?;
    Ok((temp, Document::new(MARKDOWN, Some(path))))
}

#[test]
fn html_embeds_assets_and_print_breaks_and_renders_inline_html() -> io::Result<()> {
    let (temp, document) = fixture()?;
    let output = temp.path().join("export.html");
    Format::Html.write(&document, &output)?;
    let html = fs::read_to_string(output)?;
    assert!(html.contains("<title>Export &amp; example</title>"));
    assert!(html.contains("href=\"https://example.com\""));
    assert!(html.contains("id=\"export--example\""));
    assert!(html.contains("href=\"#export--example\""));
    assert!(html.contains("<strong>inline HTML</strong>"));
    assert!(html.contains("<table>"));
    assert!(html.contains("<div class=\"markdown-alert-title\">Note</div>"));
    assert!(html.contains("th { background: #dce9f8;"));
    assert!(html.contains("print-color-adjust: exact"));
    assert!(html.contains("thead { display: table-header-group; }"));
    assert!(html.contains("type=\"checkbox\""));
    assert!(html.contains("class=\"footnote-definition\""));
    assert!(html.contains("src=\"data:image/svg+xml;base64,"));
    assert!(html.contains("break-before: page"));
    assert!(html.contains("<div class=\"page-break\""));
    assert!(!html.contains("href=\"javascript:"));
    Ok(())
}

#[test]
fn html_exports_disclosures_and_escapes_summary_markup() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("details.html");
    let document = Document::new(
        "<details open>\n\n<summary>License <b>label</b></summary>\n\n**Terms**\n\n</details>\n",
        None,
    );
    Format::Html.write(&document, &output)?;
    let html = fs::read_to_string(output)?;
    assert!(html.contains(concat!(
        "<details open=\"\">\n<summary>License &lt;b&gt;label&lt;/b&gt;</summary>\n",
        "<p><strong>Terms</strong></p>\n</details>\n",
    )));
    Ok(())
}

#[test]
fn html_footnote_labels_ignore_case() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("notes.html");
    let document = Document::new("One[^Note] two[^NOTE]\n\n[^note]: Text\n", None);
    Format::Html.write(&document, &output)?;
    let html = fs::read_to_string(output)?;
    assert_eq!(html.matches("href=\"#fn:Note\"").count(), 2);
    assert!(html.contains("id=\"fn:Note\""));
    Ok(())
}

#[test]
fn html_exports_gfm_links_and_sanitizes_raw_html() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("gfm.html");
    let document = Document::new(
        concat!(
            "[Jump](#sample)\n\n<a name=\"sample\"></a>\n\n",
            "H<sub>2</sub>O<br/>x<sup>2</sup> and <ins>added</ins>.\n\n",
            "<picture>\n<source media=\"(prefers-color-scheme: dark)\" srcset=\"https://example.com/dark.png\">\n",
            "<img src=\"https://example.com/light.png\" alt=\"Example\">\n</picture>\n\n",
            "ftp://files.example.org and user@example.com.\n\n",
            "<script>blocked</script>\n\n",
            "<table><tr><td onclick=\"blocked\">Allowed</td></tr></table>\n",
        ),
        None,
    );
    Format::Html.write(&document, &output)?;
    let html = fs::read_to_string(output)?;
    assert!(html.contains("<a href=\"#sample\">Jump</a>"), "{html}");
    assert!(html.contains("<a id=\"sample\"></a>"), "{html}");
    assert!(
        html.contains("H<sub>2</sub>O<br>x<sup>2</sup> and <ins>added</ins>"),
        "{html}"
    );
    assert!(html.contains("<source media=\"(prefers-color-scheme: dark)\" srcset=\"https://example.com/dark.png\">"), "{html}");
    assert!(html.contains("href=\"ftp://files.example.org\""));
    assert!(html.contains("href=\"mailto:user@example.com\""));
    assert!(html.contains("&lt;script&gt;blocked&lt;/script&gt;"));
    assert!(html.contains("<td>Allowed</td>"));
    assert!(!html.contains("onclick="));
    Ok(())
}

#[test]
fn refuses_to_overwrite_the_source() -> io::Result<()> {
    let (temp, document) = fixture()?;
    let output = temp.path().join(".").join("source.md");
    assert_eq!(
        Format::Html
            .write(&document, &output)
            .err()
            .map(|error| error.kind()),
        Some(io::ErrorKind::InvalidInput),
    );
    assert_eq!(fs::read_to_string(output)?, MARKDOWN);
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn typst_compiles_markdown_with_a_hard_page_break() -> io::Result<()> {
    let (temp, document) = fixture()?;
    let output = temp.path().join("export.pdf");
    Format::Pdf.write(&document, &output)?;
    let pdf = fs::read(output)?;
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(
        pdf.windows(b"/Count 2".len())
            .any(|bytes| bytes == b"/Count 2")
    );
    Ok(())
}

const THREE_PAGES: &str = r"<!-- pagebreak -->

# Première

Une introduction.

<!-- pagebreak -->

\newpage

# Deuxième

```text
<!-- pagebreak -->
\newpage
```

\newpage

# Troisième

Conclusion.

<!-- pagebreak -->
";

#[test]
fn html_prints_only_two_breaks_between_three_pages() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pages.html");
    Format::Html.write(&Document::new(THREE_PAGES, None), &path)?;
    let html = fs::read_to_string(path)?;
    assert_eq!(html.matches("<div class=\"page-break\"").count(), 2);
    assert!(html.contains("&lt;!-- pagebreak --&gt;"));
    assert!(html.contains("orphans: 2; widows: 2"));
    assert!(html.contains("break-after: avoid"));
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_preview_and_file_have_three_nonempty_pages() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("pages.pdf");
    let pdf = mden_export::Pdf::compile(&Document::new(THREE_PAGES, None))?;
    assert_eq!(pdf.page_count(), 3);
    for index in 0..3 {
        let image = pdf
            .page(index)
            .ok_or_else(|| io::Error::other("missing page"))?;
        assert!(image.pixels().any(|pixel| pixel[0] < 128));
    }
    assert!(pdf.page(3).is_none());
    pdf.write(&path)?;
    assert!(fs::read(path)?.windows(8).any(|bytes| bytes == b"/Count 3"));
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_flows_oversized_code_across_pages() -> io::Result<()> {
    let source = format!("# Code\n\n```\n{}```\n", "line\n".repeat(150));
    let pdf = mden_export::Pdf::compile(&Document::new(&source, None))?;
    assert!(pdf.page_count() >= 3);
    for page in 1..pdf.page_count() {
        assert!(pdf.break_positions(page).is_empty());
        assert_eq!(pdf.manual_break_before(page), None);
    }
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_typography_embeds_fonts_and_reflows_the_same_document() -> io::Result<()> {
    use mden_export::{PdfSource, PdfStyle};

    let source = format!(
        "# Titre\n\n**Gras** *italique* ***les deux***\n\n`inline` et <kbd>Ctrl</kbd>\n\n```\ncode\n```\n\n{}",
        "Quelques lignes de texte à composer. ".repeat(250)
    );
    let snapshot = PdfSource::new(&Document::new(&source, None));
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("style.pdf");
    let default = snapshot.compile(PdfStyle::default())?;
    default.write(&path)?;
    let bytes = fs::read(&path)?;
    let fonts = String::from_utf8_lossy(&bytes);
    assert!(fonts.contains("Inter-Regular") && fonts.contains("JetBrainsMono-Regular"));
    assert!(!fonts.contains("DejaVuSansMono"));
    let large = snapshot.compile(PdfStyle {
        size: 18,
        ..PdfStyle::default()
    })?;
    assert!(large.page_count() > default.page_count());
    let fallback = snapshot.compile(PdfStyle {
        text: "missing family".into(),
        code: "Inter".into(),
        size: 11,
    })?;
    fallback.write(&path)?;
    let bytes = fs::read(&path)?;
    let fonts = String::from_utf8_lossy(&bytes);
    assert!(fonts.contains("Inter-Regular") && fonts.contains("JetBrainsMono-Regular"));
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
#[ignore = "requires system Liberation Sans and Liberation Mono fonts"]
fn pdf_embeds_system_fonts() -> io::Result<()> {
    use mden_export::{PdfSource, PdfStyle};

    let snapshot = PdfSource::new(&Document::new("Du texte **gras** et du `code`.", None));
    let style = PdfStyle {
        text: "Liberation Sans".into(),
        code: "Liberation Mono".into(),
        size: 11,
    };
    assert!(snapshot.text_fonts().contains(&style.text));
    assert!(snapshot.code_fonts().contains(&style.code));
    assert!(!snapshot.code_fonts().contains(&style.text));
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("system.pdf");
    snapshot.compile(style)?.write(&path)?;
    let bytes = fs::read(path)?;
    let fonts = String::from_utf8_lossy(&bytes);
    for face in ["LiberationSans", "LiberationSans-Bold", "LiberationMono"] {
        assert!(fonts.contains(face), "missing embedded font {face}");
    }
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_repeats_colored_table_headers_and_frames_split_code() -> io::Result<()> {
    let source = format!(
        "| Site | Count |\n| :--- | ---: |\n{}\n<!-- pagebreak -->\n\n```\n{}```\n",
        "| North | 42 |\n".repeat(80),
        "sample\n".repeat(100),
    );
    let pdf = mden_export::Pdf::compile(&Document::new(&source, None))?;
    assert_eq!(pdf.page_count(), 4);
    for index in 0..pdf.page_count() {
        let page = pdf
            .page(index)
            .ok_or_else(|| io::Error::other("missing page"))?;
        let has_color = |rgb: [u8; 3]| page.pixels().any(|pixel| pixel.0[..3] == rgb);
        if index < 2 {
            assert!(
                has_color([0xdc, 0xe9, 0xf8]),
                "missing header on page {index}"
            );
            assert!(
                has_color([0x19, 0x3d, 0x66]),
                "missing header text on page {index}"
            );
        } else {
            assert!(
                has_color([0xf5, 0xf7, 0xfa]),
                "missing code background on page {index}"
            );
            assert!(
                has_color([0xb6, 0xc4, 0xd5]),
                "missing border on page {index}"
            );
        }
    }
    Ok(())
}

#[test]
fn html_pairs_image_introductions_without_crossing_page_breaks() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("groups.html");
    let document = Document::new(
        "# Heading\n\nIntroduction\n\n![Logo](https://example.org/logo.png)\n\n<!-- pagebreak -->\n\nRight\n\n<p align=\"right\"><img src=\"https://example.org/logo.png\" width=\"12%\"></p>",
        None,
    );
    Format::Html.write(&document, &path)?;
    let html = fs::read_to_string(path)?;
    assert_eq!(html.matches("<div class=\"print-group\">").count(), 2);
    assert!(html.contains("</p>\n</div>\n<div class=\"page-break\""));
    assert!(html.contains("<div class=\"image-right\">"));
    assert!(html.contains("style=\"width:12%\""));
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_respects_intrinsic_and_html_image_widths_and_alignment() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    image::RgbImage::from_pixel(48, 16, image::Rgb([255, 0, 0]))
        .save(dir.path().join("logo.png"))
        .map_err(io::Error::other)?;
    let document = Document::new(
        concat!(
            "![Logo][logo]\n\n",
            "<p align=\"center\"><img src=\"logo.png\" width=\"96\"></p>\n\n",
            "<p align=\"right\"><img src=\"logo.png\" width=\"12%\"></p>\n\n",
            "<picture>\n<source media=\"(prefers-color-scheme: light)\" srcset=\"logo.png\">\n",
            "<img src=\"missing.png\" width=\"72\">\n</picture>\n\n[logo]: logo.png\n",
        ),
        Some(dir.path().join("images.md")),
    );
    let pdf = mden_export::Pdf::compile(&document)?;
    assert_eq!(pdf.page_count(), 1);
    let page = pdf
        .page(0)
        .ok_or_else(|| io::Error::other("missing page"))?;
    // The preview uses two pixels per point. Compare the red runs in each image.
    let mut runs = Vec::new();
    for row in page.rows() {
        let mut red = row.enumerate().filter(|(_, p)| p[0] == 255 && p[1] < 128);
        if let Some((start, _)) = red.next() {
            runs.push((start as i32, 1 + red.count() as i32));
        }
    }
    // Antialiasing can shift an edge by a pixel between adjacent rows.
    runs.dedup_by(|a, b| a.0.abs_diff(b.0) <= 2 && a.1.abs_diff(b.1) <= 2);
    assert_eq!(runs.len(), 4, "{runs:?}");
    let margin = 20. * 144. / 25.4;
    let column = page.width() as f32 - 2. * margin;
    for ((start, width), (expected_start, expected_width)) in runs.into_iter().zip([
        (margin, 72.),
        (margin + (column - 144.) / 2., 144.),
        (margin + column * 0.88, column * 0.12),
        (margin, 108.),
    ]) {
        assert!((start as f32 - expected_start).abs() <= 2.);
        assert!((width as f32 - expected_width).abs() <= 2.);
    }
    Ok(())
}

const ALERT_MARKDOWN: &str = "> [!NOTE]\n> A\n\n> [!TIP]\n> B\n\n> [!IMPORTANT]\n> C\n\n> [!WARNING]\n> D\n\n> [!CAUTION]\n> E";

#[test]
fn html_alerts_have_distinct_colors_and_embedded_icons() -> io::Result<()> {
    use mden_export::presentation::ALERTS;
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("demo.html");
    let document = Document::new(ALERT_MARKDOWN, None);
    Format::Html.write(&document, &output)?;
    let html = fs::read_to_string(output)?;
    assert_eq!(
        html.matches("--icon: url(data:image/svg+xml;base64,")
            .count(),
        5
    );
    for (index, style) in ALERTS.iter().enumerate() {
        let class = format!("markdown-alert-{}", style.label.to_ascii_lowercase());
        assert!(html.contains(&format!("<blockquote class=\"{class}\">")));
        assert!(html.contains(&format!(
            ".{class} {{ --accent: #{:06x}; background: #{:06x};",
            style.accent, style.tint
        )));
        for other in &ALERTS[..index] {
            assert_ne!(style.accent, other.accent);
            assert_ne!(style.dark_accent, other.dark_accent);
            assert_ne!(style.svg, other.svg);
        }
    }
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_alerts_use_the_shared_palette() -> io::Result<()> {
    let pdf = mden_export::Pdf::compile(&Document::new(ALERT_MARKDOWN, None))?;
    let page = pdf.page(0).unwrap();
    for style in mden_export::presentation::ALERTS {
        for color in [style.accent, style.tint] {
            assert!(
                page.pixels()
                    .any(|pixel| pixel.0[..3] == color.to_be_bytes()[1..]),
                "missing {color:06x}"
            );
        }
    }
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_break_positions_follow_visible_blocks() -> io::Result<()> {
    let source = "# École\r\n\r\nPremier **texte**.\r\n\r\n  - un\r\n  - deux\r\n\r\n<!-- pagebreak -->\r\n\r\nSuite\r\n\r\n| A | B |\r\n|---|---|\r\n| 1 | 2 |";
    let pdf = mden_export::Pdf::compile(&Document::new(source, None))?;
    assert_eq!(pdf.manual_break_before(0), None);
    assert_eq!(pdf.manual_break_before(1), Some(3));
    assert!(pdf.thumbnail(1).unwrap().width() < pdf.page(1).unwrap().width());
    let first = pdf.break_positions(0);
    assert_eq!(first.len(), 2, "{first:?}");
    assert!(source[first[0].byte..].starts_with("Premier"));
    assert!(source[first[1].byte..].starts_with("  - un"));
    assert!(0. < first[0].top && first[0].top < first[1].top && first[1].top < 1.);
    let second = pdf.break_positions(1);
    assert_eq!(second.len(), 1, "{second:?}");
    assert!(source[second[0].byte..].starts_with("| A"));
    Ok(())
}

const MATH: &str = "# Formules\n\nInline $a^2 + b^2 = c^2$ for 5 $ only, and $\\frac{1}$.\n\n$$\\sum_{i=1}^{n} i = \\frac{n(n+1)}{2}$$\n";

#[cfg(feature = "math")]
#[test]
fn html_draws_formulas_as_images_and_shows_invalid_ones_as_source() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("math.html");
    Format::Html.write(&Document::new(MATH, None), &output)?;
    let html = fs::read_to_string(output)?;
    assert_eq!(
        html.matches("<img src=\"data:image/svg+xml;base64,")
            .count(),
        2
    );
    assert!(html.contains("alt=\"a^2 + b^2 = c^2\""));
    assert!(html.contains("<span class=\"math-display\"><img"));
    assert!(html.contains("vertical-align: -"));
    assert!(html.contains("<code class=\"math-inline math-error\">$\\frac{1}$</code>"));
    assert!(html.contains("for 5 $ only"));
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_typesets_formulas_with_the_math_font() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("math.pdf");
    Format::Pdf.write(&Document::new(MATH, None), &output)?;
    let bytes = fs::read(output)?;
    let pdf = String::from_utf8_lossy(&bytes);
    assert!(pdf.contains("NewCMMath-Regular"));
    assert!(pdf.contains("JetBrainsMono-Regular"));
    Ok(())
}

fn html(document: &Document) -> io::Result<String> {
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("export.html");
    Format::Html.write(document, &output)?;
    fs::read_to_string(output)
}

#[test]
fn html_embeds_the_local_images_of_raw_html_and_keeps_alignment() -> io::Result<()> {
    let (_temp, document) = fixture()?;
    let source = concat!(
        "<p align=\"center\">\n<a href=\"https://e.com\"><img src=\"diagram%201.svg\"></a>\n",
        "<img src=\"missing.png\" alt=\"Missing\" srcset=\"diagram%201.svg 2x\">\n</p>\n\n",
        "Text <img src=\"diagram%201.svg\"> text.\n",
    );
    let html = html(&Document::new(
        source,
        document.path().map(ToOwned::to_owned),
    ))?;
    assert_eq!(
        html.matches("<img src=\"data:image/svg+xml;base64,")
            .count(),
        2,
        "{html}"
    );
    assert!(html.contains("<p align=\"center\">"));
    assert!(html.contains("<img alt=\"Missing\">"));
    Ok(())
}

#[test]
fn html_distinguishes_a_footnote_from_a_heading_of_the_same_name() -> io::Result<()> {
    let html = html(&Document::new(
        "# Note\n\nText[^note]\n\n[^note]: Definition",
        None,
    ))?;
    assert_eq!(html.matches("id=\"note\"").count(), 1);
    assert!(html.contains("<a href=\"#fn:note\">"));
    assert!(html.contains("id=\"fn:note\""));
    Ok(())
}

#[test]
fn image_paths_stay_on_this_computer() {
    let document = std::env::temp_dir().join("note.md");
    let resolve = |destination| mden_export::image_path(Some(&document), destination);
    for network in [
        "//host/share/x.png",
        r"\\host\share\x.png",
        r"/\host/share/x.png",
        "%5C%5Chost%5Cshare%5Cx.png",
        "/%2Fhost/share/x.png",
        "file://host/share/x.png",
        "data:image/png;base64,AAAA",
    ] {
        assert_eq!(resolve(network), None, "{network}");
    }
    for (local, name) in [
        ("a%20b.png", "a b.png"),
        ("img/10:30.png", "img/10:30.png"),
        ("At 10:30.png", "At 10:30.png"),
    ] {
        assert_eq!(resolve(local), Some(std::env::temp_dir().join(name)));
    }
    assert_eq!(mden_export::image_path(None, "a.png"), None);
    let absolute = std::env::temp_dir().join("x.png");
    assert_eq!(resolve(&absolute.to_string_lossy()), Some(absolute));
}

/// The number of pages, or an error, on a stack as small as those of the background threads.
#[cfg(feature = "pdf-export")]
fn pages(source: &str) -> io::Result<usize> {
    let document = Document::new(source, None);
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || mden_export::Pdf::compile(&document).map(|pdf| pdf.page_count()))?
        .join()
        .map_err(|_| io::Error::other("the export panicked"))?
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_survives_ambiguous_and_missing_link_targets() -> io::Result<()> {
    let rows = "| 1 | 2 |\n".repeat(120);
    for source in [
        "[x](#a)\n\n<a name=\"a\"></a> One\n\n<a name=\"a\"></a> Two",
        "[x](#a)\n\n[^n]: <a name=\"a\"></a> Unused note",
        "[x](#a)\n\n![<a name=\"a\"></a>alt](missing.png)",
        &format!("[x](#a)\n\n| <a name=\"a\"></a>H | B |\n|--|--|\n{rows}"),
        &format!("| H | B[^m] |\n|--|--|\n{rows}\nText[^m]\n\n[^m]: Note"),
        &format!("[x](https://example.com/{})", "a".repeat(8000)),
    ] {
        let shown = &source[..60.min(source.len())];
        assert!(
            pages(source).is_ok(),
            "{shown}: {:?}",
            pages(source).unwrap_err()
        );
    }
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_flattens_deep_nesting() -> io::Result<()> {
    let list: String = (0..60)
        .map(|level| format!("{}- item\n", "  ".repeat(level)))
        .collect();
    let alerts: String = (1..20)
        .map(|level| format!("{0}[!NOTE]\n{0}text\n{0}\n", "> ".repeat(level)))
        .collect();
    for source in [
        format!("{}x", "> ".repeat(2000)),
        list,
        alerts,
        format!("{}x{}", "<b><i>".repeat(100), "</i></b>".repeat(100)),
    ] {
        assert!(pages(&source)? >= 1);
    }
    Ok(())
}

/// The bounds of the pixels that match, as (left, top, right, bottom).
#[cfg(feature = "pdf-export")]
fn bounds(
    page: &image::RgbaImage,
    matches: impl Fn(&image::Rgba<u8>) -> bool,
) -> Option<(u32, u32, u32, u32)> {
    page.enumerate_pixels()
        .filter(|(_, _, pixel)| matches(pixel))
        .map(|(x, y, _)| (x, y, x, y))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
}

#[cfg(feature = "pdf-export")]
fn first_page(document: &Document) -> io::Result<image::RgbaImage> {
    mden_export::Pdf::compile(document)?
        .page(0)
        .ok_or_else(|| io::Error::other("missing page"))
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_breaks_long_runs_within_the_margins() -> io::Result<()> {
    let run = "0123456789abcdef".repeat(20);
    for source in [
        run.clone(),
        format!("`{run}`"),
        format!("```\n{run}\n```"),
        format!("| A | B |\n|---|---|\n| {run} | {run} |"),
    ] {
        let page = first_page(&Document::new(&source, None))?;
        let (left, _, right, _) =
            bounds(&page, |pixel| pixel[0] < 200).ok_or_else(|| io::Error::other("empty"))?;
        let margin = (20. * 144. / 25.4) as u32;
        assert!(left + 3 >= margin, "{left} {source:.10}");
        assert!(
            right <= page.width() - margin + 3,
            "{right} of {} {source:.10}",
            page.width()
        );
    }
    Ok(())
}

/// Compares the ink at the foot of the page, where notes are.
#[cfg(feature = "pdf-export")]
#[test]
fn pdf_prints_nested_notes_and_only_the_definition() -> io::Result<()> {
    let page = |source: &str| first_page(&Document::new(source, None));
    let foot = |page: &image::RgbaImage| {
        let (_, top, _, bottom) = bounds(
            &image::imageops::crop_imm(page, 0, 800, page.width(), page.height() - 800).to_image(),
            |pixel| pixel[0] < 128,
        )
        .unwrap_or_default();
        bottom - top
    };
    let single = foot(&page("Text[^a]\n\n[^a]: First")?);
    assert!(single > 0);
    let nested = page("Text[^a]\n\n[^a]: First[^b] and itself[^a]\n\n[^b]: Second")?;
    assert!(foot(&nested) > single + 10, "the second note is missing");
    // A definition in a quotation or a list takes nothing else along.
    for source in [
        "Text[^a]\n\n> Before\n>\n> [^a]: First\n>\n> After",
        "Text[^a]\n\n- Before\n\n  [^a]: First\n\n  After",
    ] {
        assert_eq!(foot(&page(source)?), single, "{source}");
    }
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_converts_images_skips_broken_ones_and_keeps_small_ones_inline() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let red = image::RgbaImage::from_pixel(48, 16, image::Rgba([255, 0, 0, 255]));
    for name in ["a.webp", "b.bmp", "c.ico", "d.png"] {
        red.save(temp.path().join(name)).map_err(io::Error::other)?;
    }
    let png = fs::read(temp.path().join("d.png"))?;
    fs::write(temp.path().join("broken.png"), &png[..45])?;
    fs::write(temp.path().join("broken.svg"), "<svg><rect></svg>")?;
    let path = temp.path().join("images.md");
    let red_bounds = |source: &str| {
        let page = first_page(&Document::new(source, Some(path.clone())))?;
        Ok::<_, io::Error>(bounds(&page, |pixel| pixel[0] == 255 && pixel[1] < 40))
    };
    for name in ["a.webp", "b.bmp", "c.ico", "d.png"] {
        assert!(red_bounds(&format!("![x]({name})"))?.is_some(), "{name}");
    }
    assert_eq!(red_bounds("![x](broken.png) ![x](broken.svg)")?, None);
    let (_, top, _, bottom) = red_bounds("One ![x](d.png) two ![x](d.png) three")?
        .ok_or_else(|| io::Error::other("no image"))?;
    assert!(bottom - top < 30, "the images are not on the same line");
    Ok(())
}

#[cfg(feature = "pdf-export")]
#[test]
fn pdf_links_email_addresses() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let output = temp.path().join("mail.pdf");
    Format::Pdf.write(&Document::new("<user@example.com>", None), &output)?;
    assert!(String::from_utf8_lossy(&fs::read(output)?).contains("(mailto:user@example.com)"));
    Ok(())
}
