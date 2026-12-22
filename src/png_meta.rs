//! Puts the recipe inside each PNG without touching its pixels or ComfyUI's own chunks.
use crate::recipe::Recipe;
use anyhow::{Result, ensure};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const KEYWORD: &[u8] = b"bloom";
/// Signature plus the IHDR chunk, which must come first.
const AFTER_IHDR: usize = 8 + 25;

pub fn embed(png: &[u8], recipe: &Recipe) -> Result<Vec<u8>> {
    ensure!(png.len() > AFTER_IHDR && png.starts_with(SIGNATURE), "ComfyUI did not return a PNG");
    // iTXt: keyword, NUL, no compression (two zero bytes), empty language and translated keyword.
    let mut body = [b"iTXt", KEYWORD, &[0, 0, 0, 0, 0]].concat();
    serde_json::to_writer(&mut body, recipe)?;
    let mut out = Vec::with_capacity(png.len() + body.len() + 8);
    out.extend_from_slice(&png[..AFTER_IHDR]);
    out.extend_from_slice(&((body.len() - 4) as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32fast::hash(&body).to_be_bytes());
    out.extend_from_slice(&png[AFTER_IHDR..]);
    Ok(out)
}

/// Reads only the chunks before the pixels, so it is cheap on large files.
pub fn read(path: &Path) -> Option<Recipe> {
    let mut f = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut sig = [0; 8];
    f.read_exact(&mut sig).ok()?;
    if &sig != SIGNATURE {
        return None;
    }
    loop {
        let mut head = [0; 8];
        f.read_exact(&mut head).ok()?;
        let len = u32::from_be_bytes(head[..4].try_into().unwrap());
        match &head[4..] {
            b"IDAT" | b"IEND" => return None,
            b"iTXt" if len < 16 << 20 => {
                let mut body = vec![0; len as usize];
                f.read_exact(&mut body).ok()?;
                if let Some(json) = body.strip_prefix(KEYWORD).and_then(|b| b.strip_prefix(&[0, 0, 0, 0, 0])) {
                    return serde_json::from_slice(json).ok();
                }
                f.seek(SeekFrom::Current(4)).ok()?;
            }
            _ => {
                f.seek(SeekFrom::Current(len as i64 + 4)).ok()?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::Mode;

    // A valid 1x1 PNG.
    const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\0\0\0\0\x3a\x7e\x9b\x55\0\0\0\nIDAT\x78\x9c\x63\x60\0\0\0\x02\0\x01\x48\xaf\xa4\x71\0\0\0\0IEND\xae\x42\x60\x82";

    #[test]
    fn recipe_survives_the_trip_and_the_png_still_decodes() {
        let mut r = Recipe::new(Mode::Moss);
        r.prompt = "tulips, \u{1F337} \"quoted\"".into();
        r.seed = u64::MAX;
        let png = embed(PIXEL, &r).unwrap();
        let file = std::env::temp_dir().join(format!("bloom-meta-{}.png", std::process::id()));
        std::fs::write(&file, &png).unwrap();
        let back = read(&file);
        let decoded = gtk::gdk_pixbuf::Pixbuf::from_file(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(back, Some(r));
        assert_eq!(decoded.unwrap().width(), 1);
    }

    #[test]
    fn refuses_what_is_not_a_png() {
        assert!(embed(b"<html>", &Recipe::default()).is_err());
    }
}
