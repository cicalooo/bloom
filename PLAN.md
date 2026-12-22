# Rust image diffusion app on ComfyUI: plan

Dec 22, 2026 · @Alex

## Summary and key recommendations

Build a native Rust desktop app (working name **Lumen**) on **iced + wgpu** that drives a **managed ComfyUI** over its HTTP and websocket API, with one versioned workflow template per model and mode. Phase 1 ships Krea 2 (Turbo first) and MOSS Image (SFT plus community turbo LoRAs), a first-class MOSS layout canvas, and Krea2edit in both its legacy (v1.x) and current (V2) forms.

- **Low step is the default, not an option.** Krea 2 Turbo runs at 8 steps, CFG 1, with 4-step and 2-step distill LoRAs available. MOSS Image has no official few-step model yet; the community DMD/DMD2 LoRAs (8-step, 4-step) become the app’s default MOSS path, with the 25 to 50 step official path as “Quality”.
- **The MOSS layout editor writes the layout JSON itself.** ComfyUI’s text encoder takes the JSON as the prompt string, so the app owns the canvas, coordinates and serialisation and does not depend on any custom bbox node. ComfyUI 0.42+ also ships native layout nodes, kept as a fallback.
- **Workflows are data, not code.** Each model/mode is a ComfyUI API-format JSON template plus a small binding manifest that maps app parameters to node inputs. New models are added by dropping in a template, not by recompiling.
- **The app owns models and LoRAs on disk** (download, hash, metadata, previews), and points ComfyUI at the same folders via `extra_model_paths.yaml`.
- **NVIDIA only** keeps things simple: NVML for VRAM and temperature, precision picked per GPU generation (fp8 on 40-series and up, int8 “convrot” files as the universal choice, NVFP4 on 50-series where files exist).

The biggest open questions are listed at the end; the main ones are which Krea2edit build counts as “legacy” for you, and whether you want the app to manage its own ComfyUI install or attach to yours.

## Goals and non-goals

The app is a fast, hands-on prompting workstation for still images on one Linux machine with an NVIDIA GPU.

**Goals**

- Native Rust GUI on Linux (Wayland first, X11 supported) with ComfyUI as the only inference backend.
- Phase 1 models: Krea 2 (Turbo and Raw), MOSS Image (SFT, Base and fine-tunes such as Kromoss), Krea2edit legacy (v1, v1.1, v1.2) and new (V2 Identity and General).
- Low-step inference as the default path: Turbo, DMD/DMD2 and distill LoRAs, with a one-click “Quality” fallback to the full-step recipe.
- A proper MOSS layout (bbox) editor over a blank canvas, a previous generation or an imported image.
- Full LoRA support: browse, stack, weight, trigger words, compatibility checks, metadata and previews.
- Built-in Hugging Face downloader with resumable, verified downloads into the right model folders.
- Gallery and history with full parameters embedded, and one-click reuse.

**Non-goals (phase 1)**

- Video diffusion of any kind.
- LLM chat. Prompt enhancement via an LLM is deferred too; MOSS’s own enhancer stays off by default because it can rewrite or drop boxes.
- AMD, Intel, Apple or CPU backends.
- A general node-graph editor. Power users keep ComfyUI’s own UI for that; the app can open the current job’s graph in it.
- Training LoRAs (planned as a later phase hand-off to ai-toolkit, not built in).
- Cloud or multi-user hosting.

## Research findings: the phase 1 models

All three model families run on stock ComfyUI loaders today; only Krea2edit needs a custom node pack, and MOSS low-step relies on community LoRAs.

**Krea 2** ([Comfy blog](https://blog.comfy.org/p/krea-2-open-source-models-are-now), [Comfy tutorial](https://docs.comfy.org/tutorials/image/krea/krea-2), [Comfy model page](https://docs.comfy.org/catalog/models/krea/krea-2))

- A single-stream MMDiT, quoted as 12B (Comfy blog) and 12.9B (Krea2edit V2 notes). Text encoder Qwen3-VL 4B with multi-layer feature aggregation; Qwen Image VAE. Open weights released June 2026.
- Two checkpoints: **Raw** (undistilled base for LoRA training; 52 steps, CFG 3.5, up to 1024 px a side) and **Turbo** (8 steps, CFG 1, 1024 to 2048 px, euler/simple shown in Comfy’s settings grid).
- Files from `Comfy-Org/Krea-2`: `krea2_turbo_fp8_scaled`, `krea2_turbo_int8_convrot` (13.5 GB), `qwen3vl_4b_fp8_scaled` / `qwen3vl_4b_int8_convrot`, `qwen_image_vae`. Load CLIP type is `krea2`. ComfyUI 0.26.0 or newer.
- LoRAs: train on Raw, apply on Turbo. Krea publishes style LoRAs with trigger words and a style-reference LoRA (`krea2_style_reference`, 1 or 2 reference images).
- Low-step extras by lvladikov: a **4-step** distill LoRA for Turbo (guidance 0, about 1.6x faster, matches 8-step texture) and a **2-step** draft LoRA (euler/simple, CFG 1.0, strength 1.0, still in training) ([4-step](https://comfyui-wiki.com/news/2026-08-20-krea2-turbo-4step-distill-lora), [2-step](https://comfyui-wiki.com/news/2026-09-17-krea2-2step-distill)). The two pages disagree on CFG 0 vs 1, so the template must be checked against the LoRA’s own workflow.

**Krea2edit** ([comfy-nodes/ComfyUI-Krea2Edit](https://github.com/comfy-nodes/ComfyUI-Krea2Edit), [V2 notes](https://comfyui-wiki.com/en/news/2026-10-16-krea2-edit-v2))

- Edit LoRAs on Krea 2 plus two nodes: `Krea2EditModelPatch` (source image as in-context VAE tokens; `source_latent`, optional `source_latent_b`, `fit_mode`, `ref_boost`, `ref_boost_a`, `target_latent`) and `Krea2EditGroundedEncode` (instruction encoded while Qwen3-VL sees the image; `grounding_px`). Registry name `comfyui-krea2edit`.
- **Legacy, v1 to v1.2:** one Identity Edit LoRA. v1 and v1.1 need `fit_mode: crop`; v1.2 adds `fit` geometry and `ref_boost`, grounding 384 to 768 px.
- **New, V2 (node pack 2.0.0):** two LoRAs, `krea2_identity_edit_v2` and `krea2_general_edit_v2`, plus r128 (0.91 GB) and r64 (0.46 GB) low-VRAM ranks. Adds `ref_position` / `ref_position_a` (aligned, beside, bag of features). Both LoRAs at 1.0 together breaks output; use one, or about 0.6 each.
- Recipes: Turbo, 8 steps, CFG 1, `ref_boost` 2 to 4, `grounding_px` 768 for most edits; Raw, 20 steps, CFG 3 for removals, with a second grounded encode on an empty prompt as the negative. Stay at or under 2 MP.
- Neither version documents masks; region control comes from instructions and reference placement.
- A separate path exists: [ostris/ComfyUI-Krea2-Ostris-Edit](https://github.com/ostris/ComfyUI-Krea2-Ostris-Edit) for edit LoRAs trained with ai-toolkit (up to 3 reference images, optional KV cache).

**MOSS Image** ([model card](https://huggingface.co/OpenMOSS-Team/MOSS-Image-Base), [project page](https://openmoss.ai/MOSS-Image/), [user guide](https://github.com/OpenMOSS/MOSS-Image/blob/main/USERGUIDE.md), [Comfy tutorial](https://docs.comfy.org/tutorials/image/moss-image/moss-image))

- OpenMOSS, Apache-2.0, 5B DiT, Qwen3.5 9B text encoder (prompts up to 4K tokens), FLUX.2 small VAE in fp32. Variants: Base and SFT; community fine-tune Kromoss is a drop-in replacement.
- Native in ComfyUI 0.42+: Load Diffusion Model, Load CLIP type `moss_image`, `ModelSamplingAuraFlow` (shift 5), Empty Flux 2 Latent. Files `moss_image_sft_int8_convrot` / `_bf16`, text encoder `qwen3.5_9b_w4a8_gptq` or `_int8_convrot`, `flux2-vae_small`. Also an official edit LoRA and a colour/depth control LoRA (0.43+).
- Full recipe: euler, 50 steps, CFG 3 (range 3 to 6), shift 5, skip-layer guidance on layer 22 for the negative branch. Comfy’s templates use 25 steps, CFG 2.5, er\_sde/simple. Sizes in multiples of 16, best at 1 to 2 MP.
- **Layout prompt:** a JSON string as the prompt: `summary {meta[], canvas, caption}`, `items[] {label: text|object, caption, text?, bbox}`, `bbox_format: "yxyx"`, `bbox_coord_space: "abs_centralized"` (pixels from canvas centre, x right, y down, so ±512 on 1024²). ComfyUI also has native `Create Bounding Boxes` and `MOSS-Image Layout Prompt` nodes (boxes kept in draw order, a `character_boxes` field).
- **Low step (community, all Apache-2.0):** lodestones’ Kromoss 8-step DMD and DMD2 LoRAs (euler/simple, CFG 1, shift 5, no negative, 4 steps with the `cfg-static_46000` variant) ([Kromoss](https://huggingface.co/lodestones/Kromoss)); akhaliq’s 4-step DMD LoRA for SFT (3-step draft, about 6 steps at 1536 px, 8 at 2048) ([moss-image-turbo](https://huggingface.co/akhaliq/moss-image-turbo)); a merged SFT Turbo int8 and a 4-step “rapid-moss” adapter ([unofficial roundup](https://mossimage.org/turbo/)). OpenMOSS says its own DMD distillation is in progress.
- Turbo caveats from the roundup: text and layout boxes hold up well, lighting and fine constraints drift, negative prompts do nothing at CFG 1, stay near 1 MP.

**Not confirmed:** Krea 2’s licence terms for commercial use (a Community licence exists; terms not read), exact Krea 2 Raw file names, and whether the MOSS edit LoRA works with the turbo LoRAs.

## Architecture

The GUI never builds node graphs by hand: it fills a parameter struct, a template binder turns that into an API-format workflow, and a typed client submits it and streams progress and previews back.

*Diagram: The app sends workflows to ComfyUI and owns the model library (architecture · app crates, ComfyUI, disk, GPU)*

+ Lumen app (Rust, iced + wgpu)
  + Views · Generate · MOSS layout · Krea2edit · Gallery · Library
  + workflows · templates + · bindings
  + jobs · queue, seeds, · grids
  + library · models, LoRAs, · safetensors meta
  + layout · MOSS layout · JSON
  + store · SQLite history, · gallery
  + hf · resumable, · verified
  + gpu · NVML: VRAM, · temp, driver
  + comfy-client · sends workflow JSON · streams events and previews back
+ Model library on disk · diffusion\_models, vae, · text\_encoders, loras
+ Hugging Face · Hub
+ ComfyUI (managed)
  + /prompt, /queue, /interrupt
  + /ws progress + previews
  + /view, /upload, /history
  + /object\_info, /free
  + \+ Krea2edit node pack
+ NVIDIA GPU
+ library → Model library on disk: index
+ hf → Hugging Face: fetch
+ comfy-client ↔ ComfyUI (managed): HTTP/ws
+ ComfyUI (managed) → Model library on disk: reads
+ ComfyUI (managed) → NVIDIA GPU: CUDA
+ gpu → NVIDIA GPU: NVML

Only `comfy-client` talks to ComfyUI; the library and downloader own the model folders that ComfyUI reads.

**Crates (one Cargo workspace)**

| Crate | Job |
| --- | --- |
| `comfy-client` | Async ComfyUI client (tokio, reqwest, tokio-tungstenite). Typed routes, websocket event stream, binary preview decoding, reconnect. Publishable on its own. |
| `comfy-proc` | Starts, health-checks and stops a managed ComfyUI (Python venv, port, args, logs). Attaches to an external one instead when configured. |
| `workflows` | Template registry: API-format JSON plus a TOML binding manifest per model/mode. Validates bindings against `/object_info` at startup. |
| `jobs` | Job queue, batching, seeds, A/B and grid expansion, cancellation, retry. Owns the mapping from app job to `prompt_id`. |
| `layout` | MOSS layout model: boxes, items, coordinate conversion, JSON serialise/parse, import from images’ metadata. Pure, heavily unit-tested. |
| `library` | Models and LoRAs on disk: scanning, safetensors header reads, hashes, previews, compatibility tags. |
| `hf` | Hugging Face downloader: auth, resolve, resumable range downloads, checksums, folder routing. |
| `store` | SQLite (rusqlite) for history, gallery, tags, LoRA metadata cache, settings. |
| `gpu` | NVML via `nvml-wrapper`: VRAM, utilisation, temperature, driver and compute capability. |
| `app` | The iced application: views, canvas widgets, state, theming. |

**ComfyUI API surface used** ([routes doc](https://docs.comfy.org/development/comfyui-server/comms_routes))

- `POST /prompt` with a fixed `client_id` per app session; `GET /queue`, `POST /queue` (delete pending), `POST /interrupt`.
- `GET /ws?clientId=` for `status`, `execution_start`, `executing`, `progress`, `executed`, `execution_cached`, `execution_error`, plus binary preview frames (JPEG/PNG latent previews). Newer builds negotiate feature flags and can send previews tagged with node metadata; the client should handle both.
- `GET /history/{prompt_id}` and `GET /view` to fetch outputs; `POST /upload/image` and `/upload/mask` for imports and edit sources.
- `GET /object_info` (template validation, enum values such as sampler and LoRA lists), `GET /models/{folder}`, `GET /system_stats`, `POST /free` (unload models on demand), `GET /features`.
- Launch ComfyUI with `--preview-method taesd` (or `latent2rgb` as the cheap fallback) so the websocket carries live previews.

**Managed vs external ComfyUI**

- **Managed (default):** the app installs ComfyUI into its data folder with a pinned commit, a uv-managed venv with the right CUDA PyTorch wheel, and the pinned custom node packs (Krea2edit). It writes `extra_model_paths.yaml` so ComfyUI reads the app’s model library. Updates are explicit, with rollback to the previous pin.
- **External:** point at a URL (local or LAN). The app checks `/object_info` for the nodes each template needs and greys out modes that are missing, with a “what’s missing” panel.

**Template binding manifest (sketch)**

```toml
id = "krea2.turbo.t2i"
requires_nodes = ["KSampler", "CLIPLoader", "UNETLoader"]
[bind]
prompt   = { node = "6",  input = "text" }
seed     = { node = "3",  input = "seed" }
steps    = { node = "3",  input = "steps", default = 8 }
cfg      = { node = "3",  input = "cfg",   default = 1.0 }
width    = { node = "5",  input = "width" }
loras    = { inject = "lora_chain", after = "12", class = "LoraLoaderModelOnly" }
```

LoRA stacks, optional style-reference images and edit sources are inserted as small sub-graphs at named anchor points, so one template covers every LoRA count.

## GUI stack recommendation

Use **iced** on its wgpu renderer, with custom `canvas` and `shader` widgets for the image viewport and the layout editor.

| Option | Fit for this app | Main drawback |
| --- | --- | --- |
| **iced** (recommended) | Retained Elm-style state suits a long-lived app with queues, history and many panels. wgpu renderer, custom shader widget for zoom/pan of large textures, async `Task`s fit the websocket stream. Proven on Wayland by System76’s COSMIC desktop (libcosmic is built on iced). MIT. | Smaller widget catalogue than GTK; you build some widgets (dockable panels, rich text field) yourself. |
| egui | Fastest to prototype; excellent for the canvas and tool panels; wgpu or glow. Apache-2.0. | Immediate mode makes a big, stateful app with polished “modern” styling harder; repaint discipline needed with many textures. Good fallback or for a debug overlay. |
| gtk4-rs + relm4 | Most native GNOME look (libadwaita), mature text input, file dialogs, accessibility. | Custom GPU canvas is more work (GtkGLArea or snapshot API); look is GNOME-specific. |
| Slint | Declarative UI, good tooling, wgpu or Skia. | Licence is GPLv3, royalty-free with attribution, or commercial; custom canvas drawing is less flexible. |
| Tauri | Fast UI iteration with web tech. | WebKitGTK on Linux is the weak spot for GPU-heavy image views; splits the app into Rust plus TypeScript. |

Sources for the general comparison: [pistack 2026 comparison](https://www.pistack.xyz/posts/2026-08-25-rust-gui-frameworks-egui-iced-slint-comparison/). The COSMIC and WebKitGTK points are from my own knowledge, not from a page read for this plan.

**Supporting crates:** `image` and `fast_image_resize` for decode and thumbnails, `png` (tEXt/iTXt chunks for metadata), `rfd` (xdg-desktop-portal file dialogs), `notify` (watch model folders), `arboard` (clipboard images on Wayland), `directories` (XDG paths), `tracing` for logs, `rusqlite` for the store, `safetensors` for header reads, `nvml-wrapper` for the GPU.

## Phase 1 model support matrix

Each row is one shipped template; the app’s speed selector (Draft / Fast / Quality) picks between rows of the same model.

| Template | Base + adapter | Steps / CFG | Sampler / sched / shift | Notes |
| --- | --- | --- | --- | --- |
| Krea 2 Draft | Turbo + 2-step LoRA | 2 / 1.0 | euler / simple | Previews only; LoRA still in training |
| Krea 2 Fast | Turbo + 4-step LoRA | 4 / per LoRA workflow | per LoRA workflow | Default once verified |
| Krea 2 Turbo | Turbo | 8 / 1 | euler / simple | Official recipe, 1 to 4 MP |
| Krea 2 Quality | Raw | 52 / 3.5 | template default | Up to 1024 px a side; negative prompt active |
| Krea 2 Style ref | Turbo int8 + style-reference LoRA | 8 / 1 | euler / simple | 1 or 2 reference images |
| Krea2edit legacy | Turbo or Raw + Identity v1, v1.1 or v1.2 | 8 / 1 (Turbo) | euler / simple | `fit_mode` crop for v1/v1.1, fit for v1.2 |
| Krea2edit V2 Identity | Turbo + Identity V2 (full, r128, r64) | 8 / 1 | euler / simple | `ref_boost` 1 to 3, `ref_position` |
| Krea2edit V2 General | Turbo, or Raw for removals | 8 / 1, or 20 / 3 | euler / simple | Raw path adds grounded empty negative |
| MOSS Draft | SFT + 4-step DMD LoRA (or 3-step) | 4 / 1 | euler / simple / 5 | No negative, SLG off, near 1 MP |
| MOSS Fast | SFT or Kromoss + 8-step DMD/DMD2 LoRA | 8 / 1 | euler / simple / 5 | Default MOSS path |
| MOSS Quality | SFT or Base | 25 / 2.5 to 50 / 3 | er\_sde or euler / simple / 5 | SLG layer 22, negative prompt |
| MOSS Layout | any MOSS row | as row | as row | Prompt is the layout JSON from the editor |

Precision options per row: bf16, fp8 scaled (Krea 2), int8 convrot (both), w4a8 GPTQ text encoder (MOSS). Pairing rule: the Kromoss OPD-priming LoRA is only offered with the OPD-priming base, and lodestones’ update-11000 LoRAs only with that checkpoint, as the [Kromoss card](https://huggingface.co/lodestones/Kromoss) says.

## MOSS Image layout (bbox) editor

The editor is a canvas where every box is a layout item with its own caption, label and optional rendered text; the app serialises it straight into MOSS’s layout JSON, so what you draw is exactly what the model reads.

**Canvas**

- Canvas size equals the output size, snapped to multiples of 16, with presets at 1, 1.5 and 2 MP and common ratios. Resizing the canvas offers “scale boxes with canvas”, because MOSS does not rescale boxes for you.
- Background modes: **Blank**, **Previous generation** (pick from gallery or the strip under the canvas), **Imported image** (file, drag and drop, or clipboard). A background opacity slider and a grid/rule-of-thirds overlay.
- Tools: draw box, select/move/resize (8 handles), duplicate, delete, nudge with arrows (Shift = 16 px), snap to grid, edges and other boxes, lock box, hide box.
- Live coordinate readout in both pixel (top-left origin) and MOSS (centre origin, yxyx) form.

**Items panel (the layers list)**

- One row per box, in draw order, which is the order items are written to JSON. Drag rows to reorder; colour swatch matches the box on canvas.
- Per item: label (`object` or `text`; a “character” flag for people, mirroring the native node’s `character_boxes`), caption (multi-line), rendered text for `text` items (with explicit line breaks), enable toggle.
- Global fields above the list: summary caption, `meta` tags (chips such as poster, photo, anime, illustration), `canvas` (default `single`).
- A **JSON tab** shows the exact string that will be sent, editable both ways: edit the JSON and the boxes move; move a box and the JSON updates.

**Coordinate rule (in the `layout` crate)**

For a canvas W × H and a box with top-left (x0, y0) and bottom-right (x1, y1) in pixels: `bbox = [y0 − H/2, x0 − W/2, y1 − H/2, x1 − W/2]`, rounded to integers, with `bbox_format: "yxyx"` and `bbox_coord_space: "abs_centralized"` ([user guide](https://github.com/OpenMOSS/MOSS-Image/blob/main/USERGUIDE.md)). Property tests check round-trips and canvas-edge clamping.

**Using previous generations and imports**

1. **Trace (default):** the image is only a visual guide for placing boxes; nothing is sent to the model.
2. **Reuse layout:** if the image came from this app (or carries MOSS layout JSON in its metadata), its boxes load as editable items.
3. **Refine (img2img):** the background is VAE-encoded and sampled with a denoise slider, with the layout JSON as the prompt.
4. **Edit:** routes to the MOSS edit LoRA (`edit_format` Moss-Image-Edit, CFG 4) when installed. Whether edit and layout prompts combine well is not documented, so this stays experimental.

**Generation from the editor**

- Generate sends the layout JSON as the text-encoder prompt through the selected MOSS row (Draft, Fast or Quality). The prompt enhancer is forced off, because it can rewrite text and drop boxes.
- Results land in a strip under the canvas; clicking one sets it as the background, so you iterate in place.
- Overlay toggle: show the boxes over the result to see what moved.
- Fallback path: if a template prefers ComfyUI’s native `MOSS-Image Layout Prompt` node, the app passes the same boxes to it instead.

**Import and export**

- Save and load `.lumen-layout.json` (the MOSS JSON plus app-only fields: colours, locks, background reference).
- Copy and paste raw MOSS JSON, including from MOSS’s own prompt enhancer drafts (top-left `xyxy` with width and height), which the app converts.
- Every generated PNG embeds the layout JSON, so layouts travel with images.
- A layout library with reusable presets (poster title band, two-person scene, product shot with label).

**My suggestions**

- Box “prompt snippets” that drag onto a box to fill its caption.
- Optional auto-proposed boxes from an imported image using a detection node in ComfyUI (phase 3; needs a detector model choice).
- A text-fit preview that estimates whether the rendered text will fit the box at the chosen size.

## Krea2edit flow

Edit is its own workspace: source image(s) on the left, instruction and controls in the middle, results on the right, with the version picked from the installed LoRA rather than a manual switch.

**Flow**

1. Pick a source: drag in, paste, or send from the gallery or the MOSS editor. Optional second reference (scene + person composites).
2. Choose a task: **Identity** (restage a person) or **General** (remove, recolour, relight, swap background, add, rewrite sign text, restyle). Legacy builds only offer Identity.
3. Write the instruction. Presets per task fill a starting phrase.
4. Pick speed: Turbo 8 steps by default; “Removal” auto-switches to Raw, 20 steps, CFG 3 and adds the grounded empty negative.
5. Generate a batch of seeds; compare side by side or with a before/after slider; send any result back as the new source to chain edits.

**Legacy vs new**

| Setting | Legacy (v1, v1.1) | Legacy (v1.2) | V2 |
| --- | --- | --- | --- |
| LoRAs | Identity v1 / v1.1 | Identity v1.2 | Identity V2 or General V2 (full, r128, r64) |
| `fit_mode` | crop | fit | fit |
| `ref_boost` | hidden | shown | shown, plus `ref_boost_a` |
| `ref_position` | hidden | hidden | aligned, beside, bag of features (marked experimental) |
| `grounding_px` | 512 to 1536 | 384 to 768 | 768 default |

- The library tags each edit LoRA with its version from filename and safetensors metadata; the panel shows only the controls that version supports. A manual override stays available.
- V2 nodes still run v1.x weights ([node pack](https://github.com/comfy-nodes/ComfyUI-Krea2Edit)), so one pinned node pack covers both. If you need the pre-2.0 node pack for exact legacy reproduction, the managed install can pin a second ComfyUI profile.
- Running both V2 LoRAs is allowed only with a warning and both capped near 0.6.
- The ai-toolkit edit path ([Ostris nodes](https://github.com/ostris/ComfyUI-Krea2-Ostris-Edit)) is a phase 2 template for your own trained edit LoRAs.

**Masks**

Neither Krea2edit version documents mask input. The app offers a **protect mask** instead: you paint areas to keep, and after sampling the app composites the untouched source back through the mask with feathering (in ComfyUI via a composite node, or client-side). It is labelled as a composite, not model guidance.

**Auto-handling**

- Source images are resized to stay at or under 2 MP and to the model’s multiple, with the original kept for the composite.
- Results store the source hash and edit version in metadata, so “edit again” restores the exact setup.

## LoRA manager

LoRAs are first-class library items with a detected base model, trigger words and a preview, and speed adapters (distill/DMD LoRAs) sit in their own slot so they never get mixed up with style LoRAs.

**Library and detection**

- Scan `loras/` (and subfolders) on start and on file change. Read only the safetensors header: tensor names, shapes and `__metadata__`, so a 1 GB file is indexed in milliseconds.
- Detect the target architecture from key names and tensor shapes (Krea 2 vs MOSS layer layouts), backed by metadata fields such as `modelspec.architecture` and kohya `ss_*` keys. Unknown files are flagged, not hidden.
- Classify kind: style/character, speed adapter (distill, DMD, turbo), edit (Krea2edit legacy/V2, MOSS edit), control (MOSS colour/depth), style reference.
- Trigger words from metadata (`ss_tag_frequency`, model card text saved at download), editable, with a “insert triggers” button.
- Hash (SHA-256 plus the short AutoV2-style hash) for dedupe and for matching against downloaded model cards.

**Using LoRAs**

- Stack panel: add by search or drag from the browser; per-LoRA strength slider (default from metadata or 1.0), enable toggle, reorder, solo.
- Compatibility guard: incompatible LoRAs are greyed for the current model with the reason shown; you can force it.
- **Speed slot:** one adapter at a time, chosen by the Draft/Fast/Quality selector, with the pairing rules from the matrix (for example the Kromoss OPD LoRA only with its base).
- Krea 2 tip built in: LoRAs trained on Raw are marked “works on Turbo”.
- Weight sweep: render a grid across strengths (for example 0.4 to 1.2) or across two LoRAs’ strengths, with a fixed seed.
- Saved stacks (“recipes”) that can be applied with one click and are stored in each image’s metadata.

**Previews and metadata**

- Preview sources in order: sidecar image (`name.preview.png`), first image of the saved model card, or a generated thumbnail using a standard prompt you choose.
- Detail view: base model, rank and size, training metadata, trigger words, licence (from the card), source URL, notes, your rating, and every gallery image that used it.
- Optional, off by default: look up hashes on Hugging Face or Civitai for names and previews. Off by default because it sends hashes to a third party.

## Hugging Face downloader

The downloader installs whole model bundles in one click (diffusion model + text encoder + VAE + speed LoRA) and also takes any repo or file URL, verifying every file against its LFS SHA-256.

**Sources and auth**

- Paste a repo id, a repo URL, or a single file URL; browse the repo’s file tree with sizes before choosing.
- Token from, in order: the app’s keyring entry (Secret Service via the `keyring` crate), `HF_TOKEN`, then `~/.cache/huggingface/token`. Never written to logs or the SQLite store.
- Gated repos: the app detects the 401/403, opens the repo page in your browser for you to accept its terms, then retries. Accepting terms stays your step.

**Transfer**

- List files and LFS hashes with the Hub tree API; download from `resolve/{revision}/{path}` with HTTP Range requests, several parallel connections per large file, writing to `name.part` with a state record in SQLite.
- Resume after pause, crash or reboot; retries with backoff; optional bandwidth cap; queue with priorities.
- Pin a revision (commit hash) so a re-download is identical, and record it in the library.
- Check free disk space before starting, and warn when a bundle will not fit.
- Consider the official `hf-hub` Rust crate for URL resolution and auth, with the app’s own chunked downloader on top. The Hub’s newer Xet storage backend is served through the same resolve URLs; test this early because it changes redirect and range behaviour.

**Verification and placement**

- After download: SHA-256 against the LFS hash, then a safetensors header parse. A mismatch keeps the file quarantined with a retry button.
- Routing rules place files by type: diffusion models to `diffusion_models/`, text encoders to `text_encoders/`, VAEs to `vae/`, LoRAs to `loras/`, with a confirm dialog when a guess is uncertain.
- The model card (README) and its first image are saved beside the file for previews, trigger words and licence display.

**Curated catalogue (my suggestion)**

A small versioned JSON catalogue shipped with the app lists the phase 1 bundles, for example “Krea 2 Turbo fp8”, “Krea 2 Turbo int8”, “MOSS SFT int8 + 8-step LoRA”, “Krea2edit V2 r128”, each with repo, revision, files, sizes and the VRAM tier it suits. The catalogue can be updated without an app release. A ModelScope mirror for MOSS is a later option.

## Gallery and history

Every output is saved with a complete, versioned recipe in the PNG and in SQLite, so any image can be reproduced or remixed with one click.

**What is stored per image**

- PNG `iTXt` chunks: `lumen` (the app’s JSON recipe: model row, template id and version, prompt or layout JSON, seed, steps, CFG, sampler, size, LoRA stack with hashes and strengths, speed adapter, edit sources by hash, ComfyUI commit) and `prompt` / `workflow` (the exact API graph sent, so ComfyUI itself can load the image).
- SQLite row: paths, thumbnail, timings (queue, sample, decode), peak VRAM from NVML, rating, tags, collection, parent image for edits and refinements.
- Optional WebP/JPEG export with metadata in XMP, plus a “strip metadata” export for sharing.

**Browsing**

- Virtualised grid with GPU-uploaded thumbnails (fast\_image\_resize), smooth at tens of thousands of images.
- Filters: model, template, LoRA, date, rating, tag, collection, has-layout, edit chain. Full-text search over prompts and layout captions (SQLite FTS5).
- Viewer: zoom/pan, 1:1, A/B compare (slider or side by side), flip between seeds of the same job, overlay of the MOSS boxes used.
- Lineage view: an edit or refinement chain shown as a strip from the original to the latest.

**One-click reuse**

- **Reuse all:** loads every parameter into the generator or editor that made it.
- **Reuse prompt / layout / LoRAs / seed** separately, and **Vary**: same recipe, new seed, or a small step/strength nudge.
- **Send to:** MOSS editor (as background or with its layout), Krea2edit (as source), refine/upscale.
- Drag any PNG made by this app or by ComfyUI into the window to load its recipe; ComfyUI-only images load as “workflow imported” with the parameters the binder can recognise.

**Housekeeping**

- Trash with a 30-day undo, bulk delete by rating, and “keep only the best of each batch”.

## QoL features (my suggestions)

Everything in this section is my addition beyond your spec, aimed at keeping low-step iteration fast and hands-on; each item is tagged with the phase I would put it in.

**Prompting**

- Prompt editor with syntax highlighting for trigger words and wildcards, token counter per encoder (Qwen3-VL, Qwen3.5), and undo history per field. (P1)
- Prompt snippets and styles library, inserted by drag or `/` command. (P1)
- Wildcards and `{a|b|c}` alternation expanded client-side, with the resolved prompt saved per image. (P2)
- Long-prompt helper for Krea 2 (it prefers detailed prompts): sectioned fields for subject, setting, lighting, camera, style that join into one prompt. (P2)

**Iteration speed**

- **Live mode:** with the 2-step or 4-step adapter, regenerate automatically a moment after you stop typing, cancelling the previous job. (P1, Krea 2 first)
- Draft-then-final: pick a draft, press one key to rerun the same seed at Turbo or Quality. (P1)
- Seed lock, seed batch (N seeds in one job), and “vary seed” by small offsets. (P1)
- X/Y grids over any two bound parameters (steps, CFG, LoRA strength, sampler, prompt S/R). (P2)
- Queue panel with reorder, pause, cancel, duplicate and a “run after current” slot. (P1)

**Workspace**

- Keyboard-first: Ctrl+Enter generate, Esc cancel, number keys for rating, a command palette (Ctrl+K). (P1)
- Resolution picker by aspect ratio and megapixels, snapped to each model’s multiple. (P1)
- Dark and light themes, accent colour, adjustable density; dockable panels with saved layouts per workspace. (P2)
- Clipboard in and out for images (Wayland-safe), and drag results straight into other apps. (P1)
- Desktop notifications when a long batch finishes. (P2)

**Output**

- Upscale and detail pass: model upscaler plus a low-denoise refine at about 0.6 for 1.5x steps (the approach Comfy’s MOSS guide uses). (P2)
- Export presets (format, size, metadata on/off, naming pattern). (P1)

**Reliability and transparency**

- “Open this job in ComfyUI” to inspect or tweak the exact graph. (P1)
- Health panel: ComfyUI status, missing nodes per template, model files present, VRAM, last errors with the ComfyUI traceback. (P1)
- Template self-test: one tiny render per installed template to confirm the setup after updates. (P2)
- Settings and library backup/restore as one archive (no models). (P3)

## NVIDIA specifics

The app reads the GPU through NVML at startup and picks file precision, launch flags and default speed rows per VRAM tier, all overridable.

**Detection (NVML)**

- GPU name, VRAM total/free, compute capability, driver version, temperature, power, utilisation, polled about once a second for a small status bar graph.
- Driver check against the CUDA version of the pinned PyTorch wheel, with a clear message if the driver is too old.
- Multi-GPU: pick the device (sets `CUDA_VISIBLE_DEVICES` for the managed ComfyUI); later, optionally put the text encoder on a second GPU.

**Precision by generation**

| GPU family | Default diffusion weights | Notes |
| --- | --- | --- |
| RTX 30 (Ampere) | int8 convrot | fp8 files load but compute is upcast, so they only save memory |
| RTX 40 (Ada) | fp8 scaled | Native fp8; int8 as alternative |
| RTX 50 (Blackwell) | fp8, or NVFP4 where published | NVFP4 is mentioned for Krea 2 but no files were confirmed |

**VRAM tiers (starting points, to be measured)**

- **12 GB:** MOSS int8 + w4a8 text encoder with the 8-step LoRA (one tester reports about 24 s per 1 MP on an RTX 3060, [roundup](https://mossimage.org/turbo/)); Krea 2 int8 with text encoder offloaded, likely slower.
- **16 GB:** Krea 2 fp8 or int8 at reasonable sizes, per [Matt Farmer’s guide](https://mattfarmer.ai/krea-2-comfyui).
- **24 GB+:** comfortable for both; about 15 s per Krea 2 Turbo image on an RTX 4090 in that guide.

**Memory management**

- Launch flags chosen per tier: `--reserve-vram`, `--lowvram` / `--novram` for small cards, `--use-sage-attention` when SageAttention is installed, `--fast` options where the GPU supports them. Shown and editable in settings.
- Model family switch (Krea 2 to MOSS): call `POST /free` with unload when the two will not fit together, so you do not hit swap-in stalls mid-job.
- Text encoder placement option (GPU, CPU) and an “encode once” cache: unchanged prompts reuse conditioning across seeds (ComfyUI already caches unchanged node outputs; the app keeps the encoder branch identical to benefit).
- Optional `torch.compile` toggle per template, disabled automatically for MOSS Quality, where skip-layer guidance needs eager mode.
- OOM handling: on `execution_error` with an out-of-memory message, offer one-click retry at a smaller size, with tiled VAE decode, or with the next lower precision.

## Data and storage layout

The app follows XDG paths and keeps models in one library that the managed ComfyUI reads through `extra_model_paths.yaml`, so nothing is duplicated.

```text
~/.config/lumen/
  settings.toml            # UI, GPU, launch flags, paths
  keyring entry            # HF token lives in Secret Service, not here
~/.local/share/lumen/
  lumen.db                 # SQLite: history, gallery, tags, LoRA cache, downloads
  comfyui/                 # managed install (pinned commit)
    venv/                  # uv-managed Python + CUDA torch
    custom_nodes/          # pinned packs (Krea2edit)
    extra_model_paths.yaml # points at models/ below
  templates/               # shipped + user workflow templates and manifests
  layouts/                 # saved MOSS layouts and presets
  catalogue.json           # curated download bundles
~/.local/share/lumen/models/   (or any folder you choose, e.g. a big disk)
  diffusion_models/  text_encoders/  vae/  loras/  upscale_models/
  .meta/<sha256>.json      # cached headers, cards, previews
~/Pictures/lumen/YYYY/MM/DD/   # outputs, user-configurable naming pattern
~/.cache/lumen/
  thumbs/  previews/  downloads/*.part
```

- An existing ComfyUI models folder can be adopted as the library in place, with no copying.
- Templates are plain files, so you can add your own: drop an API-format JSON and a manifest, and the app validates it on next start.
- The SQLite schema is versioned with migrations from day one.

## Phased roadmap

Phase 1 is the MVP that covers your whole spec; phases 0 and 1 are sequenced so that a real image comes out of the app before any feature work starts.

*Diagram: Four phases, each closed by a working-software gate (roadmap · 4 phases, 3 gates)*

+ Foundations · Phase 0
+ comfy-client: HTTP and websocket, live previews, typed errors · Managed ComfyUI install (pinned commit, venv) or attach to external · Template binder and manifests; Krea 2 Turbo text-to-image end to end · iced shell: prompt panel, viewport, queue, NVML status bar
+ Gate: a Krea 2 Turbo image with live preview, generated from the app
+ Core (MVP) · Phase 1
+ MOSS Draft, Fast and Quality rows, and the layout (bbox) editor · Krea2edit legacy (v1 to v1.2) and V2 Identity and General · LoRA manager with speed slot; Hugging Face downloader and catalogue · Gallery and history with embedded recipes and one-click reuse · VRAM tiers and precision defaults, health panel, AppImage build
+ Gate: every phase 1 template passes self-test on a 12 GB and a 24 GB card
+ Polish · Phase 2
+ Live mode, X/Y grids, wildcards, draft-then-final · Upscale and refine pass; protect mask for edits · Krea 2 style reference, MOSS colour/depth control, Ostris edit path · Themes, dockable panels, Flatpak
+ Gate: a week of daily use without opening ComfyUI's own UI
+ Extend · Phase 3
+ LLM prompt assist (the deferred chat feature) · Detector-proposed layout boxes; new models added as templates · LoRA training hand-off to ai-toolkit
+ Foundations — Core (MVP)
+ Core (MVP) — Polish
+ Polish — Extend
+ Foundations — comfy-client: HTTP and websocket, live previews, typed errors
+ Core (MVP) — MOSS Draft, Fast and Quality rows, and the layout (bbox) editor
+ Polish — Live mode, X/Y grids, wildcards, draft-then-final
+ Extend — LLM prompt assist (the deferred chat feature)

Phases are ordered, not dated: no timeline was given, and each gate is a working-software check rather than a date. Gates 1 and 2 use your own hardware once you confirm which GPUs to target.

## Risks and open questions

The largest risk is churn: all three model families and their low-step adapters changed monthly during 2026, so pinning and template versioning matter more than any single feature.

**Risks and mitigations**

| Risk | Mitigation |
| --- | --- |
| ComfyUI node or input names change between releases | Pinned ComfyUI commit; templates validated against `/object_info` on start; template self-test |
| MOSS low-step depends on community LoRAs that keep changing (v2, v3, checkpoint pairing) | Catalogue pins revisions; pairing rules in the library; Quality path always available; swap in the official DMD model when OpenMOSS ships it |
| Krea2edit V2 placement modes “beside” and “bag of features” are untrained or experimental | Default to aligned; label the others experimental |
| Websocket preview format and feature flags differ across ComfyUI versions | Client handles both legacy and metadata-tagged binary previews; contract tests against the pinned version |
| Krea 2 licence may limit commercial use of outputs or redistribution of weights | App never redistributes weights; shows each model’s licence from its card |
| VRAM pressure when switching between Krea 2 (12B) and MOSS (5B + 9B encoder) | Explicit unload on family switch; tier-based precision defaults |
| iced widget gaps (docking, rich text input) | Budget time in phase 1 for custom widgets; egui fallback for the canvas if needed |
| Hugging Face Xet storage changes download behaviour | Use `hf-hub` for resolution; test range and resume early |

**Questions only you can answer**

1. By “Krea2edit legacy”, do you mean the v1 to v1.2 Identity LoRAs on today’s node pack, or the pre-2.0 node pack itself for exact reproduction? The plan assumes the first.
2. Should the app manage its own ComfyUI install, attach to your existing one, or both? The plan defaults to managed with an external option.
3. Is the Ostris ai-toolkit edit path (for your own trained edit LoRAs) in scope for phase 1 or later?
4. Which GPU(s) and VRAM are you targeting first? This sets the default precision and the speed rows that must feel instant.
5. Licence for the app itself (MIT/Apache-2.0 like your other repos, or GPL)? And is the working name “Lumen” fine as a placeholder?
6. Should the Krea 2 style-reference LoRA and MOSS colour/depth control count as phase 1, or wait for phase 2?

**Facts I could not confirm**

- Krea 2 licence terms; exact Raw file names; whether NVFP4 Krea 2 files exist.
- The 4-step Krea 2 LoRA’s correct CFG (0.0 on one page, 1.0 is ComfyUI’s “no CFG”).
- Whether MOSS’s edit LoRA combines with layout prompts or turbo LoRAs.
- The exact names and formats of ComfyUI’s newest websocket preview messages; to be read from the pinned `server.py`.

## Sources

Pages opened for this plan, 21 to 22 December 2026:

- [Krea 2 Open-Source Models are now available in ComfyUI](https://blog.comfy.org/p/krea-2-open-source-models-are-now) (Comfy blog)
- [Krea 2 tutorial](https://docs.comfy.org/tutorials/image/krea/krea-2) and [Krea 2 model page](https://docs.comfy.org/catalog/models/krea/krea-2) (Comfy docs)
- [Krea 2 open-source landing page](https://www.krea.ai/krea-2-open-source) (Krea)
- [Krea 2 in ComfyUI](https://comfyui.nomadoor.net/en/basic-workflows/krea-2/) and [Krea 2 ComfyUI guide](https://mattfarmer.ai/krea-2-comfyui) (community)
- [Krea 2 Turbo 4-step distill LoRA](https://comfyui-wiki.com/news/2026-08-20-krea2-turbo-4step-distill-lora) and [2-step distill LoRA](https://comfyui-wiki.com/news/2026-09-17-krea2-2step-distill) (ComfyUI Wiki)
- [ComfyUI-Krea2Edit](https://github.com/comfy-nodes/ComfyUI-Krea2Edit), [Krea 2 Edit V2](https://comfyui-wiki.com/en/news/2026-10-16-krea2-edit-v2), [ComfyUI-Krea2-Ostris-Edit](https://github.com/ostris/ComfyUI-Krea2-Ostris-Edit)
- [MOSS-Image-Base model card](https://huggingface.co/OpenMOSS-Team/MOSS-Image-Base), [MOSS-Image project page](https://openmoss.ai/MOSS-Image/), [MOSS-Image user guide](https://github.com/OpenMOSS/MOSS-Image/blob/main/USERGUIDE.md), [MOSS-Image ComfyUI README](https://github.com/OpenMOSS/MOSS-Image/blob/main/comfyui/README.md)
- [MOSS Image tutorial](https://docs.comfy.org/tutorials/image/moss-image/moss-image) (Comfy docs)
- [Kromoss](https://huggingface.co/lodestones/Kromoss), [moss-image-turbo](https://huggingface.co/akhaliq/moss-image-turbo), [MOSS-Image Turbo roundup](https://mossimage.org/turbo/) (unofficial)
- [Text Encode (MOSS Image) node](https://comfy.icu/node/TextEncodeMossImage) and [MOSS-Image regional prompting article](https://note.com/da2el_ai/n/nb02382dc5ec6?hl=en) (community)
- [ComfyUI server routes](https://docs.comfy.org/development/comfyui-server/comms_routes) (Comfy docs)
- [Rust GUI frameworks in 2026: egui vs iced vs Slint](https://www.pistack.xyz/posts/2026-08-25-rust-gui-frameworks-egui-iced-slint-comparison/)
