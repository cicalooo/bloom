//! Turns a recipe into the node graph ComfyUI runs.
//! Wiring follows Comfy's published Krea 2 and MOSS workflows and the Krea2Edit pack's own.
use crate::recipe::{EditNodes, Mode, PLACEMENTS, Recipe};
use serde_json::{Map, Value, json};

/// Model files as ComfyUI names them, which can include a subfolder.
#[derive(Clone, Debug, Default)]
pub struct Files {
    pub model: String,
    pub text_encoder: String,
    pub vae: String,
    pub speed_lora: Option<String>,
    pub edit_lora: Option<String>,
}

pub const SAMPLER: &str = "sampler";
pub const RESULT: &str = "result";

/// `images` are the uploaded names of `r.sources`, in order.
pub fn build(r: &Recipe, f: &Files, images: &[String]) -> Value {
    let mut g = Map::new();
    let mut add = |id: &str, class: &str, inputs: Value| {
        g.insert(id.into(), json!({ "class_type": class, "inputs": inputs }));
        json!([id, 0])
    };

    let moss = r.mode == Mode::Moss;
    let clip_type = if moss { "moss_image" } else { "krea2" };
    let clip = add("clip", "CLIPLoader", json!({ "clip_name": f.text_encoder, "type": clip_type, "device": "default" }));
    let vae = add("vae", "VAELoader", json!({ "vae_name": f.vae }));

    let mut model = add("model", "UNETLoader", json!({ "unet_name": f.model, "weight_dtype": "default" }));
    let fixed = f.speed_lora.iter().chain(&f.edit_lora).map(|name| (name, 1.0));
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
    add(RESULT, "PreviewImage", json!({ "images": image }));
    Value::Object(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Item, Rect};
    use crate::recipe::{EditLora, LoraUse, Source, speeds};

    fn nodes() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/nodes.json")).unwrap()
    }

    fn files(r: &Recipe) -> Files {
        Files {
            model: r.model.clone(),
            text_encoder: r.mode.text_encoder().into(),
            vae: r.mode.vae().into(),
            speed_lora: r.speed_lora.clone(),
            edit_lora: (r.mode == Mode::Edit).then(|| r.edit.lora.stem().to_owned()),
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
}
