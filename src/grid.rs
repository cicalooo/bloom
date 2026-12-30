//! One prompt made in several ways, and the sheet that shows them side by side.
use crate::recipe::{Recipe, speeds};
use crate::{paths, png_meta};
use anyhow::{Context as _, Result};
use gtk::cairo::{Context, Format, ImageSurface};
use gtk::gdk::prelude::*;
use gtk::gdk_pixbuf::Pixbuf;
use gtk::{gdk, glib, pango};
use std::path::{Path, PathBuf};

/// One thing to try, and what the sheet calls it.
#[derive(Clone, Debug)]
pub struct Change {
    pub label: String,
    pub what: What,
}

/// In the order they have to be made: each can undo a part of the ones after it.
#[derive(Clone, Debug)]
pub enum What {
    /// Another model's bench, as it was left.
    Bench(Box<Recipe>),
    /// One of the mode's `speeds`.
    Steps(usize),
    File { name: String, own_turbo: bool },
    Strength { lora: String, value: f64 },
}

impl What {
    fn turn(&self) -> u8 {
        match self {
            What::Bench(_) => 0,
            What::Steps(_) => 1,
            What::File { .. } => 2,
            What::Strength { .. } => 3,
        }
    }

    fn apply(&self, r: &mut Recipe) {
        match self {
            What::Bench(other) if other.mode == r.mode => {}
            What::Bench(other) => {
                let was = std::mem::replace(r, (**other).clone());
                (r.prompt, r.convert, r.seed) = (was.prompt, was.convert, was.seed);
                (r.width, r.height, r.change) = (was.width, was.height, was.change);
                r.sources = was.sources;
                r.sources.truncate(r.mode.pictures());
                // Boxes belong to the prompt they were drawn for.
                r.layout = if r.mode.has_boxes() && was.mode.has_boxes() { was.layout } else { Default::default() };
                (r.edit.match_source, r.edit.extend) = (was.edit.match_source && !was.edit.extend, false);
                (r.edit.protect, r.edit.protect_rest) = (was.edit.protect, was.edit.protect_rest);
                r.follow_source();
            }
            What::Steps(n) => r.set_speed(&speeds(r.mode)[*n]),
            What::File { name, own_turbo } => (r.model, r.own_turbo) = (name.clone(), *own_turbo),
            What::Strength { lora, value } => {
                for l in r.loras.iter_mut().filter(|l| l.name == *lora) {
                    (l.strength, l.on) = (*value, true);
                }
            }
        }
    }
}

/// Every combination, row by row. Without anything to change downwards there is one row.
pub fn cells(base: &Recipe, across: &[Change], down: &[Change]) -> Vec<Recipe> {
    let rows: Vec<Option<&Change>> = if down.is_empty() { vec![None] } else { down.iter().map(Some).collect() };
    let mut all = vec![];
    for row in rows {
        for column in across {
            let mut changes: Vec<&What> = [Some(column), row].into_iter().flatten().map(|c| &c.what).collect();
            changes.sort_by_key(|w| w.turn());
            let mut r = base.clone();
            changes.into_iter().for_each(|w| w.apply(&mut r));
            all.push(r);
        }
    }
    all
}

/// The longest side of one image on the sheet, and of the sheet's row of images.
const CELL: f64 = 768.0;
const WIDEST: f64 = 8192.0;
const GAP: f64 = 8.0;
const HEAD: f64 = 34.0;
const SIDE: f64 = 170.0;

/// Draws the sheet and saves it with the images. `made` has a place for each cell, empty if it failed or was removed.
pub fn save(outputs: &Path, across: &[String], down: &[String], made: &[Option<PathBuf>], base: &Recipe) -> Result<PathBuf> {
    let first = made.iter().flatten().next().context("None of the images were made")?;
    let (_, w, h) = Pixbuf::file_info(first).with_context(|| format!("{} can't be read", first.display()))?;
    let (w, h) = (w as f64, h as f64);
    let scale = (CELL / w.max(h)).min(WIDEST / across.len() as f64 / w).min(1.0);
    let (w, h) = ((w * scale).round(), (h * scale).round());
    let side = if down.is_empty() { 0.0 } else { SIDE };
    let rows = down.len().max(1);
    let width = side + across.len() as f64 * (w + GAP) + GAP;
    let height = HEAD + rows as f64 * (h + GAP) + GAP;

    let mut surface = ImageSurface::create(Format::Rgb24, width as i32, height as i32)?;
    {
        let cr = Context::new(&surface)?;
        cr.set_source_rgb(0.1, 0.1, 0.1);
        cr.paint()?;
        let write = |text: &str, x: f64, y: f64, wide: f64, align: pango::Alignment| {
            let layout = pangocairo::functions::create_layout(&cr);
            let mut font = pango::FontDescription::from_string("Sans");
            font.set_absolute_size(17.0 * pango::SCALE as f64);
            layout.set_font_description(Some(&font));
            layout.set_text(text);
            layout.set_width((wide * pango::SCALE as f64) as i32);
            layout.set_ellipsize(pango::EllipsizeMode::Middle);
            layout.set_alignment(align);
            cr.set_source_rgb(0.93, 0.93, 0.93);
            cr.move_to(x, y - layout.pixel_size().1 as f64 / 2.0);
            pangocairo::functions::show_layout(&cr, &layout);
        };
        let left = |column: usize| side + GAP + column as f64 * (w + GAP);
        let top = |row: usize| HEAD + GAP / 2.0 + row as f64 * (h + GAP);
        for (n, label) in across.iter().enumerate() {
            write(label, left(n), HEAD / 2.0, w, pango::Alignment::Center);
        }
        for (n, label) in down.iter().enumerate() {
            write(label, GAP, top(n) + h / 2.0, side - GAP, pango::Alignment::Left);
        }
        for (n, path) in made.iter().enumerate() {
            let (x, y) = (left(n % across.len()), top(n / across.len()));
            match path.as_ref().and_then(|p| Pixbuf::from_file_at_scale(p, w as i32, h as i32, true).ok()) {
                Some(image) => {
                    cr.set_source_pixbuf(&image, x + (w - image.width() as f64) / 2.0, y + (h - image.height() as f64) / 2.0);
                    cr.paint()?;
                }
                None => write("Not made", x, y + h / 2.0, w, pango::Alignment::Center),
            }
        }
    }
    let stride = surface.stride() as usize;
    let pixels = glib::Bytes::from_owned(surface.data()?.to_vec());
    let png = gdk::MemoryTexture::new(width as i32, height as i32, gdk::MemoryFormat::B8g8r8x8, &pixels, stride).save_to_png_bytes();
    let path = paths::new_image(outputs, "grid")?;
    paths::write_atomic(&path, &png_meta::embed(&png, base)?).with_context(|| format!("The comparison could not be saved in {}", outputs.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{LoraUse, Mode, Source};

    fn change(what: What) -> Change {
        Change { label: String::new(), what }
    }

    #[test]
    fn every_combination_changes_only_what_it_should() {
        let lora = LoraUse { name: "a.safetensors".into(), strength: 1.0, on: false };
        let base = Recipe { prompt: "tulips".into(), seed: 5, loras: vec![lora], ..Recipe::new(Mode::Krea) };
        // Picked before the steps, bloom's own model would be swapped for the one those steps use.
        let raw = speeds(Mode::Krea)[3].model;
        let files = [change(What::File { name: raw.into(), own_turbo: false }), change(What::File { name: "mine.safetensors".into(), own_turbo: true })];
        let steps = [change(What::Steps(0)), change(What::Steps(2)), change(What::Steps(3))];
        for (across, down) in [(&files[..], &steps[..]), (&steps, &files)] {
            let all = cells(&base, across, down);
            assert_eq!(all.len(), 6);
            assert!(all.iter().all(|r| r.seed == 5 && r.prompt == "tulips"));
            for steps in [2, 8, 52] {
                let made: Vec<_> = all.iter().filter(|r| r.steps == steps).map(|r| (r.model.as_str(), r.own_turbo)).collect();
                assert_eq!(made, [(raw, false), ("mine.safetensors", true)]);
            }
        }
        let strong = cells(&base, &[0.5, 1.5].map(|value| change(What::Strength { lora: "a.safetensors".into(), value })), &[]);
        assert_eq!(strong.iter().map(|r| (r.loras[0].strength, r.loras[0].on)).collect::<Vec<_>>(), [(0.5, true), (1.5, true)]);
    }

    #[test]
    fn another_model_gets_the_prompt_and_pictures_but_keeps_its_own_settings() {
        let picture = |n: u32| Source { path: format!("{n}.png").into(), width: 640, height: 480 };
        let mut base = Recipe { prompt: "add a hat".into(), seed: 9, sources: (0..4).map(picture).collect(), ..Recipe::new(Mode::QwenEdit) };
        base.layout.items.push(Default::default());
        base.edit.protect.push(Default::default());
        let klein = Recipe { prompt: "old".into(), model: "mine.safetensors".into(), ..Recipe::new(Mode::KleinEdit) };
        let all = cells(&base, &[change(What::Bench(Box::new(base.clone()))), change(What::Bench(Box::new(klein)))], &[]);
        assert_eq!(all[0], base);
        let r = &all[1];
        assert_eq!((r.mode, r.prompt.as_str(), r.seed, r.model.as_str()), (Mode::KleinEdit, "add a hat", 9, "mine.safetensors"));
        assert!(r.sources.len() == 2 && r.layout.items.is_empty() && r.protects() && r.blocker().is_none());
        assert_eq!((r.width, r.height), (640, 480));
    }

    #[test]
    fn the_sheet_has_every_image_in_its_place() {
        let out = std::env::temp_dir().join(format!("bloom-grid-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let image = |name: &str, colour: u32| {
            let p = Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, false, 8, 100, 50).unwrap();
            p.fill(colour);
            p.savev(out.join(name), "png", &[]).unwrap();
            Some(out.join(name))
        };
        let made = [image("red.png", 0xff0000ff), image("green.png", 0x00ff00ff), None, image("blue.png", 0x0000ffff)];
        let names = |all: [&str; 2]| all.map(String::from);
        let path = save(&out, &names(["2 steps", "8 steps"]), &names(["one", "two"]), &made, &Recipe { seed: 3, ..Recipe::default() }).unwrap();
        let (sheet, recipe) = (Pixbuf::from_file(&path).unwrap(), png_meta::read(&path));
        let single = save(&out, &names(["a", "b"]), &[], &made[..2], &Recipe::default()).unwrap();
        let (_, w, h) = Pixbuf::file_info(&single).unwrap();
        let empty = save(&out, &names(["a", "b"]), &[], &[None, None], &Recipe::default());
        std::fs::remove_dir_all(&out).unwrap();
        let at = |column: f64, row: f64| {
            let (x, y) = (SIDE + GAP + column * (100.0 + GAP) + 5.0, HEAD + GAP / 2.0 + row * (50.0 + GAP) + 5.0);
            let from = y as usize * sheet.rowstride() as usize + x as usize * sheet.n_channels() as usize;
            <[u8; 3]>::try_from(&sheet.read_pixel_bytes()[from..from + 3]).unwrap()
        };
        assert_eq!([at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0)], [[255, 0, 0], [0, 255, 0], [0, 0, 255]]);
        assert_eq!(at(0.0, 1.0), [25, 25, 25], "the missing one is left open");
        assert_eq!(recipe.map(|r| r.seed), Some(3), "bloom knows it as its own");
        assert_eq!((w, h), (224, 100));
        assert!(empty.is_err());
    }
}
