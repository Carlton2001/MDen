//! Document exporters for MDen.

use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

use mden_core::Document;

mod html;
#[cfg(feature = "pdf-export")]
mod pdf;
pub mod presentation;
#[cfg(feature = "pdf-export")]
pub use pdf::{Pdf, PdfBreak, PdfSource, PdfStyle, release_memory};

#[derive(Clone, Copy)]
pub enum Format {
    Html,
    #[cfg(feature = "pdf-export")]
    Pdf,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            #[cfg(feature = "pdf-export")]
            Self::Pdf => "pdf",
        }
    }

    pub fn write(self, document: &Document, destination: &Path) -> io::Result<()> {
        match self {
            Self::Html => write_output(document.path(), destination, || {
                Ok(html::render(document).into_bytes())
            }),
            #[cfg(feature = "pdf-export")]
            Self::Pdf => Pdf::compile(document)?.write(destination),
        }
    }
}

fn write_output(
    source: Option<&Path>,
    destination: &Path,
    render: impl FnOnce() -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    if let Some(source) = source
        && (source == destination
            || fs::canonicalize(source).ok().is_some_and(|source| {
                fs::canonicalize(destination).is_ok_and(|path| path == source)
            }))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The export would replace the Markdown source",
        ));
    }
    let contents = render()?;
    let directory = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // `NamedTempFile::new_in` would leave the export private on Linux.
    let mut file =
        tempfile::Builder::new().make_in(directory, |path| fs::File::create_new(path))?;
    #[cfg(unix)]
    if let Ok(metadata) = fs::metadata(destination) {
        file.as_file().set_permissions(metadata.permissions())?;
    }
    file.write_all(&contents)?;
    file.persist(destination).map_err(|error| error.error)?;
    Ok(())
}

fn title(document: &Document) -> &str {
    document
        .ast()
        .outline
        .first()
        .map(|heading| heading.title.as_str())
        .or_else(|| document.path()?.file_stem()?.to_str())
        .filter(|title| !title.is_empty())
        .unwrap_or("Untitled")
}

fn safe_link(destination: &str) -> Option<&str> {
    if destination.chars().any(char::is_control)
        || destination.contains('\\')
        || destination.starts_with("//")
    {
        return None;
    }
    match destination.split(['/', '?', '#']).next()?.split_once(':') {
        Some((scheme, _))
            if ["http", "https", "ftp", "mailto", "xmpp"]
                .iter()
                .any(|allowed| scheme.eq_ignore_ascii_case(allowed)) =>
        {
            Some(destination)
        }
        None => Some(destination),
        _ => None,
    }
}

struct Image {
    contents: Vec<u8>,
    mime: &'static str,
}

/// The local file that an image destination names in the document at `document`.
///
/// Refuses network paths: reading one sends the credentials of the user to its server on Windows.
pub fn image_path(document: Option<&Path>, destination: &str) -> Option<PathBuf> {
    let decoded = percent_encoding::percent_decode_str(destination)
        .decode_utf8()
        .ok()?;
    let is_separator = |character| matches!(character, '/' | '\\');
    let mut characters = decoded.chars();
    if characters.next().is_some_and(is_separator) && characters.next().is_some_and(is_separator) {
        return None;
    }
    let path = Path::new(decoded.as_ref());
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    let scheme = destination.split(is_separator).next()?.split_once(':');
    if scheme.is_some_and(|(scheme, _)| {
        scheme.starts_with(|character: char| character.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character))
    }) {
        return None;
    }
    Some(document?.parent()?.join(path))
}

fn image(document: Option<&Path>, destination: &str) -> Option<Image> {
    let path = image_path(document, destination)?;
    // Reading a device or a pipe may never end.
    if !fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let contents = fs::read(path).ok()?;
    let mime = match image::guess_format(&contents) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::Gif) => "image/gif",
        Ok(image::ImageFormat::WebP) => "image/webp",
        Ok(image::ImageFormat::Bmp) => "image/bmp",
        Ok(image::ImageFormat::Ico) => "image/x-icon",
        _ if std::str::from_utf8(&contents).is_ok_and(|text| {
            let text = text.trim_start_matches('\u{feff}').trim_start();
            text.starts_with("<svg") || (text.starts_with("<?xml") && text.contains("<svg"))
        }) =>
        {
            "image/svg+xml"
        }
        _ => return None,
    };
    Some(Image { contents, mime })
}
