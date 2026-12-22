//! Hugging Face: sign-in shared with the `hf` command line, file lists and resumable downloads.
use crate::paths;
use anyhow::{Context, Result, anyhow, bail, ensure};
use futures_util::StreamExt;
use reqwest::{Client, RequestBuilder, StatusCode, header::RANGE};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const HUB: &str = "https://huggingface.co";

/// Same places, same order, as the `hf` command line. Never logged or stored by bloom.
fn token() -> Option<String> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let file = || {
        let path = env("HF_TOKEN_PATH").map(PathBuf::from).unwrap_or_else(|| {
            env("HF_HOME").map(PathBuf::from).unwrap_or_else(|| gtk::glib::user_cache_dir().join("huggingface")).join("token")
        });
        std::fs::read_to_string(path).ok()
    };
    env("HF_TOKEN").or_else(file).map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

fn signed(req: RequestBuilder) -> RequestBuilder {
    match token() {
        Some(t) => req.bearer_auth(t),
        None => req,
    }
}

/// The account name, or `None` when signed out or the saved token has expired.
pub async fn whoami(http: &Client) -> Result<Option<String>> {
    if token().is_none() {
        return Ok(None);
    }
    let res = signed(http.get(format!("{HUB}/api/whoami-v2"))).send().await?;
    if res.status() == StatusCode::UNAUTHORIZED {
        return Ok(None);
    }
    let v: Value = res.error_for_status()?.json().await?;
    Ok(v["name"].as_str().map(Into::into))
}

/// Browser sign-in through `hf`, so the login is shared with the command line both ways.
/// Calls `on_code` with the page to open and the code to confirm there.
pub async fn sign_in(on_code: impl FnOnce(String, String)) -> Result<()> {
    let bundled = paths::install().join("venv/bin/hf");
    let hf = if bundled.exists() { bundled } else { "hf".into() };
    let mut child = tokio::process::Command::new(hf)
        .args(["auth", "login", "--force", "--format", "agent"])
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("Signing in needs the hf tool, which comes with ComfyUI. Set up ComfyUI first")?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut on_code = Some(on_code);
    while let Some(line) = lines.next_line().await? {
        if let Some((url, code)) = parse_code(&line)
            && let Some(f) = on_code.take()
        {
            f(url, code);
        }
    }
    ensure!(child.wait().await?.success(), "Hugging Face did not confirm the sign-in. Try again");
    Ok(())
}

fn parse_code(line: &str) -> Option<(String, String)> {
    let url = line.split_whitespace().find(|w| w.starts_with("https://"))?;
    let code = line.split("enter the code ").nth(1)?.split_whitespace().next()?;
    Some((url.into(), code.trim_end_matches('.').into()))
}

#[derive(Clone, Debug)]
pub struct Remote {
    pub path: String,
    pub bytes: u64,
    pub sha256: Option<String>,
}

fn remote(v: &Value) -> Option<Remote> {
    Some(Remote {
        path: v["path"].as_str()?.into(),
        bytes: v["lfs"]["size"].as_u64().or(v["size"].as_u64())?,
        sha256: v["lfs"]["oid"].as_str().map(Into::into),
    })
}

/// Accepts `owner/name`, a repo page, or a file page. Returns the repo and the file if one was named.
pub fn parse_address(text: &str) -> Option<(String, Option<String>)> {
    let text = text.trim().split(['?', '#']).next()?;
    let rest = text.trim_start_matches("https://").trim_start_matches("huggingface.co/").trim_start_matches("hf.co/");
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    let plain = |p: &str| p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if parts.len() < 2 || !plain(parts[0]) || !plain(parts[1]) {
        return None;
    }
    let file = (parts.len() > 4 && ["blob", "resolve"].contains(&parts[2])).then(|| parts[4..].join("/"));
    Some((parts[..2].join("/"), file))
}

pub async fn list(http: &Client, repo: &str) -> Result<Vec<Remote>> {
    let res = signed(http.get(format!("{HUB}/api/models/{repo}/tree/main?recursive=true"))).send().await?;
    let v: Value = allowed(res, repo)?.json().await?;
    let files = v.as_array().into_iter().flatten().filter_map(remote);
    Ok(files.filter(|f| f.path.ends_with(".safetensors")).collect())
}

/// Turns the Hub's refusals into something the person can act on.
fn allowed(res: reqwest::Response, repo: &str) -> Result<reqwest::Response> {
    match res.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN if token().is_none() => {
            bail!("{repo} needs you to sign in to Hugging Face first")
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            bail!("Accept the terms at huggingface.co/{repo}, then try again")
        }
        StatusCode::NOT_FOUND => bail!("Nothing was found at huggingface.co/{repo}"),
        _ => Ok(res.error_for_status()?),
    }
}

/// Downloads to `dest`, resuming a `.part` file if there is one, and checks the result's SHA-256.
pub async fn download(http: &Client, repo: &str, path: &str, dest: &Path, progress: impl Fn(u64, u64)) -> Result<()> {
    let info = http.post(format!("{HUB}/api/models/{repo}/paths-info/main")).json(&json!({ "paths": [path] }));
    let v: Value = allowed(signed(info).send().await?, repo)?.json().await?;
    let file = v[0].as_object().and_then(|_| remote(&v[0])).with_context(|| format!("{path} is no longer in {repo}"))?;

    let dir = dest.parent().context("No folder to download into")?;
    tokio::fs::create_dir_all(dir).await?;
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let have = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
    let free = free_space(dir)?;
    let need = file.bytes.saturating_sub(have);
    ensure!(free > need + (1 << 30), "Not enough disk space: this needs {} and {} is free", size(need), size(free));

    let mut failures = 0;
    loop {
        let before = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
        match fetch(http, repo, &file, &part, &progress).await {
            Ok(()) => break,
            Err(e) => {
                let after = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
                failures = if after > before { 1 } else { failures + 1 };
                // A refusal will not change by asking again; a dropped connection will.
                if failures > 4 || !e.chain().any(|c| c.is::<reqwest::Error>() || c.is::<tokio::time::error::Elapsed>()) {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_secs(1 << failures)).await;
            }
        }
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

// shortcut: one connection per file, add ranged chunks if the Hub's CDN ever caps single streams
async fn fetch(http: &Client, repo: &str, file: &Remote, part: &Path, progress: &impl Fn(u64, u64)) -> Result<()> {
    let (mut hash, mut have) = {
        let part = part.to_owned();
        tokio::task::spawn_blocking(move || hash_file(&part)).await?
    };
    // Without a published checksum a bad half could not be noticed, so those start over.
    if have > file.bytes || file.sha256.is_none() {
        (hash, have) = (Sha256::new(), 0);
    }
    let mut out = tokio::fs::OpenOptions::new().create(true).write(true).truncate(false).open(part).await?;
    if have < file.bytes {
        let url = format!("{HUB}/{repo}/resolve/main/{}", file.path);
        let res = signed(http.get(url)).header(RANGE, format!("bytes={have}-")).send().await?;
        let res = allowed(res, repo)?;
        if res.status() != StatusCode::PARTIAL_CONTENT {
            (hash, have) = (Sha256::new(), 0);
        }
        out.set_len(have).await?;
        tokio::io::AsyncSeekExt::seek(&mut out, std::io::SeekFrom::Start(have)).await?;
        let mut body = res.bytes_stream();
        let mut told = std::time::Instant::now();
        while let Some(chunk) = tokio::time::timeout(Duration::from_secs(60), body.next()).await? {
            let chunk = chunk?;
            out.write_all(&chunk).await?;
            hash.update(&chunk);
            have += chunk.len() as u64;
            if told.elapsed() > Duration::from_millis(200) {
                progress(have, file.bytes);
                told = std::time::Instant::now();
            }
        }
        out.sync_all().await?;
    }
    let digest: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if have != file.bytes || file.sha256.as_ref().is_some_and(|want| *want != digest) {
        tokio::fs::remove_file(part).await?;
        return Err(anyhow!("{} arrived damaged and was thrown away. Download it again", file.path));
    }
    Ok(())
}

fn hash_file(path: &Path) -> (Sha256, u64) {
    let (mut hash, mut len) = (Sha256::new(), 0);
    if let Ok(mut f) = std::fs::File::open(path) {
        let mut buf = vec![0; 1 << 20];
        while let Ok(n @ 1..) = f.read(&mut buf) {
            hash.update(&buf[..n]);
            len += n as u64;
        }
    }
    (hash, len)
}

fn free_space(dir: &Path) -> Result<u64> {
    let path = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes())?;
    // SAFETY: `path` is a valid C string and `s` is a plain struct the call fills in.
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        ensure!(libc::statvfs(path.as_ptr(), &mut s) == 0, std::io::Error::last_os_error());
        Ok(s.f_bavail * s.f_frsize)
    }
}

pub fn size(bytes: u64) -> String {
    match bytes {
        1_000_000_000.. => format!("{:.1} GB", bytes as f64 / 1e9),
        _ => format!("{} MB", bytes.div_ceil(1_000_000)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let repo = |s: &str| parse_address(s);
        assert_eq!(repo("lodestones/Kromoss"), Some(("lodestones/Kromoss".into(), None)));
        assert_eq!(repo("https://huggingface.co/a/b/tree/main"), Some(("a/b".into(), None)));
        assert_eq!(repo("https://huggingface.co/a/b/blob/main/x/y.safetensors?download=true"), Some(("a/b".into(), Some("x/y.safetensors".into()))));
        assert_eq!(repo("just words"), None);
        assert_eq!(repo("https://huggingface.co/"), None);
    }

    #[test]
    fn reads_the_sign_in_line() {
        let line = "Ask the user to open https://huggingface.co/oauth/device?user_code=AB-12 in a browser and enter the code AB-12. The code expires in 900 seconds. Waiting for authorization...";
        assert_eq!(parse_code(line), Some(("https://huggingface.co/oauth/device?user_code=AB-12".into(), "AB-12".into())));
        assert_eq!(parse_code("Login successful"), None);
    }

    /// Network: a small real file, interrupted half way, must resume and verify.
    #[test]
    #[ignore = "downloads from huggingface.co"]
    fn resumes_and_verifies() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let dir = std::env::temp_dir().join(format!("bloom-hf-{}", std::process::id()));
        let dest = dir.join("small.safetensors");
        let (repo, path) = ("lodestones/Kromoss", "experimental/dataspace_components/Q_matrix_cfg-static_46000.safetensors");
        rt.block_on(async {
            let http = Client::new();
            download(&http, repo, path, &dest, |_, _| ()).await.unwrap();
            let whole = std::fs::read(&dest).unwrap();
            std::fs::remove_file(&dest).unwrap();
            let part = dir.join("small.safetensors.part");
            std::fs::write(&part, &whole[..whole.len() / 2]).unwrap();
            download(&http, repo, path, &dest, |_, _| ()).await.unwrap();
            assert!(std::fs::read(&dest).unwrap() == whole && !part.exists());
            std::fs::remove_file(&dest).unwrap();
            std::fs::write(&part, vec![7; whole.len() / 2]).unwrap();
            let damaged = download(&http, repo, path, &dest, |_, _| ()).await.unwrap_err();
            assert!(damaged.to_string().contains("damaged"));
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
