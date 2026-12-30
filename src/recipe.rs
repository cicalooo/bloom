use crate::layout::Layout;
use crate::mask::Stroke;
use crate::styles;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// One bench: a model and what it is asked to do. Pictures and settings store these names and
/// `mode as usize`, so new ones go at the end.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Krea,
    Moss,
    /// Editing with Krea 2, from when that was the only editor.
    Edit,
    Ideogram,
    IdeogramEdit,
    IdeogramUpscale,
    Flux2,
    Flux2Edit,
    Klein,
    KleinEdit,
    Qwen,
    QwenEdit,
    QwenUpscale,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    Krea,
    Moss,
    Ideogram,
    Flux2,
    Klein,
    /// Qwen Image 2.1.
    Qwen,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Task {
    Create,
    Edit,
    Upscale,
}

impl Model {
    pub const ALL: [Model; 6] = [Model::Krea, Model::Moss, Model::Ideogram, Model::Flux2, Model::Klein, Model::Qwen];

    pub fn title(self) -> &'static str {
        match self {
            Model::Krea => "Krea 2",
            Model::Moss => "MOSS",
            Model::Ideogram => "Ideogram",
            Model::Flux2 => "Flux 2",
            Model::Klein => "Klein",
            Model::Qwen => "Qwen",
        }
    }

    pub fn text_encoder(self) -> &'static str {
        match self {
            Model::Krea => "qwen3vl_4b_int8_convrot.safetensors",
            Model::Moss => "qwen3.5_9b_w4a8_gptq.safetensors",
            Model::Ideogram | Model::Qwen => "qwen3vl_8b_int8_convrot.safetensors",
            Model::Flux2 => "mistral_3_small_flux2_fp4_mixed.safetensors",
            Model::Klein => "qwen_3_8b_fp8mixed.safetensors",
        }
    }

    /// What every build of that encoder starts with, whatever its precision.
    pub fn text_encoder_stem(self) -> &'static str {
        match self {
            Model::Krea => "qwen3vl_4b",
            Model::Moss => "qwen3.5_9b",
            Model::Ideogram | Model::Qwen => "qwen3vl_8b",
            Model::Flux2 => "mistral_3_small_flux2",
            Model::Klein => "qwen_3_8b",
        }
    }

    pub fn vae(self) -> &'static str {
        match self {
            Model::Krea => "qwen_image_vae.safetensors",
            // Black Forest Labs' small decoder, which Comfy's Klein workflow uses too.
            Model::Moss | Model::Klein => "flux2-vae_small.safetensors",
            Model::Ideogram | Model::Flux2 => "flux2-vae.safetensors",
            // Qwen's own decoder leaves a faint checkerboard on flat areas. This one was tuned to remove it.
            Model::Qwen => "texture_fix_vae_for_qwen_image_2.1_bf16.safetensors",
        }
    }
}

impl Task {
    pub const ALL: [Task; 3] = [Task::Create, Task::Edit, Task::Upscale];

    pub fn title(self) -> &'static str {
        match self {
            Task::Create => "Create",
            Task::Edit => "Edit",
            Task::Upscale => "Upscale",
        }
    }
}

impl Mode {
    pub const ALL: [Mode; 13] = [
        Mode::Krea, Mode::Moss, Mode::Edit, Mode::Ideogram, Mode::IdeogramEdit, Mode::IdeogramUpscale,
        Mode::Flux2, Mode::Flux2Edit, Mode::Klein, Mode::KleinEdit, Mode::Qwen, Mode::QwenEdit, Mode::QwenUpscale,
    ];

    pub fn model(self) -> Model {
        match self {
            Mode::Krea | Mode::Edit => Model::Krea,
            Mode::Moss => Model::Moss,
            Mode::Ideogram | Mode::IdeogramEdit | Mode::IdeogramUpscale => Model::Ideogram,
            Mode::Flux2 | Mode::Flux2Edit => Model::Flux2,
            Mode::Klein | Mode::KleinEdit => Model::Klein,
            Mode::Qwen | Mode::QwenEdit | Mode::QwenUpscale => Model::Qwen,
        }
    }

    pub fn task(self) -> Task {
        match self {
            Mode::Edit | Mode::IdeogramEdit | Mode::Flux2Edit | Mode::KleinEdit | Mode::QwenEdit => Task::Edit,
            Mode::IdeogramUpscale | Mode::QwenUpscale => Task::Upscale,
            _ => Task::Create,
        }
    }

    pub fn of(model: Model, task: Task) -> Option<Mode> {
        Mode::ALL.into_iter().find(|m| m.model() == model && m.task() == task)
    }

    pub fn edits(self) -> bool {
        self.task() == Task::Edit
    }

    /// How many pictures it takes in.
    pub fn pictures(self) -> usize {
        match self {
            Mode::QwenEdit => 10,
            m if m.edits() => 2,
            _ => 1,
        }
    }

    /// Whether there are boxes to draw: a layout for MOSS and Ideogram, areas to change for Qwen's edits.
    pub fn has_boxes(self) -> bool {
        matches!(self, Mode::Moss | Mode::Ideogram | Mode::QwenEdit)
    }

    pub fn has_styles(self) -> bool {
        matches!(self, Mode::Krea | Mode::Moss | Mode::Flux2 | Mode::Klein | Mode::Qwen)
    }

    /// Whether the wording helpers for changing the medium of a picture apply.
    pub fn converts(self) -> bool {
        matches!(self, Mode::Flux2Edit | Mode::KleinEdit | Mode::QwenEdit)
    }

    /// Whether a CFG above 1 brings in a negative prompt. Flux 2 uses the number as its guidance,
    /// Ideogram has neither, and Krea 2's edit nodes write their own.
    pub fn takes_negative(self) -> bool {
        matches!(self, Mode::Krea | Mode::Moss | Mode::Klein | Mode::KleinEdit | Mode::Qwen | Mode::QwenEdit)
    }
}

/// The two versions of the Krea2Edit pack. One ComfyUI loads both under different node ids,
/// so each edit LoRA can only ever reach the version it was made for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditNodes {
    Legacy,
    V2,
}

impl EditNodes {
    pub fn version(self) -> &'static str {
        match self {
            EditNodes::Legacy => "v1.2.5",
            EditNodes::V2 => "v2.0.0",
        }
    }

    pub fn patch(self) -> &'static str {
        match self {
            EditNodes::Legacy => "Krea2EditModelPatchLegacy",
            EditNodes::V2 => "Krea2EditModelPatch",
        }
    }

    pub fn encode(self) -> &'static str {
        match self {
            EditNodes::Legacy => "Krea2EditGroundedEncodeLegacy",
            EditNodes::V2 => "Krea2EditGroundedEncode",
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

    pub fn nodes(self) -> EditNodes {
        match self {
            EditLora::Identity12 => EditNodes::Legacy,
            EditLora::Identity2 | EditLora::General2 => EditNodes::V2,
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
    /// Qwen: add the LoRA that stops the picture drifting.
    pub hold_still: bool,
    /// Qwen: keep the picture as it is and fill the space around it.
    pub extend: bool,
    /// Painted over the picture: these parts come back as they were.
    pub protect: Vec<Stroke>,
    /// The painted parts are the ones that may change, and everything else comes back.
    pub protect_rest: bool,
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
            hold_still: false,
            extend: false,
            protect: vec![],
            protect_rest: false,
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
    /// The exact noise levels a few-step model was trained at, where a scheduler has no way to make them.
    pub sigmas: Option<&'static str>,
    pub about: &'static str,
}

const KREA_TURBO: &str = "krea2_turbo_int8_convrot.safetensors";
const KREA_RAW: &str = "krea2_raw_int8_convrot.safetensors";
const MOSS_SFT: &str = "moss_image_sft_int8_convrot.safetensors";

const fn speed(steps: u32, cfg: f64, model: &'static str, lora: Option<&'static str>, about: &'static str) -> Speed {
    Speed { steps, cfg, sampler: "euler", model, lora, skip_layer: false, sigmas: None, about }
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
const IDEOGRAM_46: &str = "ideogram_4.6_int8_convrot.safetensors";
const FLUX2_DEV: &str = "flux2_dev_fp8mixed.safetensors";
const KLEIN_9B: &str = "flux-2-klein-9b-fp8.safetensors";
const KLEIN_BASE: &str = "flux-2-klein-base-9b-fp8.safetensors";
/// Applied to the text encoder while it writes a caption, and never while the picture is made.
pub const MAGIC_LORA: &str = "qwen3vl_8b_ideogram_4.6_magic_prompt_lora_bf16.safetensors";
pub const UPSCALE_LORA: &str = "ID4.6_Up_lora.safetensors";
/// Word for word what the upscale LoRA was trained on.
const UPSCALE_PROMPT: &str = "RSTRX. Restore this image to high quality: make it sharp, remove blur, noise and compression artifacts, and bring back natural fine detail and texture. Keep the content and colors unchanged.";

static IDEOGRAM: [Speed; 2] = [
    speed(3, 1.0, IDEOGRAM_46, Some("ideogram46_3steps_edmd_ladd_rank_64_lora_comfyui.safetensors"), "Quick. Say where things go, or it can mix two layouts"),
    speed(12, 1.0, IDEOGRAM_46, None, "Ideogram 4.6 as it ships"),
];
static UPSCALE: [Speed; 1] = [speed(12, 1.0, IDEOGRAM_46, None, "The steps the upscale LoRA was tested with")];
static FLUX2: [Speed; 2] = [
    speed(8, 4.0, FLUX2_DEV, Some("Flux2TurboComfyv2.safetensors"), "Flux 2 with the Turbo LoRA"),
    speed(20, 4.0, FLUX2_DEV, None, "Flux 2 at full length, slow on 24 GB"),
];
static KLEIN: [Speed; 2] = [
    speed(4, 1.0, KLEIN_9B, None, "Klein as it ships"),
    speed(20, 5.0, KLEIN_BASE, None, "Klein Base, uses the negative prompt"),
];
const QWEN_TURBO: &str = "qwen_image_2.1_turbo_int8_convrot.safetensors";
const QWEN_FULL: &str = "qwen_image_2.1_int8_convrot.safetensors";
pub const EXTEND_TURBO: &str = "p_q_image_2.1_outpaint_turbo_v0.2.safetensors";
pub const EXTEND_SIX: &str = "p_q_image_2.1_outpaint_6_steps_v0.2.safetensors";
pub const EXTEND_FULL: &str = "p_q_image_2.1_outpaint_base_v0.1.safetensors";
pub const HOLD_STILL_LORA: &str = "qwen-image-2.1-consistency.safetensors";
pub const RESTORE_LORA: &str = "qwen-image-2.1-restore.safetensors";
// The wording below is from Qwen's card, Comfy's template, and the cards of the Extend and Restore LoRAs.
const SEE_THROUGH: (&str, &str) = ("This is an RGBA image with transparency.", "The image has alpha channel and the background is transparent.");
const CUT_OUT: &str = "Remove the background, and output a PNG image";
const EXTEND_PROMPT: &str = "Outpaint the image: replace the solid gray areas with a seamless continuation of the scene, keeping the existing picture unchanged.";
const RESTORE_PROMPT: &str = "Restore the photo: remove blur, noise and compression artifacts and recover sharp, natural detail, keeping the same composition, people and colors.";
const RESTORE_PRINT_PROMPT: &str = "Restore the old photo: remove scratches, dust, fading and grain and recover sharp, natural detail and color, keeping the same composition and people.";

const fn qwen_six(lora: &'static str, about: &'static str) -> Speed {
    Speed { sigmas: Some("1.0, 0.961054, 0.918949, 0.769302, 0.545554, 0.222292, 0"), ..speed(6, 1.0, QWEN_FULL, Some(lora), about) }
}
const QWEN_EIGHT: Speed = Speed {
    sigmas: Some("1.0, 0.978453, 0.95418, 0.926626, 0.89508, 0.845148, 0.704534, 0.414568, 0"),
    ..speed(8, 1.0, QWEN_TURBO, None, "Turbo as Qwen ships it")
};
const QWEN_25: Speed = speed(25, 1.0, QWEN_FULL, None, "The full model. Raise CFG to use the negative prompt");
static QWEN: [Speed; 3] = [qwen_six("p_q_image_2.1_6_steps_upsampled_v0.2_comfyui_bf16.safetensors", "Fills out short prompts by itself, best at 1 MP"), QWEN_EIGHT, QWEN_25];
static QWEN_EDIT: [Speed; 3] = [qwen_six("p_q_image_2.1_6_steps_v0.2_comfyui_bf16.safetensors", "Quick, best at 1 MP with up to 3 images"), QWEN_EIGHT, QWEN_25];
static QWEN_RESTORE: [Speed; 2] = [QWEN_EIGHT, QWEN_25];
static EDIT: [Speed; 2] = [
    speed(8, 1.0, KREA_TURBO, None, "Turbo, right for most edits"),
    speed(20, 3.0, KREA_RAW, None, "Krea 2 Raw, better at removing things"),
];

pub fn speeds(mode: Mode) -> &'static [Speed] {
    match mode {
        Mode::Krea => &KREA,
        Mode::Moss => &MOSS,
        Mode::Edit => &EDIT,
        Mode::Ideogram | Mode::IdeogramEdit => &IDEOGRAM,
        Mode::IdeogramUpscale => &UPSCALE,
        Mode::Flux2 | Mode::Flux2Edit => &FLUX2,
        Mode::Klein | Mode::KleinEdit => &KLEIN,
        Mode::Qwen => &QWEN,
        Mode::QwenEdit => &QWEN_EDIT,
        Mode::QwenUpscale => &QWEN_RESTORE,
    }
}

fn default_speed(mode: Mode) -> &'static Speed {
    let steps = match mode.model() {
        Model::Ideogram => 12,
        Model::Klein => 4,
        _ => 8,
    };
    speeds(mode).iter().find(|s| s.steps == steps).expect("every mode has its default steps")
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoraUse {
    /// Name as ComfyUI lists it, relative to the loras folder.
    pub name: String,
    pub strength: f64,
    pub on: bool,
}

/// A picture in a slot. One with no path is a slot left open before a filled one, so the later ones keep their place.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
}

impl Source {
    pub fn is_empty(&self) -> bool {
        self.path.as_os_str().is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Upscale {
    pub strength: f64,
    pub megapixels: f64,
    /// Qwen: also take out the scratches and fading of an old print.
    pub old_print: bool,
}

impl Default for Upscale {
    fn default() -> Self {
        Self { strength: 1.0, megapixels: 4.0, old_print: false }
    }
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
    /// `None` uses the file that belongs to the mode.
    pub text_encoder: Option<String>,
    pub vae: Option<String>,
    pub speed_lora: Option<String>,
    /// A model picked by hand has its own Turbo merged in, so `speed_lora` is left out.
    pub own_turbo: bool,
    pub loras: Vec<LoraUse>,
    /// A name from `styles`. Empty for none.
    pub style: String,
    /// The conversion last picked from `styles`. Its wording is in the prompt, where it can be edited.
    pub convert: String,
    pub layout: Layout,
    pub edit: Edit,
    /// Edit: the image and any references. Elsewhere: the start image.
    pub sources: Vec<Source>,
    /// How far to move away from a start image; 1.0 ignores it.
    pub change: f64,
    /// Ideogram: have the model write its own full caption from the prompt.
    pub magic: bool,
    /// Ideogram edits: put back the pixels the edit did not touch.
    pub snapback: bool,
    pub upscale: Upscale,
    /// Qwen: a see-through background.
    pub transparent: bool,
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
            text_encoder: None,
            vae: None,
            speed_lora: None,
            own_turbo: false,
            loras: vec![],
            style: String::new(),
            convert: String::new(),
            layout: Layout::default(),
            edit: Edit::default(),
            sources: vec![],
            change: 0.6,
            magic: true,
            snapback: true,
            upscale: Upscale { megapixels: if mode == Mode::QwenUpscale { 2.0 } else { 4.0 }, ..Upscale::default() },
            transparent: false,
        };
        r.set_speed(default_speed(mode));
        r
    }

    pub fn set_speed(&mut self, s: &Speed) {
        self.steps = s.steps;
        self.cfg = s.cfg;
        self.sampler = s.sampler.into();
        self.scheduler = "simple".into();
        self.skip_layer = s.skip_layer;
        // bloom's own models follow the steps, since each is made for some of them. One picked by hand stays.
        if !self.hand_picked() {
            self.model = s.model.into();
        }
        self.speed_lora = s.lora.map(Into::into);
    }

    /// Whether the base model is one bloom does not bring itself.
    pub fn hand_picked(&self) -> bool {
        let file = self.model.rsplit('/').next().unwrap_or_default();
        !file.is_empty() && speeds(self.mode).iter().all(|k| k.model != file)
    }

    /// The few-step LoRA to load. bloom's own models always need it; one picked by hand can have it merged in.
    pub fn turbo_lora(&self) -> Option<&str> {
        self.speed_lora.as_deref().filter(|_| !(self.own_turbo && self.hand_picked()))
    }

    /// The bench flower this recipe came from, if it was not hand-tuned away from it.
    pub fn speed(&self) -> Option<usize> {
        speeds(self.mode).iter().position(|s| s.steps == self.steps && s.lora == self.speed_lora.as_deref())
    }

    /// The noise levels this recipe has to run at, unless it was tuned away from them or skips the first ones.
    pub fn sigmas(&self) -> Option<&'static str> {
        let whole = self.mode.task() != Task::Create || self.sources.is_empty();
        self.speed().filter(|_| whole).and_then(|n| speeds(self.mode)[n].sigmas)
    }

    /// The picture in a slot, if it has one.
    pub fn source(&self, slot: usize) -> Option<&Source> {
        self.sources.get(slot).filter(|s| !s.is_empty())
    }

    /// The pictures that get sent, in the order of their slots.
    pub fn given(&self) -> impl Iterator<Item = &Source> {
        self.sources.iter().filter(|s| !s.is_empty())
    }

    /// The first slot without a picture. Past the last one when all are full.
    pub fn free_slot(&self) -> usize {
        self.sources.iter().position(Source::is_empty).unwrap_or(self.sources.len())
    }

    /// The text the model reads: the plain prompt, or the layout JSON once there are boxes.
    pub fn model_prompt(&self) -> String {
        match self.mode {
            Mode::IdeogramUpscale => return UPSCALE_PROMPT.into(),
            Mode::QwenUpscale => return if self.upscale.old_print { RESTORE_PRINT_PROMPT } else { RESTORE_PROMPT }.into(),
            Mode::QwenEdit => return self.numbered(self.qwen_edit_prompt()),
            _ => {}
        }
        let look = styles::text(&self.style).filter(|_| self.mode.has_styles());
        let prompt = look.map_or_else(|| self.prompt.clone(), |look| styles::join(&self.prompt, look));
        if self.mode == Mode::Qwen && self.see_through() {
            return styles::join(&styles::join(SEE_THROUGH.0, &prompt), SEE_THROUGH.1);
        }
        if self.boxed() { self.layout_json(&prompt) } else { prompt }
    }

    fn qwen_edit_prompt(&self) -> String {
        let own = self.prompt.trim();
        if self.extends() {
            return if own.is_empty() { EXTEND_PROMPT.into() } else { format!("{EXTEND_PROMPT} Scene: {own}") };
        }
        let prompt = if self.marks() { self.layout.to_marks(own) } else { own.to_owned() };
        if self.see_through() { styles::join(&prompt, CUT_OUT) } else { prompt }
    }

    /// Qwen numbers only the pictures it gets, so after an open slot `<image3>` has to become `<image2>`.
    fn numbered(&self, mut text: String) -> String {
        let slots = (1..).zip(&self.sources).filter(|(_, s)| !s.is_empty()).map(|(slot, _)| slot);
        for (sent, slot) in (1..).zip(slots).filter(|(sent, slot): &(usize, usize)| sent != slot) {
            text = text.replace(&format!("<image{slot}>"), &format!("<image{sent}>"));
        }
        text
    }

    /// Whether the wording names a slot that was left open. Its number would go to the next picture.
    fn names_open_slot(&self) -> bool {
        if self.mode != Mode::QwenEdit {
            return false;
        }
        let text = self.qwen_edit_prompt();
        (1..).zip(&self.sources).any(|(slot, s): (usize, _)| s.is_empty() && text.contains(&format!("<image{slot}>")))
    }

    /// The boxes in the format of the open model.
    pub fn layout_json(&self, caption: &str) -> String {
        match self.mode.model() {
            Model::Ideogram => self.layout.to_ideogram(caption, self.width, self.height),
            _ => self.layout.to_json(caption, self.width, self.height),
        }
    }

    pub fn model_negative(&self) -> String {
        // MOSS's own guide asks for these; the other models' guides do not.
        if self.mode != Mode::Moss || styles::text(&self.style).is_none() {
            self.negative.clone()
        } else if self.negative.trim().is_empty() {
            styles::NEGATIVE.into()
        } else {
            format!("{}, {}", self.negative.trim(), styles::NEGATIVE)
        }
    }

    /// Whether the prompt goes in as a layout.
    pub fn boxed(&self) -> bool {
        self.mode.has_boxes() && !self.mode.edits() && self.layout.has_boxes()
    }

    /// Whether the first picture goes in with areas outlined. They are drawn on its own shape, so only then.
    pub fn marks(&self) -> bool {
        self.mode == Mode::QwenEdit && self.edit.match_source && self.layout.has_boxes()
    }

    /// Whether the result keeps its transparency. Everything else comes out opaque.
    pub fn see_through(&self) -> bool {
        self.transparent && matches!(self.mode, Mode::Qwen | Mode::QwenEdit) && !self.extends()
    }

    /// Whether painted parts of the picture are put back afterwards. They only line up when the result has its shape.
    pub fn protects(&self) -> bool {
        self.mode.edits() && self.edit.match_source && !self.edit.protect.is_empty() && !self.see_through()
    }

    /// Whether new space is added around the picture.
    pub fn extends(&self) -> bool {
        self.mode == Mode::QwenEdit && self.edit.extend && !self.edit.match_source
    }

    /// The size of the picture inside the larger canvas. It shrinks to fit, and is never enlarged.
    pub fn inset(&self) -> Option<(u32, u32)> {
        let src = self.source(0).filter(|_| self.extends())?;
        let (w, h) = (src.width.max(1) as f64, src.height.max(1) as f64);
        let scale = (self.width as f64 / w).min(self.height as f64 / h).min(1.0);
        let side = |v: f64, most: u32| ((v * scale).round() as u32).clamp(1, most);
        Some((side(w, self.width), side(h, self.height)))
    }

    /// How much of the larger canvas the picture fills, from 0 to 1.
    pub fn filled(&self) -> Option<f64> {
        self.inset().map(|(w, h)| (w * h) as f64 / (self.width * self.height).max(1) as f64)
    }

    /// The LoRA this task cannot do without, by the start of its file name.
    pub fn task_lora(&self) -> Option<&'static str> {
        match self.mode {
            Mode::Edit => Some(self.edit.lora.stem()),
            Mode::IdeogramUpscale => Some(UPSCALE_LORA),
            Mode::QwenUpscale => Some(RESTORE_LORA),
            // One for each way to run the model, because each was trained on that one.
            Mode::QwenEdit if self.extends() => Some(match self.speed_lora {
                Some(_) => EXTEND_SIX,
                // A model picked by hand can be a Turbo without saying so in its name. Its steps say it.
                None if self.steps <= 8 || self.model.to_lowercase().contains("turbo") => EXTEND_TURBO,
                None => EXTEND_FULL,
            }),
            Mode::QwenEdit if self.edit.hold_still => Some(HOLD_STILL_LORA),
            _ => None,
        }
    }

    /// Whether Ideogram writes the caption. It drops box positions, so boxes go in as they are.
    pub fn writes_caption(&self) -> bool {
        self.magic && matches!(self.mode, Mode::Ideogram | Mode::IdeogramEdit) && !self.boxed()
    }

    /// Untouched areas only line up with the picture when the edit has its shape.
    pub fn snaps_back(&self) -> bool {
        self.mode == Mode::IdeogramEdit && self.snapback && self.edit.match_source
    }

    /// Gives the output the shape of the first picture, where this mode follows it.
    pub fn follow_source(&mut self) {
        let Some(src) = self.source(0) else { return };
        (self.width, self.height) = match self.mode {
            Mode::IdeogramUpscale => size_up(src, self.upscale.megapixels, 16),
            Mode::QwenUpscale => size_up(src, self.upscale.megapixels, 32),
            // Ideogram and Qwen read their references in tiles of 32 pixels.
            Mode::IdeogramEdit | Mode::QwenEdit if self.edit.match_source => fit(src, 2.0, 32, 256),
            Mode::QwenEdit => (self.width / 32 * 32, self.height / 32 * 32),
            m if m.edits() && self.edit.match_source => size_like(src),
            _ => return,
        };
    }

    /// What is missing before this can run, in words for the bench.
    pub fn blocker(&self) -> Option<&'static str> {
        match self.mode.task() {
            Task::Upscale => self.source(0).is_none().then_some("Add an image to upscale first"),
            Task::Edit if self.source(0).is_none() => Some("Add an image to edit first"),
            Task::Edit if self.names_open_slot() => Some("The prompt names an image whose slot is empty. Fill it, or change the prompt"),
            // The Extend LoRAs were made for pictures that fill up to nine tenths.
            Task::Edit if self.extends() => self.filled().is_some_and(|f| f > 0.9).then_some("Pick another shape or a larger size first, to make room"),
            Task::Edit if !self.prompt.trim().is_empty() => None,
            Task::Edit if self.marks() => self.layout.unsaid().then_some("Say what to change in each area first"),
            Task::Edit => (!self.see_through()).then_some("Say what to change first"),
            Task::Create => (self.prompt.trim().is_empty() && !self.boxed()).then_some("Write a prompt first"),
        }
    }
}

/// Nearest size with this shape and area whose sides are multiples of 16.
pub fn size_for(aspect: f64, megapixels: f64) -> (u32, u32) {
    let area = megapixels * MP;
    let snap = |v: f64| ((v / 16.0).round() as u32).max(16) * 16;
    (snap((area * aspect).sqrt()), snap((area / aspect).sqrt()))
}

const MP: f64 = 1024.0 * 1024.0;

/// The picture's own size, held at or under `megapixels`, with sides that are multiples of `step`.
pub fn fit(src: &Source, megapixels: f64, step: u32, least: u32) -> (u32, u32) {
    let (w, h) = (src.width.max(1) as f64, src.height.max(1) as f64);
    let scale = (megapixels * MP / (w * h)).sqrt().min(1.0);
    let snap = |v: f64| ((v * scale) as u32 / step * step).max(least);
    (snap(w), snap(h))
}

/// An edit's output size when it should match its source, held at or under 2 MP.
pub fn size_like(src: &Source) -> (u32, u32) {
    fit(src, 2.0, 16, 256)
}

/// An upscale's output size. Pictures come in at 2 MP or less, so every choice is larger.
fn size_up(src: &Source, megapixels: f64, step: u32) -> (u32, u32) {
    let (w, h) = (src.width.max(1) as f64, src.height.max(1) as f64);
    let scale = (megapixels * MP / (w * h)).sqrt();
    let snap = |v: f64| ((v * scale) as u32 / step * step).max(256);
    (snap(w), snap(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipes_from_before_the_newer_models_still_open() {
        let old = r#"{"mode":"edit","prompt":"add a hat","steps":8,"cfg":1.0,"sources":[]}"#;
        let r: Recipe = serde_json::from_str(old).unwrap();
        assert_eq!((r.mode, r.prompt.as_str(), r.magic, r.snapback), (Mode::Edit, "add a hat", true, true));
        assert_eq!((Mode::ALL[0], Mode::ALL[1], Mode::ALL[2]), (Mode::Krea, Mode::Moss, Mode::Edit), "saved by number");
        for m in Mode::ALL {
            let r = Recipe::new(m);
            assert_eq!(serde_json::from_str::<Recipe>(&serde_json::to_string(&r).unwrap()).unwrap(), r);
            assert_eq!(Mode::of(m.model(), m.task()), Some(m));
        }
        assert_eq!(Mode::KleinEdit as usize, 9, "the newer ones come after it");
        let mut klein = serde_json::to_value(Recipe::new(Mode::KleinEdit)).unwrap();
        klein.as_object_mut().unwrap().remove("transparent");
        for (part, key) in [("edit", "hold_still"), ("edit", "extend"), ("upscale", "old_print")] {
            klein[part].as_object_mut().unwrap().remove(key).unwrap();
        }
        assert_eq!(serde_json::from_value::<Recipe>(klein).unwrap(), Recipe::new(Mode::KleinEdit));
    }

    #[test]
    fn output_follows_the_picture_where_it_should() {
        let with = |mode, width, height| {
            let mut r = Recipe { sources: vec![Source { path: "a.png".into(), width, height }], ..Recipe::new(mode) };
            r.follow_source();
            (r.width, r.height)
        };
        assert_eq!(with(Mode::KleinEdit, 1000, 700), (992, 688));
        assert_eq!(with(Mode::IdeogramEdit, 1000, 700), (992, 672));
        assert_eq!(with(Mode::Klein, 1000, 700), (1024, 1024), "a start image leaves the size alone");
        assert_eq!(with(Mode::QwenEdit, 1000, 700), (992, 672));
        let (w, h) = with(Mode::IdeogramUpscale, 640, 480);
        assert!((w * h) as f64 > 3.9 * MP && (w * h) as f64 <= 4.0 * MP && w % 16 == 0 && h % 16 == 0, "{w} × {h}");
    }

    #[test]
    fn an_open_slot_moves_no_picture_and_names_the_right_ones() {
        let picture = |n: u32| Source { path: format!("{n}.png").into(), width: 256 * n, height: 256 };
        let mut r = Recipe { prompt: "Put <image3> on <image1>, lit like <image4>".into(), ..Recipe::new(Mode::QwenEdit) };
        r.sources = vec![picture(1), Source::default(), picture(3), picture(4)];
        assert_eq!((r.free_slot(), r.source(1), r.source(2), r.given().count()), (1, None, Some(&picture(3)), 3));
        assert_eq!((r.model_prompt().as_str(), r.blocker()), ("Put <image2> on <image1>, lit like <image3>", None));
        r.prompt.push_str(" and <image2>");
        assert!(r.blocker().unwrap().contains("slot is empty"));
        r.sources[1] = picture(2);
        assert_eq!((r.free_slot(), r.blocker(), r.model_prompt()), (4, None, r.prompt.clone()));

        r.sources[0] = Source::default();
        let was = (r.width, r.height);
        r.follow_source();
        assert_eq!((r.free_slot(), r.blocker(), (r.width, r.height)), (0, Some("Add an image to edit first"), was));
        assert_eq!(serde_json::from_str::<Recipe>(&serde_json::to_string(&r).unwrap()).unwrap(), r);
    }

    #[test]
    fn qwen_edits_say_what_is_missing() {
        let picture = Source { path: "a.png".into(), width: 1000, height: 1000 };
        let r = Recipe { sources: vec![picture], ..Recipe::new(Mode::QwenEdit) };
        assert!(r.blocker().is_some());
        assert_eq!(Recipe { transparent: true, ..r.clone() }.blocker(), None);

        let mut marked = r.clone();
        marked.layout.items = vec![Default::default(); 2];
        marked.layout.items[0].caption = "a hat".into();
        assert!(marked.marks() && !marked.boxed() && marked.blocker().unwrap().contains("each area"));
        marked.layout.items[1].hidden = true;
        assert_eq!(marked.blocker(), None);
        marked.edit.match_source = false;
        assert!(!marked.marks() && marked.model_prompt().is_empty(), "areas belong to the picture's own shape");

        let mut wide = r;
        (wide.edit.extend, wide.edit.match_source) = (true, false);
        (wide.width, wide.height) = (992, 992);
        assert!(wide.blocker().unwrap().contains("make room"));
        (wide.sources[0].width, wide.sources[0].height, wide.width, wide.height) = (800, 600, 800, 576);
        assert!(wide.blocker().unwrap().contains("make room"), "the sliver left by rounding is not room");
        (wide.sources[0].width, wide.sources[0].height) = (1000, 1000);
        (wide.width, wide.height) = (1024, 512);
        assert_eq!((wide.inset(), wide.filled(), wide.blocker()), (Some((512, 512)), Some(0.5), None));
        (wide.width, wide.height) = (2048, 1024);
        assert_eq!(wide.inset(), Some((1000, 1000)), "never enlarged");
    }

    #[test]
    fn edits_start_on_the_legacy_nodes_and_v2_loras_leave_them() {
        assert_eq!(Recipe::new(Mode::Edit).edit.lora.nodes(), EditNodes::Legacy);
        assert_eq!(EditLora::Identity2.nodes(), EditNodes::V2);
        assert_eq!(EditLora::General2.nodes(), EditNodes::V2);
    }

    #[test]
    fn styles_reach_the_modes_that_have_them_and_in_the_right_place() {
        let mut r = Recipe { prompt: "a fox in snow".into(), style: "Macro photo".into(), ..Recipe::new(Mode::Moss) };
        assert!(r.model_prompt().starts_with("a fox in snow. A macro photograph"));
        assert_eq!(r.model_negative(), styles::NEGATIVE);
        r.layout.items.push(Default::default());
        let json: serde_json::Value = serde_json::from_str(&r.model_prompt()).unwrap();
        assert!(json["summary"]["caption"].as_str().unwrap().contains("macro photograph"));
        r.style = "no longer here".into();
        assert!(!r.model_prompt().contains("macro") && r.model_negative().is_empty());
        let mut krea = Recipe { style: "Macro photo".into(), mode: Mode::Krea, ..r };
        assert!(krea.model_prompt().starts_with("a fox in snow. A macro photograph") && krea.model_negative().is_empty());
        krea.mode = Mode::Edit;
        assert_eq!(krea.model_prompt(), "a fox in snow");
        assert_eq!(styles::join("says \"HI\"", "B."), "says \"HI\" B.");
        assert_eq!(styles::join(" ", "B."), "B.");
    }

    #[test]
    fn a_model_picked_by_hand_survives_a_change_of_steps() {
        let mut r = Recipe::new(Mode::Krea);
        r.model = format!("Krea2/{KREA_TURBO}");
        r.set_speed(&KREA[3]);
        assert_eq!(r.model, KREA_RAW);
        r.model = "my_finetune.safetensors".into();
        r.set_speed(&KREA[1]);
        assert_eq!((r.model.as_str(), r.steps), ("my_finetune.safetensors", 4));
    }

    #[test]
    fn recipes_saved_before_these_choices_still_load() {
        let mut old = serde_json::to_value(Recipe::new(Mode::Moss)).unwrap();
        ["text_encoder", "vae", "style"].iter().for_each(|k| drop(old.as_object_mut().unwrap().remove(*k)));
        assert_eq!(serde_json::from_value::<Recipe>(old).unwrap(), Recipe::new(Mode::Moss));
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
