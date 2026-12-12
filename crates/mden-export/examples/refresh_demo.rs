fn main() -> std::io::Result<()> {
    let path = std::env::current_dir()?.join("DEMO_MARKDOWN.md");
    let document = mden_core::Document::new(&std::fs::read_to_string(&path)?, Some(path.clone()));
    for format in [mden_export::Format::Html, mden_export::Format::Pdf] {
        format.write(&document, &path.with_extension(format.extension()))?;
    }
    Ok(())
}
