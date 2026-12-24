//! The images of a document, loaded in the background and released with its tab.

use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read},
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use futures_lite::AsyncReadExt;
use gpui::{
    App, AppContext, Context, Entity, Image, ImageFormat, Pixels, RenderImage, Resource,
    SMOOTH_SVG_SCALE_FACTOR, Size, SvgRenderer, http_client::HttpClient, px,
};
use image::{Frame, ImageReader, RgbaImage, imageops};

use crate::assets;

/// The largest image file or response read.
const MAX_BYTES: u64 = 64 << 20;
/// The longest edge drawn: GPUI allocates a texture on each frame for an image larger than those
/// of the GPU, and never frees it. Direct3D 11 always allows 16,384 pixels.
const MAX_EDGE: u32 = if cfg!(windows) { 16_384 } else { 8_192 };
/// How long a local image is drawn before its file is checked again.
const CHECK_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub(super) struct Picture {
    pub image: Arc<RenderImage>,
    /// The natural size, which the pixels of the image may differ from.
    pub size: Size<Pixels>,
}

#[derive(Clone)]
pub(super) enum State {
    Loading,
    Ready(Picture),
    Failed,
}

/// The modification time and size of a file, which change with its contents.
type Stamp = (SystemTime, u64);

struct Entry {
    state: State,
    /// The file as it was loaded, or none when it could not be read.
    stamp: Option<Stamp>,
    checked: Instant,
    pending: bool,
}

/// What a check of an image found: its file and its picture, if they could be read.
type Loaded = (Option<Stamp>, Option<Picture>);

#[derive(Default)]
pub(crate) struct Images(HashMap<Resource, Entry>);

impl Images {
    pub fn new(cx: &mut App) -> Entity<Self> {
        let images = cx.new(|_| Self::default());
        cx.observe_release(&images, |images, cx| {
            for (_, entry) in images.0.drain() {
                if let State::Ready(picture) = entry.state {
                    cx.drop_image(picture.image, None);
                }
            }
        })
        .detach();
        images
    }

    /// The image as last loaded. Loads it first, or again once its file has changed.
    pub(super) fn load(&mut self, resource: &Resource, cx: &mut Context<Self>) -> State {
        let entry = self.0.entry(resource.clone()).or_insert_with(|| Entry {
            state: State::Loading,
            stamp: None,
            checked: Instant::now(),
            pending: false,
        });
        let loading = matches!(entry.state, State::Loading);
        let stale =
            matches!(resource, Resource::Path(_)) && entry.checked.elapsed() > CHECK_INTERVAL;
        if !entry.pending && (loading || stale) {
            entry.pending = true;
            let known = (!loading).then_some(entry.stamp);
            let (client, renderer) = (cx.http_client(), cx.svg_renderer());
            let resource = resource.clone();
            cx.spawn(async move |images, cx| {
                let source = resource.clone();
                let loaded = cx
                    .background_spawn(async move { load(source, known, client, renderer).await })
                    .await;
                let _ = images.update(cx, |images, cx| images.finish(&resource, loaded, cx));
            })
            .detach();
        }
        entry.state.clone()
    }

    fn finish(&mut self, resource: &Resource, loaded: Option<Loaded>, cx: &mut Context<Self>) {
        let Some(entry) = self.0.get_mut(resource) else {
            return;
        };
        entry.pending = false;
        entry.checked = Instant::now();
        let Some((stamp, picture)) = loaded else {
            return;
        };
        entry.stamp = stamp;
        let state = picture.map_or(State::Failed, State::Ready);
        if let State::Ready(previous) = std::mem::replace(&mut entry.state, state) {
            cx.drop_image(previous.image, None);
        }
        cx.notify();
    }
}

/// Loads an image, or returns none when its file is still as `known`.
async fn load(
    resource: Resource,
    known: Option<Option<Stamp>>,
    client: Arc<dyn HttpClient>,
    renderer: SvgRenderer,
) -> Option<Loaded> {
    let (stamp, bytes) = match &resource {
        Resource::Path(path) => {
            let stamp = stamp(path);
            if known == Some(stamp) {
                return None;
            }
            (stamp, stamp.and_then(|_| read(path)))
        }
        Resource::Uri(uri) => (None, download(uri.as_ref(), client).await),
        Resource::Embedded(_) => (None, None),
    };
    Some((stamp, bytes.and_then(|bytes| decode(bytes, renderer))))
}

/// Only regular files have one: reading a device or a pipe may never end.
fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = fs::metadata(path).ok()?;
    metadata
        .is_file()
        .then(|| Some((metadata.modified().ok()?, metadata.len())))?
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let file = fs::File::open(path).ok()?;
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_BYTES).then_some(bytes)
}

async fn download(uri: &str, client: Arc<dyn HttpClient>) -> Option<Vec<u8>> {
    let response = client.get(uri, ().into(), true).await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut bytes = Vec::new();
    let body = response.into_body();
    body.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .ok()?;
    (bytes.len() as u64 <= MAX_BYTES).then_some(bytes)
}

fn decode(bytes: Vec<u8>, renderer: SvgRenderer) -> Option<Picture> {
    let animated = |format, bytes| Image::from_bytes(format, bytes).to_image_data(renderer.clone());
    let (image, scale) = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Gif) => (animated(ImageFormat::Gif, bytes).ok()?, 1.),
        Ok(image::ImageFormat::WebP) => (animated(ImageFormat::Webp, bytes).ok()?, 1.),
        Ok(format) => {
            let reader = ImageReader::with_format(Cursor::new(bytes), format);
            let mut pixels = assets::decode(reader).ok()?.into_rgba8();
            // GPUI textures use BGRA.
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            (Arc::new(RenderImage::new(vec![Frame::new(pixels)])), 1.)
        }
        Err(_) => (
            renderer.render_single_frame(&bytes, 1.).ok()?,
            SMOOTH_SVG_SCALE_FACTOR,
        ),
    };
    let size = image.size(0).map(|edge| px(edge.0 as f32 / scale));
    (size.width > Pixels::ZERO && size.height > Pixels::ZERO).then_some(Picture {
        image: shrink(image)?,
        size,
    })
}

/// Reduces an image whose edges exceed `MAX_EDGE`.
fn shrink(image: Arc<RenderImage>) -> Option<Arc<RenderImage>> {
    let dimensions = |frame| {
        let size = image.size(frame);
        (size.width.0 as u32, size.height.0 as u32)
    };
    let frames = 0..image.frame_count();
    if frames.clone().all(|frame| {
        let (width, height) = dimensions(frame);
        width.max(height) <= MAX_EDGE
    }) {
        return Some(image);
    }
    let frames = frames.map(|frame| {
        let (width, height) = dimensions(frame);
        let ratio = (f64::from(MAX_EDGE) / f64::from(width.max(height))).min(1.);
        let edge = |edge: u32| ((f64::from(edge) * ratio).round() as u32).max(1);
        let pixels = RgbaImage::from_raw(width, height, image.as_bytes(frame)?.to_vec())?;
        let pixels = imageops::thumbnail(&pixels, edge(width), edge(height));
        Some(Frame::from_parts(pixels, 0, 0, image.delay(frame)))
    });
    Some(Arc::new(RenderImage::new(
        frames.collect::<Option<Vec<_>>>()?,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut bytes = Cursor::new(Vec::new());
        RgbaImage::new(width, height).write_to(&mut bytes, image::ImageFormat::Png)?;
        Ok(bytes.into_inner())
    }

    fn renderer() -> SvgRenderer {
        SvgRenderer::new(Arc::new(()))
    }

    #[test]
    fn images_larger_than_a_texture_are_reduced_but_keep_their_size()
    -> Result<(), Box<dyn std::error::Error>> {
        let picture = decode(png(4, MAX_EDGE * 2)?, renderer()).ok_or("not decoded")?;
        assert_eq!(picture.size.height, px((MAX_EDGE * 2) as f32));
        let pixels = picture.image.size(0);
        assert_eq!((pixels.width.0, pixels.height.0), (2, MAX_EDGE as i32));
        let picture = decode(png(4, 6)?, renderer()).ok_or("not decoded")?;
        assert_eq!(picture.image.size(0).height.0, 6);
        Ok(())
    }

    #[test]
    fn vector_images_have_the_size_they_declare() -> Result<(), Box<dyn std::error::Error>> {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"/>"#;
        let picture = decode(svg.to_vec(), renderer()).ok_or("not decoded")?;
        assert_eq!(picture.size, gpui::size(px(100.), px(50.)));
        Ok(())
    }

    #[test]
    fn only_regular_files_are_read() -> Result<(), Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        assert_eq!(stamp(folder.path()), None);
        #[cfg(unix)]
        assert_eq!(stamp(Path::new("/dev/zero")), None);
        let large = folder.path().join("large.png");
        fs::File::create(&large)?.set_len(MAX_BYTES + 1)?;
        assert!(stamp(&large).is_some() && read(&large).is_none());
        Ok(())
    }
}
