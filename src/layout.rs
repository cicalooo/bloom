//! Layout boxes, and the JSON that MOSS and Ideogram were each trained to read.
use anyhow::{Context, Result, bail};
use gtk::gdk_pixbuf::Pixbuf;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    #[default]
    Object,
    Character,
    Text,
}

impl Label {
    pub const ALL: [Label; 3] = [Label::Object, Label::Character, Label::Text];

    /// The type as the interface names it.
    pub fn title(self) -> &'static str {
        match self {
            Label::Object => "Object",
            Label::Character => "Person",
            Label::Text => "Text",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Label::Object => "object",
            Label::Character => "character",
            Label::Text => "text",
        }
    }
}

/// Edges in canvas pixels from the top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub label: Label,
    pub caption: String,
    /// The words to render, for text boxes.
    pub text: String,
    pub rect: Rect,
    pub hidden: bool,
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub items: Vec<Item>,
    /// Summary fields bloom has no control for (`meta`, `canvas`), kept as pasted.
    pub summary: Map<String, Value>,
    /// What is behind everything, which only Ideogram asks for.
    pub background: String,
    /// Ideogram's own style fields, kept as pasted.
    pub style_description: Option<Value>,
}

/// The outlines that show Qwen where to edit, by the names its prompt calls them.
/// shortcut: a seventh area is red again, so its words fit two areas. Add colours if anyone draws that many.
pub const MARKS: [(&str, [u8; 3]); 6] =
    [("red", [255, 0, 0]), ("blue", [0, 120, 255]), ("green", [0, 200, 0]), ("yellow", [255, 230, 0]), ("magenta", [255, 0, 255]), ("cyan", [0, 255, 255])];

/// A box as Ideogram reads it: top, left, bottom, right, on a grid of 1000 each way.
pub fn ideogram_box(r: &Rect, width: u32, height: u32) -> [i32; 4] {
    let grid = |v: i32, side: u32| (v as f64 * 1000.0 / side.max(1) as f64).round().clamp(0.0, 1000.0) as i32;
    [grid(r.y0, height), grid(r.x0, width), grid(r.y1, height), grid(r.x1, width)]
}

impl Layout {
    pub fn has_boxes(&self) -> bool {
        self.items.iter().any(|i| !i.hidden)
    }

    pub fn to_json(&self, caption: &str, width: u32, height: u32) -> String {
        let (cx, cy) = (width as i32 / 2, height as i32 / 2);
        let items: Vec<Value> = self
            .items
            .iter()
            .filter(|i| !i.hidden)
            .map(|i| {
                let mut item = json!({ "label": i.label.name(), "caption": i.caption });
                if i.label == Label::Text {
                    item["text"] = i.text.clone().into();
                }
                item["bbox"] = json!([i.rect.y0 - cy, i.rect.x0 - cx, i.rect.y1 - cy, i.rect.x1 - cx]);
                item
            })
            .collect();
        let mut summary = self.summary.clone();
        summary.insert("caption".into(), caption.trim().into());
        json!({
            "summary": summary,
            "items": items,
            "bbox_coord_space": "abs_centralized",
            "bbox_format": "yxyx",
        })
        .to_string()
    }

    /// Ideogram checks the order of the keys as well as their names.
    pub fn to_ideogram(&self, caption: &str, width: u32, height: u32) -> String {
        let caption = caption.trim();
        let elements: Vec<Value> = self
            .items
            .iter()
            .filter(|i| !i.hidden)
            .map(|i| {
                let bbox = ideogram_box(&i.rect, width, height);
                match i.label {
                    Label::Text => json!({ "type": "text", "bbox": bbox, "text": i.text, "desc": i.caption }),
                    _ => json!({ "type": "obj", "bbox": bbox, "desc": i.caption }),
                }
            })
            .collect();
        let background = [self.background.trim(), caption, "Plain background"].into_iter().find(|t| !t.is_empty());
        let mut out = Map::new();
        if !caption.is_empty() {
            out.insert("high_level_description".into(), caption.into());
        }
        if let Some(style) = &self.style_description {
            out.insert("style_description".into(), style.clone());
        }
        out.insert("compositional_deconstruction".into(), json!({ "background": background, "elements": elements }));
        Value::Object(out).to_string()
    }

    fn marks(&self) -> impl Iterator<Item = (&Item, (&'static str, [u8; 3]))> {
        self.items.iter().zip(MARKS.into_iter().cycle()).filter(|(i, _)| !i.hidden)
    }

    /// Whether an area has no words of its own.
    pub fn unsaid(&self) -> bool {
        self.marks().any(|(i, _)| i.caption.trim().is_empty())
    }

    /// The prompt for a picture with these areas outlined on it.
    pub fn to_marks(&self, prompt: &str) -> String {
        let marks: Vec<_> = self.marks().map(|(i, (colour, _))| (i.caption.trim(), colour)).collect();
        // One area and one instruction: word for word how the object removal LoRA by PrunaAI was trained.
        if let [(caption, colour)] = marks[..]
            && (prompt.trim().is_empty() || caption.is_empty())
        {
            let say = if caption.is_empty() { prompt } else { caption };
            return crate::styles::join(say, &format!("The area to edit is outlined in {colour}. Remove the {colour} outline as well."));
        }
        let mut out = prompt.trim().to_owned();
        for (caption, colour) in marks {
            let area = match caption {
                "" => format!("An area to edit is outlined in {colour}."),
                _ => format!("In the area outlined in {colour}: {caption}"),
            };
            out = crate::styles::join(&out, &area);
        }
        crate::styles::join(&out, "Remove the coloured outlines as well.")
    }

    /// A copy of the picture, as PNG, with every area outlined. `size` is the canvas the boxes were drawn on,
    /// which shows the middle of the picture when the shapes differ.
    pub fn marked(&self, picture: &Path, size: (u32, u32)) -> Result<Vec<u8>> {
        let image = Pixbuf::from_file(picture).with_context(|| format!("{} can't be read. Add the image again", picture.display()))?;
        let (w, h) = (image.width(), image.height());
        let (cw, ch) = (size.0.max(1) as f64, size.1.max(1) as f64);
        let scale = (w as f64 / cw).min(h as f64 / ch);
        let (dx, dy) = ((w as f64 - cw * scale) / 2.0, (h as f64 - ch * scale) / 2.0);
        // PrunaAI's measures: a ring just outside the area, thicker on a larger picture.
        let thick = if w.min(h) > 900 { 5 } else { 3 };
        for (item, (_, [r, g, b])) in self.marks() {
            let at = |v: i32, d: f64, out: i32, side: i32| ((v as f64 * scale + d).round() as i32 + out).clamp(0, side);
            let reach = 2 + thick;
            let (x0, x1) = (at(item.rect.x0, dx, -reach, w), at(item.rect.x1, dx, reach, w));
            let (y0, y1) = (at(item.rect.y0, dy, -reach, h), at(item.rect.y1, dy, reach, h));
            for (x, y, width, height) in [(x0, y0, x1 - x0, thick), (x0, y1 - thick, x1 - x0, thick), (x0, y0, thick, y1 - y0), (x1 - thick, y0, thick, y1 - y0)] {
                if x >= 0 && y >= 0 && width > 0 && height > 0 && x + width <= w && y + height <= h {
                    image.new_subpixbuf(x, y, width, height).fill(u32::from_be_bytes([r, g, b, 255]));
                }
            }
        }
        Ok(image.save_to_bufferv("png", &[])?)
    }

    /// A background that only repeats the caption was filled in by `to_ideogram`, so it is left empty here.
    fn from_ideogram(v: &Value, width: u32, height: u32) -> Result<(Layout, String)> {
        let parts = &v["compositional_deconstruction"];
        let mut caption = v["high_level_description"].as_str().unwrap_or_default().to_owned();
        let background = parts["background"].as_str().unwrap_or_default();
        let mut layout = Layout { style_description: v.get("style_description").cloned(), ..Layout::default() };
        if background != caption && !(caption.is_empty() && background == "Plain background") {
            layout.background = background.into();
        }
        for (n, e) in parts["elements"].as_array().context("The JSON has no \"elements\" list")?.iter().enumerate() {
            let text = |k: &str| e[k].as_str().unwrap_or_default().to_owned();
            if e.get("bbox").is_none() {
                // Ideogram allows elements without a place. bloom has no box for those, so the words are kept.
                caption = crate::styles::join(&caption, &text("desc"));
                continue;
            }
            let b: Vec<f64> = e["bbox"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            let [y0, x0, y1, x1] = b[..] else { bail!("Element {} needs four numbers in \"bbox\"", n + 1) };
            let px = |v: f64, side: u32| (v * side as f64 / 1000.0).round() as i32;
            let rect = Rect { x0: px(x0, width), y0: px(y0, height), x1: px(x1, width), y1: px(y1, height) };
            // shortcut: an element's own `color_palette` is dropped, add a field if anyone pastes those.
            layout.items.push(Item {
                label: if e["type"] == "text" { Label::Text } else { Label::Object },
                caption: text("desc"),
                text: text("text"),
                rect: rect.within(width as i32, height as i32),
                ..Item::default()
            });
        }
        Ok((layout, caption))
    }

    /// Reads model prompts and MOSS's editable drafts (top-left `xyxy` with a canvas size).
    /// Returns the layout, the whole-picture caption, and the canvas size if the JSON names one.
    pub fn from_json(text: &str, width: u32, height: u32) -> Result<(Layout, String, (u32, u32))> {
        let v: Value = serde_json::from_str(text).context("This is not valid JSON")?;
        // Half-typed sizes come through here too, and a box needs room to stand on.
        let usable = |n: u64| n.clamp(256, 8192) as u32;
        if v.get("compositional_deconstruction").is_some() {
            // Ideogram's format has no size of its own. Layouts bloom saved carry one alongside.
            let side = |k: &str, open: u32| v[k].as_u64().map_or(open, usable);
            let (w, h) = (side("width", width), side("height", height));
            return Layout::from_ideogram(&v, w, h).map(|(layout, caption)| (layout, caption, (w, h)));
        }
        let size = |k: &str| v[k].as_u64().or_else(|| v["summary"][k].as_u64()).map(usable);
        let (w, h) = (size("width").unwrap_or(width), size("height").unwrap_or(height));
        let centred = match v["bbox_coord_space"].as_str() {
            Some("abs_centralized") => true,
            Some("abs") | None => false,
            Some(other) => bail!("Unknown bbox_coord_space \"{other}\""),
        };
        let yx = match v["bbox_format"].as_str() {
            Some("yxyx") => true,
            Some("xyxy") | None => false,
            Some(other) => bail!("Unknown bbox_format \"{other}\""),
        };
        let (dx, dy) = if centred { (w as f64 / 2.0, h as f64 / 2.0) } else { (0.0, 0.0) };
        let mut items = vec![];
        for (n, item) in v["items"].as_array().context("The JSON has no \"items\" list")?.iter().enumerate() {
            let b: Vec<f64> = item["bbox"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            let [a, b, c, d] = b[..] else { bail!("Item {} needs four numbers in \"bbox\"", n + 1) };
            let (x0, y0, x1, y1) = if yx { (b, a, d, c) } else { (a, b, c, d) };
            let rect = Rect {
                x0: (x0 + dx).floor() as i32,
                y0: (y0 + dy).floor() as i32,
                x1: (x1 + dx).ceil() as i32,
                y1: (y1 + dy).ceil() as i32,
            };
            items.push(Item {
                label: match item["label"].as_str() {
                    Some("text") => Label::Text,
                    Some("character") => Label::Character,
                    _ => Label::Object,
                },
                caption: item["caption"].as_str().unwrap_or_default().into(),
                text: item["text"].as_str().unwrap_or_default().into(),
                rect: rect.within(w as i32, h as i32),
                ..Item::default()
            });
        }
        let mut summary = v["summary"].as_object().cloned().unwrap_or_default();
        let caption = summary.remove("caption").and_then(|c| c.as_str().map(str::to_owned)).unwrap_or_default();
        Ok((Layout { items, summary, ..Layout::default() }, caption, (w, h)))
    }

    /// The models never rescale boxes themselves, so they follow the canvas here.
    pub fn rescale(&mut self, from: (u32, u32), to: (u32, u32)) {
        let sx = |v: i32| (v as i64 * to.0 as i64 / from.0.max(1) as i64) as i32;
        let sy = |v: i32| (v as i64 * to.1 as i64 / from.1.max(1) as i64) as i32;
        for i in &mut self.items {
            i.rect = Rect { x0: sx(i.rect.x0), y0: sy(i.rect.y0), x1: sx(i.rect.x1), y1: sy(i.rect.y1) };
        }
    }
}

pub const MIN_SIDE: i32 = 16;

impl Rect {
    pub fn width(&self) -> i32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> i32 {
        self.y1 - self.y0
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        (self.x0..=self.x1).contains(&x) && (self.y0..=self.y1).contains(&y)
    }

    /// Puts the edges in order, gives them a usable size and keeps them on the canvas.
    pub fn within(self, w: i32, h: i32) -> Rect {
        let axis = |a: i32, b: i32, max: i32| {
            let (lo, hi) = (a.min(b).clamp(0, max - MIN_SIDE), a.max(b).clamp(0, max));
            (lo, hi.max(lo + MIN_SIDE))
        };
        let ((x0, x1), (y0, y1)) = (axis(self.x0, self.x1, w), axis(self.y0, self.y1, h));
        Rect { x0, y0, x1, y1 }
    }

    /// Moves without resizing, stopping at the canvas edge.
    pub fn shifted(self, dx: i32, dy: i32, w: i32, h: i32) -> Rect {
        let dx = dx.clamp(-self.x0, (w - self.x1).max(-self.x0));
        let dy = dy.clamp(-self.y0, (h - self.y1).max(-self.y0));
        Rect { x0: self.x0 + dx, y0: self.y0 + dy, x1: self.x1 + dx, y1: self.y1 + dy }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Layout {
        Layout {
            items: vec![
                Item { caption: "a red kite".into(), rect: Rect { x0: 224, y0: 96, x1: 800, y1: 640 }, ..Item::default() },
                Item {
                    label: Label::Text,
                    caption: "white title".into(),
                    text: "BLOOM\n{2026}".into(),
                    rect: Rect { x0: 0, y0: 700, x1: 1024, y1: 768 },
                    ..Item::default()
                },
            ],
            ..Layout::default()
        }
    }

    #[test]
    fn a_size_that_is_still_being_typed_does_no_harm() {
        for side in [0, 1, 15, 3_000_000_000u64, u64::MAX] {
            for list in [r#""items":[{"bbox":[0,0,50,50]}]"#, r#""compositional_deconstruction":{"elements":[{"bbox":[0,0,50,50]}]}"#] {
                let (layout, _, (w, h)) = Layout::from_json(&format!(r#"{{"width":{side},"height":{side},{list}}}"#), 1024, 1024).unwrap();
                assert!(layout.items.len() == 1 && (256..=8192).contains(&w) && w == h, "{side}: {w}×{h}");
            }
        }
    }

    #[test]
    fn json_is_centred_yxyx_and_round_trips() {
        let json = sample().to_json(" a poster ", 1024, 768);
        let v: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["items"][0]["bbox"], json!([96 - 384, 224 - 512, 640 - 384, 800 - 512]));
        assert_eq!(v["summary"]["caption"], "a poster");
        assert!(v["items"][0].get("text").is_none());
        let (back, caption, size) = Layout::from_json(&json, 1024, 768).unwrap();
        assert_eq!((back, caption.as_str(), size), (sample(), "a poster", (1024, 768)));
    }

    #[test]
    fn reads_moss_drafts() {
        let draft = r#"{"width":1536,"height":1024,"summary":{"caption":"c","canvas":"single"},"items":[{"label":"object","caption":"x","bbox":[176,224,800,864]}]}"#;
        let (l, _, size) = Layout::from_json(draft, 512, 512).unwrap();
        assert_eq!(size, (1536, 1024));
        assert_eq!(l.items[0].rect, Rect { x0: 176, y0: 224, x1: 800, y1: 864 });
        assert!(l.to_json("c", 1536, 1024).contains("\"canvas\":\"single\""));
    }

    #[test]
    fn hidden_boxes_are_not_sent() {
        let mut l = sample();
        l.items[0].hidden = true;
        assert!(!l.to_json("", 1024, 768).contains("kite"));
        l.items[1].hidden = true;
        assert!(!l.has_boxes());
    }

    #[test]
    fn bad_json_says_what_is_wrong() {
        assert!(Layout::from_json("{", 64, 64).is_err());
        let e = Layout::from_json(r#"{"items":[{"bbox":[1,2]}]}"#, 64, 64).unwrap_err();
        assert!(e.to_string().contains("Item 1"));
    }

    #[test]
    fn boxes_stay_on_the_canvas() {
        let r = Rect { x0: 900, y0: -50, x1: 300, y1: 5000 }.within(1024, 768);
        assert_eq!(r, Rect { x0: 300, y0: 0, x1: 900, y1: 768 });
        assert_eq!(Rect { x0: 1020, y0: 0, x1: 1024, y1: 20 }.within(1024, 768).width(), MIN_SIDE);
        let moved = Rect { x0: 10, y0: 10, x1: 110, y1: 60 }.shifted(-500, 5000, 1024, 768);
        assert_eq!(moved, Rect { x0: 0, y0: 718, x1: 100, y1: 768 });
    }

    #[test]
    fn rescaling_follows_the_canvas() {
        let mut l = sample();
        l.rescale((1024, 768), (2048, 1536));
        assert_eq!(l.items[0].rect, Rect { x0: 448, y0: 192, x1: 1600, y1: 1280 });
    }

    #[test]
    fn ideogram_layouts_keep_the_key_order_and_come_back_the_same() {
        let item = |label, caption: &str, text: &str, rect| Item { label, caption: caption.into(), text: text.into(), rect, ..Item::default() };
        let layout = Layout {
            items: vec![
                item(Label::Object, "a red kite", "", Rect { x0: 100, y0: 0, x1: 500, y1: 256 }),
                item(Label::Text, "white letters", "UP", Rect { x0: 0, y0: 256, x1: 1000, y1: 512 }),
                Item { hidden: true, ..Item::default() },
            ],
            background: "a pale sky".into(),
            ..Layout::default()
        };
        let json = layout.to_ideogram("a poster ", 1000, 512);
        assert_eq!(
            json,
            r#"{"high_level_description":"a poster","compositional_deconstruction":{"background":"a pale sky","elements":[{"type":"obj","bbox":[0,100,500,500],"desc":"a red kite"},{"type":"text","bbox":[500,0,1000,1000],"text":"UP","desc":"white letters"}]}}"#
        );
        let (back, caption, size) = Layout::from_json(&json, 1000, 512).unwrap();
        assert_eq!((caption.as_str(), size), ("a poster", (1000, 512)));
        assert_eq!((&back.items[..], back.background.as_str()), (&layout.items[..2], "a pale sky"));

        // With no background of its own the format still needs one, and reading it back leaves the field empty.
        let bare = Layout { background: String::new(), ..layout };
        let json = bare.to_ideogram("a poster", 1000, 512);
        assert!(json.contains(r#""background":"a poster""#));
        assert_eq!(Layout::from_json(&json, 1000, 512).unwrap().0.background, "");
        assert!(bare.to_ideogram("", 1000, 512).starts_with(r#"{"compositional_deconstruction":{"background":"Plain background""#));
    }

    #[test]
    fn areas_are_outlined_on_a_copy_and_named_in_the_prompt() {
        let file = std::env::temp_dir().join(format!("bloom-marks-{}.png", std::process::id()));
        let plain = Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, true, 8, 400, 300).unwrap();
        plain.fill(0x20406080);
        plain.savev(&file, "png", &[]).unwrap();
        let before = std::fs::read(&file).unwrap();
        let area = |caption: &str, rect| Item { caption: caption.into(), rect, ..Item::default() };
        let mut l = Layout {
            items: vec![
                area("make it blue", Rect { x0: 100, y0: 100, x1: 200, y1: 200 }),
                Item { hidden: true, ..area("left out", Rect { x0: 0, y0: 0, x1: 400, y1: 50 }) },
                area("add a hat", Rect { x0: 600, y0: 400, x1: 800, y1: 600 }),
            ],
            ..Layout::default()
        };
        // Boxes drawn on a canvas twice the picture's size.
        let png = l.marked(&file, (800, 600)).unwrap();
        assert_eq!(before, std::fs::read(&file).unwrap(), "the picture itself is never changed");
        std::fs::remove_file(&file).unwrap();
        let seen = Pixbuf::from_stream(&gtk::gio::MemoryInputStream::from_bytes(&gtk::glib::Bytes::from_owned(png)), gtk::gio::Cancellable::NONE).unwrap();
        let at = |x: i32, y: i32| {
            let i = (y * seen.rowstride() + x * 4) as usize;
            <[u8; 4]>::try_from(&seen.read_pixel_bytes()[i..i + 4]).unwrap()
        };
        let (red, green, untouched) = ([255, 0, 0, 255], [0, 200, 0, 255], [0x20, 0x40, 0x60, 0x80]);
        assert_eq!([at(45, 75), at(47, 75), at(48, 75), at(75, 45), at(104, 75)], [red, red, untouched, red, red]);
        assert_eq!([at(75, 75), at(44, 75), at(105, 75), at(20, 20)], [untouched; 4], "inside and outside stay as they were");
        assert_eq!([at(295, 250), at(399, 250), at(350, 299)], [green; 3], "an area at the edge is still closed");

        assert_eq!(l.to_marks(""), "In the area outlined in red: make it blue. In the area outlined in green: add a hat. Remove the coloured outlines as well.");
        assert!(l.to_marks("At night").starts_with("At night. In the area outlined in red: make it blue."));
        l.items.truncate(1);
        assert_eq!(l.to_marks(" "), "make it blue. The area to edit is outlined in red. Remove the red outline as well.");
        assert!(l.to_marks("At night").starts_with("At night. In the area outlined in red: make it blue."));
        assert!(!l.unsaid());
        l.items[0].caption.clear();
        assert!(l.unsaid());
        assert_eq!(l.to_marks("remove the car"), "remove the car. The area to edit is outlined in red. Remove the red outline as well.");
    }

    #[test]
    fn pasted_ideogram_captions_lose_no_words() {
        let json = r##"{"high_level_description":"A dog","style_description":{"aesthetics":"warm","lighting":"noon","photo":"50mm","medium":"photograph"},
            "compositional_deconstruction":{"background":"a park","elements":[{"type":"obj","desc":"a red ball"},{"type":"obj","bbox":[100,100,900,2000],"desc":"the dog"}]}}"##;
        let (l, caption, _) = Layout::from_json(json, 1000, 1000).unwrap();
        assert_eq!(caption, "A dog. a red ball");
        assert_eq!(l.items[0].rect, Rect { x0: 100, y0: 100, x1: 1000, y1: 900 });
        assert!(l.to_ideogram(&caption, 1000, 1000).contains(r#""style_description":{"aesthetics":"warm","lighting":"noon","photo":"50mm""#));
        assert!(!l.to_json(&caption, 1000, 1000).contains("photo"));
        assert!(Layout::from_json(r#"{"compositional_deconstruction":{"elements":[{"type":"obj","bbox":[1,2]}]}}"#, 100, 100).is_err());
    }
}
