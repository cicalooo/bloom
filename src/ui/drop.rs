//! Images and model files arriving by drag, paste or file chooser.
use crate::recipe::Source;
use crate::{paths, png_meta};
use anyhow::{Context, Result};
use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf::Pixbuf, gio, glib};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub enum Dropped {
    Files(Vec<PathBuf>),
    Image(gdk::Texture),
}

/// Browsers offer pixels, file managers offer files; pixels first, since a web address is no use here.
pub fn types() -> [glib::Type; 2] {
    [gdk::Texture::static_type(), gdk::FileList::static_type()]
}

/// The form to ask for, if bloom can use what is on offer. Other apps announce MIME types,
/// which only match once GTK has added the types it can turn them into.
pub fn wanted(formats: gdk::ContentFormats) -> Option<glib::Type> {
    let formats = formats.union_deserialize_types();
    types().into_iter().find(|t| formats.contains_type(*t))
}

pub fn read(value: &glib::Value) -> Option<Dropped> {
    if let Ok(t) = value.get::<gdk::Texture>() {
        return Some(Dropped::Image(t));
    }
    let files: Vec<PathBuf> = value.get::<gdk::FileList>().ok()?.files().iter().filter_map(|f| f.path()).collect();
    (!files.is_empty()).then_some(Dropped::Files(files))
}

pub fn target(f: impl Fn(Option<Dropped>) + 'static) -> gtk::DropTarget {
    let t = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
    t.set_types(&types());
    t.connect_drop(move |_, value, _, _| {
        f(read(value));
        true
    });
    t
}

pub fn is_model(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("safetensors"))
}

/// The largest source the edit nodes are comfortable with.
const MAX_PIXELS: f64 = 2.0 * 1024.0 * 1024.0;

/// Gives an image the form every later step can rely on: upright, at most 2 MP, a PNG bloom owns.
/// Images bloom made are used where they are.
pub fn ingest(from: &Dropped) -> Result<Source> {
    let bytes = match from {
        Dropped::Image(t) => t.save_to_png_bytes().to_vec(),
        Dropped::Files(f) => {
            let path = f.first().context("Nothing was dropped")?;
            if let Some(r) = png_meta::read(path)
                && r.width as f64 * r.height as f64 <= MAX_PIXELS
            {
                let (_, width, height) = Pixbuf::file_info(path).context("This image can't be read")?;
                return Ok(Source { path: path.clone(), width: width as u32, height: height as u32 });
            }
            std::fs::read(path).with_context(|| format!("{} can't be opened", path.display()))?
        }
    };
    // shortcut: these copies are never cleaned up, prune by age if the inputs folder gets large
    let name: String = Sha256::digest(&bytes).iter().take(12).map(|b| format!("{b:02x}")).collect();
    let path = paths::inputs().join(format!("{name}.png"));
    if let Some((_, w, h)) = path.exists().then(|| Pixbuf::file_info(&path)).flatten() {
        return Ok(Source { path, width: w as u32, height: h as u32 });
    }
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
    let image = Pixbuf::from_stream(&stream, gio::Cancellable::NONE).context("This is not an image bloom can read")?;
    let image = image.apply_embedded_orientation().unwrap_or(image);
    let shrink = (MAX_PIXELS / (image.width() as f64 * image.height() as f64)).sqrt();
    let image = if shrink < 1.0 {
        let side = |v: i32| ((v as f64 * shrink) as i32).max(1);
        image.scale_simple(side(image.width()), side(image.height()), gtk::gdk_pixbuf::InterpType::Hyper).context("Not enough memory to resize this image")?
    } else {
        image
    };
    let png = image.save_to_bufferv("png", &[])?;
    paths::write_atomic(&path, &png)?;
    Ok(Source { path, width: image.width() as u32, height: image.height() as u32 })
}
