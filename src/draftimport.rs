//! Bringing in a project from the desktop editor CapCraft rebuilds (the person's request):
//! its drafts are folders holding draft_content.json (tracks, clips and materials) and
//! draft_meta_info.json (name, length, last change). The draft is only read; a new CapCraft
//! project is made from it, so the original draft stays as it was.
//!
//! What comes over: the canvas size and frame rate; every video, picture, sound and text
//! track with its clips' times, trims, speed, volume, position, size, turn, opacity and flips;
//! the tracks' switches (attribute: 1 sound off, 2 hidden, 4 locked); transitions between
//! main-track clips by name; and each text's words, kind (title or caption), size, colour,
//! outline, shadow, background, alignment and spacing. Stickers, effects, filters, keyframes
//! and animations are counted in the report but not brought over.

use crate::model::{Clip, Media, MediaKind, Project, Ratio, TextKind, TextStyle, Track, TrackKind, Transition, TransitionKind};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The draft's times are in microseconds.
pub const US: f64 = 1_000_000.0;

/// One draft found on this computer.
#[derive(Clone, Debug)]
pub struct DraftEntry {
    pub dir: PathBuf,
    pub name: String,
    /// Last change (unix seconds).
    pub modified: u64,
    /// Length (seconds).
    pub duration: f64,
    /// The picture the editor made of it (draft_meta_info's draft_cover, draft_cover.jpg).
    pub cover: Option<PathBuf>,
}

/// What an import brought over and what it left behind.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub clips: usize,
    pub texts: usize,
    pub media: usize,
    /// Files the draft uses that aren't on this computer any more.
    pub missing: Vec<String>,
    /// Things not brought over, counted ("2 sticker tracks", "40 effects").
    pub left: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut s = format!("{} clips ({} texts) and {} files", self.clips, self.texts, self.media);
        if !self.missing.is_empty() {
            s += &format!("; {} files are missing on this computer", self.missing.len());
        }
        if !self.left.is_empty() {
            s += &format!("; not brought over: {}", self.left.join(", "));
        }
        s
    }
}

/// Where the editor keeps its drafts on this computer.
pub fn root() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    let p = base.join("CapCut").join("User Data").join("Projects").join("com.lveditor.draft");
    p.is_dir().then_some(p)
}

/// The drafts in a folder (or the editor's own folder), newest first.
pub fn list(folder: Option<&Path>) -> Vec<DraftEntry> {
    let Some(dir) = folder.map(Path::to_path_buf).or_else(root) else { return vec![] };
    let mut v = vec![];
    // a draft's own folder may be given too
    let dirs: Vec<PathBuf> = if dir.join("draft_content.json").is_file() {
        vec![dir.clone()]
    } else {
        std::fs::read_dir(&dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.join("draft_content.json").is_file()).collect()).unwrap_or_default()
    };
    for d in dirs {
        let meta: Value = std::fs::read_to_string(d.join("draft_meta_info.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let name = meta["draft_name"].as_str().filter(|s| !s.trim().is_empty()).map(str::to_string).unwrap_or_else(|| d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let modified = meta["tm_draft_modified"].as_u64().map(|us| us / 1_000_000).or_else(|| std::fs::metadata(d.join("draft_content.json")).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|x| x.as_secs())).unwrap_or(0);
        let duration = meta["tm_duration"].as_f64().unwrap_or(0.0) / US;
        let cover = Some(d.join(meta["draft_cover"].as_str().filter(|c| !c.is_empty() && !c.contains(['/', '\\'])).unwrap_or("draft_cover.jpg"))).filter(|c| c.is_file());
        v.push(DraftEntry { dir: d, name, modified, duration, cover });
    }
    v.sort_by(|a, b| b.modified.cmp(&a.modified));
    v
}

/// Read one draft folder into a new project (named `name`). `probe` reads a file's own facts
/// (CapCraft's `media::probe`); the draft's own numbers are used when it can't.
pub fn read(dir: &Path, name: &str, probe: &dyn Fn(u64, &Path) -> Option<Media>) -> Result<(Project, Report), String> {
    let text = std::fs::read_to_string(dir.join("draft_content.json")).map_err(|e| format!("Couldn't read the draft: {e}"))?;
    let j: Value = serde_json::from_str(&text).map_err(|_| "This draft's file is damaged or in a form CapCraft can't read".to_string())?;
    from_json(&j, name, probe)
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// A 0–1 colour list as RGBA bytes.
fn rgb(v: &Value, alpha: f64) -> Option<[u8; 4]> {
    let a = v.as_array()?;
    let c = |i: usize| (a.get(i).map(f).unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Some([c(0), c(1), c(2), (alpha.clamp(0.0, 1.0) * 255.0).round() as u8])
}

/// A "#RRGGBB" colour as RGBA bytes.
fn hex(s: &str, alpha: f64) -> Option<[u8; 4]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() < 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8])
}

/// The closest of CapCraft's fonts to a font file's name.
pub fn font_for(file: &str, bold: bool) -> String {
    let n = file.to_lowercase();
    if n.contains("kanit") {
        return if n.contains("light") || n.contains("thin") { "Kanit Light" } else if bold || n.contains("bold") || n.contains("black") { "Kanit Bold" } else { "Kanit" }.into();
    }
    if n.contains("impact") {
        return "Impact".into();
    }
    if n.contains("mono") || n.contains("consol") {
        return "Mono".into();
    }
    let heavy = bold || ["bold", "black", "heavy", "extra", "semi"].iter().any(|w| n.contains(w));
    if heavy { "Sans Bold" } else { "Sans" }.into()
}

/// A text material as CapCraft's text: its words and look.
pub fn text_style(m: &Value) -> TextStyle {
    let kind = if m["type"].as_str() == Some("subtitle") { TextKind::Caption } else { TextKind::Title };
    let raw = m["content"].as_str().unwrap_or("");
    let rich: Value = serde_json::from_str(raw).unwrap_or_default();
    let words = rich["text"].as_str().map(str::to_string).unwrap_or_else(|| strip_tags(raw));
    let mut s = TextStyle::new(&words, kind);
    let st = &rich["styles"][0];
    if !st.is_null() {
        if let Some(c) = rgb(&st["fill"]["content"]["solid"]["color"], st["fill"]["alpha"].as_f64().unwrap_or(1.0)) {
            s.color = c;
        }
        if let Some(z) = st["size"].as_f64() {
            s.size = z as f32;
        }
        s.bold = st["bold"].as_bool().unwrap_or(false);
        s.italic = st["italic"].as_bool().unwrap_or(false);
        s.underline = st["underline"].as_bool().unwrap_or(false);
        let file = st["font"]["path"].as_str().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("").to_string();
        if !file.is_empty() {
            s.font = font_for(&file, s.bold);
        }
        match st["strokes"].as_array().and_then(|a| a.first()) {
            Some(k) => {
                s.stroke = true;
                if let Some(c) = rgb(&k["content"]["solid"]["color"], k["alpha"].as_f64().unwrap_or(1.0)) {
                    s.stroke_color = c;
                }
                if let Some(w) = k["width"].as_f64() {
                    s.stroke_width = w as f32;
                }
            }
            None => s.stroke = false,
        }
        if let Some(sh) = st["shadows"].as_array().and_then(|a| a.first()) {
            s.shadow = true;
            if let Some(c) = rgb(&sh["content"]["solid"]["color"], sh["alpha"].as_f64().unwrap_or(1.0)) {
                s.shadow_color = c;
            }
            s.shadow_dist = f(&sh["distance"]) as f32;
            s.shadow_angle = f(&sh["angle"]) as f32;
            s.shadow_blur = f(&sh["feather"]) as f32;
        }
    } else if let Some(z) = m["font_size"].as_f64().filter(|z| *z > 0.0) {
        // the original's text-template upgrade (TextTemplateUtils::text_template_upgrade_pc,
        // videoeditor.dll 0x1826d4c90) writes font_size 0 and an empty font_title on the texts
        // it makes, their size living in content's styles: a 0 keeps CapCraft's own size
        s.size = z as f32;
    }
    // the heard words with their times, as the original keeps them: three lists side by side,
    // start_time and end_time in whole ms from the clip's start and text
    // (RecognizedSubtitleWord, from_json videoeditor.dll 0x180dd2270). The spaces between
    // words are entries of their own; CapCraft keeps only the words
    let (times, texts) = heard_words(&m["words"]);
    if !texts.is_empty() {
        s.word_times = times;
        s.word_texts = texts;
    }
    s.align = m["alignment"].as_u64().unwrap_or(1).min(2) as u8;
    if let Some(v) = m["letter_spacing"].as_f64() {
        s.letter_spacing = v as f32;
    }
    if let Some(v) = m["line_spacing"].as_f64() {
        s.line_spacing = v as f32;
    }
    // a background is on when its style is chosen (background_style 1)
    if m["background_style"].as_u64().unwrap_or(0) != 0 {
        if let Some(c) = hex(m["background_color"].as_str().unwrap_or(""), m["background_alpha"].as_f64().unwrap_or(1.0)) {
            s.background = true;
            s.bg_color = c;
        }
    }
    s
}

/// A draft text's heard words: their [start, end] times (ms from the clip's start) and the
/// words, spaces left out. Lists that don't line up give nothing.
pub fn heard_words(w: &Value) -> (Vec<[i32; 2]>, Vec<String>) {
    let (Some(st), Some(en), Some(tx)) = (w["start_time"].as_array(), w["end_time"].as_array(), w["text"].as_array()) else { return (vec![], vec![]) };
    if st.len() != en.len() || st.len() != tx.len() {
        return (vec![], vec![]);
    }
    let mut times = vec![];
    let mut texts = vec![];
    for ((a, b), t) in st.iter().zip(en).zip(tx) {
        let t = t.as_str().unwrap_or("").trim();
        if t.is_empty() {
            continue;
        }
        let (a, b) = (a.as_i64().unwrap_or(0) as i32, b.as_i64().unwrap_or(0) as i32);
        times.push([a, b.max(a)]);
        texts.push(t.to_string());
    }
    (times, texts)
}

/// Heard word times made to fit their clip (`start_ms`, `dur_ms` on the timeline). The original
/// marks a single word's times as counting from the clip or from the video's start
/// (RecognizedSubtitleWordParam's is_relative_time, from_json videoeditor.dll 0x1800ed890);
/// the list a draft saves has no such mark and counts from the clip (17 of the 19 heard captions
/// in the person's drafts fit that way). Times that only fit counted from the video's start
/// are moved to the clip; words past a trimmed clip's end are cut to it, and ones wholly
/// past it go with their words.
pub fn fit_words(times: &mut Vec<[i32; 2]>, texts: &mut Vec<String>, start_ms: i32, dur_ms: i32) {
    let last = times.iter().map(|t| t[1]).max().unwrap_or(0);
    let first = times.iter().map(|t| t[0]).min().unwrap_or(0);
    if start_ms > 0 && last > dur_ms + 1 && first >= start_ms - 1 && last <= start_ms + dur_ms + 1 {
        for t in times.iter_mut() {
            *t = [t[0] - start_ms, t[1] - start_ms];
        }
    }
    let keep: Vec<bool> = times.iter().map(|t| t[0] < dur_ms).collect();
    let mut k = keep.iter();
    times.retain(|_| *k.next().unwrap_or(&true));
    let mut k = keep.iter();
    texts.retain(|_| *k.next().unwrap_or(&true));
    for t in times.iter_mut() {
        t[0] = t[0].max(0);
        t[1] = t[1].clamp(t[0], dur_ms);
    }
}

/// Words with any <tags> taken out (older drafts' text).
fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            '[' | ']' if !inside => {}
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// A draft's JSON as a new project.
pub fn from_json(j: &Value, name: &str, probe: &dyn Fn(u64, &Path) -> Option<Media>) -> Result<(Project, Report), String> {
    let mut p = Project::new(name);
    let mut rep = Report::default();
    let canvas = &j["canvas_config"];
    let (w, h) = (canvas["width"].as_u64().unwrap_or(1920) as u32, canvas["height"].as_u64().unwrap_or(1080) as u32);
    if w > 0 && h > 0 {
        p.width = w;
        p.height = h;
    }
    p.ratio = match canvas["ratio"].as_str().unwrap_or("original") {
        "16:9" => Ratio::R16x9,
        "9:16" => Ratio::R9x16,
        "1:1" => Ratio::R1x1,
        "4:3" => Ratio::R4x3,
        "3:4" => Ratio::R3x4,
        "21:9" => Ratio::R21x9,
        _ => Ratio::Original,
    };
    if let Some(fps) = j["fps"].as_f64().filter(|x| *x > 0.0) {
        p.fps = fps;
    }
    let mats = &j["materials"];
    // every material by its id
    let mut by_id: HashMap<String, (&str, &Value)> = HashMap::new();
    if let Some(o) = mats.as_object() {
        for (group, list) in o {
            for m in list.as_array().into_iter().flatten() {
                if let Some(id) = m["id"].as_str() {
                    by_id.insert(id.to_string(), (group.as_str(), m));
                }
            }
        }
    }
    let mut media_of: HashMap<String, u64> = HashMap::new();
    let mut add_media = |p: &mut Project, rep: &mut Report, key: &str, m: &Value, audio: bool| -> Option<u64> {
        let path = m["path"].as_str().unwrap_or("").to_string();
        if path.is_empty() {
            return None;
        }
        if let Some(&id) = media_of.get(&path) {
            return Some(id);
        }
        let id = p.new_id();
        let kind = if audio {
            MediaKind::Audio
        } else {
            match m["type"].as_str() {
                Some("photo") | Some("gif") => MediaKind::Image,
                _ => MediaKind::Video,
            }
        };
        let on_disk = Path::new(&path).is_file();
        let probed = if on_disk { probe(id, Path::new(&path)) } else { None };
        let md = probed.unwrap_or_else(|| Media {
            id,
            kind,
            path: path.clone(),
            name: String::new(),
            duration: f(&m["duration"]) / US,
            width: m["width"].as_u64().unwrap_or(0) as u32,
            height: m["height"].as_u64().unwrap_or(0) as u32,
            has_audio: kind != MediaKind::Image,
            fps: p.fps,
            color: [0; 4],
            color2: [0; 4],
        });
        let mut md = Media { id, ..md };
        md.name = m["material_name"].as_str().or_else(|| m["name"].as_str()).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| crate::mylib::file_name(Path::new(&path)));
        if !on_disk {
            rep.missing.push(path.clone());
        }
        p.media.push(md);
        media_of.insert(path, id);
        rep.media += 1;
        let _ = key;
        Some(id)
    };
    let mut first_video = true;
    let mut left: HashMap<String, usize> = HashMap::new();
    let mut tracks: Vec<Track> = vec![];
    let mut main_clips: Vec<Clip> = vec![];
    for t in j["tracks"].as_array().into_iter().flatten() {
        let ty = t["type"].as_str().unwrap_or("");
        let kind = match ty {
            "video" if first_video => TrackKind::Main,
            "video" => TrackKind::Overlay,
            "audio" => TrackKind::Audio,
            "text" => TrackKind::Text,
            other => {
                *left.entry(format!("{other} tracks")).or_default() += 1;
                continue;
            }
        };
        if ty == "video" {
            first_video = false;
        }
        let attr = t["attribute"].as_u64().unwrap_or(0) as u32;
        let mut clips = vec![];
        for s in t["segments"].as_array().into_iter().flatten() {
            let mid = s["material_id"].as_str().unwrap_or("");
            let Some(&(group, m)) = by_id.get(mid) else { continue };
            let tr = &s["target_timerange"];
            let (start, dur) = (f(&tr["start"]) / US, f(&tr["duration"]) / US);
            if dur <= 0.0 {
                continue;
            }
            let id = p.new_id();
            let mut c = Clip::new(id, None, start, dur);
            match (kind, group) {
                (TrackKind::Text, "texts") => {
                    let mut st = text_style(m);
                    let (a, d) = ((f(&tr["start"]) / 1000.0).round() as i32, (f(&tr["duration"]) / 1000.0).round() as i32);
                    fit_words(&mut st.word_times, &mut st.word_texts, a, d);
                    c.text = Some(st);
                    rep.texts += 1;
                }
                // a text template's words live in an ordinary text it points to: they come over
                // as plain text (its moving look doesn't)
                (TrackKind::Text, "text_templates") => {
                    let inner = m["text_info_resources"].as_array().into_iter().flatten().filter_map(|r| r["text_material_id"].as_str()).filter_map(|id| by_id.get(id)).find(|(g, _)| *g == "texts");
                    let Some(&(_, tm)) = inner else {
                        *left.entry("text templates".into()).or_default() += 1;
                        continue;
                    };
                    let mut st = text_style(tm);
                    if m["type"].as_str().unwrap_or("").contains("subtitle") {
                        st.kind = TextKind::Caption;
                    }
                    c.text = Some(st);
                    rep.texts += 1;
                    *left.entry("text template looks (their words came as plain text)".into()).or_default() += 1;
                }
                (TrackKind::Audio, "audios") | (_, "videos") => {
                    let Some(media) = add_media(&mut p, &mut rep, mid, m, group == "audios") else { continue };
                    c.media = Some(media);
                    c.src_in = f(&s["source_timerange"]["start"]) / US;
                }
                _ => {
                    *left.entry(format!("{group}")).or_default() += 1;
                    continue;
                }
            }
            c.speed = s["speed"].as_f64().filter(|x| *x > 0.0).unwrap_or(1.0);
            c.volume = s["volume"].as_f64().unwrap_or(1.0) as f32;
            let k = &s["clip"];
            if !k.is_null() {
                c.transform.x = f(&k["transform"]["x"]) as f32;
                c.transform.y = f(&k["transform"]["y"]) as f32;
                // the original keeps scale x and y apart (from_json PersistentScale 0x180dda1f0);
                // CapCraft has one size, so x (they're equal unless stretched)
                c.transform.scale = k["scale"]["x"].as_f64().unwrap_or(1.0) as f32;
                c.transform.rotation = f(&k["rotation"]) as f32;
                c.transform.opacity = k["alpha"].as_f64().unwrap_or(1.0) as f32;
                c.transform.flip_h = k["flip"]["horizontal"].as_bool().unwrap_or(false);
                c.transform.flip_v = k["flip"]["vertical"].as_bool().unwrap_or(false);
            }
            if s["common_keyframes"].as_array().map(|a| !a.is_empty()).unwrap_or(false) {
                *left.entry("keyframes".into()).or_default() += 1;
            }
            // what else hangs on the clip: transitions come over by name, the rest is counted
            for r in s["extra_material_refs"].as_array().into_iter().flatten().filter_map(|r| r.as_str()) {
                let Some(&(g, em)) = by_id.get(r) else { continue };
                match g {
                    "transitions" if matches!(kind, TrackKind::Main | TrackKind::Overlay) => {
                        let nm = em["name"].as_str().unwrap_or("");
                        let tk = TransitionKind::ALL.iter().copied().find(|k| k.name().eq_ignore_ascii_case(nm)).unwrap_or(TransitionKind::Mix);
                        c.transition = Some(Transition { kind: tk, duration: f(&em["duration"]) / US });
                    }
                    // a clip's own housekeeping (speed, canvas, sound channels, colour curves...)
                    // isn't counted; effects, filters and animations that do something are
                    "video_effects" | "filters" => *left.entry(g.replace('_', " ")).or_default() += 1,
                    "material_animations" if em["animations"].as_array().map(|a| !a.is_empty()).unwrap_or(false) => *left.entry("animations".into()).or_default() += 1,
                    _ => {}
                }
            }
            rep.clips += 1;
            clips.push(c);
        }
        clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        if kind == TrackKind::Main {
            main_clips = clips;
            continue;
        }
        let tid = p.new_id();
        tracks.push(Track { id: tid, kind, clips, muted: attr & crate::model::TRACK_ATTR_MUTE != 0, hidden: attr & crate::model::TRACK_ATTR_HIDE != 0, locked: attr & crate::model::TRACK_ATTR_LOCK != 0 });
    }
    let mi = p.main_index();
    p.tracks[mi].clips = main_clips;
    // the other tracks in CapCraft's order: overlays, then text, then sound, each in the
    // draft's order
    for k in [TrackKind::Overlay, TrackKind::Text, TrackKind::Audio] {
        for t in tracks.iter().filter(|t| t.kind == k) {
            p.tracks.push(t.clone());
        }
    }
    // the last clip on the main track has no transition after it
    if let Some(c) = p.tracks[mi].clips.last_mut() {
        c.transition = None;
    }
    let mut l: Vec<(String, usize)> = left.into_iter().collect();
    l.sort();
    rep.left = l.into_iter().map(|(k, n)| format!("{n} {k}")).collect();
    p.relayout();
    Ok((p, rep))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Reads (never changes) every draft on this computer: `cargo test -- --ignored drafts_here`.
    #[test]
    #[ignore]
    fn drafts_here_can_all_be_read() {
        let l = list(None);
        let mut bad = 0;
        for e in &l {
            match read(&e.dir, &e.name, &|_, _| None) {
                Ok((p, r)) => {
                    let len = p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.end())).fold(0.0, f64::max);
                    println!("{} | draft {:.1} s, project {:.1} s | {}", e.name, e.duration, len, r.summary());
                }
                Err(err) => {
                    bad += 1;
                    println!("{} | ERROR {err}", e.name);
                }
            }
        }
        println!("{} drafts, {bad} couldn't be read", l.len());
    }

    #[test]
    fn a_draft_becomes_a_project_with_its_clips_texts_and_switches() {
        let content = json!({"text": "Hello there", "styles": [{"fill": {"content": {"solid": {"color": [1, 0.5, 0]}}}, "font": {"path": "C:/x/Kanit-Bold.ttf"}, "size": 7, "strokes": [{"content": {"solid": {"color": [0, 0, 0]}}, "width": 0.08}], "shadows": [{"alpha": 0.5, "distance": 6, "angle": -30, "feather": 0.1, "content": {"solid": {"color": [0, 0, 0]}}}], "range": [0, 11]}]}).to_string();
        let j = json!({
            "fps": 25.0,
            "canvas_config": {"width": 1080, "height": 1920, "ratio": "9:16"},
            "materials": {
                "videos": [{"id": "V1", "type": "video", "path": "C:/nowhere/a.mp4", "duration": 10_000_000, "width": 1920, "height": 1080, "material_name": "a.mp4"},
                           {"id": "P1", "type": "photo", "path": "C:/nowhere/b.png", "duration": 5_000_000, "width": 800, "height": 600}],
                "audios": [{"id": "A1", "path": "C:/nowhere/song.mp3", "duration": 30_000_000, "name": "song"}],
                "texts": [{"id": "T1", "type": "subtitle", "content": content, "alignment": 1, "background_style": 1, "background_color": "#112233", "background_alpha": 0.5}],
                "transitions": [{"id": "X1", "name": "Floodlight", "duration": 466_666}],
                "stickers": [{"id": "S1"}]
            },
            "tracks": [
                {"type": "video", "attribute": 0, "segments": [
                    {"material_id": "V1", "target_timerange": {"start": 0, "duration": 4_000_000}, "source_timerange": {"start": 2_000_000, "duration": 4_000_000}, "speed": 1.0, "volume": 0.5, "extra_material_refs": ["X1"],
                     "clip": {"alpha": 0.8, "flip": {"horizontal": true, "vertical": false}, "rotation": 10.0, "scale": {"x": 1.5, "y": 1.5}, "transform": {"x": 0.25, "y": -0.5}}},
                    {"material_id": "P1", "target_timerange": {"start": 4_000_000, "duration": 3_000_000}, "source_timerange": {"start": 0, "duration": 3_000_000}, "extra_material_refs": ["X1"]}]},
                {"type": "text", "attribute": 2, "segments": [{"material_id": "T1", "target_timerange": {"start": 1_000_000, "duration": 2_000_000}, "clip": {"transform": {"x": 0, "y": -0.73}, "scale": {"x": 1, "y": 1}}}]},
                {"type": "audio", "attribute": 5, "segments": [{"material_id": "A1", "target_timerange": {"start": 0, "duration": 7_000_000}, "source_timerange": {"start": 0, "duration": 7_000_000}, "speed": 2.0}]},
                {"type": "sticker", "segments": [{"material_id": "S1", "target_timerange": {"start": 0, "duration": 1_000_000}}]}
            ]
        });
        let (p, rep) = from_json(&j, "Imported", &|_, _| None).unwrap();
        assert_eq!((p.width, p.height, p.ratio, p.fps), (1080, 1920, Ratio::R9x16, 25.0));
        assert_eq!((rep.clips, rep.texts, rep.media, rep.missing.len()), (4, 1, 3, 3));
        assert!(rep.left.iter().any(|l| l == "1 sticker tracks"), "{:?}", rep.left);
        let main = &p.tracks[p.main_index()].clips;
        assert_eq!(main.len(), 2);
        assert_eq!((main[0].src_in, main[0].duration, main[0].volume), (2.0, 4.0, 0.5));
        assert_eq!((main[0].transform.x, main[0].transform.y, main[0].transform.scale, main[0].transform.rotation, main[0].transform.opacity, main[0].transform.flip_h), (0.25, -0.5, 1.5, 10.0, 0.8, true));
        assert_eq!(main[0].transition.map(|t| t.kind), Some(TransitionKind::Floodlight));
        assert!(main[1].transition.is_none(), "none after the last clip");
        assert_eq!(p.media(main[1].media.unwrap()).unwrap().kind, MediaKind::Image);
        let text = p.tracks.iter().find(|t| t.kind == TrackKind::Text).unwrap();
        assert!(text.hidden && !text.muted && !text.locked);
        let s = text.clips[0].text.as_ref().unwrap();
        assert_eq!((s.content.as_str(), s.kind, s.size, s.color, s.font.as_str()), ("Hello there", TextKind::Caption, 7.0, [255, 128, 0, 255], "Kanit Bold"));
        assert!(s.stroke && (s.stroke_width - 0.08).abs() < 1e-6 && s.shadow && s.background && s.bg_color == [0x11, 0x22, 0x33, 128]);
        assert_eq!(text.clips[0].transform.y, -0.73);
        let audio = p.tracks.iter().find(|t| t.kind == TrackKind::Audio).unwrap();
        assert!(audio.muted && audio.locked && !audio.hidden);
        assert_eq!(audio.clips[0].speed, 2.0);
        assert_eq!(strip_tags("<font id=\"\">[Hi]</font>"), "Hi");
        assert_eq!(font_for("Nunito-ExtraBoldItalic.ttf", false), "Sans Bold");
        // heard words come with their times, the spaces between them left out
        let (t, w) = heard_words(&json!({"start_time": [0, 320, 320], "end_time": [320, 320, 900], "text": ["are", " ", "you"]}));
        assert_eq!((t, w), (vec![[0, 320], [320, 900]], vec!["are".to_string(), "you".to_string()]));
        assert!(heard_words(&json!({"start_time": [0], "end_time": [], "text": ["x"]})).1.is_empty());
        let heard = text_style(&json!({"type": "subtitle", "content": "{\"text\":\"are you\"}", "words": {"start_time": [0, 320, 320], "end_time": [320, 320, 900], "text": ["are", " ", "you"]}}));
        assert!(heard.heard() && heard.word_texts.len() == 2);
        // times from the clip stay; past a trimmed end they're cut; from the video's start, moved
        let (mut t, mut w) = (vec![[0, 300], [300, 900], [950, 1200]], vec!["a".to_string(), "b".into(), "c".into()]);
        fit_words(&mut t, &mut w, 5000, 1000);
        assert_eq!((t, w.len()), (vec![[0, 300], [300, 900], [950, 1000]], 3));
        let (mut t, mut w) = (vec![[0, 300], [1100, 1200]], vec!["a".to_string(), "gone".into()]);
        fit_words(&mut t, &mut w, 5000, 1000);
        assert_eq!((t, w), (vec![[0, 300]], vec!["a".to_string()]));
        let (mut t, mut w) = (vec![[5000, 5400], [5400, 5900]], vec!["a".to_string(), "b".into()]);
        fit_words(&mut t, &mut w, 5000, 1000);
        assert_eq!(t, vec![[0, 400], [400, 900]]);
        // a text the template upgrade made: font_size 0 and no styles keeps a size you can see
        let t = text_style(&json!({"type": "text", "content": "plain words", "font_size": 0}));
        assert_eq!((t.content.as_str(), t.size), ("plain words", crate::model::CAPTION_SIZE_DEFAULT));
    }
}

// ------------------------------------------------------------ in the app

use crate::app::App;
use std::sync::{mpsc, Arc, Mutex};

/// A draft being read in the background (its files are looked at one by one).
pub struct DraftJob {
    pub result: Arc<Mutex<Option<Result<(Project, Report), String>>>>,
    pub name: String,
    /// The draft's picture, kept as the new project's cover.
    pub cover: Option<PathBuf>,
    pub reply: Option<mpsc::Sender<Result<String, String>>>,
}

/// The list of drafts to choose from.
pub struct DraftsWindow {
    pub list: Vec<DraftEntry>,
    /// Each draft's picture, once loaded (None: it couldn't be read).
    pub thumbs: HashMap<PathBuf, Option<egui::TextureHandle>>,
}

/// A draft's picture in the list (16:9, CapCraft's own size).
pub const THUMB_W: f32 = 112.0;
pub const THUMB_H: f32 = 63.0;
/// Pictures read per frame, so a long list opens smoothly.
pub const THUMBS_PER_FRAME: usize = 4;

/// Days ago, as a short note.
pub fn ago(secs: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let d = now.saturating_sub(secs) / 86_400;
    match d {
        0 => "today".into(),
        1 => "yesterday".into(),
        n => format!("{n} days ago"),
    }
}

impl App {
    /// Start reading a draft into a new project; `reply` hears how it went (Claude).
    pub fn start_draft_import(&mut self, e: &DraftEntry, reply: Option<mpsc::Sender<Result<String, String>>>) {
        if self.draft_job.is_some() {
            if let Some(r) = reply {
                let _ = r.send(Err("A draft is already being brought in; wait for it".into()));
            }
            return;
        }
        let result = Arc::new(Mutex::new(None));
        let (r2, dir, name) = (result.clone(), e.dir.clone(), e.name.clone());
        std::thread::spawn(move || {
            let out = read(&dir, &name, &|id, p| crate::media::probe(id, p).ok());
            *r2.lock().unwrap_or_else(|e| e.into_inner()) = Some(out);
        });
        self.draft_job = Some(DraftJob { result, name: e.name.clone(), cover: e.cover.clone(), reply });
    }

    /// Open a finished import as a new CapCraft project.
    pub fn poll_draft_import(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.draft_job else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        let Some(r) = job.result.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let Some(DraftJob { name, reply, cover, .. }) = self.draft_job.take() else { return };
        let out = r.and_then(|(p, rep)| {
            if !self.home {
                self.save_now(true);
            }
            let dir = crate::projects::new_dir(&name);
            std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make the project's folder: {e}"))?;
            let path = dir.join(crate::projects::PROJECT_FILE);
            let json = serde_json::to_string(&p).map_err(|e| e.to_string())?;
            std::fs::write(&path, json).map_err(|e| format!("Couldn't save the project: {e}"))?;
            // the draft's picture is the new project's cover on the projects screen at once
            if let Some(c) = &cover {
                if let Ok(img) = image::open(c) {
                    let _ = img.save(dir.join(crate::projects::COVER_FILE));
                }
            }
            self.open_project_file(ctx, &path);
            self.saved_rev = self.revision;
            self.home = false;
            self.drafts = None;
            Ok(format!("\"{name}\" brought in as a new project: {}.", rep.summary()))
        });
        match &out {
            Ok(t) | Err(t) => self.notify(t.clone()),
        }
        if let Some(r) = reply {
            let _ = r.send(out);
        }
    }

    /// The window listing the drafts to bring in.
    pub fn drafts_window(&mut self, ctx: &egui::Context) {
        let Some(win) = &mut self.drafts else { return };
        // the drafts' pictures, a few each frame
        let mut loaded = 0;
        for e in &win.list {
            let Some(c) = &e.cover else { continue };
            if win.thumbs.contains_key(c) || loaded >= THUMBS_PER_FRAME {
                continue;
            }
            loaded += 1;
            let img = crate::media::file_thumbnail(&c.to_string_lossy(), (THUMB_W * 2.0) as u32, (THUMB_H * 2.0) as u32);
            let tex = img.map(|i| ctx.load_texture(format!("draft-thumb-{}", c.display()), i, egui::TextureOptions::LINEAR));
            win.thumbs.insert(c.clone(), tex);
        }
        if loaded > 0 {
            ctx.request_repaint();
        }
        let thumbs: HashMap<PathBuf, Option<egui::TextureHandle>> = win.thumbs.clone();
        let mut open = true;
        let mut pick: Option<DraftEntry> = None;
        let mut other = false;
        let busy = self.draft_job.as_ref().map(|j| j.name.clone());
        let list = win.list.clone();
        egui::Window::new("Import a draft").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO).open(&mut open).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                let w = ui.available_width() - 40.0;
                ui.allocate_ui(egui::vec2(w, 32.0), |ui| {
                    ui.set_max_width(w);
                    ui.add(egui::Label::new(egui::RichText::new("Projects from the desktop editor's drafts folder. Each is copied into a new project; the draft itself isn't changed.").color(crate::theme::MUTED).size(11.5)).wrap());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if crate::theme::icon_button(ui, "📂", "Pick another drafts folder (or one draft's folder)").clicked() {
                        other = true;
                    }
                });
            });
            ui.add_space(6.0);
            if let Some(n) = &busy {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(crate::theme::ACCENT));
                    ui.label(format!("Bringing in \"{n}\"…"));
                });
                ui.add_space(4.0);
            }
            if list.is_empty() {
                ui.label(egui::RichText::new("No drafts found. Use 📂 to pick the folder they're in.").color(crate::theme::MUTED));
            }
            egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for e in &list {
                    let (row, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), THUMB_H + 8.0), if busy.is_none() { egui::Sense::click() } else { egui::Sense::hover() });
                    if !ui.is_rect_visible(row) {
                        continue;
                    }
                    let p = ui.painter();
                    if resp.hovered() {
                        p.rect_filled(row, 6.0, crate::theme::BG3);
                    }
                    let pic = egui::Rect::from_min_size(row.min + egui::vec2(4.0, 4.0), egui::vec2(THUMB_W, THUMB_H));
                    match e.cover.as_ref().and_then(|c| thumbs.get(c)).and_then(|t| t.as_ref()) {
                        Some(t) => {
                            p.image(t.id(), pic, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                        }
                        None => {
                            p.rect_filled(pic, 4.0, crate::theme::BG2);
                            p.text(pic.center(), egui::Align2::CENTER_CENTER, "▶", egui::FontId::proportional(18.0), crate::theme::MUTED);
                        }
                    }
                    let x = pic.right() + 12.0;
                    p.text(egui::pos2(x, row.center().y - 9.0), egui::Align2::LEFT_CENTER, &e.name, egui::FontId::proportional(14.0), crate::theme::TEXT);
                    p.text(egui::pos2(x, row.center().y + 11.0), egui::Align2::LEFT_CENTER, format!("{}  ·  {}", crate::model::short_time(e.duration), ago(e.modified)), egui::FontId::proportional(11.5), crate::theme::MUTED);
                    if resp.on_hover_text("Bring this draft in as a new project").clicked() {
                        pick = Some(e.clone());
                    }
                }
            });
        });
        if other {
            if let Some(d) = rfd::FileDialog::new().set_title("Drafts folder").pick_folder() {
                let l = list_or_one(&d);
                self.drafts = Some(DraftsWindow { list: l, thumbs: HashMap::new() });
            }
        }
        if let Some(e) = pick {
            self.start_draft_import(&e, None);
        }
        if !open {
            self.drafts = None;
        }
    }

    /// Show the drafts to bring in.
    pub fn open_drafts(&mut self) {
        self.drafts = Some(DraftsWindow { list: list(None), thumbs: HashMap::new() });
    }
}

/// The drafts in a folder, or the folder itself when it's one draft.
pub fn list_or_one(d: &Path) -> Vec<DraftEntry> {
    list(Some(d))
}
