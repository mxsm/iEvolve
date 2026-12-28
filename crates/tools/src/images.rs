use super::{files::Directory, scan};
use ievolve_core::RunError;
use std::path::Path;

#[derive(Clone, PartialEq, Eq)]
pub struct Picture(String);

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage, codecs::jpeg::JpegEncoder};
use std::io::Cursor;

fn invalid() -> RunError {
    RunError {
        code: "image_unavailable".into(),
    }
}
pub fn image_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png"))
}

fn dimensions(width: usize, height: usize) -> Result<(), RunError> {
    if width == 0 || height == 0 || width > 4096 || height > 4096 || width * height > 8_000_000 {
        return Err(invalid());
    }
    Ok(())
}

impl Picture {
    pub fn url(&self) -> &str {
        &self.0
    }
    pub fn rgba(width: usize, height: usize, bytes: Vec<u8>) -> Result<Self, RunError> {
        dimensions(width, height)?;
        if bytes.len() != width * height * 4 {
            return Err(invalid());
        }
        let rgba = RgbaImage::from_raw(width as u32, height as u32, bytes).ok_or_else(invalid)?;
        Self::from_pixels(DynamicImage::ImageRgba8(rgba))
    }
    /// Read an image that the user named directly. It can be outside the
    /// project, so never pass a path from a model or a project file.
    pub fn file(path: &Path) -> Result<Self, RunError> {
        use std::io::Read;
        const MAX: u64 = 4 * 1024 * 1024;
        // Opening a pipe or a device could wait forever.
        if !std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX) {
            return Err(invalid());
        }
        let mut data = vec![];
        std::fs::File::open(path)
            .and_then(|file| file.take(MAX + 1).read_to_end(&mut data))
            .map_err(|_| invalid())?;
        if data.len() as u64 > MAX {
            return Err(invalid());
        }
        decode(&data)
    }
    fn from_pixels(image: DynamicImage) -> Result<Self, RunError> {
        // Composite before resizing. Fully transparent pixels must not reveal hidden text.
        let mut rgba = image.into_rgba8();
        for pixel in rgba.pixels_mut() {
            let a = u32::from(pixel.0[3]);
            for c in &mut pixel.0[..3] {
                *c = ((u32::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8;
            }
            pixel.0[3] = 255;
        }
        let mut rgb = DynamicImage::ImageRgba8(rgba).into_rgb8();
        for side in [1280, 896, 640, 448, 320] {
            if rgb.width().max(rgb.height()) > side {
                let longest = rgb.width().max(rgb.height());
                rgb = image::imageops::thumbnail(
                    &rgb,
                    (rgb.width() * side / longest).max(1),
                    (rgb.height() * side / longest).max(1),
                );
            }
            let mut clean = vec![];
            JpegEncoder::new_with_quality(&mut clean, 88)
                .encode_image(&rgb)
                .map_err(|_| invalid())?;
            if clean.len() <= 64 * 1024 {
                return Ok(Self(format!(
                    "data:image/jpeg;base64,{}",
                    STANDARD.encode(clean)
                )));
            }
        }
        Err(invalid())
    }
}

pub(super) fn load(root: &Directory, path: &str) -> Result<Picture, RunError> {
    if !image_path(path) {
        return Err(invalid());
    }
    decode(&scan::image(root, path).map_err(|_| invalid())?)
}

fn decode(data: &[u8]) -> Result<Picture, RunError> {
    let format = image::guess_format(data).map_err(|_| invalid())?;
    if !matches!(format, ImageFormat::Jpeg | ImageFormat::Png) {
        return Err(invalid());
    }
    let reader = || ImageReader::with_format(Cursor::new(data), format);
    let (w, h) = reader().into_dimensions().map_err(|_| invalid())?;
    dimensions(w as usize, h as usize)?;
    let mut input = reader();
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    input.limits(limits);
    Picture::from_pixels(input.decode().map_err(|_| invalid())?)
}

pub fn project_image(root: &Path, path: &str) -> Result<Picture, RunError> {
    let path = scan::relative(path.to_owned()).map_err(|_| invalid())?;
    load(&Directory::project(root).map_err(|_| invalid())?, &path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    use std::fs;
    type Test = Result<(), Box<dyn std::error::Error>>;
    fn sample() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut data = vec![];
        let mut encoder = PngEncoder::new(&mut data);
        encoder.set_exif_metadata(b"II*\0GPS-LATITUDE-TEST".to_vec())?;
        encoder.write_image(&[255, 0, 0, 255], 1, 1, ExtendedColorType::Rgba8)?;
        Ok(data)
    }
    #[test]
    fn decode_only_pixels_bound_dimensions_and_remove_private_metadata() -> Test {
        let temp = tempfile::tempdir()?;
        let p = temp.path();
        let source = sample()?;
        assert!(String::from_utf8_lossy(&source).contains("GPS-LATITUDE-TEST"));
        fs::write(p.join("red.png"), source)?;
        let pic = project_image(p, "red.png")?;
        let raw = STANDARD.decode(
            pic.url()
                .strip_prefix("data:image/jpeg;base64,")
                .ok_or("jpeg")?,
        )?;
        assert!(!String::from_utf8_lossy(&raw).contains("GPS-LATITUDE-TEST"));
        assert!(image::load_from_memory(&raw)?.to_rgb8().get_pixel(0, 0)[0] > 240);
        assert!(Picture::rgba(usize::MAX, 3, vec![]).is_err());
        assert!(Picture::rgba(4000, 4000, vec![0; 16]).is_err());
        assert!(Picture::rgba(1, 1, vec![0; 3]).is_err());
        assert!(Picture::rgba(1, 1, vec![255, 0, 0, 255])?.url() == pic.url());
        fs::write(p.join("bad.png"), b"<svg>")?;
        fs::write(p.join("huge.jpg"), vec![0; 4 * 1024 * 1024 + 1])?;
        for path in ["bad.png", "huge.jpg", "outside.gif", "../red.png"] {
            assert!(project_image(p, path).is_err());
        }
        assert!(Picture::file(&p.join("red.png"))?.url() == pic.url());
        for path in ["bad.png", "huge.jpg", "missing.png", "."] {
            assert!(Picture::file(&p.join(path)).is_err());
        }
        Ok(())
    }
    #[test]
    fn image_reads_obey_nested_ignores_links_and_model_capabilities() -> Test {
        use crate::tests::image_read;
        let temp = tempfile::tempdir()?;
        let p = temp.path().join("cart");
        fs::create_dir_all(p.join("src"))?;
        let source = sample()?;
        for path in ["src/yes.png", "src/no.png", "ignored.png"] {
            fs::write(p.join(path), &source)?;
        }
        fs::write(p.join(".gitignore"), "ignored.png\n")?;
        fs::write(p.join("src/.gitignore"), "no.png\n")?;
        fs::write(temp.path().join("outer.png"), &source)?;
        fs::hard_link(temp.path().join("outer.png"), p.join("link.png"))?;
        for path in ["ignored.png", "src/no.png", "link.png", "../outer.png"] {
            assert!(project_image(&p, path).is_err());
            assert!(!image_read(&p, path, true).is_ok_and(|v| v.image.is_some()));
        }
        assert!(image_read(&p, "src/yes.png", true)?.image.is_some());
        assert!(
            image_read(&p, "src/yes.png", false).is_err_and(|e| e.code == "images_unsupported")
        );
        Ok(())
    }
}
