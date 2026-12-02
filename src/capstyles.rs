//! The person's own caption styles: a caption's whole look (font, size, colours, outline,
//! background, glow, shadow, bend, letter case, how its words show, highlight colour and its
//! animations) and where it sits on the picture, saved under a name in the settings folder so
//! every project can use it. The words and their times are never part of a style.

use crate::model::{Clip, TextKind, TextStyle, Transform};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct CaptionStyle {
    pub name: String,
    /// Which layout of this file wrote it, as the original's text presets carry a "version"
    /// beside their "name" (TextPreset::RegisterParams 0x18100f350).
    #[serde(default)]
    pub version: u32,
    pub look: TextStyle,
    /// Where the caption sits (position, size, turn); None keeps each caption where it is.
    #[serde(default)]
    pub place: Option<Transform>,
    /// New captions (typed, from speech or from a subtitle file) start with this style.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub for_new: bool,
}

/// The layout this build writes.
pub const VERSION: u32 = 1;

/// Longest name kept (characters, our own choice, as for colour looks).
pub const NAME_MAX: usize = 40;

fn file() -> std::path::PathBuf {
    crate::projects::settings_dir().join("caption_styles.json")
}

pub fn load() -> Vec<CaptionStyle> {
    load_from(&file())
}

fn load_from(p: &std::path::Path) -> Vec<CaptionStyle> {
    std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save(styles: &[CaptionStyle]) {
    save_to(&file(), styles);
}

fn save_to(p: &std::path::Path, styles: &[CaptionStyle]) {
    if let Ok(j) = serde_json::to_string_pretty(styles) {
        // written beside, then moved into place, so a crash can't leave half a file
        let tmp = p.with_extension("json.tmp");
        if std::fs::write(&tmp, j).is_ok() {
            let _ = std::fs::rename(&tmp, p);
        }
    }
}

/// The look as saved: no words, no heard times.
pub fn look_of(s: &TextStyle) -> TextStyle {
    let mut l = s.clone();
    l.content.clear();
    l.word_times.clear();
    l.word_texts.clear();
    l.lang = None;
    l.from_text = None;
    l.kind = TextKind::Caption;
    l
}

/// Whether a caption looks exactly like a saved style (its words aside).
pub fn matches(s: &TextStyle, style: &CaptionStyle) -> bool {
    look_of(s) == style.look
}

/// Add a style, or replace the one with the same name (any case). Returns its index, or None
/// for an empty name.
pub fn put(styles: &mut Vec<CaptionStyle>, name: &str, s: &TextStyle, place: Option<Transform>) -> Option<usize> {
    let name: String = name.trim().chars().take(NAME_MAX).collect();
    if name.is_empty() {
        return None;
    }
    let mut style = CaptionStyle { name: name.clone(), version: VERSION, look: look_of(s), place, for_new: false };
    match styles.iter().position(|l| l.name.to_lowercase() == name.to_lowercase()) {
        Some(i) => {
            // saving over a style keeps its star
            style.for_new = styles[i].for_new;
            styles[i] = style;
            Some(i)
        }
        None => {
            styles.push(style);
            Some(styles.len() - 1)
        }
    }
}

/// Put a saved style on a caption: its look over the whole text, keeping the caption's own
/// words and times, as the original applies a text preset's style to the full text range
/// (RichTextUtils::richTextFromPresetStyle 0x18271dea0: fill, strokes and shadows with
/// their colour, alpha, width, angle, distance and softness).
pub fn apply(s: &mut TextStyle, style: &CaptionStyle) {
    s.copy_look(&style.look);
}

/// The style new captions start with: the starred one, if any.
pub fn for_new(styles: &[CaptionStyle]) -> Option<&CaptionStyle> {
    styles.iter().find(|s| s.for_new)
}

/// Star one style for new captions (only one at a time), or take the star off it.
pub fn star(styles: &mut [CaptionStyle], i: usize) {
    let on = !styles.get(i).map(|s| s.for_new).unwrap_or(true);
    for (k, s) in styles.iter_mut().enumerate() {
        s.for_new = on && k == i;
    }
}

/// Put a whole saved style on a caption clip: its look (words and times stay) and its place.
/// A caption that moves (has keyframes) keeps its motion: every keyframe shifts by what it
/// takes to bring the caption at time `t` to the saved place.
pub fn apply_to_clip(c: &mut Clip, style: &CaptionStyle, t: f64) {
    if let Some(s) = c.text.as_mut() {
        apply(s, style);
    }
    let Some(p) = style.place else { return };
    if c.keyframes.is_empty() {
        c.transform = p;
        return;
    }
    let now = c.transform_at(t);
    let move_by = |k: &mut Transform| {
        k.x += p.x - now.x;
        k.y += p.y - now.y;
        k.scale = if now.scale.abs() > 1e-6 { k.scale * p.scale / now.scale } else { p.scale };
        k.rotation += p.rotation - now.rotation;
        k.opacity = if now.opacity > 1e-6 { (k.opacity * p.opacity / now.opacity).clamp(0.0, 1.0) } else { p.opacity };
        k.flip_h = p.flip_h;
        k.flip_v = p.flip_v;
    };
    for k in c.keyframes.iter_mut() {
        move_by(&mut k.tf);
    }
    move_by(&mut c.transform);
}

/// Where a caption sits at time `t`, as a style saves it.
pub fn place_of(c: &Clip, t: f64) -> Transform {
    c.transform_at(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::WordMode;

    #[test]
    fn a_saved_caption_style_comes_back_with_its_words_mode_and_keeps_the_words() {
        let dir = std::env::temp_dir().join(format!("capcraft-capstyles-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("caption_styles.json");
        let mut s = TextStyle::new("hello there", TextKind::Caption);
        s.font = "Kanit Bold".into();
        s.size = 42.0;
        s.word_mode = WordMode::Highlight;
        s.word_color = [255, 200, 0, 255];
        s.word_times = vec![[0, 400], [400, 900]];
        s.word_texts = vec!["hello".into(), "there".into()];
        let place = Transform { y: -0.7, ..Transform::default() };
        let mut styles = vec![];
        assert_eq!(put(&mut styles, "  Big yellow ", &s, Some(place)), Some(0));
        assert_eq!(put(&mut styles, "BIG YELLOW", &s, Some(place)), Some(0));
        assert_eq!(put(&mut styles, "  ", &s, None), None);
        assert_eq!(styles.len(), 1);
        assert!(styles[0].look.content.is_empty() && styles[0].look.word_times.is_empty());
        save_to(&p, &styles);
        let back = load_from(&p);
        assert_eq!(back, styles);
        // on another caption: the look comes, its own words and times stay
        let mut other = TextStyle::new("another line", TextKind::Caption);
        other.word_times = vec![[0, 700], [700, 1500]];
        other.word_texts = vec!["another".into(), "line".into()];
        apply(&mut other, &back[0]);
        assert_eq!(other.content, "another line");
        assert_eq!(other.word_times, vec![[0, 700], [700, 1500]]);
        assert_eq!(other.font, "Kanit Bold");
        assert_eq!(other.size, 42.0);
        assert_eq!(other.word_mode, WordMode::Highlight);
        assert_eq!(other.word_color, [255, 200, 0, 255]);
        assert!(matches(&other, &back[0]));
        assert_eq!(back[0].place.map(|t| t.y), Some(-0.7));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_style_puts_its_place_on_the_caption_and_one_can_be_starred_for_new_captions() {
        use crate::model::Keyframe;
        let mut s = TextStyle::new("hi", TextKind::Caption);
        s.color = [10, 20, 30, 255];
        let place = Transform { x: 0.2, y: -0.6, scale: 1.5, ..Transform::default() };
        let mut styles = vec![];
        put(&mut styles, "A", &s, Some(place));
        put(&mut styles, "B", &s, None);
        assert!(for_new(&styles).is_none());
        star(&mut styles, 1);
        assert_eq!(for_new(&styles).map(|st| st.name.as_str()), Some("B"));
        star(&mut styles, 0);
        assert_eq!(for_new(&styles).map(|st| st.name.as_str()), Some("A"));
        // saving over a starred style keeps the star
        put(&mut styles, "a", &s, Some(place));
        assert!(styles[0].for_new && !styles[1].for_new);
        star(&mut styles, 0);
        assert!(for_new(&styles).is_none());

        // a still caption takes the place as it is
        let mut c = Clip::new(1, None, 2.0, 3.0);
        c.text = Some(TextStyle::new("words", TextKind::Caption));
        apply_to_clip(&mut c, &styles[0], 2.0);
        assert_eq!(c.transform, place);
        assert_eq!(c.text.as_ref().unwrap().color, [10, 20, 30, 255]);
        assert_eq!(c.text.as_ref().unwrap().content, "words");
        // a moving caption keeps its motion, shifted so it sits at the place at the playhead
        let mut m = Clip::new(2, None, 0.0, 4.0);
        m.text = Some(TextStyle::new("move", TextKind::Caption));
        m.keyframes = vec![Keyframe { t: 0.0, tf: Transform::default() }, Keyframe { t: 2.0, tf: Transform { x: 0.4, ..Transform::default() } }];
        apply_to_clip(&mut m, &styles[0], 0.0);
        let at0 = place_of(&m, 0.0);
        assert!((at0.x - 0.2).abs() < 1e-6 && (at0.y + 0.6).abs() < 1e-6 && (at0.scale - 1.5).abs() < 1e-6);
        assert!((m.keyframes[1].tf.x - 0.6).abs() < 1e-6);
        // a style with no place leaves the caption where it is
        let before = c.transform;
        apply_to_clip(&mut c, &styles[1], 2.0);
        assert_eq!(c.transform, before);
    }
}
