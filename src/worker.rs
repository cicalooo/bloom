//! Installing ComfyUI and running it as two separate processes, legacy and current.
use crate::paths;
use crate::recipe::Worker;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};

const COMFY: &str = "v0.49.0";
const COMFY_REPO: &str = "https://github.com/comfyanonymous/ComfyUI";
const EDIT_REPO: &str = "https://github.com/lbouaraba/comfyui-krea2edit";
const WORKERS: [Worker; 2] = [Worker::Legacy, Worker::Current];

fn stamp() -> (PathBuf, String) {
    let want = format!("{COMFY} {} {}", Worker::Legacy.node_pack(), Worker::Current.node_pack());
    (paths::install().join(".setup"), want)
}

pub fn is_set_up() -> bool {
    let (file, want) = stamp();
    std::fs::read_to_string(file).is_ok_and(|s| s == want) && python().exists()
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
    for w in WORKERS {
        say(&format!("Getting the {} edit nodes", w.dir()));
        checkout(EDIT_REPO, w.node_pack(), &root.join("workers").join(w.dir()).join("custom_nodes/comfyui-krea2edit"), &say).await?;
    }
    let venv = root.join("venv");
    if !python().exists() {
        say("Getting Python");
        run(Command::new("uv").args(["venv", "--python", "3.13"]).arg(&venv), &say).await?;
    }
    say("Getting PyTorch and the rest, about 7 GB the first time");
    let mut pip = Command::new("uv");
    pip.args(["pip", "install", "--torch-backend=auto", "torch", "torchvision", "torchaudio", "-r"]);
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
    pub worker: Worker,
    pub port: u16,
    child: Child,
    log: PathBuf,
}

impl Running {
    pub async fn start(worker: Worker, extra_models: &[PathBuf], extra_args: &str) -> Result<Running> {
        let root = paths::install();
        let base = root.join("workers").join(worker.dir());
        let log = base.join("comfyui.log");
        let out = std::fs::File::create(&log).context("The worker folder is missing. Set up ComfyUI again")?;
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
        // SAFETY: prctl is async-signal-safe. The worker must not outlive bloom and keep the GPU.
        unsafe {
            cmd.pre_exec(|| match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        let child = cmd.spawn().context("ComfyUI is not set up yet")?;
        let mut me = Running { worker, port, child, log };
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

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn log_tail(&self) -> String {
        let text = std::fs::read(&self.log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(15)..].join("\n")
    }

    /// Returns once the process is gone, so its GPU memory is free for the other worker.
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

    /// Starts each real worker on the CPU and checks it carries only its own edit nodes.
    /// Nothing is generated and no model is loaded.
    #[test]
    #[ignore = "needs the ComfyUI install"]
    fn workers_start_apart_and_stop() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let extra = [std::env::temp_dir()];
            let (a, b) = tokio::join!(Running::start(Worker::Legacy, &extra, "--cpu"), Running::start(Worker::Current, &extra, "--cpu"));
            for (run, has_placement) in [(a.unwrap(), false), (b.unwrap(), true)] {
                let url = format!("http://127.0.0.1:{}/object_info/Krea2EditModelPatch", run.port);
                let v: serde_json::Value = reqwest::get(url).await.unwrap().json().await.unwrap();
                let optional = &v["Krea2EditModelPatch"]["input"]["optional"];
                assert!(optional.is_object());
                assert_eq!(optional.get("ref_position").is_some(), has_placement);
                let pid = run.child.id().unwrap() as i32;
                run.stop().await;
                // SAFETY: signal 0 only asks whether the process exists.
                assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
            }
        });
    }
}
