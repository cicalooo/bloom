//! Turns a recipe into the node graph ComfyUI runs.
//! Wiring follows Comfy's published workflows, the Krea2Edit pack's own, and those of the upscale and extend LoRAs.
use crate::recipe::{EditNodes, Mode, Model, PLACEMENTS, Recipe, Task, fit};
use serde_json::{Map, Value, json};

/// Model files as ComfyUI names them, which can include a subfolder.
#[derive(Clone, Debug, Default)]
pub struct Files {
    pub model: String,
    pub text_encoder: String,
    pub vae: String,
    pub speed_lora: Option<String>,
    /// The LoRA the task itself needs: an edit adapter, or the upscaler.
    pub edit_lora: Option<String>,
    pub magic_lora: Option<String>,
    /// The uploaded name of the picture from `mask::keep`.
    pub keep: Option<String>,
}

pub const SAMPLER: &str = "sampler";
pub const CAPTION: &str = "caption";
pub const RESULT: &str = "result";

/// `images` are the uploaded names of `r.given()`, in order.
pub fn build(r: &Recipe, f: &Files, images: &[String]) -> Value {
    let mut g = Map::new();
    let mut add = |id: &str, class: &str, inputs: Value| {
        g.insert(id.into(), json!({ "class_type": class, "inputs": inputs }));
        json!([id, 0])
    };

    let moss = r.mode == Mode::Moss;
    let clip_type = match r.mode.model() {
        Model::Krea => "krea2",
        Model::Moss => "moss_image",
        Model::Ideogram => "ideogram4",
        Model::Flux2 | Model::Klein => "flux2",
        Model::Qwen => "qwen_image",
    };
    let clip = add("clip", "CLIPLoader", json!({ "clip_name": f.text_encoder, "type": clip_type, "device": "default" }));
    let vae = add("vae", "VAELoader", json!({ "vae_name": f.vae }));

    let plain = add("model", "UNETLoader", json!({ "unet_name": f.model, "weight_dtype": "default" }));
    let mut model = plain.clone();
    let hold = if r.mode.task() == Task::Upscale { r.upscale.strength } else { 1.0 };
    let fixed = f.speed_lora.iter().map(|name| (name, 1.0)).chain(f.edit_lora.iter().map(|name| (name, hold)));
    let chosen = r.loras.iter().filter(|l| l.on && l.strength != 0.0).map(|l| (&l.name, l.strength));
    for (n, (name, strength)) in fixed.chain(chosen).enumerate() {
        let inputs = json!({ "model": model, "lora_name": name, "strength_model": strength });
        model = add(&format!("lora{n}"), "LoraLoaderModelOnly", inputs);
    }
    if r.skip_layer {
        model = add("skip_layer", "SkipLayerGuidanceDiTSimple", json!({
            "model": model, "double_layers": "", "single_layers": "22", "start_percent": 0.0, "end_percent": 0.5,
        }));
    }

    if !matches!(r.mode.model(), Model::Krea | Model::Moss) {
        let on = Loaded { plain, model, clip, vae };
        let image = if r.mode.model() == Model::Qwen { qwen(r, images, &mut add, on) } else { custom(r, f, images, &mut add, on) };
        let image = put_back(f, &mut add, image);
        add(RESULT, "PreviewImage", json!({ "images": image }));
        return Value::Object(g);
    }

    let empty = if moss { "EmptyFlux2LatentImage" } else { "EmptySD3LatentImage" };
    let blank = json!({ "width": r.width, "height": r.height, "batch_size": 1 });
    let mut denoise = 1.0;
    let (latent, positive, negative);

    if r.mode == Mode::Edit {
        let nodes = r.edit.lora.nodes();
        latent = add("latent", empty, blank);
        let loaded: Vec<Value> = images
            .iter()
            .take(2)
            .enumerate()
            .map(|(n, name)| add(&format!("source{n}"), "LoadImage", json!({ "image": name })))
            .collect();
        let encoded: Vec<Value> = loaded
            .iter()
            .enumerate()
            .map(|(n, img)| add(&format!("encoded{n}"), "VAEEncode", json!({ "pixels": img, "vae": vae })))
            .collect();

        let mut patch = json!({
            "model": model, "source_latent": encoded[0], "source_image": loaded[0],
            "vae": vae, "target_latent": latent, "fit_mode": "fit", "ref_boost": r.edit.ref_boost,
        });
        let two = loaded.len() == 2;
        if two {
            patch["source_latent_b"] = encoded[1].clone();
            patch["source_image_b"] = loaded[1].clone();
            patch["ref_boost_a"] = r.edit.ref_boost_a.into();
        }
        if nodes == EditNodes::V2 {
            patch["ref_position"] = PLACEMENTS[r.edit.place.min(2)].into();
            if two {
                patch["ref_position_a"] = PLACEMENTS[r.edit.place_a.min(2)].into();
            }
        }
        model = add("edit", nodes.patch(), patch);

        let grounded = |prompt: &str| {
            let mut v = json!({ "clip": clip, "prompt": prompt, "image": loaded[0], "grounding_px": r.edit.grounding_px });
            if two {
                v["image_b"] = loaded[1].clone();
            }
            v
        };
        positive = add("positive", nodes.encode(), grounded(&r.prompt));
        // Above CFG 1 the empty side has to see the image too, or the edit drifts.
        negative = if r.cfg > 1.0 {
            add("negative", nodes.encode(), grounded(""))
        } else {
            add("negative", "ConditioningZeroOut", json!({ "conditioning": positive }))
        };
    } else {
        latent = match images.first() {
            Some(name) => {
                denoise = r.change;
                let image = add("start", "LoadImage", json!({ "image": name }));
                let fitted = add("start_fit", "ImageScale", json!({
                    "image": image, "upscale_method": "lanczos", "width": r.width, "height": r.height, "crop": "center",
                }));
                add("latent", "VAEEncode", json!({ "pixels": fitted, "vae": vae }))
            }
            None => add("latent", empty, blank),
        };
        positive = add("positive", "CLIPTextEncode", json!({ "clip": clip, "text": r.model_prompt() }));
        negative = if r.cfg > 1.0 {
            add("negative", "CLIPTextEncode", json!({ "clip": clip, "text": r.model_negative() }))
        } else {
            add("negative", "ConditioningZeroOut", json!({ "conditioning": positive }))
        };
    }

    let sampled = add(SAMPLER, "KSampler", json!({
        "model": model, "positive": positive, "negative": negative, "latent_image": latent,
        "seed": r.seed, "steps": r.steps, "cfg": r.cfg,
        "sampler_name": r.sampler, "scheduler": r.scheduler, "denoise": denoise,
    }));
    let image = add("decoded", "VAEDecode", json!({ "samples": sampled, "vae": vae }));
    let image = put_back(f, &mut add, image);
    add(RESULT, "PreviewImage", json!({ "images": image }));
    Value::Object(g)
}

/// Lays the protected parts of the original over the result.
fn put_back(f: &Files, add: &mut impl FnMut(&str, &str, Value) -> Value, image: Value) -> Value {
    let Some(name) = &f.keep else { return image };
    let original = add("keep", "LoadImage", json!({ "image": name }));
    // What is see-through in the file is what `LoadImage` hands over as its mask.
    add("protected", "ImageCompositeMasked", json!({ "destination": image, "source": original, "mask": ["keep", 1], "x": 0, "y": 0, "resize_source": false }))
}

struct Loaded {
    /// The model before any LoRA.
    plain: Value,
    model: Value,
    clip: Value,
    vae: Value,
}

/// Ideogram, Flux 2 and Klein: each has its own schedule and guider, so none of them fit `KSampler`.
fn custom(r: &Recipe, f: &Files, images: &[String], add: &mut impl FnMut(&str, &str, Value) -> Value, on: Loaded) -> Value {
    let Loaded { plain, model, clip, vae } = on;
    let ideogram = r.mode.model() == Model::Ideogram;
    let task = r.mode.task();
    let sources = &r.sources[..images.len().min(r.sources.len()).min(2)];
    let loaded: Vec<Value> = (0..sources.len()).map(|n| add(&format!("source{n}"), "LoadImage", json!({ "image": images[n] }))).collect();
    let resized = |image: &Value, (w, h): (u32, u32)| json!({ "image": image, "upscale_method": "lanczos", "width": w, "height": h, "crop": "center" });

    let text = if r.writes_caption() {
        let lora = f.magic_lora.clone().unwrap_or_default();
        // Its second output is the text encoder. The model passes through at strength 0, untouched.
        add("magic", "LoraLoader", json!({ "model": plain, "clip": clip, "lora_name": lora, "strength_model": 0.0, "strength_clip": 1.0 }));
        let mut ask = json!({
            "clip": ["magic", 1], "prompt": r.model_prompt(), "width": r.width, "height": r.height, "seed": r.seed,
            "max_length": 8192, "temperature": 0.7, "top_k": 20, "top_p": 0.8,
        });
        if task == Task::Edit {
            for (n, image) in loaded.iter().enumerate() {
                ask[format!("images.image{}", n + 1)] = image.clone();
            }
        }
        add(CAPTION, "Ideogram46MagicPrompt", ask)
    } else {
        r.model_prompt().into()
    };
    let mut positive = add("text", "CLIPTextEncode", json!({ "clip": clip, "text": text }));
    let mut negative = None;
    match r.mode.model() {
        Model::Flux2 => positive = add("positive", "FluxGuidance", json!({ "conditioning": positive, "guidance": r.cfg })),
        Model::Klein if r.cfg > 1.0 => negative = Some(add("negative", "CLIPTextEncode", json!({ "clip": clip, "text": r.model_negative() }))),
        Model::Klein => negative = Some(add("negative", "ConditioningZeroOut", json!({ "conditioning": positive }))),
        _ => {}
    }

    // The schedule leans on the size. The upscale LoRA was tested with its input's size here, not its output's.
    let (mut w, mut h) = (r.width, r.height);
    match task {
        Task::Upscale => {
            (w, h) = fit(&sources[0], 64.0, 8, 8);
            let even = add("fit0", "ImageScale", resized(&loaded[0], (w, h)));
            positive = add("reference", "ReferenceMultiLatent", json!({
                "positive": positive, "vae": vae, "resolution": "resize", "resolution.megapixels": 1.0, "images.image0": even,
            }));
        }
        Task::Edit => {
            let mut fitted = vec![];
            for (n, src) in sources.iter().enumerate() {
                // The picture being edited goes in at the output's size, so the two line up.
                let size = match n {
                    0 if r.edit.match_source => (r.width, r.height),
                    _ if ideogram => fit(src, 2.0, 32, 256),
                    _ => fit(src, 1.0, 16, 256),
                };
                fitted.push(add(&format!("fit{n}"), "ImageScale", resized(&loaded[n], size)));
            }
            if ideogram {
                let mut refs = json!({ "positive": positive, "vae": vae, "resolution": "keep resolution" });
                for (n, image) in fitted.iter().enumerate() {
                    refs[format!("images.image{n}")] = image.clone();
                }
                positive = add("reference", "ReferenceMultiLatent", refs);
            } else {
                for (n, image) in fitted.iter().enumerate() {
                    let latent = add(&format!("encoded{n}"), "VAEEncode", json!({ "pixels": image, "vae": vae }));
                    positive = add(&format!("reference{n}"), "ReferenceLatent", json!({ "conditioning": positive, "latent": latent }));
                    negative = negative.map(|c| add(&format!("negative{n}"), "ReferenceLatent", json!({ "conditioning": c, "latent": latent })));
                }
            }
        }
        Task::Create => {}
    }

    let start = (task == Task::Create).then(|| loaded.first()).flatten();
    let latent = match start {
        Some(image) => {
            let fitted = add("start_fit", "ImageScale", resized(image, (r.width, r.height)));
            add("latent", "VAEEncode", json!({ "pixels": fitted, "vae": vae }))
        }
        None => add("latent", "EmptyFlux2LatentImage", json!({ "width": r.width, "height": r.height, "batch_size": 1 })),
    };
    // From a start image, a longer schedule is made and only its last steps run, as `KSampler` does.
    let (total, run) = match start {
        Some(_) if r.steps as f64 / r.change <= MOST_STEPS => ((r.steps as f64 / r.change) as u32, r.steps),
        Some(_) => (MOST_STEPS as u32, (MOST_STEPS * r.change).round() as u32),
        None => (r.steps, r.steps),
    };
    let mut sigmas = if ideogram {
        add("schedule", "Ideogram4Scheduler", json!({
            "steps": total, "width": w.clamp(256, 8192), "height": h.clamp(256, 8192), "mu": 1.25, "std": 2.25, "alpha": 0.25,
        }))
    } else {
        add("schedule", "Flux2Scheduler", json!({ "steps": total, "width": w, "height": h }))
    };
    if total > run {
        add("late", "SplitSigmas", json!({ "sigmas": sigmas, "step": total - run }));
        sigmas = json!(["late", 1]);
    }

    let guider = match negative {
        Some(negative) => add("guider", "CFGGuider", json!({ "model": model, "positive": positive, "negative": negative, "cfg": r.cfg })),
        None => add("guider", "BasicGuider", json!({ "model": model, "conditioning": positive })),
    };
    let noise = add("noise", "RandomNoise", json!({ "noise_seed": r.seed }));
    let method = add("method", "KSamplerSelect", json!({ "sampler_name": r.sampler }));
    let sampled = add(SAMPLER, "SamplerCustomAdvanced", json!({
        "noise": noise, "guider": guider, "sampler": method, "sigmas": sigmas, "latent_image": latent,
    }));
    let image = add("decoded", "VAEDecode", json!({ "samples": sampled, "vae": vae }));
    if !r.snaps_back() {
        return image;
    }
    add("snapback", "Ideogram46Snapback", json!({
        "image": image, "reference": loaded[0], "change_threshold": 15.0, "blur": 8.0, "feather": 60.0, "shade_match": true,
    }))
}

/// Qwen Image 2.1: one node reads the wording and every picture together, and pictures keep their transparency.
fn qwen(r: &Recipe, images: &[String], add: &mut impl FnMut(&str, &str, Value) -> Value, on: Loaded) -> Value {
    let Loaded { model, clip, vae, .. } = on;
    let create = r.mode.task() == Task::Create;
    let negative = if r.cfg > 1.0 { r.model_negative() } else { String::new() };
    let mut ask = json!({ "clip": clip, "prompt": r.model_prompt(), "negative_prompt": negative, "resolution": 0 });
    let mut start = None;
    for (n, (src, name)) in r.given().zip(images).take(r.mode.pictures()).enumerate() {
        let from = format!("source{n}");
        let mut image = add(&from, "LoadImage", json!({ "image": name }));
        let inset = r.inset().filter(|_| n == 0);
        let (w, h) = match inset {
            Some(size) => size,
            // The picture being worked on goes in at the output's size, or the result would shift.
            None if n == 0 && (!r.mode.edits() || r.edit.match_source) => (r.width, r.height),
            None => fit(src, 1.0, 32, 256),
        };
        if inset.is_none() && r.mode.task() != Task::Upscale {
            // `LoadImage` hands the transparency over apart from the picture.
            image = add(&format!("whole{n}"), "JoinImageWithAlpha", json!({ "image": image, "alpha": [from, 1] }));
        }
        image = add(&format!("fit{n}"), "ImageScale", json!({ "image": image, "upscale_method": "lanczos", "width": w, "height": h, "crop": "center" }));
        if inset.is_some() {
            let (left, top) = ((r.width - w) / 2, (r.height - h) / 2);
            // Without feathering this pads in the flat grey, with the hard edge, that the LoRA looks for.
            image = add("canvas", "ImagePadForOutpaint", json!({
                "image": image, "left": left, "top": top, "right": r.width - w - left, "bottom": r.height - h - top, "feathering": 0,
            }));
        }
        if create {
            start = Some(add("latent", "VAEEncode", json!({ "pixels": image, "vae": vae })));
        } else {
            ask["vae"] = vae.clone();
            ask[format!("images.image_{}", n + 1)] = image;
        }
    }
    let positive = add("text", "TextEncodeQwenImage21", ask);
    let negative = json!(["text", 1]);
    let denoise = if start.is_some() { r.change } else { 1.0 };
    let latent = start.unwrap_or_else(|| add("latent", "EmptyLatentImage", json!({ "width": r.width, "height": r.height, "batch_size": 1 })));

    let sampled = if let Some(levels) = r.sigmas() {
        let sigmas = add("schedule", "ManualSigmas", json!({ "sigmas": levels }));
        let guider = add("guider", "CFGGuider", json!({ "model": model, "positive": positive, "negative": negative, "cfg": r.cfg }));
        let noise = add("noise", "RandomNoise", json!({ "noise_seed": r.seed }));
        let method = add("method", "KSamplerSelect", json!({ "sampler_name": r.sampler }));
        add(SAMPLER, "SamplerCustomAdvanced", json!({ "noise": noise, "guider": guider, "sampler": method, "sigmas": sigmas, "latent_image": latent }))
    } else {
        add(SAMPLER, "KSampler", json!({
            "model": model, "positive": positive, "negative": negative, "latent_image": latent,
            "seed": r.seed, "steps": r.steps, "cfg": r.cfg,
            "sampler_name": r.sampler, "scheduler": r.scheduler, "denoise": denoise,
        }))
    };
    let image = add("decoded", "VAEDecode", json!({ "samples": sampled, "vae": vae }));
    // Qwen always returns transparency too, and an ordinary picture must not come out faintly see-through.
    if r.see_through() { image } else { add("opaque", "SplitImageWithAlpha", json!({ "image": image })) }
}

/// The longest schedule Ideogram's scheduler accepts.
const MOST_STEPS: f64 = 200.0;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Item, Rect};
    use crate::recipe::{EditLora, LoraUse, MAGIC_LORA, Source, UPSCALE_LORA, speeds};

    fn nodes() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/nodes.json")).unwrap()
    }

    fn files(r: &Recipe) -> Files {
        Files {
            model: r.model.clone(),
            text_encoder: r.mode.model().text_encoder().into(),
            vae: r.mode.model().vae().into(),
            speed_lora: r.speed_lora.clone(),
            edit_lora: r.task_lora().map(str::to_owned),
            magic_lora: r.writes_caption().then(|| MAGIC_LORA.to_owned()),
            keep: r.protects().then(|| "keep.png".to_owned()),
        }
    }

    /// The checks ComfyUI makes before running, against definitions captured from the real ComfyUI.
    fn check(graph: &Value, defs: &Value) {
        let graph = graph.as_object().unwrap();
        for (id, node) in graph {
            let class = node["class_type"].as_str().unwrap();
            let def = defs.get(class).unwrap_or_else(|| panic!("{class} does not exist"));
            let inputs = node["inputs"].as_object().unwrap();
            for (name, spec) in def["inputs"].as_object().unwrap() {
                assert!(spec["required"] == false || inputs.contains_key(name), "{id} is missing {name}");
            }
            for (name, value) in inputs {
                let spec = def["inputs"].get(name).unwrap_or_else(|| panic!("{class} has no input {name}"));
                let ty = spec["type"].as_str().unwrap();
                match value {
                    Value::Array(link) => {
                        let from = &graph[link[0].as_str().unwrap()]["class_type"];
                        let out = &defs[from.as_str().unwrap()]["outputs"][link[1].as_u64().unwrap() as usize];
                        assert_eq!(out, ty, "{id}.{name}");
                    }
                    Value::String(s) => {
                        assert!(ty == "STRING" || ty == "COMBO", "{id}.{name}");
                        if let Some(options) = spec["options"].as_array() {
                            assert!(options.contains(value), "{id}.{name} cannot be {s}");
                        }
                    }
                    Value::Bool(_) => assert_eq!(ty, "BOOLEAN", "{id}.{name}"),
                    Value::Number(n) => {
                        let n = n.as_f64().unwrap();
                        assert!(ty == "INT" || ty == "FLOAT", "{id}.{name}");
                        assert!(n >= spec["min"].as_f64().unwrap_or(n) && n <= spec["max"].as_f64().unwrap_or(n), "{id}.{name} = {n}");
                    }
                    other => panic!("{id}.{name} is {other}"),
                }
            }
        }
    }

    fn source() -> Source {
        Source { path: "a.png".into(), width: 1024, height: 768 }
    }

    #[test]
    fn every_text_to_image_recipe_is_valid() {
        for mode in [Mode::Krea, Mode::Moss] {
            for s in speeds(mode) {
                for start in [false, true] {
                    let mut r = Recipe::new(mode);
                    r.set_speed(s);
                    r.prompt = "tulips".into();
                    r.loras = vec![
                        LoraUse { name: "a.safetensors".into(), strength: 0.8, on: true },
                        LoraUse { name: "off.safetensors".into(), strength: 1.0, on: false },
                    ];
                    r.layout.items.push(Item { rect: Rect { x0: 0, y0: 0, x1: 64, y1: 64 }, ..Item::default() });
                    let images = if start { vec!["up.png".to_owned()] } else { vec![] };
                    let g = build(&r, &files(&r), &images);
                    check(&g, &nodes());
                    assert!(!g.to_string().contains("Krea2Edit"));
                    assert!(!g.to_string().contains("off.safetensors"));
                    assert_eq!(g["positive"]["inputs"]["text"].as_str().unwrap().contains("abs_centralized"), mode == Mode::Moss);
                    assert_eq!(g[SAMPLER]["inputs"]["denoise"] == 1.0, !start);
                }
            }
        }
    }

    #[test]
    fn every_edit_recipe_is_valid_and_keeps_to_its_own_nodes() {
        for lora in EditLora::ALL {
            for s in speeds(Mode::Edit) {
                for count in 1..=2 {
                    let mut r = Recipe::new(Mode::Edit);
                    r.set_speed(s);
                    r.edit.lora = lora;
                    r.edit.place = 1;
                    r.sources = vec![source(); count];
                    let images = vec!["up.png".to_owned(); count];
                    let g = build(&r, &files(&r), &images);
                    check(&g, &nodes());
                    let legacy = lora == EditLora::Identity12;
                    let classes = g.as_object().unwrap().values().map(|n| n["class_type"].as_str().unwrap());
                    let edit: Vec<&str> = classes.filter(|c| c.starts_with("Krea2Edit")).collect();
                    assert!(edit.len() >= 2 && edit.iter().all(|c| c.ends_with("Legacy") == legacy), "{lora:?} uses {edit:?}");
                    let patch = &g["edit"]["inputs"];
                    assert_eq!(patch.get("ref_position").is_some(), !legacy);
                    assert_eq!(patch.get("source_image_b").is_some(), count == 2);
                    let grounded_negative = g["negative"]["class_type"] == lora.nodes().encode();
                    assert_eq!(grounded_negative, s.cfg > 1.0);
                }
            }
        }
    }

    #[test]
    #[should_panic(expected = "no input ref_position")]
    fn a_v2_edit_cannot_pass_through_the_legacy_node() {
        let mut r = Recipe::new(Mode::Edit);
        r.edit.lora = EditLora::Identity2;
        r.sources = vec![source()];
        let mut g = build(&r, &files(&r), &["up.png".to_owned()]);
        g["edit"]["class_type"] = EditNodes::Legacy.patch().into();
        check(&g, &nodes());
    }

    /// Every way to run the three newer models, with `count` pictures each.
    fn each(mode: Mode, counts: &[usize], mut look: impl FnMut(&Recipe, usize, &Value)) {
        for s in speeds(mode) {
            for &count in counts {
                let mut r = Recipe::new(mode);
                r.set_speed(s);
                r.prompt = "tulips".into();
                r.loras = vec![LoraUse { name: "a.safetensors".into(), strength: 0.8, on: true }];
                r.sources = vec![source(); count];
                r.follow_source();
                let g = build(&r, &files(&r), &vec!["up.png".to_owned(); count]);
                check(&g, &nodes());
                assert_eq!(g[SAMPLER]["class_type"], "SamplerCustomAdvanced");
                look(&r, count, &g);
            }
        }
    }

    #[test]
    fn newer_models_create_and_start_from_an_image() {
        for mode in [Mode::Ideogram, Mode::Flux2, Mode::Klein] {
            each(mode, &[0, 1], |r, count, g| {
                assert_eq!(g.get("late").is_some(), count == 1, "{mode:?}");
                if count == 1 {
                    let (total, skip) = (g["schedule"]["inputs"]["steps"].as_u64().unwrap(), g["late"]["inputs"]["step"].as_u64().unwrap());
                    assert_eq!(total - skip, r.steps as u64);
                    assert_eq!(total, (r.steps as f64 / r.change) as u64);
                    assert_eq!(g[SAMPLER]["inputs"]["sigmas"], json!(["late", 1]));
                }
                assert_eq!(g["guider"]["class_type"] == "CFGGuider", mode == Mode::Klein);
                assert_eq!(g.get("positive").is_some(), mode == Mode::Flux2);
                assert!(!g.to_string().contains("ReferenceLatent") && g.get("snapback").is_none());
            });
        }
        // A long run barely changed from its start image would ask for more steps than the schedule has.
        let mut r = Recipe { steps: 150, change: 0.1, sources: vec![source()], ..Recipe::new(Mode::Ideogram) };
        r.follow_source();
        let g = build(&r, &files(&r), &["up.png".to_owned()]);
        check(&g, &nodes());
        assert_eq!((&g["schedule"]["inputs"]["steps"], &g["late"]["inputs"]["step"]), (&json!(200), &json!(180)));
    }

    #[test]
    fn newer_models_edit_with_one_or_two_pictures() {
        for mode in [Mode::IdeogramEdit, Mode::Flux2Edit, Mode::KleinEdit] {
            each(mode, &[1, 2], |r, count, g| {
                assert_eq!(g["fit0"]["inputs"]["width"], r.width);
                assert_eq!(g.get("fit1").is_some(), count == 2);
                assert!(g.get("late").is_none() && !g.to_string().contains("Krea2Edit"));
                if mode == Mode::IdeogramEdit {
                    assert_eq!(g["reference"]["inputs"].get("images.image1").is_some(), count == 2);
                    assert_eq!(g[CAPTION]["inputs"].get("images.image2").is_some(), count == 2);
                    assert_eq!(g[RESULT]["inputs"]["images"], json!(["snapback", 0]));
                    assert_eq!(g["snapback"]["inputs"]["reference"], json!(["source0", 0]));
                } else {
                    let last = format!("reference{}", count - 1);
                    let end = if mode == Mode::KleinEdit { "positive" } else { "conditioning" };
                    assert_eq!(g["guider"]["inputs"][end], json!([last, 0]));
                    assert_eq!(g.get("negative0").is_some(), mode == Mode::KleinEdit);
                }
            });
        }
        let mut r = Recipe { sources: vec![source()], ..Recipe::new(Mode::IdeogramEdit) };
        r.edit.match_source = false;
        let g = build(&r, &files(&r), &["up.png".to_owned()]);
        check(&g, &nodes());
        assert!(g.get("snapback").is_none(), "another shape cannot line up with the picture");
    }

    fn qwen_with(mode: Mode, count: usize, set: impl FnOnce(&mut Recipe)) -> (Recipe, Value) {
        let mut r = Recipe { prompt: "tulips".into(), sources: vec![source(); count], ..Recipe::new(mode) };
        set(&mut r);
        r.follow_source();
        let g = build(&r, &files(&r), &(0..count).map(|n| format!("up{n}.png")).collect::<Vec<_>>());
        check(&g, &nodes());
        (r, g)
    }

    #[test]
    fn qwen_runs_every_mode_at_every_length() {
        for (mode, counts) in [(Mode::Qwen, &[0, 1][..]), (Mode::QwenEdit, &[1, 2, 10]), (Mode::QwenUpscale, &[1])] {
            for s in speeds(mode) {
                for &count in counts {
                    let (r, g) = qwen_with(mode, count, |r| r.set_speed(s));
                    let start = mode == Mode::Qwen && count == 1;
                    // Few-step models run at the noise levels they were trained at, except from a start image.
                    let fixed = s.steps < 25 && !start;
                    assert_eq!(g[SAMPLER]["class_type"], if fixed { "SamplerCustomAdvanced" } else { "KSampler" }, "{mode:?} {}", s.steps);
                    if fixed {
                        assert_eq!(g["schedule"]["inputs"]["sigmas"].as_str().unwrap().split(", ").count(), s.steps as usize + 1);
                    } else {
                        assert_eq!(g[SAMPLER]["inputs"]["denoise"], if start { r.change } else { 1.0 });
                    }
                    let taken = g["text"]["inputs"].as_object().unwrap().keys().filter(|k| k.starts_with("images.")).count();
                    assert_eq!(taken, if mode == Mode::Qwen { 0 } else { count });
                    assert_eq!(g[RESULT]["inputs"]["images"], json!(["opaque", 0]));
                    if count > 0 {
                        assert_eq!((&g["fit0"]["inputs"]["width"], &g["fit0"]["inputs"]["height"]), (&json!(r.width), &json!(r.height)));
                    }
                }
            }
        }
        let (_, g) = qwen_with(Mode::QwenEdit, 3, |r| (r.sources[1], r.sources[2].width) = (Source::default(), 512));
        let asked = &g["text"]["inputs"];
        assert!(asked.get("images.image_2").is_some() && asked.get("images.image_3").is_none(), "an open slot sends nothing");
        assert_eq!((&g["fit1"]["inputs"]["width"], &g["source1"]["inputs"]["image"]), (&json!(512), &json!("up1.png")));
        let (_, g) = qwen_with(Mode::Qwen, 0, |r| r.steps = 9);
        assert_eq!(g[SAMPLER]["inputs"]["steps"], 9, "tuned by hand, so the fixed levels no longer fit");
        let (_, g) = qwen_with(Mode::Qwen, 0, |r| (r.negative, r.cfg) = ("fog".into(), 1.0));
        assert_eq!(g["text"]["inputs"]["negative_prompt"], "");
        let (_, g) = qwen_with(Mode::Qwen, 0, |r| (r.negative, r.cfg) = ("fog".into(), 3.0));
        assert_eq!(g["text"]["inputs"]["negative_prompt"], "fog");
    }

    #[test]
    fn qwen_keeps_transparency_only_when_asked() {
        let said = |g: &Value| g["text"]["inputs"]["prompt"].as_str().unwrap().to_owned();
        let (_, g) = qwen_with(Mode::Qwen, 0, |r| r.transparent = true);
        assert_eq!(g[RESULT]["inputs"]["images"], json!(["decoded", 0]));
        assert_eq!(said(&g), "This is an RGBA image with transparency. tulips. The image has alpha channel and the background is transparent.");
        let (_, g) = qwen_with(Mode::QwenEdit, 1, |r| (r.transparent, r.prompt) = (true, String::new()));
        assert_eq!((said(&g).as_str(), &g[RESULT]["inputs"]["images"]), ("Remove the background, and output a PNG image", &json!(["decoded", 0])));
        assert_eq!(g["whole0"]["inputs"]["alpha"], json!(["source0", 1]));
    }

    #[test]
    fn qwen_extends_around_the_picture_with_the_lora_for_its_steps() {
        use crate::recipe::{EXTEND_FULL, EXTEND_SIX, EXTEND_TURBO, HOLD_STILL_LORA, RESTORE_LORA};
        for (s, lora) in speeds(Mode::QwenEdit).iter().zip([EXTEND_SIX, EXTEND_TURBO, EXTEND_FULL]) {
            let (r, g) = qwen_with(Mode::QwenEdit, 2, |r| {
                r.set_speed(s);
                // Hold still and Transparent give way to Extend.
                (r.edit.extend, r.edit.match_source, r.edit.hold_still, r.transparent) = (true, false, true, true);
                (r.width, r.height) = (1376, 768);
            });
            let used = &g[format!("lora{}", usize::from(r.speed_lora.is_some()))]["inputs"];
            assert_eq!((&used["lora_name"], &used["strength_model"]), (&json!(lora), &json!(1.0)));
            assert_eq!(g["canvas"]["inputs"], json!({ "image": ["fit0", 0], "left": 176, "top": 0, "right": 176, "bottom": 0, "feathering": 0 }));
            assert_eq!((&g["text"]["inputs"]["images.image_1"], &g["text"]["inputs"]["images.image_2"]), (&json!(["canvas", 0]), &json!(["fit1", 0])));
            assert!(g["text"]["inputs"]["prompt"].as_str().unwrap().ends_with("keeping the existing picture unchanged. Scene: tulips"));
            assert_eq!(g[RESULT]["inputs"]["images"], json!(["opaque", 0]));
        }
        let lora = |g: &Value| g["lora0"]["inputs"]["lora_name"].clone();
        for (n, wanted) in [(1, EXTEND_TURBO), (2, EXTEND_FULL)] {
            let (_, g) = qwen_with(Mode::QwenEdit, 1, |r| {
                r.model = "mine.safetensors".into();
                r.set_speed(&speeds(Mode::QwenEdit)[n]);
                (r.edit.extend, r.edit.match_source, r.width, r.height) = (true, false, 1376, 768);
            });
            assert_eq!(lora(&g), wanted, "a model of one's own goes by its steps");
        }
        assert_eq!(lora(&qwen_with(Mode::QwenEdit, 1, |r| r.edit.hold_still = true).1), HOLD_STILL_LORA);
        assert_eq!(lora(&qwen_with(Mode::QwenEdit, 1, |_| {}).1), Value::Null, "no helper LoRA unless asked");
        let (r, g) = qwen_with(Mode::QwenUpscale, 1, |r| (r.upscale.strength, r.upscale.old_print) = (0.75, true));
        assert_eq!((lora(&g), &g["lora0"]["inputs"]["strength_model"]), (json!(RESTORE_LORA), &json!(0.75)));
        assert!(g["text"]["inputs"]["prompt"].as_str().unwrap().starts_with("Restore the old photo"));
        assert!(r.width % 32 == 0 && r.height % 32 == 0 && r.width * r.height > 1_900_000, "{}×{}", r.width, r.height);
    }

    #[test]
    fn the_magic_prompt_lora_only_ever_reaches_the_caption() {
        each(Mode::Ideogram, &[0], |_, _, g| {
            assert_eq!(g["text"]["inputs"], json!({ "clip": ["clip", 0], "text": [CAPTION, 0] }));
            assert_eq!(g[CAPTION]["inputs"]["clip"], json!(["magic", 1]));
            assert_eq!(g["magic"]["inputs"]["strength_model"], 0.0);
            assert_eq!(g["lora0"]["inputs"]["model"], json!(["model", 0]));
        });
        let mut r = Recipe { prompt: "tulips".into(), ..Recipe::new(Mode::Ideogram) };
        r.layout.items.push(Item { rect: Rect { x0: 0, y0: 0, x1: 512, y1: 512 }, ..Item::default() });
        let g = build(&r, &files(&r), &[]);
        check(&g, &nodes());
        assert!(g.get("magic").is_none() && g["text"]["inputs"]["text"].as_str().unwrap().contains(r#""bbox":[0,0,500,500]"#));
    }

    #[test]
    fn protected_parts_go_over_the_result_in_every_edit() {
        for mode in Mode::ALL.into_iter().filter(|m| m.edits()) {
            let mut r = Recipe { prompt: "tulips".into(), sources: vec![source()], ..Recipe::new(mode) };
            r.edit.protect.push(Default::default());
            r.follow_source();
            let g = build(&r, &files(&r), &["up.png".to_owned()]);
            check(&g, &nodes());
            assert_eq!(g[RESULT]["inputs"]["images"], json!(["protected", 0]), "{mode:?}");
            r.edit.match_source = false;
            assert!(build(&r, &files(&r), &["up.png".to_owned()]).get("protected").is_none(), "another shape would not line up");
        }
        let mut r = Recipe { transparent: true, sources: vec![source()], ..Recipe::new(Mode::QwenEdit) };
        r.edit.protect.push(Default::default());
        assert!(!r.protects() && !Recipe { mode: Mode::Klein, transparent: false, ..r }.protects());
    }

    /// Settings from the LoRA's card and its published workflow.
    #[test]
    fn upscales_follow_the_published_workflow() {
        let small = Source { path: "a.png".into(), width: 514, height: 387 };
        let mut r = Recipe { prompt: "left over".into(), sources: vec![small], ..Recipe::new(Mode::IdeogramUpscale) };
        r.upscale.strength = 0.8;
        r.follow_source();
        let g = build(&r, &files(&r), &["up.png".to_owned()]);
        check(&g, &nodes());
        assert_eq!((&g["lora0"]["inputs"]["lora_name"], &g["lora0"]["inputs"]["strength_model"]), (&json!(UPSCALE_LORA), &json!(0.8)));
        assert!(g["text"]["inputs"]["text"].as_str().unwrap().starts_with("RSTRX. Restore this image"));
        assert!(g.get("magic").is_none() && g.get("snapback").is_none());
        assert_eq!((&g["schedule"]["inputs"]["width"], &g["schedule"]["inputs"]["height"]), (&json!(512), &json!(384)));
        assert_eq!(g["schedule"]["inputs"]["steps"], 12);
        let (w, h) = (r.width as f64, r.height as f64);
        assert!((w * h / (4.0 * 1048576.0) - 1.0).abs() < 0.03 && (w / h - 514.0 / 387.0).abs() < 0.02, "{w}×{h}");
    }
}
