use crate::layout::Layout;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Krea,
    Moss,
    Edit,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Krea, Mode::Moss, Mode::Edit];

    pub fn text_encoder(self) -> &'static str {
        match self {
            Mode::Moss => "qwen3.5_9b_w4a8_gptq.safetensors",
            _ => "qwen3vl_4b_int8_convrot.safetensors",
        }
    }

    pub fn vae(self) -> &'static str {
        match self {
            Mode::Moss => "flux2-vae_small.safetensors",
            _ => "qwen_image_vae.safetensors",
        }
    }
}

/// Two ComfyUI processes that never share a custom_nodes folder, so each edit
/// LoRA can only ever reach the node pack it was made for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Worker {
    Legacy,
    Current,
}

impl Worker {
    pub fn dir(self) -> &'static str {
        match self {
            Worker::Legacy => "legacy",
            Worker::Current => "current",
        }
    }

    pub fn node_pack(self) -> &'static str {
        match self {
            Worker::Legacy => "v1.2.5",
            Worker::Current => "v2.0.0",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditLora {
    #[default]
    Identity12,
    Identity2,
    General2,
}

impl EditLora {
    pub const ALL: [EditLora; 3] = [EditLora::Identity12, EditLora::Identity2, EditLora::General2];

    pub fn worker(self) -> Worker {
        match self {
            EditLora::Identity12 => Worker::Legacy,
            _ => Worker::Current,
        }
    }

    /// File name without rank suffix; r128 and r64 builds share it.
    pub fn stem(self) -> &'static str {
        match self {
            EditLora::Identity12 => "krea2_identity_edit_v1_2",
            EditLora::Identity2 => "krea2_identity_edit_v2",
            EditLora::General2 => "krea2_general_edit_v2",
        }
    }

    pub fn matches(self, file_name: &str) -> bool {
        file_name
            .strip_prefix(self.stem())
            .is_some_and(|rest| rest == ".safetensors" || rest.starts_with("_r"))
    }

    pub fn ref_boost(self) -> f64 {
        match self {
            EditLora::Identity2 => 2.0,
            _ => 4.0,
        }
    }
}

pub const PLACEMENTS: [&str; 3] = ["aligned (trained)", "beside (right of target)", "bag of features"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    pub lora: EditLora,
    /// Hold on the last reference, which is the only one when there is one image.
    pub ref_boost: f64,
    /// Hold on the first of two references.
    pub ref_boost_a: f64,
    pub grounding_px: u32,
    /// Indexes into `PLACEMENTS`; the legacy node has no such input.
    pub place: usize,
    pub place_a: usize,
    pub match_source: bool,
}

impl Default for Edit {
    fn default() -> Self {
        Self {
            lora: EditLora::default(),
            ref_boost: EditLora::default().ref_boost(),
            ref_boost_a: 1.0,
            grounding_px: 768,
            place: 0,
            place_a: 0,
            match_source: true,
        }
    }
}

/// One way to run a model: each is a flower on the bench with `steps` petals.
#[derive(Clone, Copy, Debug)]
pub struct Speed {
    pub steps: u32,
    pub cfg: f64,
    pub sampler: &'static str,
    pub model: &'static str,
    pub lora: Option<&'static str>,
    pub skip_layer: bool,
    pub about: &'static str,
}

const KREA_TURBO: &str = "krea2_turbo_int8_convrot.safetensors";
const KREA_RAW: &str = "krea2_raw_int8_convrot.safetensors";
const MOSS_SFT: &str = "moss_image_sft_int8_convrot.safetensors";

const fn speed(steps: u32, cfg: f64, model: &'static str, lora: Option<&'static str>, about: &'static str) -> Speed {
    Speed { steps, cfg, sampler: "euler", model, lora, skip_layer: false, about }
}

static KREA: [Speed; 4] = [
    speed(2, 1.0, KREA_TURBO, Some("krea2_turbo_2step_rank_64_lora_comfyui.safetensors"), "Rough draft, for finding a composition"),
    speed(4, 1.0, KREA_TURBO, Some("krea2_turbo_4step_rank_64_lora_comfyui.safetensors"), "Quick, close to Turbo quality"),
    speed(8, 1.0, KREA_TURBO, None, "Turbo as Krea ships it"),
    speed(52, 3.5, KREA_RAW, None, "Krea 2 Raw, uses the negative prompt, best up to 1024 px"),
];
static MOSS: [Speed; 4] = [
    speed(4, 1.0, MOSS_SFT, Some("moss_sft_4step_rank_64_lora_comfyui.safetensors"), "Quick, holds text and boxes well"),
    speed(8, 1.0, "kromoss_int8_convrot_OPD-priming.safetensors", Some("opd-priming-8-steps-dmd-lora_cfg-static_46000.safetensors"), "Kromoss, trained on box layouts"),
    Speed { sampler: "er_sde", ..speed(25, 2.5, MOSS_SFT, None, "MOSS SFT, uses the negative prompt") },
    Speed { skip_layer: true, ..speed(50, 3.0, MOSS_SFT, None, "MOSS SFT at full length, slowest and steadiest") },
];
static EDIT: [Speed; 2] = [
    speed(8, 1.0, KREA_TURBO, None, "Turbo, right for most edits"),
    speed(20, 3.0, KREA_RAW, None, "Krea 2 Raw, better at removing things"),
];

pub fn speeds(mode: Mode) -> &'static [Speed] {
    match mode {
        Mode::Krea => &KREA,
        Mode::Moss => &MOSS,
        Mode::Edit => &EDIT,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoraUse {
    /// Name as ComfyUI lists it, relative to the loras folder.
    pub name: String,
    pub strength: f64,
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

/// Everything needed to make one image again. Stored in each PNG.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub mode: Mode,
    pub prompt: String,
    pub negative: String,
    pub width: u32,
    pub height: u32,
    pub seed: u64,
    pub steps: u32,
    pub cfg: f64,
    pub sampler: String,
    pub scheduler: String,
    pub skip_layer: bool,
    pub model: String,
    pub speed_lora: Option<String>,
    pub loras: Vec<LoraUse>,
    pub layout: Layout,
    pub edit: Edit,
    /// Edit: the image and an optional second reference. Elsewhere: the start image.
    pub sources: Vec<Source>,
    /// How far to move away from a start image; 1.0 ignores it.
    pub change: f64,
}

impl Default for Recipe {
    fn default() -> Self {
        Recipe::new(Mode::Krea)
    }
}

impl Recipe {
    pub fn new(mode: Mode) -> Self {
        let mut r = Recipe {
            mode,
            prompt: String::new(),
            negative: String::new(),
            width: 1024,
            height: 1024,
            seed: 0,
            steps: 0,
            cfg: 1.0,
            sampler: String::new(),
            scheduler: "simple".into(),
            skip_layer: false,
            model: String::new(),
            speed_lora: None,
            loras: vec![],
            layout: Layout::default(),
            edit: Edit::default(),
            sources: vec![],
            change: 0.6,
        };
        let default = speeds(mode).iter().find(|s| s.steps == 8).expect("every mode has 8 steps");
        r.set_speed(default);
        r
    }

    pub fn set_speed(&mut self, s: &Speed) {
        self.steps = s.steps;
        self.cfg = s.cfg;
        self.sampler = s.sampler.into();
        self.scheduler = "simple".into();
        self.skip_layer = s.skip_layer;
        self.model = s.model.into();
        self.speed_lora = s.lora.map(Into::into);
    }

    /// The bench flower this recipe came from, if it was not hand-tuned away from it.
    pub fn speed(&self) -> Option<usize> {
        speeds(self.mode).iter().position(|s| s.steps == self.steps && s.lora == self.speed_lora.as_deref())
    }

    /// `None` means the job needs no custom nodes and can run on whichever worker is up.
    pub fn worker(&self) -> Option<Worker> {
        (self.mode == Mode::Edit).then(|| self.edit.lora.worker())
    }

    /// The text the model reads: the plain prompt, or the layout JSON once there are boxes.
    pub fn model_prompt(&self) -> String {
        if self.mode == Mode::Moss && self.layout.has_boxes() {
            self.layout.to_json(&self.prompt, self.width, self.height)
        } else {
            self.prompt.clone()
        }
    }

    /// What is missing before this can run, in words for the bench.
    pub fn blocker(&self) -> Option<&'static str> {
        if self.mode == Mode::Edit && self.sources.is_empty() {
            Some("Add an image to edit first")
        } else if self.prompt.trim().is_empty() && !(self.mode == Mode::Moss && self.layout.has_boxes()) {
            Some(if self.mode == Mode::Edit { "Say what to change first" } else { "Write a prompt first" })
        } else {
            None
        }
    }
}

/// Nearest size with this shape and area whose sides are multiples of 16.
pub fn size_for(aspect: f64, megapixels: f64) -> (u32, u32) {
    let area = megapixels * 1024.0 * 1024.0;
    let snap = |v: f64| ((v / 16.0).round() as u32).max(16) * 16;
    (snap((area * aspect).sqrt()), snap((area / aspect).sqrt()))
}

/// An edit's output size when it should match its source, held at or under 2 MP.
pub fn size_like(src: &Source) -> (u32, u32) {
    let (w, h) = (src.width.max(1) as f64, src.height.max(1) as f64);
    let scale = (2.0 * 1024.0 * 1024.0 / (w * h)).sqrt().min(1.0);
    let snap = |v: f64| ((v * scale / 16.0).floor() as u32).max(16) * 16;
    (snap(w), snap(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_loras_pick_their_worker_and_nothing_else_does() {
        assert_eq!(EditLora::default().worker(), Worker::Legacy);
        assert_eq!(EditLora::Identity2.worker(), Worker::Current);
        assert_eq!(EditLora::General2.worker(), Worker::Current);
        assert_eq!(Recipe::new(Mode::Krea).worker(), None);
        assert_eq!(Recipe::new(Mode::Edit).worker(), Some(Worker::Legacy));
    }

    #[test]
    fn edit_lora_files_do_not_cross_versions() {
        assert!(EditLora::Identity12.matches("krea2_identity_edit_v1_2.safetensors"));
        assert!(EditLora::Identity12.matches("krea2_identity_edit_v1_2_r64.safetensors"));
        assert!(!EditLora::Identity12.matches("krea2_identity_edit_v1_1.safetensors"));
        assert!(!EditLora::Identity2.matches("krea2_identity_edit_v1_2.safetensors"));
    }

    #[test]
    fn sizes_snap_and_stay_in_budget() {
        assert_eq!(size_for(1.0, 1.0), (1024, 1024));
        let (w, h) = size_for(16.0 / 9.0, 1.0);
        assert!(w % 16 == 0 && h % 16 == 0 && w > h);
        let (w, h) = size_like(&Source { path: "a".into(), width: 6000, height: 4000 });
        assert!(w % 16 == 0 && h % 16 == 0 && w * h <= 2 * 1024 * 1024);
        assert_eq!(size_like(&Source { path: "a".into(), width: 1024, height: 768 }), (1024, 768));
    }
}
