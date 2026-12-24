//! Images in the diff: both versions of a changed picture, decoded on the diff thread.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use eframe::egui::{Color32, ColorImage};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use crate::git::{self, FileEntry, Scope};

/// Bigger files are not decoded.
const MAX_BYTES: usize = 64 * 1024 * 1024;
/// Pictures are kept with at most this many pixels per side: enough for half a window, and
/// every graphics card takes a texture this big.
const MAX_SIDE: u32 = 2048;

/// One version of the picture, ready to draw.
pub struct Picture {
    /// The real size, which `pixels` may be smaller than.
    pub width: u32,
    pub height: u32,
    /// Size of the file.
    pub bytes: usize,
    pub format: &'static str,
    pub pixels: Arc<ColorImage>,
}

/// `None`: there is no such version. An error: there is one, but it cannot be shown.
pub type Side = Option<Result<Picture, String>>;

pub struct Images {
    pub old: Side,
    pub new: Side,
}

impl Images {
    /// Both versions of `file` as `scope` sees them, if it is a picture that can be shown.
    pub fn load(root: &Path, file: &FileEntry, scope: Scope) -> Option<Images> {
        // By name first, so other binaries are not read whole.
        ImageFormat::from_path(&file.path).ok()?;
        let (old, new) = git::sides(root, file, scope);
        let images = Images { old: old.map(|b| decode(&b)), new: new.map(|b| decode(&b)) };
        let any = images.shown().next().is_some();
        any.then_some(images)
    }

    /// The versions that can be shown.
    pub fn shown(&self) -> impl Iterator<Item = &Picture> {
        [&self.old, &self.new].into_iter().flatten().flatten()
    }

    /// There is a before and an after to compare.
    pub fn both(&self) -> bool {
        self.shown().count() == 2
    }

    /// Memory taken by the pixels.
    pub fn memory(&self) -> usize {
        self.shown().map(|p| p.pixels.pixels().len() * size_of::<Color32>()).sum()
    }
}

impl Picture {
    /// "1200 × 800 px · 34.5 KB · PNG"
    pub fn describe(&self) -> String {
        format!("{} × {} px · {} · {}", self.width, self.height, file_size(self.bytes), self.format)
    }

    /// Average color of the part of the picture at column `x` of `w` and row `y` of `h`
    /// (from a few samples), for screens with few "pixels".
    pub fn sample(&self, (x, w): (usize, usize), (y, h): (usize, usize)) -> Color32 {
        const N: usize = 4;
        let [pw, ph] = self.pixels.resolution();
        let mut sum = [0u32; 4];
        for i in 0..N * N {
            let px = ((x * N + i % N) * pw / (w * N)).min(pw - 1);
            let py = ((y * N + i / N) * ph / (h * N)).min(ph - 1);
            for (s, v) in sum.iter_mut().zip(self.pixels.pixels()[py * pw + px].to_array()) {
                *s += u32::from(v);
            }
        }
        let [r, g, b, a] = sum.map(|s| (s / (N * N) as u32) as u8);
        Color32::from_rgba_premultiplied(r, g, b, a)
    }
}

fn file_size(bytes: usize) -> String {
    match bytes as f64 {
        b if b < 1024.0 => format!("{bytes} B"),
        b if b < 1024.0 * 1024.0 => format!("{:.1} KB", b / 1024.0),
        b => format!("{:.1} MB", b / 1024.0 / 1024.0),
    }
}

/// The first frame, when there are several.
fn decode(bytes: &[u8]) -> Result<Picture, String> {
    if bytes.len() > MAX_BYTES {
        return Err(format!("too big to show ({})", file_size(bytes.len())));
    }
    // By content: the name may lie.
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let format = match reader.format() {
        Some(ImageFormat::Png) => "PNG",
        Some(ImageFormat::Jpeg) => "JPEG",
        Some(ImageFormat::Gif) => "GIF",
        Some(ImageFormat::WebP) => "WebP",
        Some(ImageFormat::Bmp) => "BMP",
        Some(ImageFormat::Ico) => "ICO",
        _ => return Err("unknown image format".into()),
    };
    reader.limits(Limits::default());
    let read = || -> image::ImageResult<DynamicImage> {
        let mut decoder = reader.into_decoder()?;
        // Photos say in their metadata which way up they go.
        let orientation = decoder.orientation()?;
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        Ok(image)
    };
    let image = read().map_err(|e| e.to_string())?;
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return Err("the image is empty".into());
    }
    let image = if width.max(height) > MAX_SIDE { image.thumbnail(MAX_SIDE, MAX_SIDE) } else { image };
    let rgba = image.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let pixels = Arc::new(ColorImage::from_rgba_unmultiplied(size, &rgba));
    Ok(Picture { width, height, bytes: bytes.len(), format, pixels })
}

/// A PNG of one color, for tests.
#[cfg(test)]
pub fn png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(width, height, image::Rgba(color)).write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempRepo;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    /// Color and width of each version, in `scope`.
    fn versions(repo: &TempRepo, path: &str, scope: Scope) -> [Option<(Color32, u32)>; 2] {
        let snap = git::snapshot(&repo.root()).unwrap();
        let file = snap.files.iter().find(|f| f.path == path).unwrap();
        let images = Images::load(&repo.root(), file, scope).unwrap();
        [images.old, images.new].map(|side| side.map(|p| p.unwrap()).map(|p| (p.sample((0, 1), (0, 1)), p.width)))
    }

    #[test]
    fn each_scope_has_its_two_versions() {
        let color = |[r, g, b, _]: [u8; 4], w| Some((Color32::from_rgb(r, g, b), w));
        let repo = TempRepo::new();
        repo.write("a.png", png(4, 4, RED));
        repo.write("gone.png", png(4, 4, RED));
        repo.write("old name.png", png(9, 9, BLUE));
        repo.commit_all("init");
        repo.write("a.png", png(5, 4, GREEN));
        repo.git(&["add", "."]);
        repo.write("a.png", png(6, 4, BLUE));
        repo.remove("gone.png");
        repo.write("new.png", png(7, 4, GREEN));
        repo.git(&["mv", "old name.png", "moved.png"]);

        assert_eq!(versions(&repo, "a.png", Scope::All), [color(RED, 4), color(BLUE, 6)]);
        assert_eq!(versions(&repo, "a.png", Scope::Staged), [color(RED, 4), color(GREEN, 5)]);
        assert_eq!(versions(&repo, "a.png", Scope::Unstaged), [color(GREEN, 5), color(BLUE, 6)]);
        assert_eq!(versions(&repo, "gone.png", Scope::All), [color(RED, 4), None]);
        assert_eq!(versions(&repo, "new.png", Scope::All), [None, color(GREEN, 7)]);
        assert_eq!(versions(&repo, "moved.png", Scope::All), [color(BLUE, 9), color(BLUE, 9)]);
    }

    #[test]
    fn what_cannot_be_shown() {
        let repo = TempRepo::new();
        repo.write("a.png", png(4, 4, RED));
        repo.commit_all("init");
        repo.write("a.png", b"\0not a picture");
        repo.write("b.png", b"\0nor this");
        repo.write("c.bin", png(4, 4, RED));
        let snap = git::snapshot(&repo.root()).unwrap();
        let load = |i: usize| Images::load(&repo.root(), &snap.files[i], Scope::All);
        let broken = load(0).unwrap();
        assert!(broken.old.as_ref().unwrap().is_ok() && broken.new.as_ref().unwrap().is_err() && !broken.both());
        assert!(load(1).is_none(), "no version can be shown");
        assert!(load(2).is_none(), "not an image by its name");
    }

    #[test]
    fn big_pictures_are_reduced_but_keep_their_size() {
        let p = decode(&png(4096, 100, RED)).unwrap();
        assert_eq!((p.width, p.height, p.pixels.resolution()), (4096, 100, [2048, 50]));
        assert!(p.describe().starts_with("4096 × 100 px · ") && p.describe().ends_with(" · PNG"), "{}", p.describe());
        assert_eq!((file_size(12), file_size(1536), file_size(3 << 20)), ("12 B".into(), "1.5 KB".into(), "3.0 MB".into()));
    }
}
