//! Validated image inputs and references to files on the agent's machine.
//! CLI-owned conversation/session storage is outside the host’s persistence boundary.
use anyhow::{Result, anyhow, bail};
use base64::Engine as _;
use image::{ImageDecoder, ImageEncoder, ImageFormat, ImageReader};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

pub const MAX_IMAGE_ATTACHMENTS: usize = 4;
pub const MAX_IMAGE_SOURCE_BYTES: usize = 12 * 1024 * 1024;
pub const IMAGE_UPLOAD_LIMIT: usize = 1_000_000;
pub const MAX_TOTAL_IMAGE_BYTES: usize = 12 * 1024 * 1024;
pub const MAX_IMAGE_EDGE: u32 = 8192;
pub const MAX_IMAGE_PIXELS: u64 = 32_000_000;
const MAX_PREVIEW_PNG_BYTES: usize = 6 * 1024 * 1024;
const MAX_DECODE_BYTES: u64 = MAX_IMAGE_PIXELS * 8 + 32 * 1024 * 1024;
pub const MAX_ENCODED_IMAGE_BYTES: usize = MAX_IMAGE_SOURCE_BYTES.div_ceil(3) * 4;

const LOCAL_FILES_PREFIX: &str =
    "Naro local attachments (use these paths on the agent's machine): ";

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct LocalAttachment {
    pub path: String,
    pub directory: bool,
}

impl LocalAttachment {
    pub fn name(&self) -> &str {
        Path::new(&self.path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&self.path)
    }
}

pub(crate) fn serialize_local_file_labels<S: serde::Serializer>(
    files: &[LocalAttachment],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeSeq;

    #[derive(serde::Serialize)]
    struct FileLabel<'a> {
        name: &'a str,
        directory: bool,
    }

    let mut sequence = serializer.serialize_seq(Some(files.len()))?;
    for file in files {
        let name = file
            .path
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or("/");
        sequence.serialize_element(&FileLabel {
            name,
            directory: file.directory,
        })?;
    }
    sequence.end()
}

pub fn with_local_files<'a>(prompt: &'a str, files: &[LocalAttachment]) -> Cow<'a, str> {
    if files.is_empty() {
        return Cow::Borrowed(prompt);
    }
    let files = serde_json::to_string(files).expect("serializable attachment paths");
    Cow::Owned(format!("{LOCAL_FILES_PREFIX}{files}\n\n{prompt}"))
}

pub fn split_local_files(text: &str) -> Option<(&str, Vec<LocalAttachment>)> {
    let (files, prompt) = text.strip_prefix(LOCAL_FILES_PREFIX)?.split_once("\n\n")?;
    Some((prompt, serde_json::from_str(files).ok()?))
}

#[cfg(test)]
mod local_file_tests {
    use super::*;
    use crate::engine::{Message, Role};

    #[test]
    fn local_files_round_trip_through_cli_history_without_changing_user_text() {
        let files = vec![
            LocalAttachment {
                path: "/work/project/notes with spaces.md".into(),
                directory: false,
            },
            LocalAttachment {
                path: r"C:\private\资料\".into(),
                directory: true,
            },
        ];
        let prompt = "Compare the notes with the project.\n\nFocus on the examples.";
        let cli_prompt = with_local_files(prompt, &files).into_owned();
        assert!(cli_prompt.contains(&serde_json::to_string(&files).unwrap()));
        let message = Message::new(Role::User, cli_prompt);
        assert_eq!(message.text, prompt);
        assert_eq!(message.local_files, files);
        let public_message = serde_json::to_value(&message).unwrap();
        assert_eq!(
            public_message["local_files"],
            serde_json::json!([
                {"name": "notes with spaces.md", "directory": false},
                {"name": "资料", "directory": true},
            ])
        );
        assert_eq!(with_local_files(prompt, &[]), prompt);
    }
}

#[derive(Clone, Debug)]
pub struct UserAttachment {
    pub name: String,
    pub image: Option<HistoryImage>,
}

#[derive(Clone, Debug)]
pub enum HistoryImage {
    Local(PathBuf),
    Inline(InlineImage),
    Remote(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageFileVersion {
    pub modified: SystemTime,
    pub size: u64,
}

impl ImageFileVersion {
    pub(crate) fn read(path: &Path) -> Option<Self> {
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX_IMAGE_SOURCE_BYTES as u64 {
            return None;
        }
        Some(Self {
            modified: meta.modified().ok()?,
            size: meta.len(),
        })
    }
}

#[derive(Clone)]
pub struct InlineImage {
    id: [u8; 32],
    data: Arc<str>,
    media: &'static str,
}

impl std::fmt::Debug for InlineImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InlineImage").finish_non_exhaustive()
    }
}

impl InlineImage {
    pub fn from_url(url: &str, remaining: &mut usize) -> Option<Self> {
        let (header, data) = url.split_once(',')?;
        let mime_type = header.strip_prefix("data:")?.strip_suffix(";base64")?;
        Self::from_base64(mime_type, data, remaining)
    }

    pub fn from_base64(mime_type: &str, data: &str, remaining: &mut usize) -> Option<Self> {
        let media = match mime_type {
            "image/png" => "png",
            "image/jpeg" => "jpeg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => return None,
        };
        if data.is_empty() || data.len() > MAX_ENCODED_IMAGE_BYTES.min(*remaining) {
            return None;
        }
        *remaining -= data.len();
        let mut hash = Sha256::new();
        hash.update(media.as_bytes());
        hash.update([0]);
        hash.update(data.as_bytes());
        Some(Self {
            id: hash.finalize().into(),
            data: Arc::from(data),
            media,
        })
    }

    pub fn id(&self) -> [u8; 32] {
        self.id
    }

    pub fn encoded_len(&self) -> usize {
        self.data.len()
    }

    pub fn decode(&self) -> Result<ImageAttachment> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(self.data.as_bytes())
            .map_err(|_| anyhow!("图片编码无效"))?;
        ImageAttachment::preview_bytes(format!("image.{}", self.media), &bytes)
    }
}

/// A single normalized PNG, shared cheaply between composer/queue snapshots.
/// Deliberately not serializable: image inputs are not project attachments.
#[derive(Clone)]
pub struct ImageAttachment {
    id: Arc<str>,
    name: Arc<str>,
    width: u32,
    height: u32,
    png: Arc<[u8]>,
}
impl std::fmt::Debug for ImageAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Neither source names/paths nor encoded image contents belong in logs.
        f.debug_struct("ImageAttachment")
            .field("id", &self.id)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("byte_len", &self.byte_len())
            .finish_non_exhaustive()
    }
}
impl ImageAttachment {
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let (name, bytes) = read_image_file(path.as_ref())?;
        Self::from_bytes(name, &bytes)
    }

    pub(crate) fn preview_file(path: impl AsRef<Path>) -> Result<Self> {
        let (name, bytes) = read_image_file(path.as_ref())?;
        Self::preview_bytes(name, &bytes)
    }

    pub fn from_bytes(name: impl Into<String>, bytes: &[u8]) -> Result<Self> {
        let name = name.into();
        let pixels = decode_image(&name, bytes)?;
        Self::from_rgba(name, pixels.width(), pixels.height(), pixels.as_raw())
    }

    pub(crate) fn preview_bytes(name: impl Into<String>, bytes: &[u8]) -> Result<Self> {
        let name = name.into();
        let pixels = decode_image(&name, bytes)?;
        let (width, height) = pixels.dimensions();
        let png = encode_png(width, height, pixels.as_raw(), MAX_PREVIEW_PNG_BYTES)
            .map_err(|_| anyhow!("Normalized PNG exceeds the 6 MiB limit or cannot be encoded"))?;
        Ok(Self::normalized(name, width, height, png))
    }

    pub fn from_rgba(
        name: impl Into<String>,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<Self> {
        validate_dimensions(width, height)?;
        let expected = u64::from(width) * u64::from(height) * 4;
        if expected != rgba.len() as u64 {
            bail!("Image RGBA length does not match its dimensions");
        }
        let name = name.into();
        let limit = IMAGE_UPLOAD_LIMIT - 1;
        if let Ok(png) = encode_png(width, height, rgba, limit) {
            return Ok(Self::normalized(name, width, height, png));
        }
        let source = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, rgba)
            .ok_or_else(|| anyhow!("Image RGBA length does not match its dimensions"))?;
        let source_edge = width.max(height);
        let mut edge = source_edge;
        while edge > 1 {
            edge = (edge * 3 / 4).max(1);
            let width = (width * edge / source_edge).max(1);
            let height = (height * edge / source_edge).max(1);
            let pixels = image::imageops::resize(
                &source,
                width,
                height,
                image::imageops::FilterType::Triangle,
            );
            if let Ok(png) = encode_png(width, height, pixels.as_raw(), limit) {
                return Ok(Self::normalized(name, width, height, png));
            }
        }
        bail!("图片无法压缩到 1 MB 以下。")
    }

    fn normalized(name: String, width: u32, height: u32, png: Vec<u8>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string().into(),
            name: display_name(&name).into(),
            width,
            height,
            png: png.into(),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn media_type(&self) -> &'static str {
        "image/png"
    }
    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn byte_len(&self) -> usize {
        self.png.len()
    }
    pub fn png_bytes(&self) -> &[u8] {
        &self.png
    }
    pub fn base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(&self.png)
    }
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.media_type(), self.base64())
    }
}

/// Validate a complete turn before starting any CLI or network worker.
pub fn validate_image_attachments(images: &[ImageAttachment]) -> Result<()> {
    if images.len() > MAX_IMAGE_ATTACHMENTS {
        bail!("A turn supports at most 4 images");
    }
    if images
        .iter()
        .any(|image| image.byte_len() >= IMAGE_UPLOAD_LIMIT)
    {
        bail!("图片无法压缩到 1 MB 以下。")
    }
    Ok(())
}

fn read_image_file(path: &Path) -> Result<(String, Vec<u8>)> {
    let file = std::fs::File::open(path).map_err(|_| anyhow!("Cannot open image file"))?;
    let metadata = file
        .metadata()
        .map_err(|_| anyhow!("Cannot inspect image file"))?;
    if !metadata.is_file() {
        bail!("Image input must be a regular file");
    }
    if metadata.len() > MAX_IMAGE_SOURCE_BYTES as u64 {
        bail!("Image source exceeds the 12 MiB limit");
    }
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| anyhow!("Cannot read image file"))?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".into());
    Ok((name, bytes))
}

fn decode_image(name: &str, bytes: &[u8]) -> Result<image::RgbaImage> {
    if bytes.is_empty() {
        bail!("Image source is empty");
    }
    if bytes.len() > MAX_IMAGE_SOURCE_BYTES {
        bail!("Image source exceeds the 12 MiB limit");
    }
    let format = image::guess_format(bytes)
        .map_err(|_| anyhow!("Image is not a supported PNG, JPEG, GIF or WebP"))?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        bail!("Image is not a supported PNG, JPEG, GIF or WebP");
    }
    validate_declared_format(name, format)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    // Header/dimension checks precede allocation of the decoded pixel buffer.
    let mut decoder = reader
        .into_decoder()
        .map_err(|_| anyhow!("Image header is invalid or exceeds decoding limits"))?;
    let (width, height) = decoder.dimensions();
    validate_dimensions(width, height)?;
    if decoder.total_bytes() > MAX_DECODE_BYTES {
        bail!("Decoded image exceeds the memory limit");
    }
    let orientation = decoder
        .orientation()
        .map_err(|_| anyhow!("Image orientation metadata is invalid"))?;
    let mut decoded = image::DynamicImage::from_decoder(decoder)
        .map_err(|_| anyhow!("Image data is invalid or exceeds decoding limits"))?;
    decoded.apply_orientation(orientation);
    Ok(decoded.into_rgba8())
}
fn validate_dimensions(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 {
        bail!("Image dimensions must be nonzero");
    }
    if width > MAX_IMAGE_EDGE || height > MAX_IMAGE_EDGE {
        bail!("Image dimensions exceed the 8192 pixel edge limit");
    }
    if u64::from(width) * u64::from(height) > MAX_IMAGE_PIXELS {
        bail!("Image exceeds the 32 million pixel limit");
    }
    Ok(())
}
fn validate_declared_format(name: &str, actual: ImageFormat) -> Result<()> {
    if let Some(extension) = Path::new(name).extension() {
        let declared = extension.to_str().and_then(ImageFormat::from_extension);
        if declared != Some(actual) {
            bail!("Image filename format does not match its actual contents");
        }
    }
    Ok(())
}
pub(super) fn display_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
    let name: String = name.chars().filter(|c| !c.is_control()).take(160).collect();
    let name = name.trim();
    if name.is_empty() {
        "image".into()
    } else {
        name.into()
    }
}

fn encode_png(width: u32, height: u32, rgba: &[u8], limit: usize) -> image::ImageResult<Vec<u8>> {
    let mut output = BoundedPng {
        bytes: Vec::new(),
        limit,
    };
    image::codecs::png::PngEncoder::new(&mut output).write_image(
        rgba,
        width,
        height,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(output.bytes)
}

struct BoundedPng {
    bytes: Vec<u8>,
    limit: usize,
}
impl Write for BoundedPng {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::other(
                "Normalized PNG exceeds the size limit",
            ));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ImageUpload {
    pub name: String,
    pub data: String,
    pub display_name: Option<String>,
}

pub fn decode_uploads(uploads: Vec<ImageUpload>) -> Result<Vec<ImageAttachment>> {
    if uploads.len() > MAX_IMAGE_ATTACHMENTS {
        bail!("最多可以发送四张图片");
    }
    let mut total = 0;
    let mut images = Vec::with_capacity(uploads.len());
    for upload in uploads {
        if upload.name.len() > 1024 || upload.data.len() > MAX_ENCODED_IMAGE_BYTES {
            bail!("图片超过大小限制");
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(upload.data)
            .map_err(|_| anyhow!("图片编码无效"))?;
        total += bytes.len();
        if total > MAX_IMAGE_SOURCE_BYTES {
            bail!("图片总大小不能超过 12 MiB");
        }
        let mut image = ImageAttachment::from_bytes(upload.name, &bytes)?;
        if let Some(name) = upload.display_name {
            image.name = display_name(&name).into();
        }
        images.push(image);
    }
    validate_image_attachments(&images)?;
    Ok(images)
}

#[cfg(test)]
mod image_tests {
    use super::*;

    #[test]
    fn file_clipboard_and_legacy_uploads_are_bounded_without_shrinking_previews() {
        let (width, height) = (1400, 900);
        let mut seed = 132_u32;
        let rgba: Vec<_> = (0..width * height * 4)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        let original = encode_png(width, height, &rgba, MAX_PREVIEW_PNG_BYTES).unwrap();
        assert!(original.len() > IMAGE_UPLOAD_LIMIT);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shot.png");
        std::fs::write(&path, &original).unwrap();
        let preview = ImageAttachment::preview_file(&path).unwrap();
        assert_eq!((preview.width(), preview.height()), (width, height));
        assert!(validate_image_attachments(&[preview]).is_err());

        let uploaded = decode_uploads(vec![ImageUpload {
            name: "shot.png".into(),
            data: base64::engine::general_purpose::STANDARD.encode(&original),
            display_name: Some("original.png".into()),
        }])
        .unwrap();
        assert_eq!(uploaded[0].name(), "original.png");
        for image in [
            ImageAttachment::from_file(path).unwrap(),
            ImageAttachment::from_rgba("paste.png", width, height, &rgba).unwrap(),
            uploaded[0].clone(),
        ] {
            assert!(image.byte_len() < IMAGE_UPLOAD_LIMIT);
            let decoded = decode_image("image.png", image.png_bytes()).unwrap();
            assert_eq!(decoded.dimensions(), (image.width(), image.height()));
            assert!(decoded.width() < width && decoded.height() < height);
            assert!(decoded.pixels().any(|pixel| pixel[3] < 255));
        }
    }

    #[test]
    fn small_image_keeps_its_pixels_and_dimensions() {
        let rgba = [9, 25, 23, 35, 88, 30, 47, 255];
        let image = ImageAttachment::from_rgba("small.png", 2, 1, &rgba).unwrap();
        let decoded = decode_image("small.png", image.png_bytes()).unwrap();
        assert_eq!(decoded.dimensions(), (2, 1));
        assert_eq!(decoded.as_raw(), &rgba);
    }
}
