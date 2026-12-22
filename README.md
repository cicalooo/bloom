# bloom

A native Linux app for making and editing images with Krea 2 and MOSS Image. ComfyUI does the work out of sight; you never see a node graph.

- **Krea 2** text to image in 2, 4, 8 or 52 steps
- **MOSS** text to image in 4, 8, 25 or 50 steps, with boxes you draw for objects, people and text
- **Edit** with Krea 2 Identity 1.2 (default), Identity 2 and General 2

Identity 1.2 and the 2.0 adapters run in two separate ComfyUI processes, each with only its own version of the edit nodes. Only one runs at a time, so the GPU is never shared.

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
    cargo test -- --ignored --skip the_whole_window   # real workers on the CPU, a real download

No test runs a model.

GPL-3.0. Alegreya Sans is under the SIL Open Font License.
