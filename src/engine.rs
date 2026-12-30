//! The background half of bloom: one ComfyUI, one job at a time, events out.
use crate::catalogue::File;
use crate::graph;
use crate::library::Known;
use crate::paths::{self, Settings};
use crate::recipe::Recipe;
use crate::worker::{self, Running};
use crate::{hf, png_meta};
use anyhow::{Context, Result, anyhow};
use async_channel::{Receiver, Sender};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, Semaphore};
use tokio::task::AbortHandle;
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug)]
pub enum Event {
    Starting,
    Ready,
    Started { id: u64, recipe: Box<Recipe> },
    /// The model that writes captions has started (`true`), or handed over to the one that draws.
    Writing { id: u64, on: bool },
    Step { id: u64, step: u32 },
    Preview { id: u64, image: Vec<u8> },
    Done { id: u64, path: PathBuf },
    Cancelled { id: u64 },
    Failed { id: u64, recipe: Box<Recipe>, problem: Problem },
    Idle,
    Download { file: String, state: Download },
    SetupLine(String),
    SetupDone(Result<()>),
}

#[derive(Debug, Clone)]
pub enum Download {
    Waiting,
    Progress(u64, u64),
    Done,
    Stopped,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Problem {
    pub title: String,
    pub detail: String,
}

struct Job {
    id: u64,
    recipe: Recipe,
}

pub struct Engine {
    pub rt: tokio::runtime::Runtime,
    pub http: reqwest::Client,
    pub settings: Mutex<Settings>,
    events: Sender<Event>,
    queue: Mutex<VecDeque<Job>>,
    wake: Notify,
    cancel: Notify,
    next_id: AtomicU64,
    /// Port of the ComfyUI that is up, 0 when none is.
    port: AtomicU16,
    downloads: Mutex<HashMap<String, AbortHandle>>,
    slots: Arc<Semaphore>,
    library: Arc<Mutex<Known>>,
}

impl Engine {
    pub fn start(settings: Settings) -> (Arc<Engine>, Receiver<Event>) {
        let (engine, rx) = Engine::idle(settings);
        let worker = engine.clone();
        engine.rt.spawn(async move { worker.work().await });
        (engine, rx)
    }

    /// Everything but the worker that takes jobs from the queue.
    fn idle(settings: Settings) -> (Arc<Engine>, Receiver<Event>) {
        let (events, rx) = async_channel::unbounded();
        let engine = Arc::new(Engine {
            rt: tokio::runtime::Runtime::new().expect("tokio runtime"),
            http: reqwest::Client::builder().user_agent("bloom").connect_timeout(Duration::from_secs(15)).build().expect("http client"),
            settings: Mutex::new(settings),
            events,
            queue: Mutex::default(),
            wake: Notify::new(),
            cancel: Notify::new(),
            next_id: AtomicU64::new(1),
            port: AtomicU16::new(0),
            downloads: Mutex::default(),
            slots: Arc::new(Semaphore::new(2)),
            library: Arc::default(),
        });
        (engine, rx)
    }

    fn tell(&self, e: Event) {
        let _ = self.events.try_send(e);
    }

    pub fn enqueue(&self, recipe: Recipe) -> u64 {
        let id = self.next_id.fetch_add(1, Relaxed);
        self.queue.lock().unwrap().push_back(Job { id, recipe });
        self.wake.notify_one();
        id
    }

    pub fn waiting(&self) -> usize {
        self.queue.lock().unwrap().len()
    }

    /// The jobs still waiting, in the order they will run.
    pub fn queued(&self) -> Vec<(u64, Recipe)> {
        self.queue.lock().unwrap().iter().map(|j| (j.id, j.recipe.clone())).collect()
    }

    /// Takes a waiting job out, unless it has started by now.
    pub fn unqueue(&self, id: u64) -> bool {
        let mut queue = self.queue.lock().unwrap();
        let at = queue.iter().position(|j| j.id == id);
        at.and_then(|n| queue.remove(n)).is_some()
    }

    /// Moves a waiting job one place, towards the front or the back.
    pub fn move_job(&self, id: u64, sooner: bool) {
        let mut queue = self.queue.lock().unwrap();
        let Some(at) = queue.iter().position(|j| j.id == id) else { return };
        let to = if sooner { at.saturating_sub(1) } else { (at + 1).min(queue.len() - 1) };
        queue.swap(at, to);
    }

    /// Stops the running image and drops everything behind it.
    pub fn cancel_all(&self) {
        self.queue.lock().unwrap().clear();
        self.cancel.notify_waiters();
    }

    /// Asks ComfyUI to drop its models from GPU memory. It loads them again when needed.
    pub fn free_vram(self: &Arc<Self>) {
        let me = self.clone();
        self.rt.spawn(async move {
            let _ = me.post("free", json!({ "unload_models": true, "free_memory": true })).await;
        });
    }

    async fn post(&self, route: &str, body: Value) -> Result<reqwest::Response> {
        let port = self.port.load(Relaxed);
        anyhow::ensure!(port != 0, "ComfyUI is not running");
        Ok(self.http.post(format!("http://127.0.0.1:{port}/{route}")).json(&body).send().await?)
    }

    async fn work(self: Arc<Self>) {
        let mut running: Option<Running> = None;
        loop {
            let next = self.queue.lock().unwrap().pop_front();
            let Some(job) = next else {
                self.tell(Event::Idle);
                self.wake.notified().await;
                continue;
            };
            let id = job.id;
            self.tell(Event::Started { id, recipe: Box::new(job.recipe.clone()) });
            let end = tokio::select! {
                end = self.run(&job, &mut running) => Some(end),
                _ = self.cancel.notified() => None,
            };
            self.tell(match end {
                Some(Ok(path)) => Event::Done { id, path },
                Some(Err(e)) => Event::Failed { id, recipe: Box::new(job.recipe), problem: explain(e, running.as_mut()) },
                None => {
                    // Only bloom talks to this ComfyUI, so clearing everything is safe.
                    let _ = self.post("queue", json!({ "clear": true })).await;
                    let _ = self.post("interrupt", json!({})).await;
                    Event::Cancelled { id }
                }
            });
        }
    }

    async fn run(&self, job: &Job, running: &mut Option<Running>) -> Result<PathBuf> {
        let r = &job.recipe;
        let settings = self.settings.lock().unwrap().clone();
        let roots = settings.model_roots();
        let (known, wanted) = (self.library.clone(), r.clone());
        let files = tokio::task::spawn_blocking(move || known.lock().unwrap().look(&roots).resolve(&wanted)).await?.map_err(|missing| {
            anyhow!(Problem { title: "Some models are missing".into(), detail: format!("Get these from Models: {}", missing.join(", ")) })
        })?;

        self.ensure_running(running, &settings).await?;
        self.make(job, &files, &settings).await
    }

    /// One job on the ComfyUI that is up: send the images and graph, follow it, keep the result.
    async fn make(&self, job: &Job, files: &graph::Files, settings: &Settings) -> Result<PathBuf> {
        let r = &job.recipe;
        let port = self.port.load(Relaxed);
        let base = format!("http://127.0.0.1:{port}");

        let mut images = vec![];
        for (n, s) in r.given().enumerate() {
            let mut bytes = tokio::fs::read(&s.path).await.with_context(|| format!("{} is gone. Add the image again", s.path.display()))?;
            // Named by slot: two pictures can share a file name, and ComfyUI keeps every name it is given.
            let mut name = format!("bloom-{n}.png");
            if n == 0 && r.marks() {
                let (layout, path, size) = (r.layout.clone(), s.path.clone(), (r.width, r.height));
                bytes = tokio::task::spawn_blocking(move || layout.marked(&path, size)).await??;
                name = format!("marked-{name}");
            }
            images.push(self.upload(&base, name, bytes).await?);
        }
        let mut files = files.clone();
        if let Some(s) = r.source(0).filter(|_| r.protects()) {
            let (path, edit, size) = (s.path.clone(), r.edit.clone(), (r.width, r.height));
            let original = tokio::task::spawn_blocking(move || crate::mask::keep(&path, &edit.protect, edit.protect_rest, size)).await??;
            files.keep = Some(self.upload(&base, "bloom-keep.png".into(), original).await?);
        }

        let client = gtk::glib::uuid_string_random();
        let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws?clientId={client}")).await?;
        let sent = self.post("prompt", json!({ "prompt": graph::build(r, &files, &images), "client_id": client.as_str() })).await?;
        let ok = sent.status().is_success();
        let answer: Value = sent.json().await?;
        if !ok {
            return Err(anyhow!(Problem { title: "ComfyUI turned this job down".into(), detail: refusal(&answer) }));
        }
        let prompt = answer["prompt_id"].as_str().context("ComfyUI did not return a job id")?.to_owned();

        while let Some(msg) = socket.next().await {
            match msg? {
                Message::Text(t) => {
                    let v: Value = serde_json::from_str(&t)?;
                    let data = &v["data"];
                    if data["prompt_id"] != prompt.as_str() {
                        continue;
                    }
                    match v["type"].as_str().unwrap_or_default() {
                        "executing" if r.writes_caption() && (data["node"] == graph::CAPTION || data["node"] == graph::SAMPLER) => {
                            self.tell(Event::Writing { id: job.id, on: data["node"] == graph::CAPTION });
                        }
                        "progress" if data["node"] == graph::SAMPLER => {
                            self.tell(Event::Step { id: job.id, step: data["value"].as_u64().unwrap_or(0) as u32 });
                        }
                        "execution_success" => return self.save(&base, &prompt, r, settings).await,
                        "execution_error" => return Err(anyhow!(execution_problem(data))),
                        "execution_interrupted" => return Err(anyhow!("The job was stopped from outside bloom")),
                        _ => {}
                    }
                }
                Message::Binary(b) => {
                    if let Some(image) = preview(&b) {
                        self.tell(Event::Preview { id: job.id, image: image.to_vec() });
                    }
                }
                _ => {}
            }
        }
        Err(anyhow!("ComfyUI stopped in the middle of the job"))
    }

    /// Sends ComfyUI a picture and returns the name it keeps it under.
    async fn upload(&self, base: &str, name: String, bytes: Vec<u8>) -> Result<String> {
        let form = reqwest::multipart::Form::new().part("image", reqwest::multipart::Part::bytes(bytes).file_name(name)).text("overwrite", "true");
        let v: Value = self.http.post(format!("{base}/upload/image")).multipart(form).send().await?.error_for_status()?.json().await?;
        Ok(v["name"].as_str().context("ComfyUI did not accept the image")?.to_owned())
    }

    /// Every mode shares one ComfyUI. It restarts only if it died or its start-up settings changed.
    async fn ensure_running(&self, running: &mut Option<Running>, s: &Settings) -> Result<()> {
        if let Some(r) = running
            && r.alive()
            && r.started_with(&s.extra_models, &s.comfy_args)
        {
            return Ok(());
        }
        self.port.store(0, Relaxed);
        if let Some(old) = running.take() {
            old.stop().await;
        }
        self.tell(Event::Starting);
        let up = Running::start(&s.extra_models, &s.comfy_args).await?;
        self.port.store(up.port, Relaxed);
        *running = Some(up);
        self.tell(Event::Ready);
        Ok(())
    }

    async fn save(&self, base: &str, prompt: &str, r: &Recipe, s: &Settings) -> Result<PathBuf> {
        let v: Value = self.http.get(format!("{base}/history/{prompt}")).send().await?.json().await?;
        let image = &v[prompt]["outputs"][graph::RESULT]["images"][0];
        let field = |k: &str| image[k].as_str().unwrap_or_default().to_owned();
        let mut url = reqwest::Url::parse(&format!("{base}/view"))?;
        url.query_pairs_mut().extend_pairs(["filename", "subfolder", "type"].map(|k| (k, field(k))));
        let png = self.http.get(url).send().await?.error_for_status().context("ComfyUI finished but kept no image")?.bytes().await?;
        let png = png_meta::embed(&png, r)?;
        let path = paths::new_image(&s.outputs, &r.seed.to_string())?;
        paths::write_atomic(&path, &png).with_context(|| format!("The image could not be saved in {}", s.outputs.display()))?;
        Ok(path)
    }

    pub fn set_up(self: &Arc<Self>) {
        let me = self.clone();
        self.rt.spawn(async move {
            let done = worker::set_up(|line| me.tell(Event::SetupLine(line.into()))).await;
            me.tell(Event::SetupDone(done));
        });
    }

    /// Starts or resumes a download. Asking twice for the same file is harmless.
    pub fn download(self: &Arc<Self>, file: File) {
        let name = file.name().to_owned();
        let mut active = self.downloads.lock().unwrap();
        if active.contains_key(&name) {
            return;
        }
        self.tell(Event::Download { file: name.clone(), state: Download::Waiting });
        let (me, key) = (self.clone(), name.clone());
        let task = self.rt.spawn(async move {
            let _slot = me.slots.clone().acquire_owned().await;
            let dest = paths::models().join(file.folder.dirs()[0]).join(file.name());
            let tell = |done, total| me.tell(Event::Download { file: name.clone(), state: Download::Progress(done, total) });
            let end = if dest.exists() {
                Err(anyhow!("{name} is already in that folder. If it is still being copied, wait for it. If it is damaged, remove it first"))
            } else {
                hf::download(&me.http, &file.repo, &file.path, &dest, tell).await
            };
            me.downloads.lock().unwrap().remove(&name);
            me.tell(Event::Download { file: name.clone(), state: end.map_or_else(|e| Download::Failed(plain(&e)), |()| Download::Done) });
        });
        active.insert(key, task.abort_handle());
    }

    /// The part already fetched stays on disk, so downloading again carries on from there.
    pub fn stop_download(&self, file: &str) {
        if let Some(task) = self.downloads.lock().unwrap().remove(file) {
            task.abort();
            self.tell(Event::Download { file: file.into(), state: Download::Stopped });
        }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}\n{}", self.title, self.detail)
    }
}

impl std::error::Error for Problem {}

/// An error and its causes on one line.
pub fn plain(e: &anyhow::Error) -> String {
    e.chain().map(ToString::to_string).collect::<Vec<_>>().join(": ")
}

fn explain(e: anyhow::Error, running: Option<&mut Running>) -> Problem {
    if let Some(p) = e.downcast_ref::<Problem>() {
        return p.clone();
    }
    if let Some(r) = running
        && !r.alive()
    {
        return Problem { title: "ComfyUI stopped unexpectedly".into(), detail: r.log_tail() };
    }
    Problem { title: "This image could not be made".into(), detail: plain(&e) }
}

fn execution_problem(data: &Value) -> Problem {
    let text = |k: &str| data[k].as_str().unwrap_or_default().trim();
    let (kind, message) = (text("exception_type"), text("exception_message"));
    if kind.contains("OutOfMemory") || message.to_lowercase().contains("out of memory") {
        return Problem {
            title: "The GPU ran out of memory".into(),
            detail: format!("Pick a smaller size, or close other programs that use the GPU.\n\n{message}"),
        };
    }
    let trace: String = data["traceback"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    Problem { title: format!("ComfyUI failed in {}", text("node_type")), detail: format!("{kind}: {message}\n\n{trace}") }
}

fn refusal(v: &Value) -> String {
    let mut lines = vec![v["error"]["message"].as_str().unwrap_or("No reason was given").to_owned()];
    for node in v["node_errors"].as_object().into_iter().flatten().map(|(_, n)| n) {
        for e in node["errors"].as_array().into_iter().flatten() {
            let part = |k: &str| e[k].as_str().unwrap_or_default();
            lines.push(format!("{}: {} {}", node["class_type"].as_str().unwrap_or("node"), part("message"), part("details")));
        }
    }
    lines.join("\n")
}

/// The image inside a preview frame, in either of ComfyUI's two framings.
fn preview(frame: &[u8]) -> Option<&[u8]> {
    let word = |at: usize| Some(u32::from_be_bytes(frame.get(at..at + 4)?.try_into().ok()?));
    match word(0)? {
        1 => frame.get(8..),
        4 => frame.get(8 + word(4)? as usize..),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_frames_in_both_formats() {
        assert_eq!(preview(b"\0\0\0\x01\0\0\0\x01JPEG"), Some(&b"JPEG"[..]));
        assert_eq!(preview(b"\0\0\0\x04\0\0\0\x02{}PNG"), Some(&b"PNG"[..]));
        assert_eq!(preview(b"\0\0\0\x03\0\0\0\0text"), None);
        assert_eq!(preview(b"\0\0\0\x04\xff\xff\xff\xff"), None);
        assert_eq!(preview(b"\0"), None);
    }

    #[test]
    fn waiting_jobs_can_be_moved_and_removed() {
        // Built by hand, so no worker takes jobs out meanwhile.
        let (engine, _events) = Engine::idle(Settings::default());
        let ids: Vec<u64> = (0..3).map(|seed| engine.enqueue(Recipe { seed, ..Recipe::default() })).collect();
        let seeds = || engine.queued().iter().map(|(_, r)| r.seed).collect::<Vec<_>>();
        engine.move_job(ids[2], true);
        assert_eq!(seeds(), [0, 2, 1]);
        engine.move_job(ids[0], true);
        engine.move_job(ids[1], false);
        assert_eq!(seeds(), [0, 2, 1], "the ends stay the ends");
        engine.move_job(ids[0], false);
        assert!(engine.unqueue(ids[2]) && !engine.unqueue(ids[2]));
        engine.move_job(99, true);
        assert_eq!((seeds(), engine.waiting()), (vec![0, 1], 2));
    }

    #[test]
    fn memory_errors_say_what_to_do() {
        let p = execution_problem(&json!({ "exception_type": "torch.OutOfMemoryError", "exception_message": "Allocation on device", "node_type": "KSampler" }));
        assert!(p.title.contains("out of memory") && p.detail.contains("smaller size"));
        let p = execution_problem(&json!({ "exception_type": "ValueError", "exception_message": "bad", "node_type": "VAEDecode", "traceback": ["line 1\n"] }));
        assert!(p.title.contains("VAEDecode") && p.detail.contains("line 1"));
    }

    #[test]
    fn refusals_name_the_node() {
        let v = json!({ "error": { "message": "Prompt outputs failed validation" }, "node_errors": { "model": { "class_type": "UNETLoader", "errors": [{ "message": "Value not in list", "details": "unet_name" }] } } });
        assert!(refusal(&v).contains("UNETLoader: Value not in list unet_name"));
    }

    /// A whole job against a stand-in ComfyUI: no model, no inference, only the protocol.
    #[test]
    fn a_job_runs_end_to_end_against_a_fake_server() {
        use futures_util::SinkExt;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\0\0\0\0\x3a\x7e\x9b\x55\0\0\0\nIDAT\x78\x9c\x63\x60\0\0\0\x02\0\x01\x48\xaf\xa4\x71\0\0\0\0IEND\xae\x42\x60\x82";
        let out = std::env::temp_dir().join(format!("bloom-job-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let photo = out.join("photo.png");
        std::fs::write(&photo, PIXEL).unwrap();
        let settings = Settings { outputs: out.clone(), ..Settings::default() };
        let (engine, events) = Engine::start(settings.clone());
        static EDIT_FILES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let paths = engine.rt.block_on(async {
            let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            engine.port.store(server.local_addr().unwrap().port(), Relaxed);
            tokio::spawn(async move {
                while let Ok((mut s, _)) = server.accept().await {
                    tokio::spawn(async move {
                        let mut head = vec![0; 8192];
                        let n = s.peek(&mut head).await.unwrap();
                        if head[..n].starts_with(b"GET /ws?clientId=") {
                            let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                            let say = |kind: &str, data: Value| Message::text(json!({ "type": kind, "data": data }).to_string());
                            for m in [
                                say("status", json!({})),
                                say("progress", json!({ "prompt_id": "other", "node": "sampler", "value": 9 })),
                                say("progress", json!({ "prompt_id": "p1", "node": "decoded", "value": 7 })),
                                say("progress", json!({ "prompt_id": "p1", "node": "sampler", "value": 1 })),
                                Message::binary(b"\0\0\0\x01\0\0\0\x01JPEG".to_vec()),
                                say("execution_success", json!({ "prompt_id": "p1" })),
                            ] {
                                ws.send(m).await.unwrap();
                            }
                            while ws.next().await.is_some() {}
                            return;
                        }
                        let n = s.read(&mut head).await.unwrap();
                        let (body, ok) = match &head[..n] {
                            h if h.starts_with(b"POST /upload/image") => (br#"{"name":"photo.png"}"#.to_vec(), true),
                            h if h.starts_with(b"POST /prompt") => (br#"{"prompt_id":"p1"}"#.to_vec(), true),
                            h if h.starts_with(b"GET /history/p1") => {
                                (br#"{"p1":{"outputs":{"result":{"images":[{"filename":"a b.png","subfolder":"","type":"temp"}]}}}}"#.to_vec(), true)
                            }
                            h if h.starts_with(b"GET /view?filename=a+b.png&subfolder=&type=temp") => (PIXEL.to_vec(), true),
                            _ => (vec![], false),
                        };
                        let status = if ok { "200 OK" } else { "404 Not Found" };
                        s.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).await.unwrap();
                        s.write_all(&body).await.unwrap();
                        // Drain the rest of an upload so closing does not reset the connection.
                        let mut all = head[..n].to_vec();
                        while let Ok(Ok(more @ 1..)) = tokio::time::timeout(std::time::Duration::from_millis(50), s.read(&mut head)).await {
                            all.extend_from_slice(&head[..more]);
                        }
                        let sent = String::from_utf8_lossy(&all);
                        EDIT_FILES.fetch_add(["\"marked-bloom-0.png\"", "\"bloom-1.png\"", "\"bloom-keep.png\""].iter().filter(|name| sent.contains(**name)).count(), Relaxed);
                    });
                }
            });
            let mut recipe = Recipe { seed: 42, ..Recipe::default() };
            recipe.sources = vec![crate::recipe::Source { path: photo.clone(), width: 1, height: 1 }];
            let job = Job { id: 5, recipe };
            let files = graph::Files::default();
            let first = engine.make(&job, &files, &settings).await.unwrap();
            let second = engine.make(&job, &files, &settings).await.unwrap();
            // Of two pictures only the first has areas marked on it.
            let mut edit = Recipe { mode: crate::recipe::Mode::QwenEdit, ..job.recipe.clone() };
            edit.sources.push(edit.sources[0].clone());
            edit.layout.items.push(Default::default());
            edit.edit.protect.push(Default::default());
            engine.make(&Job { id: 6, recipe: edit }, &files, &settings).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            [first, second]
        });
        assert_eq!(EDIT_FILES.load(Relaxed), 3, "the marked picture, the plain second one, and what to protect");
        assert_ne!(paths[0], paths[1], "a second image in the same second must not overwrite the first");
        assert_eq!(png_meta::read(&paths[0]).unwrap().seed, 42);
        std::fs::remove_dir_all(&out).unwrap();
        let mut seen = vec![];
        while let Ok(e) = events.try_recv() {
            match e {
                Event::Step { id: 5, step } => seen.push(format!("step {step}")),
                Event::Preview { id: 5, image } => seen.push(String::from_utf8(image).unwrap()),
                _ => {}
            }
        }
        assert_eq!(seen, ["step 1", "JPEG", "step 1", "JPEG"]);
    }
}
