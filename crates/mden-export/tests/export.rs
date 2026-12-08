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
    assert!(html.contains("type=\"checkbox\""));
    assert!(html.contains("class=\"footnote-definition\""));
    assert!(html.contains("src=\"data:image/svg+xml;base64,"));
    assert!(html.contains("page-break-after: always"));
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
