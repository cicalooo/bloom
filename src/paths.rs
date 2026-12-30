use crate::recipe::Recipe;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Everything ComfyUI needs lives here: checkout, venv, custom nodes, models.
/// `BLOOM_HOME` wins, then an `install/` folder next to the source tree, then XDG data.
pub fn install() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        if let Some(dir) = std::env::var_os("BLOOM_HOME") {
            return dir.into();
        }
        let beside_source = std::env::current_exe().ok().and_then(|exe| {
            exe.ancestors()
                .find(|a| a.join("Cargo.toml").is_file() && a.join("install").is_dir())
                .map(|a| a.join("install"))
        });
        beside_source.unwrap_or_else(|| gtk::glib::user_data_dir().join("bloom"))
    })
}

pub fn models() -> PathBuf {
    install().join("models")
}

/// Normalised copies of dropped and pasted images.
pub fn inputs() -> PathBuf {
    install().join("inputs")
}

fn settings_file() -> PathBuf {
    gtk::glib::user_config_dir().join("bloom/settings.json")
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub outputs: PathBuf,
    /// Other ComfyUI-style model folders to read from.
    pub extra_models: Vec<PathBuf>,
    pub comfy_args: String,
    /// An interface font by name; empty follows the desktop.
    pub font: String,
    /// Whether the strip of finished images is on show.
    pub history: bool,
    /// The benches as they were left, in `Mode` order.
    pub drafts: Vec<Recipe>,
    pub mode: usize,
    /// Models known to have their own Turbo merged in.
    pub turbo_models: Vec<String>,
    pub favourites: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        let pictures = gtk::glib::user_special_dir(gtk::glib::UserDirectory::Pictures)
            .unwrap_or_else(|| gtk::glib::home_dir().join("Pictures"));
        Self {
            outputs: pictures.join("bloom"),
            extra_models: vec![],
            comfy_args: String::new(),
            font: String::new(),
            history: true,
            drafts: vec![],
            mode: 0,
            turbo_models: vec![],
            favourites: vec![],
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let file = settings_file();
        let Ok(text) = std::fs::read_to_string(&file) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            // Keep the unreadable file so nothing the user set is lost.
            eprintln!("settings.json is unreadable ({e}); starting fresh, old file kept as settings.json.bad");
            let _ = std::fs::rename(&file, file.with_extension("json.bad"));
            Self::default()
        })
    }

    pub fn save(&self) -> anyhow::Result<()> {
        write_atomic(&settings_file(), &serde_json::to_vec_pretty(self)?)
    }

    pub fn model_roots(&self) -> Vec<PathBuf> {
        std::iter::once(models()).chain(self.extra_models.iter().cloned()).collect()
    }
}

/// Where the next image goes: in today's folder, under the time and `end`, where there is no file yet.
pub fn new_image(outputs: &Path, end: &str) -> anyhow::Result<PathBuf> {
    let now = gtk::glib::DateTime::now_local()?;
    let dir = outputs.join(now.format("%Y-%m-%d")?.as_str());
    let stem = format!("{}-{end}", now.format("%H-%M-%S")?);
    let names = (0..).map(|n| if n == 0 { format!("{stem}.png") } else { format!("{stem}-{n}.png") });
    Ok(names.map(|n| dir.join(n)).find(|p| !p.exists()).unwrap())
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
