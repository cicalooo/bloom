//! Installing ComfyUI with both versions of the edit nodes, and running it.
use crate::paths;
use crate::recipe::EditNodes;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

const COMFY: &str = "v0.49.0";
const COMFY_REPO: &str = "https://github.com/comfyanonymous/ComfyUI";
const EDIT_REPO: &str = "https://github.com/lbouaraba/comfyui-krea2edit";
/// PyTorch as it was when this ComfyUI was tried, so a newer release cannot break a fresh setup. Move them together.
const TORCH: [&str; 3] = ["torch==2.16.0", "torchvision==0.29.2", "torchaudio==2.11.1"];
/// Loads the untouched v1.2.5 pack from `pack/` and gives its nodes ids of their own.
const LEGACY_IDS: &str = r#"from .pack import NODE_CLASS_MAPPINGS as _nodes

NODE_CLASS_MAPPINGS = {name + "Legacy": cls for name, cls in _nodes.items()}
"#;

/// The file that marks a finished setup, and what it must say for this version of bloom.
pub(crate) fn stamp() -> (PathBuf, String) {
    let want = format!("{COMFY} {} {} one", EditNodes::Legacy.version(), EditNodes::V2.version());
    (paths::install().join(".setup"), want)
}

pub fn is_set_up() -> bool {
    let (file, want) = stamp();
    std::fs::read_to_string(file).is_ok_and(|s| s == want) && python().exists()
}

/// ComfyUI's own folder for custom nodes, uploads and its log, apart from its code.
fn base() -> PathBuf {
    paths::install().join("base")
}

/// Where ComfyUI keeps the pictures bloom sends it.
pub fn uploads() -> PathBuf {
    base().join("input")
}

fn python() -> PathBuf {
    paths::install().join("venv/bin/python")
}

/// Safe to run again: finished parts are kept, and changed versions are switched in place.
pub async fn set_up(say: impl Fn(&str)) -> Result<()> {
    let root = paths::install();
    for dir in ["models/diffusion_models", "models/text_encoders", "models/vae", "models/loras", "inputs"] {
        std::fs::create_dir_all(root.join(dir))?;
    }
    say("Getting ComfyUI");
    checkout(COMFY_REPO, COMFY, &root.join("comfyui"), &say).await?;
    say("Getting the edit nodes, legacy and 2.0");
    let nodes = base().join("custom_nodes");
    checkout(EDIT_REPO, EditNodes::V2.version(), &nodes.join("krea2edit_v2"), &say).await?;
    checkout(EDIT_REPO, EditNodes::Legacy.version(), &nodes.join("krea2edit_legacy/pack"), &say).await?;
    paths::write_atomic(&nodes.join("krea2edit_legacy/__init__.py"), LEGACY_IDS.as_bytes())?;
    let venv = root.join("venv");
    if !python().exists() {
        say("Getting Python");
        run(Command::new("uv").args(["venv", "--python", "3.13"]).arg(&venv), &say).await?;
    }
    say("Getting PyTorch and the rest, about 7 GB the first time");
    let mut pip = Command::new("uv");
    pip.args(["pip", "install", "--torch-backend=auto"]).args(TORCH).arg("-r");
    run(pip.arg(root.join("comfyui/requirements.txt")).env("VIRTUAL_ENV", &venv), &say).await?;
    let (file, want) = stamp();
    std::fs::write(file, want)?;
    Ok(())
}

async fn checkout(url: &str, tag: &str, dir: &Path, say: &impl Fn(&str)) -> Result<()> {
    if !dir.exists() {
        // Cloned aside, so an interrupted clone is never mistaken for a finished one.
        let tmp = dir.with_extension("tmp");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(dir.parent().unwrap())?;
        run(Command::new("git").args(["-c", "advice.detachedHead=false", "clone", "--depth", "1", "--branch", tag, url]).arg(&tmp), say).await?;
        std::fs::rename(&tmp, dir)?;
        return Ok(());
    }
    let git = |args: &[&str]| {
        let mut c = Command::new("git");
        c.arg("-C").arg(dir).args(args);
        c
    };
    let now = git(&["describe", "--tags", "--exact-match"]).output().await?;
    if String::from_utf8_lossy(&now.stdout).trim() != tag {
        run(&mut git(&["fetch", "--depth", "1", "origin", "tag", tag]), say).await?;
        run(&mut git(&["-c", "advice.detachedHead=false", "checkout", tag]), say).await?;
    }
    Ok(())
}

async fn run(cmd: &mut Command, say: &impl Fn(&str)) -> Result<()> {
    let name = cmd.as_std().get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("Setup needs {name}. Install it with: sudo pacman -S {name}"))?;
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut last = String::new();
    while let Ok(Some(line)) = lines.next_line().await {
        if !line.trim().is_empty() {
            say(line.trim());
            last = line;
        }
    }
    if !child.wait().await?.success() {
        bail!("{name} stopped with: {}", last.trim());
    }
    Ok(())
}

pub struct Running {
    pub port: u16,
    child: Child,
    log: PathBuf,
    extra_models: Vec<PathBuf>,
    extra_args: String,
}

impl Running {
    pub async fn start(extra_models: &[PathBuf], extra_args: &str) -> Result<Running> {
        let root = paths::install();
        let base = base();
        let log = base.join("comfyui.log");
        let out = std::fs::File::create(&log).context("The ComfyUI folder is missing. Set up ComfyUI again")?;
        let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();

        let mut cmd = Command::new(python());
        cmd.arg(root.join("comfyui/main.py"))
            .args(["--listen", "127.0.0.1", "--port", &port.to_string()])
            .args(["--disable-auto-launch", "--offline", "--preview-method", "auto"])
            .arg("--base-directory")
            .arg(&base)
            .arg("--models-directory")
            .arg(paths::models());
        if !extra_models.is_empty() {
            let file = root.join("extra_models.yaml");
            std::fs::write(&file, extra_models_config(extra_models))?;
            cmd.arg("--extra-model-paths-config").arg(file);
        }
        cmd.args(extra_args.split_whitespace())
            .env("PYTHONUNBUFFERED", "1")
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out)
            .kill_on_drop(true);
        // SAFETY: prctl is async-signal-safe. ComfyUI must not outlive bloom and keep the GPU.
        unsafe {
            cmd.pre_exec(|| match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        let child = cmd.spawn().context("ComfyUI is not set up yet")?;
        let mut me = Running { port, child, log, extra_models: extra_models.into(), extra_args: extra_args.into() };
        let http = reqwest::Client::new();
        for _ in 0..600 {
            if !me.alive() {
                bail!("ComfyUI stopped while starting.\n{}", me.log_tail());
            }
            if http.get(format!("http://127.0.0.1:{port}/system_stats")).send().await.is_ok_and(|r| r.status().is_success()) {
                return Ok(me);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        bail!("ComfyUI did not answer within two minutes.\n{}", me.log_tail())
    }

    /// ComfyUI reads these only while starting.
    pub fn started_with(&self, extra_models: &[PathBuf], extra_args: &str) -> bool {
        self.extra_models == extra_models && self.extra_args == extra_args
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn log_tail(&self) -> String {
        let text = std::fs::read(&self.log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(15)..].join("\n")
    }

    /// Returns once the process is gone, so its GPU memory is free for the next one.
    pub async fn stop(mut self) {
        if let Some(pid) = self.child.id() {
            // SAFETY: the child has not been reaped, so its pid is still ours.
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        }
        if tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await.is_err() {
            let _ = self.child.kill().await;
        }
    }
}

/// ComfyUI reads YAML; JSON is valid YAML and needs no extra crate.
fn extra_models_config(roots: &[PathBuf]) -> String {
    let entries = roots.iter().enumerate().map(|(n, root)| {
        let mut e = serde_json::Map::from_iter([("base_path".to_owned(), root.to_string_lossy().into())]);
        for f in crate::library::Folder::ALL {
            e.insert(f.dirs()[0].into(), f.dirs().join("\n").into());
        }
        (format!("folder{n}"), serde_json::Value::Object(e))
    });
    serde_json::Value::Object(entries.collect()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Setup over a finished install must change nothing and end ready.
    #[test]
    #[ignore = "needs the ComfyUI install and the network"]
    fn setup_can_be_repeated() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let lines = std::cell::RefCell::new(vec![]);
        rt.block_on(set_up(|l| lines.borrow_mut().push(l.to_owned()))).unwrap();
        assert!(is_set_up() && !lines.borrow().iter().any(|l| l.contains("Cloning")), "{lines:?}");
    }

    /// Every mode at every length, plain and with all it can take. No file named here exists, so
    /// ComfyUI checks the wiring and then has to turn each job down.
    fn every_graph() -> Vec<serde_json::Value> {
        use crate::recipe::{LoraUse, Mode, Recipe, Source, Task, speeds};
        // What a mode does not have leaves its graph as it was.
        let ways: [fn(&mut Recipe); 6] = [
            |_| {},
            |r| r.layout.items.push(Default::default()),
            |r| r.transparent = true,
            |r| r.edit.hold_still = true,
            |r| r.edit.protect.push(Default::default()),
            |r| (r.edit.extend, r.edit.match_source, r.width, r.height) = (true, false, 1376, 768),
        ];
        let absent = || "absent.safetensors".to_owned();
        let mut graphs = vec![];
        for mode in Mode::ALL {
            let counts = [0, 1, 2, 10].into_iter().filter(|n| *n <= mode.pictures() && (*n > 0 || mode.task() == Task::Create));
            for ((speed, count), way) in counts.flat_map(|n| speeds(mode).iter().map(move |s| (s, n))).flat_map(|k| ways.map(|w| (k, w))) {
                let mut r = Recipe { prompt: "a boat".into(), change: 0.6, ..Recipe::new(mode) };
                r.set_speed(speed);
                r.loras.push(LoraUse { name: absent(), strength: 1.0, on: true });
                r.sources = vec![Source { path: "absent.png".into(), width: 640, height: 480 }; count];
                way(&mut r);
                r.follow_source();
                let files = crate::graph::Files {
                    model: absent(),
                    text_encoder: absent(),
                    vae: absent(),
                    speed_lora: r.speed_lora.as_ref().map(|_| absent()),
                    edit_lora: r.task_lora().map(|_| absent()),
                    magic_lora: r.writes_caption().then(absent),
                    keep: r.protects().then(|| "absent.png".to_owned()),
                };
                let graph = crate::graph::build(&r, &files, &vec!["absent.png".to_owned(); count]);
                if !graphs.contains(&graph) {
                    graphs.push(graph);
                }
            }
        }
        graphs
    }

    /// Starts the real ComfyUI on the CPU and checks both edit versions are there, each from its own
    /// pack, and that it accepts bloom's wiring. Nothing is generated and no model is loaded.
    #[test]
    #[ignore = "needs the ComfyUI install"]
    fn both_edit_versions_load_and_comfyui_stops() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let extra = [std::env::temp_dir()];
            let run = Running::start(&extra, "--cpu").await.unwrap();
            assert!(run.started_with(&extra, "--cpu") && !run.started_with(&[], "--cpu"));
            let url = format!("http://127.0.0.1:{}/object_info", run.port);
            let all: serde_json::Value = reqwest::get(url).await.unwrap().json().await.unwrap();
            for (nodes, pack) in [(EditNodes::Legacy, "custom_nodes.krea2edit_legacy"), (EditNodes::V2, "custom_nodes.krea2edit_v2")] {
                for id in [nodes.patch(), nodes.encode()] {
                    assert_eq!(all[id]["python_module"], pack, "{id}");
                }
                let placement = all[nodes.patch()]["input"]["optional"].get("ref_position");
                assert_eq!(placement.is_some(), nodes == EditNodes::V2);
            }
            for graph in every_graph() {
                let sent = reqwest::Client::new().post(format!("http://127.0.0.1:{}/prompt", run.port)).json(&serde_json::json!({ "prompt": graph })).send().await.unwrap();
                assert_eq!(sent.status(), 400, "a job without its files was accepted");
                let answer: serde_json::Value = sent.json().await.unwrap();
                let errors = answer["node_errors"].as_object().unwrap().values();
                let problems = errors.flat_map(|n| n["errors"].as_array().unwrap().iter().map(|e| (n["class_type"].clone(), e.clone())));
                // The absent files are the only thing ComfyUI may object to.
                let real: Vec<_> = problems.filter(|(_, e)| !e.to_string().contains("absent")).collect();
                assert!(real.is_empty(), "{real:#?}\n{graph:#}");
            }
            let pid = run.child.id().unwrap() as i32;
            run.stop().await;
            // SAFETY: signal 0 only asks whether the process exists.
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        });
    }
}
