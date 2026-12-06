//! Note-scoped local image files. Markdown text is never used to fetch URLs or arbitrary files.
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Cursor, Read},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use crate::store::write_atomic;

const MAX_BYTES: u64 = 16 * 1024 * 1024;

fn extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif").then_some(ext)
}

fn unescape(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn relative(raw: &str) -> Option<PathBuf> {
    let decoded = unescape(raw)?;
    let path = Path::new(&decoded);
    if decoded
        .chars()
        .any(|c| c.is_control() || matches!(c, '\\' | ':' | '?' | '#'))
        || decoded.starts_with('/')
        || !path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        || decoded.split('/').any(|c| c == "..")
    {
        return None;
    }
    extension(path)?;
    Some(
        path.components()
            .filter_map(|c| {
                if let Component::Normal(part) = c {
                    Some(part)
                } else {
                    None
                }
            })
            .collect(),
    )
}

fn under(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let root = fs::canonicalize(root)?;
    let full = fs::canonicalize(root.join(path))?;
    if full.starts_with(&root) && full.is_file() {
        Ok(full)
    } else {
        Err(io::Error::other("image path leaves its allowed directory"))
    }
}

fn bytes(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("image is larger than 16 MiB"));
    }
    Ok(bytes)
}

fn decoded(bytes: &[u8]) -> io::Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    if !matches!(
        reader.format(),
        Some(
            image::ImageFormat::Png
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
                | image::ImageFormat::Gif
        )
    ) {
        return Err(io::Error::other("use a PNG, JPEG, WebP, or GIF image"));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(io::Error::other)
}

fn install(root: &Path, relative: &Path, data: &[u8]) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let root = fs::canonicalize(root)?;
    let mut parent = root.clone();
    for step in relative.parent().into_iter().flat_map(Path::components) {
        let Component::Normal(part) = step else {
            return Err(io::Error::other("invalid asset path"));
        };
        parent.push(part);
        match fs::symlink_metadata(&parent) {
            Ok(metadata) if metadata.is_dir() && !metadata.is_symlink() => {}
            Ok(_) => {
                return Err(io::Error::other(
                    "asset directory is not a regular directory",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir(&parent)?,
            Err(e) => return Err(e),
        }
    }
    let output = root.join(relative);
    match fs::symlink_metadata(&output) {
        Ok(m) if m.is_file() && !m.is_symlink() && bytes(&output)? == data => Ok(()),
        Ok(_) => Err(io::Error::other(format!(
            "{} already exists with different contents",
            output.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => write_atomic(&output, data),
        Err(e) => Err(e),
    }
}

pub fn insert(root: &Path, selected: &Path) -> io::Result<(String, String)> {
    let ext = extension(selected).ok_or_else(|| io::Error::other("use PNG, JPEG, WebP, or GIF"))?;
    let bytes = bytes(selected)?;
    decoded(&bytes)?;
    let path = format!("images/{:016x}.{ext}", fastrand::u64(..));
    install(root, Path::new(&path), &bytes)?;
    let alt = selected
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Image");
    Ok((path, alt.replace(['\n', '\r'], " ")))
}

fn references(source: &str) -> BTreeSet<PathBuf> {
    use pulldown_cmark::{Event, Parser, Tag};
    Parser::new(source)
        .filter_map(|ev| match ev {
            Event::Start(Tag::Image { dest_url, .. }) => relative(&dest_url),
            _ => None,
        })
        .collect()
}

pub fn copy_import(source: &str, original: &Path, root: &Path) -> Vec<String> {
    let Some(parent) = original.parent() else {
        return Vec::new();
    };
    references(source)
        .into_iter()
        .filter_map(|path| {
            let result = under(parent, &path)
                .and_then(|p| bytes(&p))
                .and_then(|bytes| {
                    decoded(&bytes)?;
                    install(root, &path, &bytes)
                });
            result.err().map(|e| format!("{}: {e}", path.display()))
        })
        .collect()
}

pub fn export(source: &str, root: &Path, target: &Path) -> io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("missing export directory"))?;
    for path in references(source) {
        if path.as_path() == Path::new(target.file_name().unwrap_or_default()) {
            return Err(io::Error::other(
                "the export filename conflicts with a referenced asset",
            ));
        }
        match under(root, &path) {
            Ok(file) => install(parent, &path, &bytes(&file)?)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound && !path.starts_with("images") => {
                continue;
            }
            Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", path.display()))),
        }
    }
    write_atomic(target, source.as_bytes())
}

pub fn load(root: &Path, name: &str) -> io::Result<Arc<gpui::RenderImage>> {
    let path = relative(name).ok_or_else(|| io::Error::other("not a managed image path"))?;
    let img = decoded(&bytes(&under(root, &path)?)?)?;
    let mut rgba = if img.width() > 1000 || img.height() > 1000 {
        img.thumbnail(1000, 1000).into_rgba8()
    } else {
        img.into_rgba8()
    };
    for rgba in rgba.as_mut().chunks_exact_mut(4) {
        rgba.swap(0, 2);
    }
    let frame = image::Frame::new(rgba);
    Ok(Arc::new(gpui::RenderImage::new(smallvec::smallvec![frame])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_assets_cannot_reference_other_trees() {
        for path in [
            "../outside.jpg",
            "%2e%2e/outside.jpg",
            "https://example.com/a.png",
            "/home/a.png",
            "x/../a.png",
            "a.svg",
            "a%5cb.png",
        ] {
            assert!(relative(path).is_none(), "{path}");
        }
        assert_eq!(
            relative("./images/hello%20world.png"),
            Some(PathBuf::from("images/hello world.png"))
        );
    }

    #[test]
    fn exported_image_round_trips_and_missing_managed_image_blocks_export() {
        let d = tempfile::tempdir().unwrap();
        let image = d.path().join("an image.png");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([12, 34, 56, 255]))
            .save(&image)
            .unwrap();
        let first = d.path().join("first");
        let (path, alt) = insert(&first, &image).unwrap();
        let source = format!("# Picture\r\n\r\n![{alt}]({path})\r\n");
        let out = d.path().join("out");
        fs::create_dir(&out).unwrap();
        let note = out.join("Note.md");
        export(&source, &first, &note).unwrap();
        assert_eq!(fs::read_to_string(&note).unwrap(), source);
        let reread = d.path().join("reimport");
        assert!(copy_import(&source, &note, &reread).is_empty());
        let rendered = load(&reread, &path).unwrap();
        assert_eq!(rendered.size(0).width.0, 3);
        assert_eq!(&rendered.as_bytes(0).unwrap()[..4], &[56, 34, 12, 255]);
        fs::remove_file(first.join(&path)).unwrap();
        let missing = out.join("missing.md");
        assert!(export(&source, &first, &missing).is_err());
        assert!(!missing.exists());
    }
}
