//! The parts of a picture an edit must leave alone, painted by hand.
use anyhow::{Context as _, Result};
use gtk::cairo::{Context, Error, Format, ImageSurface, LineCap, LineJoin, Operator};
use gtk::gdk_pixbuf::{Colorspace, InterpType, Pixbuf};
use gtk::glib;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Strokes are measured in parts of the picture, so they fit it at any size.
pub const WHOLE: f64 = 10_000.0;

/// One drag of the brush.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub erase: bool,
    /// How wide the brush is, as part of the picture's width.
    pub size: i32,
    /// Across and down, as parts of the width and the height.
    pub points: Vec<(i32, i32)>,
}

/// Draws the strokes in one colour. Erasing clears whatever is there, so other drawing needs a group of its own.
pub fn trace(cr: &Context, strokes: &[Stroke], (w, h): (f64, f64), (r, g, b): (f64, f64, f64)) -> Result<(), Error> {
    cr.set_source_rgb(r, g, b);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    for s in strokes {
        cr.set_operator(if s.erase { Operator::Clear } else { Operator::Over });
        cr.set_line_width(s.size as f64 / WHOLE * w);
        // The first point twice, so a single click leaves a dot.
        for (x, y) in s.points.iter().take(1).chain(&s.points) {
            cr.line_to(*x as f64 / WHOLE * w, *y as f64 / WHOLE * h);
        }
        cr.stroke()?;
    }
    cr.set_operator(Operator::Over);
    Ok(())
}

/// The picture at the size of the result, see-through where it has to be put back. ComfyUI reads that as the mask.
/// `rest` protects everything but the strokes.
pub fn keep(picture: &Path, strokes: &[Stroke], rest: bool, (w, h): (u32, u32)) -> Result<Vec<u8>> {
    let image = Pixbuf::from_file(picture).with_context(|| format!("{} can't be read. Add the image again", picture.display()))?;
    // The same middle part the model gets to see.
    let (iw, ih) = (image.width(), image.height());
    let scale = (w as f64 / iw as f64).max(h as f64 / ih as f64);
    let part = |side: u32, most: i32| ((side as f64 / scale).round() as i32).clamp(1, most);
    let (cw, ch) = (part(w, iw), part(h, ih));
    let image = image.new_subpixbuf((iw - cw) / 2, (ih - ch) / 2, cw, ch).scale_simple(w as i32, h as i32, InterpType::Hyper).context("Not enough memory for the protected areas")?;
    let image = image.add_alpha(false, 0, 0, 0)?;

    let mut surface = ImageSurface::create(Format::A8, w as i32, h as i32)?;
    trace(&Context::new(&surface)?, strokes, (w as f64, h as f64), (1.0, 1.0, 1.0))?;
    let (w, h, stride) = (w as usize, h as usize, surface.stride() as usize);
    let mut mask: Vec<u8> = surface.data()?.chunks(stride).flat_map(|row| &row[..w]).map(|v| if rest { 255 - v } else { *v }).collect();
    // A short fade, so the edge of a protected part does not show.
    soften(&mut mask, w, h, (w.max(h) / 200).clamp(2, 16));

    let (bytes, row) = (image.read_pixel_bytes(), image.rowstride() as usize);
    let mut pixels: Vec<u8> = bytes.chunks(row).take(h).flat_map(|r| &r[..w * 4]).copied().collect();
    for (pixel, protected) in pixels.chunks_mut(4).zip(mask) {
        pixel[3] = 255 - protected;
    }
    let image = Pixbuf::from_bytes(&glib::Bytes::from_owned(pixels), Colorspace::Rgb, true, 8, w as i32, h as i32, w as i32 * 4);
    Ok(image.save_to_bufferv("png", &[])?)
}

/// Averages each value with its neighbours up to `reach` away, along the rows and then the columns.
fn soften(mask: &mut [u8], w: usize, h: usize, reach: usize) {
    let (mut line, wide) = (vec![], (2 * reach + 1) as u32);
    for (lines, next, len, step) in [(h, w, w, 1), (w, 1, h, w)] {
        for start in (0..lines).map(|n| n * next) {
            line.clear();
            line.extend((0..len).map(|i| mask[start + i * step] as u32));
            // Past the ends, the last value goes on.
            let at = |i: usize| line[i.saturating_sub(reach).min(len - 1)];
            let mut sum: u32 = (0..2 * reach + 1).map(at).sum();
            for i in 0..len {
                mask[start + i * step] = (sum / wide) as u8;
                sum = sum + at(i + 2 * reach + 1) - at(i);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_parts_keep_their_pixels_and_fade_out_at_the_edge() {
        let file = std::env::temp_dir().join(format!("bloom-keep-{}.png", std::process::id()));
        let p = Pixbuf::new(Colorspace::Rgb, false, 8, 400, 200).unwrap();
        p.fill(0xff8000ff);
        p.savev(&file, "png", &[]).unwrap();
        // A thick line down the left, a dot on the right, and the middle of the line rubbed out.
        let strokes = [
            Stroke { size: 2000, points: vec![(2000, 0), (2000, 10000)], ..Stroke::default() },
            Stroke { size: 1000, points: vec![(8000, 5000)], ..Stroke::default() },
            Stroke { size: 1500, points: vec![(2000, 5000)], erase: true },
        ];
        let read = |rest: bool| {
            let png = keep(&file, &strokes, rest, (400, 200)).unwrap();
            let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(png));
            let p = Pixbuf::from_stream(&stream, gtk::gio::Cancellable::NONE).unwrap();
            let (bytes, row) = (p.read_pixel_bytes(), p.rowstride() as usize);
            move |x: usize, y: usize| <[u8; 4]>::try_from(&bytes[y * row + x * 4..][..4]).unwrap()
        };
        let (painted, rest) = (read(false), read(true));
        std::fs::remove_file(&file).unwrap();
        for (x, y, protected) in [(80, 20, true), (80, 180, true), (320, 100, true), (80, 100, false), (200, 100, false), (399, 0, false)] {
            assert_eq!(painted(x, y), [255, 128, 0, if protected { 0 } else { 255 }], "{x},{y}");
            assert_eq!(rest(x, y), [255, 128, 0, if protected { 255 } else { 0 }], "{x},{y} the other way round");
        }
        let edge = painted(120, 20)[3];
        assert!((60..200).contains(&edge), "{edge}");
    }

    #[test]
    fn softening_leaves_even_parts_alone() {
        let mut even = vec![255; 35];
        soften(&mut even, 7, 5, 2);
        assert!(even.iter().all(|v| *v == 255));
        let mut step = [0, 0, 0, 0, 255, 255, 255, 255];
        soften(&mut step, 8, 1, 1);
        assert_eq!(step, [0, 0, 0, 85, 170, 255, 255, 255]);
    }
}
