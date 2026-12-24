use std::{
    env,
    error::Error,
    fs,
    io::{self, BufRead, Cursor, Seek, Write},
    path::{Component, Path, PathBuf},
};

use gpui::{Image, ImageFormat};
use image::{DynamicImage, ImageDecoder, ImageReader, ImageResult};

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Config {
    editor: EditorConfig,
}

#[derive(serde::Deserialize)]
#[serde(default)]
struct EditorConfig {
    assets_dir: PathBuf,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            assets_dir: "assets".into(),
        }
    }
}

pub fn default_directory() -> PathBuf {
    EditorConfig::default().assets_dir
}

pub(crate) fn config_directory() -> Option<PathBuf> {
    let config_home = if cfg!(target_os = "windows") {
        env::var_os("APPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    };
    config_home.map(|home| home.join("mden"))
}

pub fn directory() -> Result<PathBuf, Box<dyn Error>> {
    let Some(path) = config_directory().map(|directory| directory.join("config.toml")) else {
        return Ok(default_directory());
    };
    let config: Config = match fs::read_to_string(path) {
        // Editors may save a byte order mark, which TOML does not allow.
        Ok(text) => toml::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Config::default(),
        Err(error) => return Err(error.into()),
    };
    let directory = config.editor.assets_dir;
    if directory.as_os_str().is_empty()
        || directory
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(
            "editor.assets_dir must be a relative directory inside the document folder".into(),
        );
    }
    Ok(directory)
}

pub fn clipboard(image: &Image) -> Result<Vec<u8>, Box<dyn Error>> {
    if image.format == ImageFormat::Png {
        return Ok(image.bytes.clone());
    }
    encode(decode(
        ImageReader::new(Cursor::new(&image.bytes)).with_guessed_format()?,
    )?)
}

pub fn dropped(path: &Path) -> Result<Vec<u8>, Box<dyn Error>> {
    encode(decode(ImageReader::open(path)?.with_guessed_format()?)?)
}

/// Decodes an image upright, as its metadata asks.
pub(crate) fn decode(reader: ImageReader<impl BufRead + Seek>) -> ImageResult<DynamicImage> {
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn encode(image: DynamicImage) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, image::ImageFormat::Png)?;
    Ok(output.into_inner())
}

pub fn store(document: &Path, directory: &Path, png: &[u8]) -> io::Result<(PathBuf, String)> {
    let parent = document.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "The document has no parent directory",
        )
    })?;
    let folder = parent.join(directory);
    fs::create_dir_all(&folder)?;
    let mut file = crate::write::create_in(&folder)?;
    file.write_all(png)?;
    let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut suffix = 0u64;
    loop {
        let name = if suffix == 0 {
            format!("img-{timestamp}.png")
        } else {
            format!("img-{timestamp}-{suffix}.png")
        };
        let path = folder.join(&name);
        match file.persist_noclobber(&path) {
            Ok(_) => return Ok((path, markdown_path(directory, &name))),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                file = error.file;
                suffix = suffix.checked_add(1).ok_or(error.error)?;
            }
            Err(error) => return Err(error.error),
        }
    }
}

fn markdown_path(directory: &Path, name: &str) -> String {
    let path = directory.join(name);
    let path = path
        .components()
        .filter_map(|part| match part {
            Component::Normal(part) => Some(part.to_string_lossy()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/");
    let escaped = path
        .replace('&', "&amp;")
        .replace('\\', "&#92;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    if escaped.contains(|c: char| c.is_whitespace() || c == '(' || c == ')') {
        format!("![](<{escaped}>)")
    } else {
        format!("![]({escaped})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_pngs_without_overwriting_and_generates_relative_links() -> Result<(), Box<dyn Error>>
    {
        let files = tempfile::tempdir()?;
        let document = files.path().join("notes.md");
        let directory = Path::new("my images/nested");
        let png = encode(DynamicImage::new_rgba8(2, 2))?;
        let png = clipboard(&Image {
            format: ImageFormat::Png,
            bytes: png,
            id: 0,
        })?;
        let (first, link) = store(&document, directory, &png)?;
        let (second, _) = store(&document, directory, &png)?;
        assert_ne!(first, second);
        assert_eq!(fs::read(&first)?, png);
        let name = first.file_name().ok_or("missing image filename")?;
        assert_eq!(link, format!("![](<my images/nested/{}>)", name.display()));
        assert_eq!(image::open(second)?.width(), 2);
        Ok(())
    }

    /// A photograph keeps the pixels of the sensor and records how the camera was held.
    #[test]
    fn dropped_photographs_are_stored_upright() -> Result<(), Box<dyn Error>> {
        let mut jpeg = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(16, 8).write_to(&mut jpeg, image::ImageFormat::Jpeg)?;
        let mut jpeg = jpeg.into_inner();
        // An Exif segment, after the start marker, asking to turn the image by a quarter.
        let exif = b"\xff\xe1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        jpeg.splice(2..2, exif.iter().copied());
        let files = tempfile::tempdir()?;
        let path = files.path().join("photo.jpg");
        fs::write(&path, jpeg)?;
        let stored = image::load_from_memory(&dropped(&path)?)?;
        assert_eq!((stored.width(), stored.height()), (8, 16));
        Ok(())
    }
}
