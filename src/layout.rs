//! MOSS layout boxes and the JSON the model was trained to read.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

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

    /// Reads model prompts and MOSS's editable drafts (top-left `xyxy` with a canvas size).
    /// Returns the layout, the whole-picture caption, and the canvas size if the JSON names one.
    pub fn from_json(text: &str, width: u32, height: u32) -> Result<(Layout, String, (u32, u32))> {
        let v: Value = serde_json::from_str(text).context("This is not valid JSON")?;
        let size = |k: &str| v[k].as_u64().or_else(|| v["summary"][k].as_u64()).map(|n| n as u32);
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
        Ok((Layout { items, summary }, caption, (w, h)))
    }

    /// MOSS never rescales boxes itself, so they follow the canvas here.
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
}
