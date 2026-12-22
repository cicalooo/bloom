//! Looks for MOSS, which paints a short prompt soft and plain. MOSS's own guide asks for camera,
//! light and materials in plain words and calls quality tags redundant, so that is what these add.
//! Each PNG stores the name only: to change a look, add a new one, so old images still rerun the same.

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
