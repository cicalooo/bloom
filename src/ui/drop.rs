//! Images and model files arriving by drag, paste or file chooser.
use crate::recipe::Source;
use crate::{paths, png_meta};
use anyhow::{Context, Result, anyhow, bail};
use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf::Pixbuf, gio, glib};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum Dropped {
    Files(Vec<PathBuf>),
    /// An image in whatever format the other app had it.
    Image(Vec<u8>),
    /// The web address of an image.
    Link(String),
}

/// Something copied or dragged. Apps offer the same image in very different forms, and GTK only knows
/// a few of them, so bloom looks through the raw types itself.
pub enum Offer {
    Copied(gdk::Clipboard),
    Dragged(gdk::Drop),
}

fn is_file_list(mime: &str) -> bool {
    // File managers have their own names for it, such as x-special/gnome-copied-files.
    mime == "text/uri-list" || mime.ends_with("copied-files")
}

/// Whether an offer is an image or files, going by its types. Plain text can still turn out to be the address of one.
pub fn holds_image(formats: &gdk::ContentFormats) -> bool {
    types(formats).iter().any(|t| t.starts_with("image/") || is_file_list(t) || t == "text/x-moz-url")
}

fn types(formats: &gdk::ContentFormats) -> Vec<glib::GString> {
    formats.clone().union_serialize_mime_types().mime_types()
}

impl Offer {
    async fn bytes(&self, mime: &str) -> Option<Vec<u8>> {
        // An app that stops answering must not leave a paste waiting for ever.
        const PATIENCE: Duration = Duration::from_secs(10);
        let open = async {
            match self {
                Offer::Copied(c) => c.read_future(&[mime], glib::Priority::DEFAULT).await,
                Offer::Dragged(d) => d.read_future(&[mime], glib::Priority::DEFAULT).await,
            }
        };
        let (from, _) = glib::future_with_timeout(PATIENCE, open).await.ok()?.ok()?;
        // Piece by piece, never with a splice or GTK's own image reading. On X11 larger images come in pieces of 256 KB,
        // and GTK drops a read that is asked for while it hands over the one before, so those never finish.
        let mut all = vec![];
        loop {
            let piece = glib::future_with_timeout(PATIENCE, from.read_bytes_future(1 << 18, glib::Priority::DEFAULT)).await.ok()?.ok()?;
            if piece.is_empty() {
                return Some(all).filter(|b| !b.is_empty());
            }
            all.extend_from_slice(&piece);
        }
    }

    /// Saved files first, as they are the original, then the image itself, then whatever the text points to.
    pub async fn read(&self) -> Option<Dropped> {
        let mut types = types(&match self {
            Offer::Copied(c) => c.formats(),
            Offer::Dragged(d) => d.formats(),
        });
        // PNG loses nothing and always opens. UTF-8 is the text least likely to arrive garbled.
        types.sort_by_key(|t| t != "image/png" && !t.contains("utf-8"));
        let mut links = vec![];
        for t in types.iter().filter(|t| is_file_list(t)) {
            links.extend(pointers(&text(self.bytes(t).await.unwrap_or_default())));
        }
        let saved = files(&links);
        if !saved.is_empty() {
            return Some(Dropped::Files(saved));
        }
        for t in types.iter().filter(|t| t.starts_with("image/")) {
            if let Some(image) = self.bytes(t).await {
                return Some(Dropped::Image(image));
            }
        }
        // In a browser the page's own markup names the image, where the address can be that of a link around it.
        for (kind, find) in [("text/html", image_in as fn(&str) -> Vec<Dropped>), ("text/x-moz-url", pointers), ("text/plain", only_pointers)] {
            for t in types.iter().filter(|t| t.starts_with(kind)) {
                let mut found = find(&text(self.bytes(t).await.unwrap_or_default()));
                let saved = files(&found);
                if !saved.is_empty() {
                    return Some(Dropped::Files(saved));
                }
                if !found.is_empty() {
                    return Some(found.swap_remove(0));
                }
            }
        }
        links.into_iter().next()
    }
}

/// Text in the encodings apps use for it: UTF-8, or UTF-16 from Firefox.
fn text(bytes: Vec<u8>) -> String {
    match bytes.iter().position(|b| *b == 0) {
        Some(n) if n + 1 < bytes.len() => String::from_utf16_lossy(&bytes.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect::<Vec<_>>()),
        // Some apps end plain text with a zero.
        n => String::from_utf8_lossy(&bytes[..n.unwrap_or(bytes.len())]).into_owned(),
    }
}

/// What one line points to: a file that is here, an image written out as text, or a web address.
fn pointer(line: &str) -> Option<Dropped> {
    let line = line.trim_matches(|c: char| c.is_whitespace() || matches!(c, '\0' | '\u{feff}'));
    let path = if line.starts_with("file:") { gio::File::for_uri(line).path() } else { line.starts_with('/').then(|| line.into()) };
    if let Some(path) = path {
        return path.is_file().then(|| Dropped::Files(vec![path]));
    }
    if let Some((_, data)) = line.strip_prefix("data:image/").and_then(|d| d.split_once(";base64,")) {
        return Some(Dropped::Image(glib::base64_decode(data)));
    }
    (line.starts_with("https://") || line.starts_with("http://")).then(|| Dropped::Link(line.into()))
}

fn pointers(text: &str) -> Vec<Dropped> {
    text.lines().filter_map(pointer).collect()
}

/// For text that could be anything: a page of prose that mentions an address is not an image.
fn only_pointers(text: &str) -> Vec<Dropped> {
    let found = pointers(text);
    if found.len() == text.lines().filter(|l| !l.trim().is_empty()).count() { found } else { vec![] }
}

fn files(found: &[Dropped]) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = vec![];
    for path in found.iter().filter_map(|d| if let Dropped::Files(f) = d { f.first() } else { None }) {
        // The same list often comes under two names.
        if !all.contains(path) {
            all.push(path.clone());
        }
    }
    all
}

/// The first image in a piece of a web page.
fn image_in(html: &str) -> Vec<Dropped> {
    let source = || {
        // Lowercasing ASCII keeps every position the same.
        let plain = html.to_ascii_lowercase();
        let tag = plain.find("<img")?;
        let at = plain[tag..].match_indices("src=").map(|(n, _)| tag + n).find(|n| plain.as_bytes()[n - 1].is_ascii_whitespace())? + 4;
        let quote = html[at..].chars().next().filter(|c| matches!(c, '"' | '\''))?;
        html[at + 1..].split(quote).next()
    };
    source().and_then(|s| pointer(&s.replace("&amp;", "&"))).into_iter().collect()
}

/// Fetches an image that came only as its web address.
pub async fn fetch(http: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let failed = || anyhow!("That image can't be fetched. Save it first, then drop the file here");
    let get = http.get(url).timeout(Duration::from_secs(60)).send().await;
    let mut page = get.and_then(|r| r.error_for_status()).map_err(|_| failed())?;
    let mut bytes = vec![];
    while let Some(part) = page.chunk().await.map_err(|_| failed())? {
        bytes.extend_from_slice(&part);
        if bytes.len() > 100 << 20 {
            bail!("That image is too large to fetch");
        }
    }
    Ok(bytes)
}

/// Takes images and files dropped on a widget. `f` gets nothing when no image could be found in them.
pub fn target(f: impl Fn(Option<Dropped>) + 'static) -> gtk::DropTargetAsync {
    // Never a move: the other app would then delete its original.
    let t = gtk::DropTargetAsync::new(None, gdk::DragAction::COPY | gdk::DragAction::LINK);
    t.connect_accept(|_, drop| holds_image(&drop.formats()));
    let f = Rc::new(f);
    t.connect_drop(move |_, drop, _, _| {
        let (f, drop) = (f.clone(), drop.clone());
        glib::spawn_future_local(async move {
            let how = if drop.actions().contains(gdk::DragAction::COPY) { gdk::DragAction::COPY } else { gdk::DragAction::LINK };
            let offer = Offer::Dragged(drop.clone());
            let what = offer.read().await;
            drop.finish(how);
            f(what);
        });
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
        Dropped::Image(bytes) => bytes.clone(),
        Dropped::Link(url) => bail!("{url} was not fetched"),
        Dropped::Files(f) => {
            let path = f.first().context("Nothing was dropped")?;
            // By its own size: a comparison is much larger than the images its settings describe.
            if png_meta::read(path).is_some()
                && let Some((_, width, height)) = Pixbuf::file_info(path)
                && width as f64 * height as f64 <= MAX_PIXELS
            {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_is_found_however_it_was_copied() {
        let dir = std::env::temp_dir().join(format!("bloom-offer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (one, two) = (dir.join("a b.png"), dir.join("two.png"));
        [&one, &two].into_iter().for_each(|p| std::fs::write(p, "x").unwrap());
        let uri = |p: &Path| gio::File::for_path(p).uri();
        let both = vec![one.clone(), two.clone()];
        assert_eq!(files(&pointers(&format!("# note\r\n{}\r\n{}\r\n{}\r\n", uri(&one), uri(&two), uri(&one)))), both);
        assert_eq!(files(&pointers(&format!("copy\n{}\n{}\0", uri(&one), uri(&two)))), both, "a file manager's own list");
        assert_eq!(files(&only_pointers(&format!("{}\n{}\n", one.display(), two.display()))), both);
        assert!(only_pointers(&format!("Look at this:\n{}", one.display())).is_empty(), "prose");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(pointers(&uri(&one)).is_empty(), "a file that is gone");

        let link = |s: &str| vec![Dropped::Link(s.into())];
        let wide: Vec<u8> = "https://a.b/c.png\nA title".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(pointers(&text(wide)), link("https://a.b/c.png"));
        assert_eq!(text(b"plain\0".to_vec()), "plain");
        let page = r#"<a href="https://a.b/page"><IMG data-src="no" alt="é" src="https://a.b/c.png?x=1&amp;y=2"></a>"#;
        assert_eq!(image_in(page), link("https://a.b/c.png?x=1&y=2"));
        assert_eq!(image_in("<img src='data:image/png;base64,aGk='>"), [Dropped::Image(b"hi".to_vec())]);
        for none in ["<p>src=\"https://a.b\"</p>", "<img>", "<img src=>", "<img src=\"cat.png\">", ""] {
            assert!(image_in(none).is_empty(), "{none}");
        }
    }
}
