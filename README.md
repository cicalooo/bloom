# bloom

A native Linux app for making, editing and upscaling images on your own GPU. ComfyUI does the work out of sight, so you never see a node graph.

![The bloom window: models along the top, the prompt and settings on the left, the picture area on the right](docs/bloom.png)

It runs Krea 2, MOSS Image, Ideogram 4.6, Flux 2 and Klein 9B. Pick a model at the top, pick what to do with it, write a prompt and press the main button. That button always offers the next real step: set up, download what is missing, or generate.

- [Install](#install)
- [First image](#first-image)
- [Models](#models)
- [What each mode does](#what-each-mode-does)
- [Your images](#your-images)
- [Settings and resets](#settings-and-resets)
- [Keys](#keys)
- [Your own model files](#your-own-model-files)
- [Update and remove](#update-and-remove)
- [Development](#development)

## Install

You need:

- an NVIDIA GPU. bloom is made for 24 GB cards; smaller ones are untested
- GTK 4.16 or newer
- Rust, `git` and `uv`
- about 7 GB for ComfyUI, plus room for the models you choose

Then:

    git clone https://github.com/cicalooo/bloom
    cd bloom
    scripts/install

This builds bloom and adds it to your launcher. Keep the folder: bloom runs from it, and ComfyUI and your models go in its `install/` folder. To keep those somewhere else, set `BLOOM_HOME`.

## First image

1. Open bloom and press **Set up ComfyUI**. It gets its own copy, separate from any ComfyUI you already have.
2. Choose a model at the top, then how many steps. Fewer steps are quicker, more are steadier.
3. Press **Download**. Only the files that choice needs are fetched, and a stopped download picks up where it left off.
4. Write a prompt and press **Generate**, or Ctrl+Enter.

Ideogram and Klein ask you to accept their terms first. The Models page links to each one, and you sign in to Hugging Face there too. If you already use the `hf` command line tool, bloom uses that sign-in.

## Models

| Model | Create | Edit | Upscale | Steps |
| --- | --- | --- | --- | --- |
| Krea 2 | styles | yes, with three adapters | | 2, 4, **8**, 52 |
| MOSS | boxes, styles | | | 4, **8**, 25, 50 |
| Ideogram 4.6 | boxes, magic prompt | up to 2 pictures | yes | 3, **12** |
| Flux 2 | styles | up to 2 pictures, Convert | | **8**, 20 |
| Klein 9B | styles | up to 2 pictures, Convert | | **4**, 20 |

Bold is the usual choice. Editing with Krea 2 takes 8 or 20 steps, and upscaling always takes 12.

| Download | Size | Good to know |
| --- | --- | --- |
| Krea 2 Turbo | 18.6 GB | the 2 and 4-step adapters add 0.4 GB each |
| Krea 2 Raw | 13.5 GB more | for 52 steps, and for removing things in an edit |
| MOSS | 13 to 14 GB for the first model | boxes and lettering |
| Ideogram 4.6 | 20.1 GB | 3 steps adds 0.5 GB, Upscale 0.1 GB |
| Klein 9B | 18.3 GB | the 20-step Base adds 9.6 GB |
| Flux 2 | 50.8 GB | needs about 48 GB of memory, so expect it to be slow |

Ideogram, Klein and Flux 2 are licensed for non-commercial use only. Every model has its own licence, so read it before you use the images for work.

## What each mode does

### Create

Makes a picture from a prompt. Add a **start image** to work from a picture you have; **Change** sets how far to move away from it.

- **Styles** (Krea 2, MOSS, Flux 2, Klein) add camera, light and detail to a short prompt. There are 16, from film still to ink and watercolour.
- **Boxes** (MOSS, Ideogram) let you draw where objects, people and text go. Turn on Draw boxes, drag on the canvas and describe each box. You can trace over a picture, edit the layout as JSON, save it, or send it from one model to the other.
- **Magic prompt** (Ideogram) writes your prompt out in full before drawing. It is left out when there are boxes, because it would drop their positions.

### Edit

Changes a picture you give it. Say what to change and what should stay.

- **Krea 2** has three adapters. Identity 1.2, the default, keeps a person or subject recognisable. Identity 2 puts a person into a new scene, pose or outfit. General 2 removes, recolours, relights and restyles.
- **Convert** (Flux 2, Klein) changes the medium: drawings, anime and 3D to photos, photos to anime, illustration and 3D, and 2D to 3D or back. It writes the instruction into your prompt, where you can change it.
- **Anything to Real** (Klein) is a second way to get to a photo, for when the wording alone falls short. It adds a LoRA, and only when you pick it.
- **Keep untouched areas exact** (Ideogram) puts the original pixels back wherever nothing changed.

### Upscale

Redraws a small, blurry or JPEG-damaged picture at 4, 8 or 16 MP, with Ideogram. It works from a 1 MP copy, so fine detail in larger pictures can change. If it invents hair or texture, lower the strength to 0.7 or 0.8.

### Moving between models

Switching model keeps the mode where the new model has it. If its bench is empty, your prompt and pictures come along, so you can try one idea on several models.

## Your images

Images are saved in `Pictures/bloom`, in a folder for each day. Every PNG holds the settings that made it, so **Reuse settings** brings them all back. Those settings include your prompt, which anyone you send the original file to can read.

- **History** in the title bar shows or hides the strip of images you have made. The folder button beside it opens where they are saved.
- **Vary** makes the picture again with a new seed. **Edit** and **Upscale** open it in those modes.
- **Compare** slides between before and after.
- Right-click an image for more, such as the same seed at other steps.
- Drop a picture on the window to edit it, start from it, trace boxes over it or reuse its settings. Drag a result out to use it in another app.

## Settings and resets

The gear in the title bar sets where images are saved, the font, and extra arguments for ComfyUI. It also has two resets. Both ask first and say how many images are affected.

| | Partial reset | Factory reset |
| --- | --- | --- |
| Images bloom made | to the trash | to the trash |
| Copies of pictures you dropped or pasted in | kept | to the trash |
| Prompts and model choices | kept | cleared |
| Settings and extra model folders | kept | cleared |
| Downloaded models and ComfyUI | kept | kept |

Pictures in the same folder that bloom didn't make are left alone.

## Keys

| Key | Does |
| --- | --- |
| Ctrl+Enter | Press the main button |
| Esc | Stop, and clear what is waiting |
| Ctrl+1 to 5 | Krea 2, MOSS, Ideogram, Flux 2, Klein |
| Alt+1, 2, 3 | Create, Edit, Upscale |
| Ctrl+V | Use a copied image, when no text or number field is active |
| Left, Right, Delete | Browse images, move one to the trash |

On the box canvas:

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

## Your own model files

Drop a `.safetensors` file anywhere in bloom, or copy it into the right folder inside `install/models/`:

| Folder | For |
| --- | --- |
| `diffusion_models` | base models |
| `text_encoders` | text encoders, called CLIP in bloom |
| `vae` | VAE |
| `loras` | LoRAs |

Symlinks work. To use a folder you already have, such as another ComfyUI's `models` folder, add it on the Models page and nothing is copied.

New files show up within a few seconds. bloom works out which model a file belongs to and offers it only there. A base model you pick yourself stays when you change the number of steps.

## Update and remove

To update, close bloom, then run this in its folder:

    git pull
    scripts/install

Your models, images and settings are not touched. If an update needs a newer ComfyUI, the main button says **Set up ComfyUI** again and keeps your models.

To remove bloom, delete its folder, which holds ComfyUI and your models too, and these:

    ~/.local/bin/bloom
    ~/.local/share/applications/io.github.cicalooo.bloom.desktop
    ~/.local/share/icons/hicolor/scalable/apps/io.github.cicalooo.bloom.svg
    ~/.config/bloom

Your images stay in `Pictures/bloom`.

## Development

bloom is one Rust crate using GTK 4. The parts worth knowing:

| File | Holds |
| --- | --- |
| `src/recipe.rs` | models, modes, step presets, and everything needed to make an image again |
| `src/graph.rs` | the ComfyUI workflow for each mode |
| `src/catalogue.rs` | what the Models page offers |
| `src/library.rs` | which model a file belongs to |
| `src/worker.rs`, `src/engine.rs` | setting up and running ComfyUI |
| `src/ui/` | the window |

The Krea 2 adapters need two versions of the same node pack, [comfyui-krea2edit](https://github.com/lbouaraba/comfyui-krea2edit). Both are installed side by side under different node ids: v1.2.5 for Identity 1.2 (`Krea2EditModelPatchLegacy`, `Krea2EditGroundedEncodeLegacy`), and v2.0.0 for Identity 2 and General 2 (`Krea2EditModelPatch`, `Krea2EditGroundedEncode`).

    cargo test                 # no GPU, no network, no ComfyUI
    scripts/ui-test            # the real window, on a headless KWin
    cargo test -- --ignored --skip the_whole_window   # the real ComfyUI on the CPU, and a small download

No test runs a model. `PLAN.md` is the plan bloom started from; where the two differ, the code is right.

## Licence

GPL-3.0. Models, ComfyUI and its nodes come with their own licences.
