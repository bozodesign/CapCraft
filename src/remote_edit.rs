//! Claude's editing tools (the person's request: "let the MCP edit too, not only captions"):
//! clips, media, cuts, trims, speed, sound, position, filters, effects, transitions, text,
//! saving and exporting the video, and bringing in drafts from the desktop editor. They run
//! in the CapCraft window like the caption tools (remote.rs), through the same edits the
//! person makes with the mouse.

use crate::app::{App, Selection};
use crate::model::{fade_limit, Filter, MediaKind, TextKind, TextStyle, TrackKind, Transition, TransitionKind, VideoEffect, SPEED_MAX, SPEED_MIN, TRANSITION_DEFAULT, TRANSITION_MAX_SHARE, VOLUME_MAX};
use crate::remote::{find_track, locked_note, track_name, Reply};
use serde_json::{json, Value};
use std::sync::mpsc;

fn names<T: Copy>(all: &[T], name: fn(T) -> &'static str) -> String {
    all.iter().map(|&x| name(x)).collect::<Vec<_>>().join(", ")
}

/// The editing tools, as MCP lists them.
pub fn tools() -> Vec<Value> {
    let id = json!({"type": "integer", "description": "A clip's id (see list_clips)."});
    let track = json!({"type": ["string", "integer"], "description": "A track's id or name as get_project shows it (\"Main\", \"Overlay 1\", \"Sound 1\", \"Captions 1\")."});
    vec![
        json!({"name": "list_clips", "description": "Every clip on the timeline (or on one track), in time order: id, track, start and end (seconds), what it shows or plays, its trim, speed, volume, filter, effect and transition.", "inputSchema": {"type": "object", "properties": {"track": track}}}),
        json!({"name": "list_media", "description": "The files in the project's media list: id, name, kind (video, picture, sound), length and how many clips use each.", "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "import_media", "description": "Bring video, picture or sound files (absolute paths) into the project's media list, optionally straight onto the timeline. They arrive within seconds; list_media shows them.", "inputSchema": {"type": "object", "properties": {"paths": {"type": "array", "items": {"type": "string"}}, "add_to_timeline": {"type": "boolean", "default": false}}, "required": ["paths"]}}),
        json!({"name": "add_to_timeline", "description": "Put a file from the media list on the timeline at a time (seconds; the playhead when left out). On the main track it goes in between the clips there (past a clip's middle goes after it); on an overlay it goes over the video; sound goes on a sound track.", "inputSchema": {"type": "object", "properties": {"media": {"type": ["string", "integer"], "description": "Its id or name (see list_media)."}, "at": {"type": "number", "minimum": 0}, "track": {"type": "string", "enum": ["main", "overlay", "sound"]}}, "required": ["media"]}}),
        json!({"name": "split_clip", "description": "Cut a clip in two at a time (seconds), as Ctrl+B does: the clip given, or the main-track clip at that time.", "inputSchema": {"type": "object", "properties": {"at": {"type": "number"}, "id": id}, "required": ["at"]}}),
        json!({"name": "delete_clips", "description": "Remove clips from the timeline (main-track clips close up behind them). Clips on locked tracks stay.", "inputSchema": {"type": "object", "properties": {"ids": {"type": "array", "items": {"type": "integer"}}}, "required": ["ids"]}}),
        json!({"name": "move_clip", "description": "Move a clip to a new start time (seconds). On the main track it goes in at that place among the others; elsewhere it moves to that time, onto another track of its kind when it would cover a clip.", "inputSchema": {"type": "object", "properties": {"id": id, "start": {"type": "number", "minimum": 0}}, "required": ["id", "start"]}}),
        json!({"name": "trim_clip", "description": "Move a clip's start and/or end on the timeline (seconds), taking from or giving back to the file it plays; it can't run past the file's own length.", "inputSchema": {"type": "object", "properties": {"id": id, "start": {"type": "number"}, "end": {"type": "number"}}, "required": ["id"]}}),
        json!({"name": "set_clip", "description": format!("Change a clip: speed ({SPEED_MIN} to {SPEED_MAX}; its length changes with it), volume (0 to {VOLUME_MAX}, 1 is as recorded), fade in/out (seconds), and where it sits: x and y (0 is the centre, 1 the edge), scale (1 is its own size), rotation (degrees), opacity (0 to 1), flips."), "inputSchema": {"type": "object", "properties": {"id": id, "speed": {"type": "number"}, "volume": {"type": "number"}, "fade_in": {"type": "number"}, "fade_out": {"type": "number"}, "x": {"type": "number"}, "y": {"type": "number"}, "scale": {"type": "number"}, "rotation": {"type": "number"}, "opacity": {"type": "number"}, "flip_h": {"type": "boolean"}, "flip_v": {"type": "boolean"}}, "required": ["id"]}}),
        json!({"name": "set_filter", "description": format!("Put a filter on a video or picture clip: {}. Strength 0 to 1.", names(&Filter::ALL, Filter::name)), "inputSchema": {"type": "object", "properties": {"id": id, "filter": {"type": "string"}, "strength": {"type": "number"}}, "required": ["id", "filter"]}}),
        json!({"name": "set_effect", "description": format!("Put an effect on a video or picture clip: {}.", names(&VideoEffect::ALL, VideoEffect::name)), "inputSchema": {"type": "object", "properties": {"id": id, "effect": {"type": "string"}}, "required": ["id", "effect"]}}),
        json!({"name": "set_transition", "description": format!("Put a transition after a clip (into the next one): on the main track, or on an overlay track when the next clip starts where this one ends: {}, or \"none\" to take it off. Duration in seconds, at most half the clip.", names(&TransitionKind::ALL, TransitionKind::name)), "inputSchema": {"type": "object", "properties": {"id": id, "kind": {"type": "string"}, "duration": {"type": "number"}}, "required": ["id", "kind"]}}),
        json!({"name": "add_text", "description": "Add a title text (or a caption) at a time (seconds), lasting `duration` seconds.", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}, "start": {"type": "number", "minimum": 0}, "duration": {"type": "number"}, "caption": {"type": "boolean", "default": false}}, "required": ["text", "start"]}}),
        json!({"name": "set_text", "description": "Change a text clip: its words, size (5 is a usual caption on a wide video, 15 a title), colour (\"#RRGGBB\"), font, bold.", "inputSchema": {"type": "object", "properties": {"id": id, "text": {"type": "string"}, "size": {"type": "number"}, "color": {"type": "string"}, "font": {"type": "string"}, "bold": {"type": "boolean"}}, "required": ["id"]}}),
        json!({"name": "set_track", "description": "Hide or show a track in the video, turn its sound off or on, lock or unlock it.", "inputSchema": {"type": "object", "properties": {"track": track, "hidden": {"type": "boolean"}, "muted": {"type": "boolean"}, "locked": {"type": "boolean"}}, "required": ["track"]}}),
        json!({"name": "redo", "description": "Redo what undo took back (as Ctrl+Y).", "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "save_project", "description": "Save the project now (CapCraft also saves by itself).", "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "export_video", "description": "Make the video file (.mp4) at an absolute path, at a size (the short side in pixels: 720, 1080, 1440 or 2160; 1080 when left out). It runs in the background; export_status says how far it is.", "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}, "short_side": {"type": "integer"}}, "required": ["path"]}}),
        json!({"name": "export_status", "description": "How far the video export has got, and where the file is when it's done.", "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "list_drafts", "description": "The projects in the desktop editor's drafts folder on this computer (name, length, last change), which import_draft can bring in.", "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "import_draft", "description": "Bring one of those drafts in as a new CapCraft project (by name from list_drafts) and open it: its tracks, clips, trims, speed, volume, position, texts and transitions. The draft itself isn't changed. Waits until it's done.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}}),
    ]
}

/// Tools that only read, so the window doesn't announce them.
pub fn read_only(tool: &str) -> bool {
    matches!(tool, "list_clips" | "list_media" | "export_status" | "list_drafts")
}

/// Tools that work with no project open.
pub fn without_project(tool: &str) -> bool {
    matches!(tool, "list_drafts" | "import_draft")
}

impl App {
    /// One editing tool; None when `tool` isn't one of them.
    pub fn edit_call(&mut self, ctx: &egui::Context, tool: &str, a: &Value, reply: mpsc::Sender<Result<String, String>>) -> Option<Reply> {
        let num = |k: &str| a.get(k).and_then(|x| x.as_f64());
        let s = |k: &str| a.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let clip_id = a.get("id").and_then(|x| x.as_u64());
        // a clip named by id, on a track that isn't locked
        let open_clip = |app: &App| -> Result<(usize, usize, u64), String> {
            let id = clip_id.ok_or("Give the clip's id (see list_clips)")?;
            let (ti, ci) = app.project.find_clip(id).ok_or(format!("No clip with id {id} (see list_clips)"))?;
            if let Some(e) = locked_note(&app.project, ti) {
                return Err(e);
            }
            Ok((ti, ci, id))
        };
        let r: Result<String, String> = match tool {
            "list_clips" => {
                let only = if a["track"].is_null() { None } else { Some(find_track(&self.project, &a["track"], None)) };
                match only {
                    Some(Err(e)) => Err(e),
                    Some(Ok(ti)) => Ok(self.describe_clips(Some(ti))),
                    None => Ok(self.describe_clips(None)),
                }
            }
            "list_media" => {
                if self.project.media.is_empty() {
                    Ok("The media list is empty.".into())
                } else {
                    Ok(self
                        .project
                        .media
                        .iter()
                        .filter(|m| m.kind != MediaKind::Color)
                        .map(|m| format!("- id {} | {} | {} | {:.2} s | used by {} clips | {}", m.id, m.name, kind_name(m.kind), m.duration, self.project.media_uses(m.id), m.path))
                        .collect::<Vec<_>>()
                        .join("\n"))
                }
            }
            "import_media" => {
                let paths: Vec<std::path::PathBuf> = a["paths"].as_array().into_iter().flatten().filter_map(|p| p.as_str()).map(std::path::PathBuf::from).collect();
                let (ok, bad): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_absolute() && p.is_file());
                if ok.is_empty() {
                    Err("None of those files were found (give absolute paths)".into())
                } else {
                    let n = ok.len();
                    let add = a.get("add_to_timeline").and_then(|x| x.as_bool()).unwrap_or(false);
                    self.import_paths(ctx, ok, add);
                    let missing = if bad.is_empty() { String::new() } else { format!(" {} weren't found: {}.", bad.len(), bad.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")) };
                    Ok(format!("{n} files are coming in{}; list_media shows them in a moment.{missing}", if add { " and going onto the timeline" } else { "" }))
                }
            }
            "add_to_timeline" => {
                let want = &a["media"];
                let m = match want {
                    Value::Number(n) => n.as_u64().and_then(|id| self.project.media(id)),
                    Value::String(n) => {
                        let l = n.to_lowercase();
                        self.project.media.iter().find(|m| m.name.to_lowercase() == l).or_else(|| self.project.media.iter().find(|m| m.name.to_lowercase().contains(&l)))
                    }
                    _ => None,
                };
                match m.map(|m| (m.id, m.kind, m.name.clone())) {
                    None => Err("No file like that in the media list (see list_media)".into()),
                    Some((mid, mk, name)) => {
                        let t = num("at").unwrap_or(self.playhead).max(0.0);
                        let kind = match (mk, s("track").as_str()) {
                            (MediaKind::Audio, _) | (_, "sound") => TrackKind::Audio,
                            (_, "overlay") => TrackKind::Overlay,
                            _ => TrackKind::Main,
                        };
                        self.add_media_at(mid, Some(kind), t);
                        let id = self.selected_id();
                        let at = self.project.clip(id).map(|c| c.start).unwrap_or(t);
                        let tr = self.project.find_clip(id).map(|(ti, _)| track_name(&self.project, ti)).unwrap_or_default();
                        Ok(format!("\"{name}\" is clip {id} on {tr}, from {at:.2} s."))
                    }
                }
            }
            "split_clip" => {
                let t = num("at").unwrap_or(self.playhead);
                if let Some(id) = clip_id {
                    match self.project.find_clip(id) {
                        Some((ti, _)) => {
                            if let Some(e) = locked_note(&self.project, ti) {
                                return Some(Reply::Now(Err(e)));
                            }
                            self.selection = Selection::Clip(id);
                        }
                        None => return Some(Reply::Now(Err(format!("No clip with id {id}")))),
                    }
                } else {
                    self.selection = Selection::None;
                }
                self.playhead = t.max(0.0);
                let before = self.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
                self.split_at_playhead();
                let after = self.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
                if after > before {
                    Ok(format!("Cut at {t:.2} s; the part after it is clip {}.", self.selected_id()))
                } else {
                    Err(format!("Nothing to cut at {t:.2} s (give a time inside the clip, at least one frame from its ends)"))
                }
            }
            "delete_clips" => {
                let ids: Vec<u64> = a["ids"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()).filter(|&id| self.project.clip(id).is_some()).collect();
                if ids.is_empty() {
                    Err("None of those clips are on the timeline (see list_clips)".into())
                } else {
                    let before = self.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
                    self.pick(ids.clone());
                    if ids.len() == 1 {
                        self.selection = Selection::Clip(ids[0]);
                    }
                    self.delete_selected();
                    let gone = before - self.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
                    let kept = ids.len() - gone;
                    Ok(format!("Removed {gone} clips{}.", if kept > 0 { format!("; {kept} on locked tracks stayed") } else { String::new() }))
                }
            }
            "move_clip" => open_clip(self).and_then(|(ti, ci, id)| {
                let to = num("start").ok_or("Give the new start time")?.max(0.0);
                let kind = self.project.tracks[ti].kind;
                if kind == TrackKind::Main {
                    let at = self.main_insert_index(to, Some(id));
                    let c = self.project.tracks[ti].clips.remove(ci);
                    let at = at.min(self.project.tracks[ti].clips.len());
                    self.project.tracks[ti].clips.insert(at, c);
                } else {
                    let mut c = self.project.tracks[ti].clips.remove(ci);
                    c.start = to;
                    if self.project.tracks[ti].clips.iter().all(|o| !crate::model::overlaps(&c, o)) {
                        self.project.tracks[ti].clips.push(c);
                        self.project.tracks[ti].clips.sort_by(|x, y| x.start.total_cmp(&y.start));
                    } else {
                        self.project.place_free(kind, c);
                    }
                }
                self.project.relayout();
                self.selection = Selection::Clip(id);
                let (ti2, _) = self.project.find_clip(id).unwrap_or((ti, 0));
                Ok(format!("Clip {id} is on {} from {:.2} s.", track_name(&self.project, ti2), self.project.clip(id).map(|c| c.start).unwrap_or(to)))
            }),
            "trim_clip" => open_clip(self).and_then(|(_, _, id)| {
                let fps = self.project.fps.max(1.0);
                let frame = 1.0 / fps;
                let media_len = self.project.clip(id).and_then(|c| c.media).and_then(|m| self.project.media(m)).filter(|m| m.kind != MediaKind::Image && m.duration > 0.0).map(|m| m.duration);
                let c = self.project.clip_mut(id).ok_or("No such clip")?;
                if let Some(ns) = num("start") {
                    // the start moves: the file is taken from (or given back) at its beginning
                    let d = (ns - c.start).max(-c.src_in / c.speed).min(c.duration - frame);
                    c.src_in += d * c.speed;
                    c.start += d;
                    c.duration -= d;
                }
                if let Some(ne) = num("end") {
                    let mut len = (ne - c.start).max(frame);
                    if let Some(ml) = media_len {
                        len = len.min((ml - c.src_in) / c.speed);
                    }
                    c.duration = len.max(frame);
                }
                c.fade_in = c.fade_in.min(fade_limit(c.duration));
                c.fade_out = c.fade_out.min(fade_limit(c.duration));
                let (st, en) = (c.start, c.end());
                self.project.relayout();
                Ok(format!("Clip {id} now runs {st:.2}–{en:.2} s ({:.2} s long).", en - st))
            }),
            "set_clip" => open_clip(self).and_then(|(_, _, id)| {
                let mut done = vec![];
                if let Some(sp) = num("speed") {
                    let sp = sp.clamp(SPEED_MIN, SPEED_MAX);
                    if self.project.set_speed(id, sp, true) {
                        done.push(format!("speed {sp}×"));
                    }
                }
                let t = self.playhead;
                let fps = self.project.fps;
                let c = self.project.clip_mut(id).ok_or("No such clip")?;
                if let Some(v) = num("volume") {
                    c.volume = (v as f32).clamp(0.0, VOLUME_MAX);
                    done.push(format!("volume {}", c.volume));
                }
                if let Some(v) = num("fade_in") {
                    c.fade_in = (v as f32).clamp(0.0, fade_limit(c.duration));
                    done.push(format!("fade in {:.2} s", c.fade_in));
                }
                if let Some(v) = num("fade_out") {
                    c.fade_out = (v as f32).clamp(0.0, fade_limit(c.duration));
                    done.push(format!("fade out {:.2} s", c.fade_out));
                }
                let mut tf = c.transform_at(t);
                let before = tf;
                let b = |k: &str| a.get(k).and_then(|x| x.as_bool());
                if let Some(v) = num("x") {
                    tf.x = v as f32;
                }
                if let Some(v) = num("y") {
                    tf.y = v as f32;
                }
                if let Some(v) = num("scale") {
                    tf.scale = (v as f32).max(0.01);
                }
                if let Some(v) = num("rotation") {
                    tf.rotation = v as f32;
                }
                if let Some(v) = num("opacity") {
                    tf.opacity = (v as f32).clamp(0.0, 1.0);
                }
                if let Some(v) = b("flip_h") {
                    tf.flip_h = v;
                }
                if let Some(v) = b("flip_v") {
                    tf.flip_v = v;
                }
                if tf != before {
                    // a moving clip gets a keyframe at the playhead, as dragging it there does
                    c.set_transform_at(t.clamp(c.start, c.end()), tf, fps);
                    done.push("its place".into());
                }
                self.project.relayout();
                if done.is_empty() {
                    Err("Nothing to change: give speed, volume, fade_in, fade_out, x, y, scale, rotation, opacity or a flip".into())
                } else {
                    Ok(format!("Clip {id}: {}.", done.join(", ")))
                }
            }),
            "set_filter" => open_clip(self).and_then(|(_, _, id)| {
                let want = s("filter");
                let f = Filter::ALL.iter().copied().find(|f| f.name().eq_ignore_ascii_case(&want)).or((want.eq_ignore_ascii_case("none")).then_some(Filter::None)).ok_or(format!("No filter called \"{want}\". There are: {}", names(&Filter::ALL, Filter::name)))?;
                self.visual(id)?;
                let c = self.project.clip_mut(id).ok_or("No such clip")?;
                c.filter = f;
                c.filter_strength = num("strength").map(|v| v as f32).unwrap_or(if c.filter_strength > 0.0 { c.filter_strength } else { 1.0 }).clamp(0.0, 1.0);
                Ok(format!("Clip {id}: filter {} at {:.0}%.", f.name(), c.filter_strength * 100.0))
            }),
            "set_effect" => open_clip(self).and_then(|(_, _, id)| {
                let want = s("effect");
                let e = VideoEffect::ALL.iter().copied().find(|e| e.name().eq_ignore_ascii_case(&want)).or((want.eq_ignore_ascii_case("none")).then_some(VideoEffect::None)).ok_or(format!("No effect called \"{want}\". There are: {}", names(&VideoEffect::ALL, VideoEffect::name)))?;
                self.visual(id)?;
                self.project.clip_mut(id).ok_or("No such clip")?.effect = e;
                Ok(format!("Clip {id}: effect {}.", e.name()))
            }),
            "set_transition" => open_clip(self).and_then(|(ti, ci, id)| {
                let overlay = self.project.tracks[ti].kind == TrackKind::Overlay;
                if !matches!(self.project.tracks[ti].kind, TrackKind::Main | TrackKind::Overlay) {
                    return Err("Transitions go between clips on the main track or two touching clips on an overlay".into());
                }
                if overlay && !crate::model::overlay_joined(&self.project.tracks[ti].clips, ci, self.project.fps) {
                    return Err("On an overlay track a transition goes between two clips that touch end to end: move the next clip to start where this one ends".into());
                }
                let n = self.project.tracks[ti].clips.len();
                let want = s("kind");
                if want.eq_ignore_ascii_case("none") {
                    self.project.tracks[ti].clips[ci].transition = None;
                    self.project.relayout();
                    return Ok(format!("No transition after clip {id}."));
                }
                // addVideoTransition (0x182909700): none after the last clip, none longer than
                // half the clip it follows
                if ci + 1 >= n {
                    return Err("A transition can't go after the last clip".into());
                }
                let k = TransitionKind::ALL.iter().copied().find(|k| k.name().eq_ignore_ascii_case(&want)).ok_or(format!("No transition called \"{want}\". There are: {}", names(&TransitionKind::ALL, TransitionKind::name)))?;
                let c = &mut self.project.tracks[ti].clips[ci];
                let dur = num("duration").unwrap_or(TRANSITION_DEFAULT).max(0.1);
                if !crate::model::transition_fits(c.duration, dur) {
                    return Err(format!("That's too long for this clip: at most {:.2} s", c.duration * TRANSITION_MAX_SHARE));
                }
                c.transition = Some(Transition { kind: k, duration: dur });
                self.project.relayout();
                Ok(format!("{} of {dur:.2} s after clip {id}.", k.name()))
            }),
            "add_text" => {
                let text = s("text");
                if text.trim().is_empty() {
                    Err("Give the text some words".into())
                } else {
                    let start = num("start").unwrap_or(self.playhead).max(0.0);
                    let caption = a.get("caption").and_then(|x| x.as_bool()).unwrap_or(false);
                    self.add_text_at(TextStyle::new(&text, if caption { TextKind::Caption } else { TextKind::Title }), start);
                    let id = self.selected_id();
                    if let Some(d) = num("duration").filter(|d| *d > 0.0) {
                        if let Some(c) = self.project.clip_mut(id) {
                            c.duration = d;
                        }
                        self.project.relayout();
                    }
                    let tr = self.project.find_clip(id).map(|(ti, _)| track_name(&self.project, ti)).unwrap_or_default();
                    Ok(format!("Added text {id} at {start:.2} s on {tr}."))
                }
            }
            "set_text" => open_clip(self).and_then(|(_, _, id)| {
                let c = self.project.clip_mut(id).ok_or("No such clip")?;
                let st = c.text.as_mut().ok_or("That clip isn't a text")?;
                if let Some(t) = a.get("text").and_then(|x| x.as_str()) {
                    st.content = t.to_string();
                }
                if let Some(z) = num("size") {
                    st.size = (z as f32).max(1.0);
                }
                if let Some(c) = a.get("color").and_then(|x| x.as_str()).and_then(hex) {
                    st.color = c;
                }
                if let Some(fnt) = a.get("font").and_then(|x| x.as_str()) {
                    match crate::render::fonts().iter().find(|(n, _)| n.eq_ignore_ascii_case(fnt)) {
                        Some((n, _)) => st.font = n.clone(),
                        None => return Err(format!("No font called \"{fnt}\". There are: {}", crate::render::fonts().iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", "))),
                    }
                }
                if let Some(b) = a.get("bold").and_then(|x| x.as_bool()) {
                    st.bold = b;
                }
                Ok(format!("Text {id}: \"{}\", {} size {}.", st.content, st.font, st.size))
            }),
            "set_track" => find_track(&self.project, &a["track"], None).map(|ti| {
                let b = |k: &str| a.get(k).and_then(|x| x.as_bool());
                let t = &mut self.project.tracks[ti];
                if let Some(v) = b("hidden") {
                    t.hidden = v;
                }
                if let Some(v) = b("muted") {
                    t.muted = v;
                }
                if let Some(v) = b("locked") {
                    t.locked = v;
                }
                let (h, m, l) = (t.hidden, t.muted, t.locked);
                format!("{}: {}, sound {}, {}.", track_name(&self.project, ti), if h { "hidden" } else { "shown" }, if m { "off" } else { "on" }, if l { "locked" } else { "unlocked" })
            }),
            "redo" => {
                if self.can_redo() {
                    self.do_redo();
                    Ok("Redone.".into())
                } else {
                    Err("There's nothing to redo".into())
                }
            }
            "save_project" => {
                self.save_now(true);
                Ok(match &self.project_path {
                    Some(p) => format!("Saved to {}.", p.display()),
                    None => "Nothing to save yet (the project is empty).".into(),
                })
            }
            "export_video" => {
                let path = std::path::PathBuf::from(s("path"));
                if !path.is_absolute() || path.extension().map(|e| !e.eq_ignore_ascii_case("mp4")).unwrap_or(true) {
                    Err("Give an absolute path ending in .mp4".into())
                } else if self.export_status.as_ref().is_some_and(|s| !s.lock().unwrap_or_else(|e| e.into_inner()).done) {
                    Err("A video is already being made; see export_status".into())
                } else {
                    let short = a.get("short_side").and_then(|x| x.as_u64()).map(|v| v as u32).filter(|v| crate::export::RESOLUTIONS.iter().any(|r| r.1 == *v)).unwrap_or(1080);
                    let fps = self.project.fps;
                    let settings = crate::export::Settings {
                        path: path.clone(),
                        short_side: short,
                        fps,
                        quality: crate::export::DEFAULT_QUALITY,
                        kbps: crate::export::CUSTOM_KBPS_DEFAULT,
                        constant: false,
                        audio: true,
                        audio_kbps: crate::export::AUDIO_KBPS[crate::export::DEFAULT_AUDIO_KBPS],
                        cover: self.project.cover.as_ref().and_then(crate::cover::Source::of),
                    };
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    self.stop();
                    let pcm = self.pcm.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    self.export_status = Some(crate::export::start(self.project.clone(), pcm, self.images.clone(), settings));
                    Ok(format!("Making the video at {} ({short}p); export_status says how far it is.", path.display()))
                }
            }
            "export_status" => match &self.export_status {
                None => Ok("No video is being made.".into()),
                Some(st) => {
                    let g = st.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    Ok(match (&g.error, g.done) {
                        (Some(e), _) => format!("The export stopped: {e}"),
                        (None, true) => format!("Done: {}", g.out_path),
                        (None, false) => format!("{:.0}% done, about {:.0} s left.", g.progress * 100.0, g.eta_secs),
                    })
                }
            },
            "list_drafts" => {
                let l = crate::draftimport::list(None);
                if l.is_empty() {
                    Ok("No drafts found on this computer.".into())
                } else {
                    Ok(l.iter().map(|e| format!("- {} ({:.1} s, changed {})", e.name, e.duration, crate::draftimport::ago(e.modified))).collect::<Vec<_>>().join("\n"))
                }
            }
            "import_draft" => {
                let want = s("name").to_lowercase();
                let l = crate::draftimport::list(None);
                match l.iter().find(|e| e.name.to_lowercase() == want).or_else(|| l.iter().find(|e| !want.is_empty() && e.name.to_lowercase().contains(&want))) {
                    Some(e) => {
                        let e = e.clone();
                        // the answer comes when the new project is open
                        self.start_draft_import(&e, Some(reply));
                        return Some(Reply::Later);
                    }
                    None => Err(format!("No draft called \"{}\" (see list_drafts)", s("name"))),
                }
            }
            _ => return None,
        };
        Some(Reply::Now(r))
    }

    fn selected_id(&self) -> u64 {
        match self.selection {
            Selection::Clip(id) => id,
            _ => 0,
        }
    }

    /// A clip that shows a video or picture.
    fn visual(&self, id: u64) -> Result<(), String> {
        let ok = self.project.clip(id).and_then(|c| c.media).and_then(|m| self.project.media(m)).map(|m| m.is_visual()).unwrap_or(false);
        if ok { Ok(()) } else { Err("Filters and effects go on video or picture clips".into()) }
    }

    /// Every clip, or one track's, for Claude.
    pub fn describe_clips(&self, only: Option<usize>) -> String {
        let p = &self.project;
        let mut out = String::new();
        for ti in 0..p.tracks.len() {
            if only.is_some_and(|o| o != ti) {
                continue;
            }
            let t = &p.tracks[ti];
            out += &format!("{} (id {}, {} clips{}{}{}):\n", track_name(p, ti), t.id, t.clips.len(), if t.muted { ", sound off" } else { "" }, if t.hidden { ", hidden" } else { "" }, if t.locked { ", locked" } else { "" });
            for c in &t.clips {
                let what = match (&c.text, c.media.and_then(|m| p.media(m))) {
                    (Some(s), _) => format!("text \"{}\"", s.content.replace('\n', " / ").chars().take(60).collect::<String>()),
                    (_, Some(m)) => format!("{} \"{}\" from {:.2} s", kind_name(m.kind), m.name, c.src_in),
                    _ => "clip".into(),
                };
                let mut extra = vec![];
                if (c.speed - 1.0).abs() > 1e-6 {
                    extra.push(format!("speed {}×", c.speed));
                }
                if c.text.is_none() && (c.volume - 1.0).abs() > 1e-6 {
                    extra.push(format!("volume {}", c.volume));
                }
                if c.filter != Filter::None {
                    extra.push(format!("filter {}", c.filter.name()));
                }
                if c.effect != VideoEffect::None {
                    extra.push(format!("effect {}", c.effect.name()));
                }
                if let Some(tr) = c.transition {
                    extra.push(format!("then {} {:.2} s", tr.kind.name(), tr.duration));
                }
                if !c.keyframes.is_empty() {
                    extra.push(format!("{} keyframes", c.keyframes.len()));
                }
                let extra = if extra.is_empty() { String::new() } else { format!(" | {}", extra.join(", ")) };
                out += &format!("- id {} | {:.2}–{:.2} s | {}{}\n", c.id, c.start, c.end(), what, extra);
            }
        }
        out
    }
}

fn kind_name(k: MediaKind) -> &'static str {
    match k {
        MediaKind::Video => "video",
        MediaKind::Image => "picture",
        MediaKind::Audio => "sound",
        MediaKind::Color => "colour",
    }
}

/// "#RRGGBB" (or "#RRGGBBAA") as a colour.
fn hex(s: &str) -> Option<[u8; 4]> {
    let h = s.trim().trim_start_matches('#');
    let b = |i: usize| h.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok());
    match h.len() {
        6 => Some([b(0)?, b(2)?, b(4)?, 255]),
        8 => Some([b(0)?, b(2)?, b(4)?, b(6)?]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_editing_tool_has_a_name_a_description_and_a_schema() {
        let t = tools();
        assert!(t.len() >= 20);
        for x in &t {
            assert!(x["name"].as_str().is_some_and(|n| !n.is_empty()));
            assert!(x["description"].as_str().is_some_and(|d| d.len() > 10));
            assert_eq!(x["inputSchema"]["type"], "object");
        }
        let names: Vec<&str> = t.iter().map(|x| x["name"].as_str().unwrap()).collect();
        for n in ["split_clip", "trim_clip", "set_clip", "set_transition", "export_video", "import_draft"] {
            assert!(names.contains(&n), "{n}");
        }
        assert_eq!(hex("#ff8000"), Some([255, 128, 0, 255]));
        assert_eq!(hex("00000080"), Some([0, 0, 0, 128]));
        assert_eq!(hex("nope"), None);
    }
}
