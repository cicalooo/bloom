//! The downloads bloom offers by name. Anything else can be added from its Hugging Face address.
use crate::library::{Folder, Library};
use crate::recipe::{EXTEND_FULL, EXTEND_SIX, EXTEND_TURBO, HOLD_STILL_LORA, RESTORE_LORA};

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub repo: String,
    pub path: String,
    pub folder: Folder,
    pub bytes: u64,
}

impl File {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

pub struct Item {
    pub title: &'static str,
    pub about: &'static str,
    files: &'static [(&'static str, &'static str, Folder, u64)],
}

impl Item {
    pub fn files(&self) -> Vec<File> {
        self.files
            .iter()
            .map(|&(repo, path, folder, mb)| File { repo: repo.into(), path: path.into(), folder, bytes: mb * 1_000_000 })
            .collect()
    }

    /// Where to accept a licence that Hugging Face asks for before it hands over the files.
    pub fn terms(&self) -> Option<String> {
        self.files.iter().find(|f| GATED.contains(&f.0)).map(|f| format!("https://huggingface.co/{}", f.0))
    }

    pub fn missing(&self, lib: &Library) -> Vec<File> {
        self.files().into_iter().filter(|f| lib.find(f.folder, f.name()).is_none()).collect()
    }
}

pub struct Group {
    pub title: &'static str,
    pub items: &'static [Item],
}

const KREA: &str = "Comfy-Org/Krea-2";
const MOSS: &str = "Comfy-Org/MOSS-Image";
const EDIT: &str = "conradlocke/krea2-identity-edit";
const KROMOSS: &str = "lodestones/Kromoss";
const IDEOGRAM: &str = "ideogram-ai/Ideogram-4.6-dev-Comfy";
const FLUX2: &str = "Comfy-Org/Flux-2-Dev";
const KLEIN: &str = "black-forest-labs/FLUX.2-klein-9b-fp8";
const KLEIN_BASE: &str = "black-forest-labs/FLUX.2-klein-base-9b-fp8";
const QWEN: &str = "Comfy-Org/Qwen-Image-2.1";
const QWEN_EXTEND: &str = "PrunaAI/P-Q-Image-2.1-Outpaint";
const GATED: [&str; 3] = [IDEOGRAM, KLEIN, KLEIN_BASE];

type Row = (&'static str, &'static str, Folder, u64);
const KREA_TEXT: Row = (KREA, "text_encoders/qwen3vl_4b_int8_convrot.safetensors", Folder::TextEncoders, 4860);
const KREA_VAE: Row = (KREA, "vae/qwen_image_vae.safetensors", Folder::Vae, 254);
const MOSS_TEXT: Row = (MOSS, "text_encoders/qwen3.5_9b_w4a8_gptq.safetensors", Folder::TextEncoders, 7340);
const MOSS_VAE: Row = (MOSS, "vae/flux2-vae_small.safetensors", Folder::Vae, 250);
const FLUX2_VAE: Row = (MOSS, "vae/flux2-vae.safetensors", Folder::Vae, 336);
const IDEOGRAM_TEXT: Row = ("Comfy-Org/Qwen3-VL", "text_encoders/qwen3vl_8b_int8_convrot.safetensors", Folder::TextEncoders, 9351);
const QWEN_VAE: Row = ("madebyollin/texture-fix-vae-for-qwen-image-2.1", "texture_fix_vae_for_qwen_image_2.1_bf16.safetensors", Folder::Vae, 676);
const KLEIN_TEXT: Row = ("Comfy-Org/Flux-2-Klein-9B", "split_files/text_encoders/qwen_3_8b_fp8mixed.safetensors", Folder::TextEncoders, 8665);

macro_rules! style {
    ($title:literal, $file:literal) => {
        Item { title: $title, about: "Style LoRA by Krea", files: &[(KREA, concat!("loras/", $file, ".safetensors"), Folder::Loras, 470)] }
    };
}

pub static GROUPS: &[Group] = &[
    Group {
        title: "Krea 2",
        items: &[
            Item {
                title: "Krea 2 Turbo",
                about: "Images in 8 steps, and the base for every edit",
                files: &[(KREA, "diffusion_models/krea2_turbo_int8_convrot.safetensors", Folder::Models, 13490), KREA_TEXT, KREA_VAE],
            },
            Item {
                title: "4-step adapter",
                about: "Halves Turbo's steps and stays close to its look",
                files: &[("lvladikov/Krea2-Turbo-Distill-4step-LoRA", "krea2_turbo_4step_rank_64_lora_comfyui.safetensors", Folder::Loras, 440)],
            },
            Item {
                title: "2-step adapter",
                about: "Rough drafts, almost instantly",
                files: &[("lvladikov/Krea2-Turbo-Distill-2step-LoRA", "krea2_turbo_2step_rank_64_lora_comfyui.safetensors", Folder::Loras, 440)],
            },
            Item {
                title: "Krea 2 Raw",
                about: "Slow, full-quality images, and edits that remove things",
                files: &[(KREA, "diffusion_models/krea2_raw_int8_convrot.safetensors", Folder::Models, 13490), KREA_TEXT, KREA_VAE],
            },
        ],
    },
    Group {
        title: "MOSS",
        items: &[
            Item {
                title: "Kromoss",
                about: "Images in 8 steps, trained to follow box layouts",
                files: &[
                    (KROMOSS, "diffusion_models/kromoss_int8_convrot_OPD-priming.safetensors", Folder::Models, 5410),
                    (KROMOSS, "experimental/opd-priming-8-steps-dmd-lora_cfg-static_46000.safetensors", Folder::Loras, 1190),
                    MOSS_TEXT,
                    MOSS_VAE,
                ],
            },
            Item {
                title: "MOSS Image SFT",
                about: "The official model, for 25 and 50 steps",
                files: &[(MOSS, "diffusion_models/moss_image_sft_int8_convrot.safetensors", Folder::Models, 5410), MOSS_TEXT, MOSS_VAE],
            },
            Item {
                title: "4-step adapter for SFT",
                about: "Runs MOSS Image SFT in 4 steps",
                files: &[("lvladikov/MOSS-SFT-Distill-4step-LoRA", "moss_sft_4step_rank_64_lora_comfyui.safetensors", Folder::Loras, 590)],
            },
        ],
    },
    Group {
        title: "Ideogram 4.6, for non-commercial use",
        items: &[
            Item {
                title: "Ideogram 4.6",
                about: "Creates and edits in 12 steps, with its own prompt writer",
                files: &[
                    (IDEOGRAM, "diffusion_models/ideogram_4.6_int8_convrot.safetensors", Folder::Models, 9588),
                    IDEOGRAM_TEXT,
                    FLUX2_VAE,
                    (IDEOGRAM, "loras/qwen3vl_8b_ideogram_4.6_magic_prompt_lora_bf16.safetensors", Folder::Loras, 840),
                ],
            },
            Item {
                title: "3-step adapter",
                about: "Creates and edits in a quarter of the steps",
                files: &[("lvladikov/Ideogram-4.6-dev-Distill-3steps-eDMD-LADD-LoRA", "ideogram46_3steps_edmd_ladd_rank_64_lora_comfyui.safetensors", Folder::Loras, 501)],
            },
            Item {
                title: "Upscale adapter",
                about: "Restores small, blurry or JPEG-damaged pictures at 4 MP and up",
                files: &[("Mayradai/ID4.6_Upscale_lora", "ID4.6_Up_lora.safetensors", Folder::Loras, 100)],
            },
        ],
    },
    Group {
        title: "Klein 9B, for non-commercial use",
        items: &[
            Item {
                title: "Klein 9B",
                about: "Creates and edits in 4 steps",
                files: &[(KLEIN, "flux-2-klein-9b-fp8.safetensors", Folder::Models, 9433), KLEIN_TEXT, MOSS_VAE],
            },
            Item {
                title: "Klein 9B Base",
                about: "Slower and more varied, for 20 steps with a negative prompt",
                files: &[(KLEIN_BASE, "flux-2-klein-base-9b-fp8.safetensors", Folder::Models, 9567), KLEIN_TEXT, MOSS_VAE],
            },
            Item {
                title: "Anything to Real",
                about: "A second way to turn drawings and 3D into photos. Convert works without it",
                files: &[("WarmBloodAban/Flux2_Klein_Anything_to_Real_Characters", "Flux2 Klein动漫转写实真人 AnythingtoRealCharacters.safetensors", Folder::Loras, 166)],
            },
        ],
    },
    Group {
        title: "Qwen Image 2.1, for non-commercial use",
        items: &[
            Item {
                title: "Qwen Image 2.1 Turbo",
                about: "Creates and edits in 8 steps, with up to 10 pictures and real transparency",
                files: &[(QWEN, "diffusion_models/qwen_image_2.1_turbo_int8_convrot.safetensors", Folder::Models, 7257), IDEOGRAM_TEXT, QWEN_VAE],
            },
            Item {
                title: "Qwen Image 2.1",
                about: "The full model, for 25 steps and for the 6-step adapters",
                files: &[(QWEN, "diffusion_models/qwen_image_2.1_int8_convrot.safetensors", Folder::Models, 7257), IDEOGRAM_TEXT, QWEN_VAE],
            },
            Item {
                title: "6-step adapters",
                about: "Run the full model in 6 steps. One is for creating, the other for editing",
                files: &[
                    (QWEN, "loras/p_q_image_2.1_6_steps_upsampled_v0.2_comfyui_bf16.safetensors", Folder::Loras, 344),
                    (QWEN, "loras/p_q_image_2.1_6_steps_v0.2_comfyui_bf16.safetensors", Folder::Loras, 344),
                ],
            },
            Item {
                title: "Extend adapters",
                about: "Fill new space around a picture. One for each choice of steps",
                files: &[
                    (QWEN_EXTEND, EXTEND_TURBO, Folder::Loras, 168),
                    (QWEN_EXTEND, EXTEND_SIX, Folder::Loras, 168),
                    (QWEN_EXTEND, EXTEND_FULL, Folder::Loras, 168),
                ],
            },
            Item {
                title: "Hold still adapter",
                about: "Stops a picture shifting while it is edited",
                files: &[("ausboss/Qwen-Image-2.1-Consistency-LoRA", HOLD_STILL_LORA, Folder::Loras, 159)],
            },
            Item {
                title: "Restore adapter",
                about: "Repairs blurry, noisy and old pictures at 2 MP",
                files: &[("ausboss/Qwen-Image-2.1-Restore-LoRA", RESTORE_LORA, Folder::Loras, 159)],
            },
            Item {
                title: "Anything to Real",
                about: "A second way to turn drawings and 3D into photos. Convert works without it",
                files: &[("WarmBloodAban/Qwen-Image-2.1-LoRAs", "Qwen2.1_Anything2RealCharacters.safetensors", Folder::Loras, 319)],
            },
        ],
    },
    Group {
        title: "Flux 2, for non-commercial use",
        items: &[
            Item {
                title: "Flux 2 Turbo",
                about: "Creates and edits in 8 steps. Needs about 48 GB of memory",
                files: &[
                    (FLUX2, "split_files/diffusion_models/flux2_dev_fp8mixed.safetensors", Folder::Models, 35456),
                    (FLUX2, "split_files/text_encoders/mistral_3_small_flux2_fp4_mixed.safetensors", Folder::TextEncoders, 12276),
                    FLUX2_VAE,
                    (FLUX2, "split_files/loras/Flux2TurboComfyv2.safetensors", Folder::Loras, 2761),
                ],
            },
        ],
    },
    Group {
        title: "Edit adapters for Krea 2",
        items: &[
            Item {
                title: "Identity 1.2",
                about: "The default editor, with its own legacy nodes",
                files: &[(EDIT, "krea2_identity_edit_v1_2.safetensors", Folder::Loras, 1830)],
            },
            Item {
                title: "Identity 2",
                about: "Puts a person into a new scene, pose or outfit",
                files: &[(EDIT, "krea2_identity_edit_v2.safetensors", Folder::Loras, 1830)],
            },
            Item {
                title: "General 2",
                about: "Remove, recolour, relight, restyle, change text",
                files: &[(EDIT, "krea2_general_edit_v2.safetensors", Folder::Loras, 1830)],
            },
        ],
    },
    Group {
        title: "Styles for Krea 2",
        items: &[
            style!("Dark brush", "krea2_darkbrush"),
            style!("Dot matrix", "krea2_dotmatrix"),
            style!("Kids' drawing", "krea2_kidsdrawing"),
            style!("Neon drip", "krea2_neondrip"),
            style!("Rainy window", "krea2_rainywindow"),
            style!("Retro anime", "krea2_retroanime"),
            style!("Soft watercolour", "krea2_softwatercolor"),
            style!("Sunset blur", "krea2_sunsetblur"),
            style!("Vintage tarot", "krea2_vintagetarot"),
        ],
    },
];

/// The download that provides a file, if the catalogue has it.
pub fn find(name: &str) -> Option<File> {
    GROUPS.iter().flat_map(|g| g.items).flat_map(|i| i.files()).find(|f| f.name() == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::{EditLora, Mode, Model, Recipe, speeds};

    #[test]
    fn every_recipe_can_be_downloaded() {
        for lora in Model::ALL.into_iter().filter_map(crate::styles::real_lora).map(|l| l.0).chain([EXTEND_FULL, EXTEND_SIX, EXTEND_TURBO, HOLD_STILL_LORA]) {
            assert!(find(lora).is_some(), "{lora}");
        }
        let gated: Vec<&str> = GROUPS.iter().flat_map(|g| g.items).filter(|i| i.terms().is_some()).map(|i| i.title).collect();
        assert_eq!(gated, ["Ideogram 4.6", "Klein 9B", "Klein 9B Base"]);
        for mode in Mode::ALL {
            for s in speeds(mode) {
                for lora in EditLora::ALL {
                    let mut r = Recipe::new(mode);
                    r.set_speed(s);
                    r.edit.lora = lora;
                    for need in Library::default().resolve(&r).unwrap_err() {
                        assert!(find(&need).is_some(), "{need} is not in the catalogue");
                    }
                }
            }
        }
    }
}
