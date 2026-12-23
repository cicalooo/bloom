# bloom

A native Linux app for making and editing images with Krea 2, MOSS Image, Ideogram 4.6, Flux 2 and Klein 9B. ComfyUI does the work out of sight; you never see a node graph.

Pick a model in the title bar and what to do with it below:

| Model | Create | Edit | Upscale | Steps |
| --- | --- | --- | --- | --- |
| Krea 2 | yes | Identity 1.2 (default), Identity 2, General 2 | | 2, 4, 8, 52 |
| MOSS | boxes, styles | | | 4, 8, 25, 50 |
| Ideogram 4.6 | boxes, magic prompt | up to 2 pictures, magic prompt | 4, 8 or 16 MP | 3, 12 |
| Flux 2 | styles | up to 2 pictures, Convert | | 8, 20 |
| Klein 9B | styles | up to 2 pictures, Convert | | 4, 20 |

- **Start image**: add one under Create, on any model, to work from a picture you have.
- **Boxes**: draw where objects, people and text go. "Send to Ideogram" and "Send to MOSS" in the boxes menu move a layout between the two.
- **Styles** give short prompts real camera, light and detail.
- **Magic prompt**: Ideogram writes your prompt out in full before it draws. It is left out when there are boxes, because it would drop their positions.
- **Keep untouched areas exact**: an Ideogram edit puts back the original pixels wherever nothing changed.
- **Convert** writes a change of medium into the prompt, for you to edit: drawings, anime and 3D to photos, photos to anime, illustration and 3D, and between 2D and 3D. The wording does the work. On Klein, "Anything to Real" adds a LoRA as a second option, only when you pick it.
- **Upscale** redraws small, blurry or JPEG-damaged pictures larger. It works from a 1 MP copy, so fine detail in larger pictures can change. If it invents hair or texture, lower the strength to 0.7 or 0.8.

Switching to a model with an empty bench takes your prompt and pictures along.

## Krea 2 edit adapters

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
| `diffusion_models` | Base models |
| `text_encoders` | CLIP |
| `vae` | VAE |
| `loras` | LoRAs |

Space for the newer models, as the Models page downloads them:

| Set | Size | Before downloading |
| --- | --- | --- |
| Ideogram 4.6 | 20.1 GB, and 0.6 GB for 3 steps and Upscale | accept the terms on Hugging Face |
| Klein 9B | 18.1 GB, and 9.6 GB for the 20-step Base | accept the terms on Hugging Face |
| Flux 2 | 50.5 GB, and about 48 GB of memory to run | |

These three are licensed for non-commercial use.

The folder buttons in bloom open them. New files show up within a few seconds, once they have finished copying. Choose the base model, CLIP and VAE beside each other on the left; a base model you pick yourself stays when you change steps.

## Drag, drop and keys

Drop an image to edit it, start from it, trace boxes over it, or reuse its settings. Ctrl+V does the same with a copied image, as long as no text or number field is active; click anywhere else to leave one. Drag any result out into another app.

| Key | Does |
| --- | --- |
| Ctrl+Enter | Generate |
| Esc | Stop, and clear what is waiting |
| Ctrl+1 to 5 | Krea 2, MOSS, Ideogram, Flux 2, Klein |
| Alt+1, 2, 3 | Create, Edit, Upscale |
| Ctrl+V | Use a copied image, outside text and number fields |
| Left, Right, Delete | Browse and trash results |

On the box canvas, for MOSS and Ideogram (the Keys button there shows the same list):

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
