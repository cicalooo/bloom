# bloom

A native Linux app for making and editing images with Krea 2 and MOSS Image. ComfyUI does the work out of sight; you never see a node graph.

- **Krea 2** text to image in 2, 4, 8 or 52 steps
- **MOSS** text to image in 4, 8, 25 or 50 steps, with boxes you draw for objects, people and text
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

## Drag, drop and keys

Drop or paste an image to edit it, start from it, trace boxes over it, or reuse its settings. Drop a `.safetensors` file to add it to your library. Drag any result out into another app.

| Key | Does |
| --- | --- |
| Ctrl+Enter | Generate |
| Esc | Stop, and clear what is waiting |
| Ctrl+1, 2, 3 | Krea 2, MOSS, Edit |
| Ctrl+V | Paste an image |
| Left, Right, Delete | Browse and trash results |
| Arrows, Shift+arrows | Nudge a box by 1 or 16 px |
| Alt while dragging a box | Ignore snapping |
| Ctrl+D, Ctrl+Z, Ctrl+Shift+Z | Duplicate a box, undo, redo |

## Tests

    cargo test                 # no GPU, no network, no ComfyUI
    scripts/ui-test            # the real window on a headless compositor
    cargo test -- --ignored --skip the_whole_window   # the real ComfyUI on the CPU, a real download

No test runs a model.

`PLAN.md` is the plan bloom started from. Where the two differ, the code is right.

GPL-3.0. Alegreya Sans is under the SIL Open Font License.
