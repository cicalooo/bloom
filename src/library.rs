//! What is on disk, and which model family each file belongs to.
use crate::graph::Files;
use crate::recipe::{EXTEND_FULL, EXTEND_SIX, EXTEND_TURBO, HOLD_STILL_LORA, MAGIC_LORA, Mode, Model, RESTORE_LORA, Recipe};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Folder {
    Models,
    TextEncoders,
    Vae,
    Loras,
}

impl Folder {
    pub const ALL: [Folder; 4] = [Folder::Models, Folder::TextEncoders, Folder::Vae, Folder::Loras];

    pub fn title(self) -> &'static str {
        match self {
            Folder::Models => "models",
            Folder::TextEncoders => "CLIP",
            Folder::Vae => "VAE",
            Folder::Loras => "LoRAs",
        }
    }

    /// First name is where bloom writes; the rest are older ComfyUI names it also reads.
    pub fn dirs(self) -> &'static [&'static str] {
        match self {
            Folder::Models => &["diffusion_models", "unet"],
            Folder::TextEncoders => &["text_encoders", "clip"],
            Folder::Vae => &["vae"],
            Folder::Loras => &["loras"],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoraRole {
    Style,
    /// Few-step adapters; the step flowers manage these.
    Speed,
    /// What a task cannot do without: edit adapters, the upscaler, the caption writer. Their benches manage these.
    Edit,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub folder: Folder,
    /// Relative to its folder, the way ComfyUI lists it.
    pub name: String,
    pub path: PathBuf,
    /// `None` when bloom can't tell, or it belongs to a model bloom doesn't run.
    pub family: Option<Model>,
    pub role: LoraRole,
    pub bytes: u64,
}

impl Entry {
    pub fn file_name(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }

    /// What to know before using this with `ours`. Nothing if it was made for it.
    pub fn made_for(&self, ours: Model) -> Option<String> {
        match self.family {
            Some(m) if m == ours => None,
            Some(m) => Some(format!("Made for {}", m.title())),
            None => Some("May not fit this model".into()),
        }
    }

    pub fn title(&self) -> &str {
        self.file_name().trim_end_matches(".safetensors")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Library {
    pub entries: Vec<Entry>,
}

impl Library {
    pub fn scan(roots: &[PathBuf]) -> Library {
        let mut entries = vec![];
        for root in roots {
            for folder in Folder::ALL {
                for dir in folder.dirs() {
                    let base = root.join(dir);
                    walk(&base, 0, &mut |path| {
                        // A file still being copied is not there yet.
                        let Some((header, bytes)) = whole(path) else { return };
                        let name = path.strip_prefix(&base).unwrap_or(path).to_string_lossy().into_owned();
                        let (family, role) = (family(&header), role(&name));
                        entries.push(Entry { folder, name, path: path.into(), family, role, bytes });
                    });
                }
            }
        }
        entries.sort_by_cached_key(|e| e.title().to_lowercase());
        Library { entries }
    }

    pub fn find(&self, folder: Folder, file_name: &str) -> Option<&Entry> {
        let by = |fits: &dyn Fn(&Entry) -> bool| self.entries.iter().find(|e| e.folder == folder && fits(e));
        // The exact name first: a subfolder can hold another file called the same.
        by(&|e| e.name == file_name).or_else(|| by(&|e| e.file_name() == file_name))
    }

    /// Every file in a folder. Nothing is held back, since a guess about what fits can be wrong; those that fit go first.
    pub fn files(&self, folder: Folder, model: Model) -> Vec<&Entry> {
        let mut all: Vec<&Entry> = self.entries.iter().filter(|e| e.folder == folder).collect();
        all.sort_by_key(|e| e.family != Some(model));
        all
    }

    /// The text encoder or VAE a model uses unless told otherwise. Any precision of the right encoder
    /// will do, and with none on disk this is the one bloom downloads.
    pub fn default_file(&self, folder: Folder, model: Model) -> String {
        let (wanted, stem) = match folder {
            Folder::TextEncoders => (model.text_encoder(), model.text_encoder_stem()),
            _ => (model.vae(), model.vae()),
        };
        let other = || self.entries.iter().find(|e| e.folder == folder && e.file_name().starts_with(stem));
        self.find(folder, wanted).or_else(other).map_or_else(|| wanted.to_owned(), |e| e.name.clone())
    }

    /// The default first, then everything else in that folder.
    pub fn choices(&self, folder: Folder, model: Model) -> Vec<String> {
        let own = self.default_file(folder, model);
        let rest = self.entries.iter().filter(|e| e.folder == folder && e.name != own).map(|e| e.name.clone());
        std::iter::once(own.clone()).chain(rest).collect()
    }

    /// The files a recipe needs, or the names of those that are missing.
    pub fn resolve(&self, r: &Recipe) -> Result<Files, Vec<String>> {
        let mut missing = vec![];
        let mut get = |folder, name: &str| match self.find(folder, name) {
            Some(e) => e.name.clone(),
            None => {
                missing.push(name.to_owned());
                String::new()
            }
        };
        let model = get(Folder::Models, &r.model);
        let mut part = |folder, chosen: &Option<String>| match chosen {
            Some(name) => get(folder, name),
            None => get(folder, &self.default_file(folder, r.mode.model())),
        };
        let text_encoder = part(Folder::TextEncoders, &r.text_encoder);
        let vae = part(Folder::Vae, &r.vae);
        let speed_lora = r.turbo_lora().map(|n| get(Folder::Loras, n));
        for l in r.loras.iter().filter(|l| l.on) {
            get(Folder::Loras, &l.name);
        }
        let magic_lora = r.writes_caption().then(|| get(Folder::Loras, MAGIC_LORA));
        let edit_lora = match r.mode {
            // Krea 2's edit adapters come in several ranks, and any of them will do.
            Mode::Edit => r.task_lora().map(|stem| {
                let found = self.entries.iter().find(|e| e.folder == Folder::Loras && r.edit.lora.matches(e.file_name()));
                if found.is_none() {
                    missing.push(format!("{stem}.safetensors"));
                }
                found.map(|e| e.name.clone()).unwrap_or_default()
            }),
            _ => r.task_lora().map(|n| get(Folder::Loras, n)),
        };
        if missing.is_empty() {
            Ok(Files { model, text_encoder, vae, speed_lora, edit_lora, magic_lora, keep: None })
        } else {
            Err(missing)
        }
    }
}

/// The library as of the last look. Reading every header takes a while, so that is done again only after a change.
#[derive(Default)]
pub struct Known {
    seen: Vec<(PathBuf, u64, Option<SystemTime>)>,
    library: Library,
}

impl Known {
    pub fn look(&mut self, roots: &[PathBuf]) -> &Library {
        let now = snapshot(roots);
        if now != self.seen {
            (self.seen, self.library) = (now, Library::scan(roots));
        }
        &self.library
    }
}

fn walk(dir: &Path, depth: usize, found: &mut impl FnMut(&Path)) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for path in read.flatten().map(|e| e.path()) {
        if path.is_dir() {
            // Deep enough for any sane library, shallow enough that a symlink loop ends.
            if depth < 4 {
                walk(&path, depth + 1, found);
            }
        } else if path.extension().is_some_and(|e| e == "safetensors") {
            found(&path);
        }
    }
}

/// Every model file with its size and time, cheap enough to ask for every few seconds.
/// Watching beats file events here: it also works on network drives and through symlinks.
pub fn snapshot(roots: &[PathBuf]) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    let mut seen = vec![];
    for dir in roots.iter().flat_map(|r| Folder::ALL.iter().flat_map(|f| f.dirs()).map(|d| r.join(d))) {
        walk(&dir, 0, &mut |path| {
            if let Ok(m) = path.metadata() {
                seen.push((path.into(), m.len(), m.modified().ok()));
            }
        });
    }
    seen.sort();
    seen
}

/// The header and size of a file that is as long as its header says.
fn whole(path: &Path) -> Option<(Map<String, Value>, u64)> {
    let mut len = [0; 8];
    std::fs::File::open(path).ok()?.read_exact(&mut len).ok()?;
    let header = header(path).ok()?;
    let bytes = path.metadata().ok()?.len();
    let end = header.values().filter_map(|t| t["data_offsets"][1].as_u64()).max().unwrap_or(0);
    (bytes >= 8 + u64::from_le_bytes(len) + end).then_some((header, bytes))
}

/// The JSON header of a safetensors file; the weights are never read.
pub fn header(path: &Path) -> Result<Map<String, Value>> {
    let mut f = std::fs::File::open(path)?;
    let mut len = [0; 8];
    f.read_exact(&mut len).context("This file is empty or cut short")?;
    let len = u64::from_le_bytes(len);
    ensure!(len < 100 << 20, "This is not a safetensors file");
    let mut json = vec![0; len as usize];
    f.read_exact(&mut json).context("This file is cut short")?;
    serde_json::from_slice(&json).context("This is not a safetensors file")
}

fn is_lora(header: &Map<String, Value>) -> bool {
    header.keys().any(|k| [".lora_", "lora_down", "lora_A", ".lora.down", ".lokr_"].iter().any(|s| k.contains(s)))
}

/// Same tells ComfyUI's own model detection uses, plus the layer names and widths LoRAs carry.
fn family(header: &Map<String, Value>) -> Option<Model> {
    let has = |s: &str| header.keys().any(|k| k.contains(s));
    if has("txtfusion.") || has(".attn.gate") || has(".ff.gate") {
        Some(Model::Krea)
    } else if has("shared_block_modulation") || has("layers.0.proj.") {
        Some(Model::Moss)
    } else if has("ref_latent_proj") || (is_lora(header) && width(header, &[".attention.qkv.", ".attention.to_q."]) == Some(4608)) {
        // Ideogram 4.0 has the same layers without the reference input, and can't edit.
        Some(Model::Ideogram)
    } else if has(".img_mlp.gate_") {
        Some(Model::Qwen)
    } else {
        // Flux 1, Klein 4B and the first Qwen Image share these names too, and are 3072 wide.
        match width(header, &[".linear1.", ".img_attn.qkv.", ".attn.to_q."]) {
            Some(6144) => Some(Model::Flux2),
            // As wide as Klein, which has 8 blocks and 24 single ones where Qwen has 32 of one kind.
            Some(4096) if has("transformer_blocks.31.") => Some(Model::Qwen),
            Some(4096) => Some(Model::Klein),
            _ => None,
        }
    }
}

/// How many values the first of these layers reads, from its own weight or from the LoRA half that sees its input.
fn width(header: &Map<String, Value>, layers: &[&str]) -> Option<u64> {
    let reads = |t: &Value| t["shape"][1].as_u64();
    header.iter().filter(|(k, _)| layers.iter().any(|l| k.contains(l))).find_map(|(k, t)| {
        if let Some(layer) = k.strip_suffix("lokr_w2") {
            return Some(reads(t)? * reads(header.get(&format!("{layer}lokr_w1"))?)?);
        }
        let output_half = ["lora_B", "lora_up", "lora.up"].iter().any(|s| k.contains(s));
        (k.ends_with("weight") && !output_half).then(|| reads(t)).flatten()
    })
}

fn role(name: &str) -> LoraRole {
    if [EXTEND_TURBO, EXTEND_SIX, EXTEND_FULL, HOLD_STILL_LORA, RESTORE_LORA].iter().any(|own| name.ends_with(own)) {
        return LoraRole::Edit;
    }
    let n = name.to_lowercase();
    // "4step", "8-steps": a bare "step" would also catch style names such as "footsteps".
    let counted = n.match_indices("step").any(|(i, _)| n[..i].trim_end_matches(['-', '_', ' ']).ends_with(|c: char| c.is_ascii_digit()));
    if counted || ["dmd", "distill", "turbo_lora", "turbo-lora", "flux2turbo"].iter().any(|s| n.contains(s)) {
        LoraRole::Speed
    } else if n.contains("identity_edit") || n.contains("general_edit") || n.contains("edit_lora") || n.contains("magic_prompt") || n.contains("id4.6_up_lora") {
        LoraRole::Edit
    } else {
        LoraRole::Style
    }
}

/// Copies a dropped model file into the library, choosing its folder from its contents.
pub fn import(path: &Path) -> Result<Folder> {
    let h = header(path)?;
    let has = |s: &str| h.keys().any(|k| k.contains(s));
    let folder = if is_lora(&h) {
        Folder::Loras
    } else if family(&h).is_some() {
        Folder::Models
    } else if has("decoder.") && has("encoder.") && !has("model.layers.") {
        Folder::Vae
    } else {
        ensure!(has("model.layers.") || has("embed_tokens"), "bloom can't tell what kind of model this is");
        Folder::TextEncoders
    };
    let dir = crate::paths::models().join(folder.dirs()[0]);
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(path.file_name().context("This file has no name")?);
    ensure!(!dest.exists(), "{} is already in your library", dest.file_name().unwrap().to_string_lossy());
    let part = dest.with_extension("part");
    let copied = std::fs::copy(path, &part).and_then(|_| std::fs::rename(&part, &dest));
    if copied.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    copied?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(k: &[&str]) -> Map<String, Value> {
        k.iter().map(|k| (k.to_string(), Value::Null)).collect()
    }

    #[test]
    fn families_from_real_key_names() {
        for k in ["transformer.transformer_blocks.19.ff.gate.lora_A.weight", "diffusion_model.blocks.0.attn.gate.lora_down.weight", "txtfusion.projector.weight"] {
            assert_eq!(family(&keys(&[k])), Some(Model::Krea), "{k}");
        }
        for k in ["diffusion_model.layers.0.proj.ffn_down.alpha", "layers.0.proj.ffn_down.lora_A", "shared_block_modulation.weight"] {
            assert_eq!(family(&keys(&[k])), Some(Model::Moss), "{k}");
        }
        assert_eq!(family(&keys(&["model.layers.0.self_attn.q_proj.weight"])), None);
    }

    /// Names and shapes read from the published files.
    #[test]
    fn newer_families_are_told_apart_by_width() {
        let of = |tensors: &[(&str, [u64; 2])]| family(&tensors.iter().map(|(k, s)| (k.to_string(), serde_json::json!({ "shape": s }))).collect());
        assert_eq!(of(&[("single_blocks.0.linear1.weight", [55296, 6144])]), Some(Model::Flux2));
        assert_eq!(of(&[("single_blocks.0.linear1.weight", [36864, 4096])]), Some(Model::Klein));
        assert_eq!(of(&[("single_blocks.0.linear1.weight", [21504, 3072])]), None, "Flux 1");
        assert_eq!(of(&[("diffusion_model.single_blocks.0.linear1.lora_B.weight", [55296, 256]), ("diffusion_model.single_blocks.0.linear1.lora_A.weight", [256, 6144])]), Some(Model::Flux2));
        assert_eq!(of(&[("diffusion_model.double_blocks.0.img_attn.qkv.lora_A.weight", [32, 4096])]), Some(Model::Klein));
        let lokr = [("diffusion_model.double_blocks.0.img_attn.qkv.lokr_w1", [4, 4]), ("diffusion_model.double_blocks.0.img_attn.qkv.lokr_w2", [3072, 1024])];
        assert_eq!(of(&lokr), Some(Model::Klein));
        assert!(is_lora(&keys(&[lokr[0].0])), "a LoKr goes with the LoRAs");
        assert_eq!(of(&[("ref_latent_proj.weight", [4608, 512]), ("layers.0.attention.qkv.weight", [13824, 4608])]), Some(Model::Ideogram));
        assert_eq!(of(&[("layers.0.attention.qkv.weight", [13824, 4608])]), None, "Ideogram 4.0");
        assert_eq!(of(&[("diffusion_model.layers.18.attention.qkv.lora_A.weight", [32, 4608])]), Some(Model::Ideogram));
        assert_eq!(of(&[("transformer.layers.0.attention.to_q.lora_A.weight", [32, 4608])]), Some(Model::Ideogram));

        // Qwen Image 2.1 is as wide as Klein.
        assert_eq!(of(&[("transformer_blocks.0.attn.to_q.weight", [4096, 4096]), ("transformer_blocks.0.img_mlp.gate_up.weight", [24576, 4096])]), Some(Model::Qwen));
        assert_eq!(of(&[("diffusion_model.transformer_blocks.0.attn.to_q.lora_A.weight", [32, 4096]), ("diffusion_model.transformer_blocks.0.img_mlp.gate_layer.lora_A.weight", [32, 4096])]), Some(Model::Qwen));
        let attention_only = [("transformer_blocks.31.attn.to_q.lora.up.weight", [4096, 64]), ("transformer_blocks.31.attn.to_q.lora.down.weight", [64, 4096])];
        assert_eq!(of(&attention_only), Some(Model::Qwen));
        assert!(is_lora(&keys(&[attention_only[1].0])));
        assert_eq!(of(&[("transformer.single_transformer_blocks.23.attn.to_q.lora_A.weight", [32, 4096]), ("transformer.transformer_blocks.7.attn.to_q.lora_A.weight", [32, 4096])]), Some(Model::Klein));
        assert_eq!(of(&[("transformer_blocks.31.attn.to_q.lora_A.weight", [16, 3072]), ("transformer_blocks.31.img_mlp.net.2.lora_A.weight", [16, 12288])]), None, "the first Qwen Image");
    }

    #[test]
    fn speed_and_edit_loras_are_told_apart_from_styles() {
        assert_eq!(role("krea2_turbo_4step_rank_64_lora_comfyui.safetensors"), LoraRole::Speed);
        assert_eq!(role("opd-priming-8-steps-dmd-lora_cfg-static_46000.safetensors"), LoraRole::Speed);
        assert_eq!(role("Krea2/krea2_identity_edit_v1_2_r64.safetensors"), LoraRole::Edit);
        assert_eq!(role("Flux2TurboComfyv2.safetensors"), LoraRole::Speed);
        assert_eq!(role("ideogram46_3steps_edmd_ladd_rank_64_lora_comfyui.safetensors"), LoraRole::Speed);
        assert_eq!((role(MAGIC_LORA), role(crate::recipe::UPSCALE_LORA)), (LoraRole::Edit, LoraRole::Edit));
        for own in [EXTEND_TURBO, EXTEND_SIX, EXTEND_FULL, HOLD_STILL_LORA, RESTORE_LORA] {
            assert_eq!(role(&format!("Qwen/{own}")), LoraRole::Edit);
        }
        assert_eq!(role("p_q_image_2.1_6_steps_v0.2_comfyui_bf16.safetensors"), LoraRole::Speed);
        for model in [Model::Klein, Model::Qwen] {
            assert_eq!(role(crate::styles::real_lora(model).unwrap().0), LoraRole::Style);
        }
        assert_eq!(role("krea2_darkbrush.safetensors"), LoraRole::Style);
        assert_eq!(role("footsteps_in_snow.safetensors"), LoraRole::Style);
    }

    #[test]
    fn half_copied_files_wait_and_other_encoders_and_vaes_can_be_picked() {
        let root = std::env::temp_dir().join(format!("bloom-pick-{}", std::process::id()));
        let roots = std::slice::from_ref(&root);
        let put = |rel: &str, body: usize| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let json = br#"{"decoder.x":{"data_offsets":[0,64]}}"#;
            std::fs::write(p, [&(json.len() as u64).to_le_bytes()[..], json, &vec![0; body]].concat()).unwrap();
        };
        put("vae/mine.safetensors", 10);
        let before = snapshot(roots);
        let mut known = Known::default();
        assert_eq!(known.look(roots).entries.len(), 0);
        assert_eq!((before.len(), Library::scan(roots).entries.len()), (1, 0));
        put("vae/mine.safetensors", 64);
        put("vae/flux2-vae_small.safetensors", 64);
        put("vae/qwen_image_vae.safetensors", 64);
        put("clip/qwen3.5_9b_fp8.safetensors", 64);
        assert_ne!(before, snapshot(roots));
        put("vae/other/mine.safetensors", 64);
        let lib = known.look(roots).clone();
        assert_eq!(lib.entries.len(), Library::scan(roots).entries.len(), "new files are noticed");
        for name in ["mine.safetensors", "other/mine.safetensors"] {
            assert_eq!(lib.find(Folder::Vae, name).unwrap().name, name, "two files with one name");
        }
        std::fs::remove_dir_all(root.join("vae/other")).unwrap();
        let lib = known.look(roots).clone();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(lib.choices(Folder::Vae, Model::Moss), ["flux2-vae_small.safetensors", "mine.safetensors", "qwen_image_vae.safetensors"]);
        assert_eq!(lib.choices(Folder::Vae, Model::Flux2), ["flux2-vae.safetensors", "flux2-vae_small.safetensors", "mine.safetensors", "qwen_image_vae.safetensors"]);
        assert_eq!(lib.choices(Folder::Vae, Model::Krea), ["qwen_image_vae.safetensors", "flux2-vae_small.safetensors", "mine.safetensors"]);
        assert_eq!(lib.default_file(Folder::TextEncoders, Model::Moss), "qwen3.5_9b_fp8.safetensors");
        assert_eq!(lib.choices(Folder::TextEncoders, Model::Klein), ["qwen_3_8b_fp8mixed.safetensors", "qwen3.5_9b_fp8.safetensors"]);
        let r = Recipe { vae: Some("gone.safetensors".into()), ..Recipe::new(Mode::Moss) };
        let missing = lib.resolve(&r).unwrap_err();
        assert!(missing.contains(&"gone.safetensors".to_owned()) && !missing.iter().any(|m| m.contains("qwen")), "{missing:?}");
    }

    #[test]
    fn a_picked_model_with_its_own_turbo_leaves_out_the_turbo_lora() {
        for mode in Mode::ALL {
            for s in crate::recipe::speeds(mode) {
                let Some(lora) = s.lora else { continue };
                let needs = |r: &Recipe| Library::default().resolve(r).unwrap_err().iter().any(|m| m == lora);
                let mut r = Recipe { own_turbo: true, ..Recipe::new(mode) };
                r.set_speed(s);
                assert!(needs(&r), "{mode:?} {}: bloom's own model cannot do without it", s.steps);
                r.model = "Mine/tune.safetensors".into();
                assert!(!needs(&r), "{mode:?} {}", s.steps);
                assert_eq!((r.speed().is_some(), r.sigmas()), (true, s.sigmas), "the steps stay as they were");
                r.own_turbo = false;
                assert!(needs(&r));
            }
        }
    }

    #[test]
    fn resolve_finds_subfolders_and_names_what_is_missing() {
        let root = std::env::temp_dir().join(format!("bloom-lib-{}", std::process::id()));
        let r = Recipe::new(Mode::Edit);
        let put = |rel: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let json = br#"{"txtfusion.projector.weight":null}"#;
            std::fs::write(p, [&(json.len() as u64).to_le_bytes()[..], json].concat()).unwrap();
        };
        put(&format!("unet/{}", r.model));
        put("vae/qwen_image_vae.safetensors");
        put("text_encoders/qwen3vl_4b_fp8_scaled.safetensors");
        let missing = Library::scan(std::slice::from_ref(&root)).resolve(&r).unwrap_err();
        put("loras/Krea2/krea2_identity_edit_v1_2_r64.safetensors");
        let lib = Library::scan(std::slice::from_ref(&root));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(missing, ["krea2_identity_edit_v1_2.safetensors"]);
        let files = lib.resolve(&r).unwrap();
        assert_eq!(files.edit_lora.as_deref(), Some("Krea2/krea2_identity_edit_v1_2_r64.safetensors"));
        assert_eq!(files.text_encoder, "qwen3vl_4b_fp8_scaled.safetensors");
        for model in Model::ALL {
            assert_eq!(lib.files(Folder::Models, model).len(), 1, "every model lists every file");
        }
    }
}
