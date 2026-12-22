# bloom

A native Linux app for making and editing images with Krea 2 and MOSS Image. ComfyUI does the work out of sight; you never see a node graph.

- **Krea 2** text to image in 2, 4, 8 or 52 steps
- **MOSS** text to image in 4, 8, 25 or 50 steps, with boxes you draw for objects, people and text, and styles that give short prompts real camera, light and detail
- **Edit** with Krea 2 Identity 1.2 (default), Identity 2 and General 2

Identity 1.2 and the 2.0 adapters each have their own workflow and their own nodes, side by side in one ComfyUI. Switching between them needs no restart.

| Adapter | Edit nodes | Node ids |
| --- | --- | --- |
| Identity 1.2 | [comfyui-krea2edit](https://github.com/lbouaraba/comfyui-krea2edit) v1.2.5 | `Krea2EditModelPatchLegacy`, `Krea2EditGroundedEncodeLegacy` |
| Identity 2, General 2 | the same pack, v2.0.0 | `Krea2EditModelPatch`, `Krea2EditGroundedEncode` |

## Install

Needs an NVIDIA GPU, GTK 4.16 or newer, Rust, `git` and `uv`.

    scripts/install

Then open bloom from your launcher. The main button always offers the next step: set up ComfyUI, download what your current choice needs, or generate.

ComfyUI, its Python and your models live in `install/` beside this file, or wherever `BLOOM_HOME` points. Images are saved in `Pictures/bloom`, each with its full settings inside the PNG.

## Update

In the folder you cloned:

    git pull
    scripts/install

Then close bloom and open it again. Your models, images and settings are not touched. When an update needs a newer ComfyUI or newer edit nodes, the main button says "Set up ComfyUI" again; it updates what is there and keeps your models.

## Models

Download the ones bloom suggests from the Models page, or bring your own `.safetensors` files. Copy them into these folders inside `install/models/`, or drop them anywhere in bloom:

| Folder | For |
| --- | --- |
| `diffusion_models` | Krea 2 and MOSS base models |
| `text_encoders` | CLIP |
| `vae` | VAE |
| `loras` | LoRAs |

The folder buttons in bloom open them. New files show up within a few seconds, once they have finished copying. Choose the base model, CLIP and VAE beside each other on the left; a base model you pick yourself stays when you change steps.

## Drag, drop and keys

Drop an image to edit it, start from it, trace boxes over it, or reuse its settings. Ctrl+V does the same with a copied image, as long as no text or number field is active; click anywhere else to leave one. Drag any result out into another app.

| Key | Does |
| --- | --- |
| Ctrl+Enter | Generate |
| Esc | Stop, and clear what is waiting |
| Ctrl+1, 2, 3 | Krea 2, MOSS, Edit |
| Ctrl+V | Use a copied image, outside text and number fields |
| Left, Right, Delete | Browse and trash results |

On the MOSS box canvas (the Keys button there shows the same list):

| Key | Does |
| --- | --- |
| M | Move boxes, and draw on empty space |
| D | Draw, even on top of other boxes |
| Shift+drag | Draw over a box just this once |
| Ctrl+drag | Move the chosen box from anywhere |
| Alt+drag | Ignore snapping |
| Click again | Choose the box underneath |
| Tab, Shift+Tab | Next box, previous box |
| Enter | Write the caption; Enter again to come back |
| 1, 2, 3 | Object, Person, Text |
| Arrows, Ctrl+arrows | Move, resize by 1 px; with Shift by 16 |
| L, H, Delete | Lock, leave out, remove |
| Ctrl+D, Ctrl+Z, Ctrl+Shift+Z | Duplicate, undo, redo |
| Esc | Cancel a drag, stop drawing, let go of the box |

## Tests

    cargo test                 # no GPU, no network, no ComfyUI
    scripts/ui-test            # the real window on a headless compositor
    cargo test -- --ignored --skip the_whole_window   # the real ComfyUI on the CPU, a real download

No test runs a model.

`PLAN.md` is the plan bloom started from. Where the two differ, the code is right.

GPL-3.0. bloom ships no fonts: it uses your desktop's, or another installed one you pick in Settings.
