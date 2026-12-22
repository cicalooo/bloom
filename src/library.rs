//! What is on disk, and which model family each file belongs to.
use crate::graph::Files;
use crate::recipe::{Mode, Recipe};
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
pub enum Family {
    Krea,
    Moss,
    Other,
}

impl Family {
    pub fn fits(self, mode: Mode) -> bool {
        match self {
            Family::Krea => mode != Mode::Moss,
            Family::Moss => mode == Mode::Moss,
            Family::Other => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoraRole {
    Style,
    /// Few-step adapters; the step flowers manage these.
    Speed,
    /// Edit adapters; the Edit bench manages these.
    Edit,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub folder: Folder,
    /// Relative to its folder, the way ComfyUI lists it.
    pub name: String,
    pub path: PathBuf,
    pub family: Family,
    pub role: LoraRole,
    pub bytes: u64,
}

impl Entry {
    pub fn file_name(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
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
        self.entries.iter().find(|e| e.folder == folder && (e.name == file_name || e.file_name() == file_name))
    }

    pub fn models(&self, mode: Mode) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |e| e.folder == Folder::Models && e.family.fits(mode))
    }

    /// The text encoder or VAE a mode uses unless told otherwise. Any precision of the right encoder
    /// will do, and with none on disk this is the one bloom downloads.
    pub fn default_file(&self, folder: Folder, mode: Mode) -> String {
        let (wanted, stem) = match folder {
            Folder::TextEncoders => (mode.text_encoder(), if mode == Mode::Moss { "qwen3.5_9b" } else { "qwen3vl_4b" }),
            _ => (mode.vae(), mode.vae()),
        };
        let other = || self.entries.iter().find(|e| e.folder == folder && e.file_name().starts_with(stem));
        self.find(folder, wanted).or_else(other).map_or_else(|| wanted.to_owned(), |e| e.name.clone())
    }

    /// The default first, then everything else in that folder except the other model's own file.
    pub fn choices(&self, folder: Folder, mode: Mode) -> Vec<String> {
        let own = self.default_file(folder, mode);
        let not = self.default_file(folder, if mode == Mode::Moss { Mode::Krea } else { Mode::Moss });
        let rest = self.entries.iter().filter(|e| e.folder == folder && e.name != own && e.name != not).map(|e| e.name.clone());
        std::iter::once(own.clone()).chain(rest).collect()
    }

    pub fn style_loras(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.folder == Folder::Loras && e.role == LoraRole::Style)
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
            None => get(folder, &self.default_file(folder, r.mode)),
        };
        let text_encoder = part(Folder::TextEncoders, &r.text_encoder);
        let vae = part(Folder::Vae, &r.vae);
        let speed_lora = r.speed_lora.as_ref().map(|n| get(Folder::Loras, n));
        for l in r.loras.iter().filter(|l| l.on) {
            get(Folder::Loras, &l.name);
        }
        let edit_lora = (r.mode == Mode::Edit).then(|| {
            let lora = r.edit.lora;
            let found = self.entries.iter().find(|e| e.folder == Folder::Loras && lora.matches(e.file_name()));
            if found.is_none() {
                missing.push(format!("{}.safetensors", lora.stem()));
            }
            found.map(|e| e.name.clone()).unwrap_or_default()
        });
        if missing.is_empty() {
            Ok(Files { model, text_encoder, vae, speed_lora, edit_lora })
        } else {
            Err(missing)
        }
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
    header.keys().any(|k| k.contains(".lora_") || k.contains("lora_down") || k.contains("lora_A"))
}

/// Same tells ComfyUI's own model detection uses, plus the layer names LoRAs carry.
fn family(header: &Map<String, Value>) -> Family {
    let has = |s: &str| header.keys().any(|k| k.contains(s));
    if has("txtfusion.") || has(".attn.gate") || has(".ff.gate") {
        Family::Krea
    } else if has("shared_block_modulation") || has("layers.0.proj.") {
        Family::Moss
    } else {
        Family::Other
    }
}

fn role(name: &str) -> LoraRole {
    let n = name.to_lowercase();
    // "4step", "8-steps": a bare "step" would also catch style names such as "footsteps".
    let counted = n.match_indices("step").any(|(i, _)| n[..i].trim_end_matches(['-', '_', ' ']).ends_with(|c: char| c.is_ascii_digit()));
    if counted || ["dmd", "distill", "turbo_lora", "turbo-lora"].iter().any(|s| n.contains(s)) {
        LoraRole::Speed
    } else if n.contains("identity_edit") || n.contains("general_edit") || n.contains("edit_lora") {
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
    } else if family(&h) != Family::Other {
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
            assert_eq!(family(&keys(&[k])), Family::Krea, "{k}");
        }
        for k in ["diffusion_model.layers.0.proj.ffn_down.alpha", "layers.0.proj.ffn_down.lora_A", "shared_block_modulation.weight"] {
            assert_eq!(family(&keys(&[k])), Family::Moss, "{k}");
        }
        assert_eq!(family(&keys(&["model.layers.0.self_attn.q_proj.weight"])), Family::Other);
    }

    #[test]
    fn speed_and_edit_loras_stay_out_of_the_style_list() {
        assert_eq!(role("krea2_turbo_4step_rank_64_lora_comfyui.safetensors"), LoraRole::Speed);
        assert_eq!(role("opd-priming-8-steps-dmd-lora_cfg-static_46000.safetensors"), LoraRole::Speed);
        assert_eq!(role("Krea2/krea2_identity_edit_v1_2_r64.safetensors"), LoraRole::Edit);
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
        assert_eq!((before.len(), Library::scan(roots).entries.len()), (1, 0));
        put("vae/mine.safetensors", 64);
        put("vae/flux2-vae_small.safetensors", 64);
        put("vae/qwen_image_vae.safetensors", 64);
        put("clip/qwen3.5_9b_fp8.safetensors", 64);
        assert_ne!(before, snapshot(roots));
        let lib = Library::scan(roots);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(lib.choices(Folder::Vae, Mode::Moss), ["flux2-vae_small.safetensors", "mine.safetensors"]);
        assert_eq!(lib.default_file(Folder::TextEncoders, Mode::Moss), "qwen3.5_9b_fp8.safetensors");
        let r = Recipe { vae: Some("gone.safetensors".into()), ..Recipe::new(Mode::Moss) };
        let missing = lib.resolve(&r).unwrap_err();
        assert!(missing.contains(&"gone.safetensors".to_owned()) && !missing.iter().any(|m| m.contains("qwen")), "{missing:?}");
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
        assert_eq!(lib.models(Mode::Krea).count(), 1);
    }
}
