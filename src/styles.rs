//! Looks for Krea 2, MOSS, Flux 2, Klein and Qwen, which paint a short prompt soft and plain. Their guides ask for
//! camera, light and materials in plain words and call quality tags redundant, so that is what these add.
//! Each PNG stores the name only: to change a look, add a new one, so old images still rerun the same.
use crate::recipe::Model;

pub static STYLES: [(&str, &str); 16] = [
    ("Natural photo", "A sharp, natural photograph taken on a full-frame camera with a 35mm lens at f/5.6. Soft daylight, true colour, crisp focus across the scene, and every surface showing its real texture."),
    ("Portrait photo", "A close portrait photograph on an 85mm lens at f/2. Large soft window light from one side, catchlights in the eyes, sharp focus on the eyes, visible skin pores and single strands of hair, and a softly blurred background."),
    ("Studio product photo", "A studio product photograph on a 100mm lens at f/11. Softbox light with clean edge highlights, a plain seamless backdrop, a gentle contact shadow, and sharp focus from front to back that shows material and grain."),
    ("Film still", "A still from a feature film, shot on a large-format cinema camera. Light that comes from sources in the scene, deep but readable shadows, restrained colour grading, sharp focus on the subject and fine film grain."),
    ("35mm film photo", "A photograph on 35mm colour negative film with a 50mm lens. Warm highlights, gentle contrast, natural colour, fine visible grain and clear focus on the subject."),
    ("Landscape photo", "A landscape photograph on a 24mm lens at f/11, taken from a tripod soon after sunrise. Low raking light picks out every ridge and leaf, the air is clear, and detail is sharp from the foreground to the horizon."),
    ("Night photo", "A night photograph on a 35mm lens at f/1.8. Light from signs, lamps and windows, reflections on the ground, deep clean blacks, controlled highlights and sharp focus on the subject."),
    ("Macro photo", "A macro photograph on a 100mm lens at life size. Diffused light, a thin band of very sharp focus on the subject, and tiny surface structures, fibres and edges clearly visible."),
    ("Architecture photo", "An architectural photograph on a 24mm shift lens at f/8. Straight verticals, even daylight, crisp edges, and the texture of every material sharp from near to far."),
    ("Phone snapshot", "A candid snapshot from a modern phone, held by hand. Available light, unposed framing, natural colour, and almost everything in focus."),
    ("Black and white photo", "A black and white photograph on medium-format film. Directional light, a full range from deep black to clean white, fine grain and very sharp detail."),
    ("Digital painting", "A finished digital painting with confident brushwork. Clear light direction, rich but controlled colour, crisp edges at the focal point, and carefully rendered materials."),
    ("Anime", "A polished anime illustration with clean, even line art. Cel shading with soft gradients, bright clear colour, detailed eyes and hair, and a fully painted background."),
    ("Ink and watercolour", "An ink and watercolour illustration on cold-pressed paper. Fine confident pen lines, layered transparent washes, visible paper grain and pigment edges, and areas of clean white."),
    ("3D render", "A high-resolution 3D render with physically based materials. Soft area lights, accurate reflections and contact shadows, fine surface detail, and clean edges without noise."),
    ("Graphic poster", "A professionally printed graphic poster. A strong simple composition, a limited palette of flat ink colours, crisp vector edges, and clear, well-spaced lettering."),
];

/// Negative tags MOSS's guide recommends. They only count above CFG 1.
pub const NEGATIVE: &str = "worst quality, bad anatomy, watermark, jpeg artifact";

/// Wording for turning a picture into another medium. Black Forest Labs' guide says to name the look
/// to turn into, then what must stay. The person can edit the sentence, so it is theirs once picked.
pub struct Conversion {
    pub name: &'static str,
    pub text: &'static str,
    /// Ends in a photo, where the Anything to Real LoRA can help.
    pub to_real: bool,
}

/// The second way to get to a photo, after the wording alone: the Anything to Real LoRA made for a model,
/// and the strength its author suggests.
pub fn real_lora(model: Model) -> Option<(&'static str, f64)> {
    match model {
        Model::Klein => Some(("Flux2 Klein动漫转写实真人 AnythingtoRealCharacters.safetensors", 1.0)),
        Model::Qwen => Some(("Qwen2.1_Anything2RealCharacters.safetensors", 0.7)),
        _ => None,
    }
}

pub static CONVERSIONS: [Conversion; 9] = [
    Conversion {
        name: "Drawing to photo",
        text: "Turn this drawing into a realistic photograph. Give skin, hair, fabric and surroundings real texture, with natural light and true depth. Keep the composition, poses, expressions, clothing and colours exactly as they are.",
        to_real: true,
    },
    Conversion {
        name: "Anime to photo",
        text: "Turn this anime image into a realistic photograph of real people. Give them natural facial proportions, real skin texture, individual strands of hair and real fabric, lit by natural light. Keep the poses, expressions, hairstyles, hair colours, outfits, background and framing exactly as they are.",
        to_real: true,
    },
    Conversion {
        name: "3D render to photo",
        text: "Turn this 3D render into a realistic photograph taken with a full-frame camera. Replace smooth computer-generated surfaces with real materials, small imperfections and natural light. Keep the composition, camera angle, shapes, colours and every object in place.",
        to_real: true,
    },
    Conversion {
        name: "Photo to anime",
        text: "Turn this photo into an anime illustration with clean line art, flat cel shading and a painted background. Keep each person's pose, expression, hairstyle, hair colour and outfit, and keep the composition and framing exactly as they are.",
        to_real: false,
    },
    Conversion {
        name: "Photo to illustration",
        text: "Turn this photo into a hand-painted digital illustration with visible brushwork, confident shapes and rich colour. Keep each person recognisable, and keep the poses, composition and lighting direction exactly as they are.",
        to_real: false,
    },
    Conversion {
        name: "Photo to 3D render",
        text: "Turn this photo into a detailed 3D render with physically based materials, soft global illumination and crisp geometry. Keep the composition, camera angle, proportions, colours and every object in place.",
        to_real: false,
    },
    Conversion {
        name: "Photo to 3D cartoon",
        text: "Turn this photo into a frame from a 3D animated film, with stylised characters, large expressive eyes, smooth sculpted hair and soft cinematic light. Keep each person recognisable, and keep the poses, outfits, colours and composition exactly as they are.",
        to_real: false,
    },
    Conversion {
        name: "2D to 3D",
        text: "Turn this 2D drawing into a 3D render with full volume, realistic shadows and tactile materials. Keep the character design, proportions, colours, pose and composition exactly as they are.",
        to_real: false,
    },
    Conversion {
        name: "3D to 2D",
        text: "Turn this 3D image into a 2D illustration with clean line art and flat, simple shading. Keep the character design, proportions, colours, pose and composition exactly as they are.",
        to_real: false,
    },
];

/// The conversion whose wording is in a prompt, as written.
pub fn conversion_in(prompt: &str) -> Option<&'static Conversion> {
    CONVERSIONS.iter().find(|c| prompt.contains(c.text))
}

/// Puts a conversion's wording into a prompt: in place of the last one if it is still as written, or
/// after whatever else is there. Empty wording takes the last one out.
pub fn convert(prompt: &str, wording: &str) -> String {
    if let Some(old) = conversion_in(prompt) {
        return prompt.replacen(old.text, wording, 1).trim().to_owned();
    }
    match prompt.trim() {
        "" => wording.to_owned(),
        own if wording.is_empty() => own.to_owned(),
        own => format!("{own}\n\n{wording}"),
    }
}

pub fn text(name: &str) -> Option<&'static str> {
    STYLES.iter().find(|s| s.0 == name).map(|s| s.1)
}

/// `a`, then `b`, as separate sentences.
pub fn join(a: &str, b: &str) -> String {
    let a = a.trim();
    match a.chars().last() {
        None => b.to_owned(),
        Some('.' | '!' | '?' | '"' | '”' | '。' | '！' | '？') => format!("{a} {b}"),
        Some(_) => format!("{a}. {b}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_replaces_the_last_one_and_keeps_your_words() {
        let (photo, anime) = (CONVERSIONS[0].text, CONVERSIONS[3].text);
        assert_eq!(convert("  ", photo), photo);
        assert_eq!(convert(photo, anime), anime);
        let mine = convert("Keep the red scarf.", photo);
        assert_eq!(mine, format!("Keep the red scarf.\n\n{photo}"));
        assert_eq!(convert(&mine, anime), format!("Keep the red scarf.\n\n{anime}"));
        assert_eq!(convert(&mine, ""), "Keep the red scarf.");
        assert_eq!(convert("Keep the red scarf.", ""), "Keep the red scarf.");
    }
}
