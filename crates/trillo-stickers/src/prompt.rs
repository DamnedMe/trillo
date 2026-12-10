//! What is asked of the model: the person's words, a style, and the
//! instructions that make the picture easy to cut out.

/// How the sticker is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Cartoon,
    Plush,
    Pixel,
    Watercolor,
}

/// The styles in the order the app offers them, with their Italian names.
pub const STYLES: [(Style, &str); 4] = [
    (Style::Cartoon, "Fumetto"),
    (Style::Plush, "3D morbido"),
    (Style::Pixel, "Pixel art"),
    (Style::Watercolor, "Acquerello"),
];

impl Style {
    fn words(self) -> &'static str {
        match self {
            Style::Cartoon => {
                "cute cartoon illustration, bold clean outlines, flat vibrant colours"
            }
            Style::Plush => {
                "soft plush 3D render, rounded fuzzy shapes, gentle studio lighting, friendly look"
            }
            Style::Pixel => "pixel art, 32-bit game sprite, crisp square pixels, limited palette",
            Style::Watercolor => {
                "hand-painted watercolour illustration, soft brush strokes, delicate colours"
            }
        }
    }
}

/// The request for one sticker. `subject` is what the person typed, in any
/// language. The flat green background is what [`crate::cutout`] removes.
pub fn prompt(subject: &str, style: Style) -> String {
    format!(
        "Create one die-cut sticker of: {subject}\n\
         Style: {style}.\n\
         The subject is centred, fully visible and fills most of the square picture, with a \
         thick, clean white outline all around it. No frame, no drop shadow, no extra objects, \
         and no text unless the description asks for it.\n\
         Background: a single flat, uniform, pure chroma green (#00FF00), with no gradient, \
         texture or shadow. Avoid that exact green inside the subject.",
        subject = subject.trim(),
        style = style.words(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_carries_the_subject_and_the_green() {
        let p = prompt("  un gatto che beve il caffè ", Style::Plush);
        assert!(p.contains("of: un gatto che beve il caffè\n"));
        assert!(p.contains("plush"));
        assert!(p.contains("#00FF00"));
        assert_eq!(STYLES[0].0, Style::default());
    }
}
