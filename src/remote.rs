//! Claude's remote control of the open CapCraft window (the person's request: "let Claude
//! come in and run the app, e.g. translate the English track into another language on a new
//! track and hide the English one").
//!
//! `CapCraft.exe --mcp` is the MCP server Claude starts (voice.rs answers it). Its editor
//! tools are passed on to the CapCraft window over a private connection on this computer
//! only: the window listens on 127.0.0.1 at a port of the system's choosing and writes the
//! port and a secret key, new every start, into remote.json in the settings folder. Only a
//! message carrying that key is acted on. When no window is open, the first tool opens one.

use crate::app::{App, Selection};
use crate::model::{Project, TextKind, TextStyle, TrackKind};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::Duration;

/// Longest a tool may take before Claude hears it's still going (a long translation).
pub const REPLY_SECS: u64 = 15 * 60;

/// How long a new CapCraft window gets to open and start listening.
pub const OPEN_SECS: u64 = 40;

/// Longest message read (bytes).
pub const MESSAGE_MAX: u64 = 4 << 20;

fn conn_file() -> std::path::PathBuf {
    crate::projects::settings_dir().join("remote.json")
}

/// The editor tools, as MCP lists them.
pub fn tools() -> Vec<Value> {
    let track = json!({"description": "A caption or other track: its id, its name as get_project shows it (\"Captions 1\"), or for captions the language of a translated track (\"Spanish\", \"es\"). Leave it out for the caption track shown in the Captions tab.", "type": ["string", "integer"]});
    vec![
        json!({"name": "get_project", "description": "What's open in the CapCraft window: the project's name, length and size, every track (id, name, kind, hidden or not, number of clips; caption tracks with their language and first words), the saved caption styles and the languages captions can be translated into.", "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "list_projects", "description": "The person's CapCraft projects, newest first.", "inputSchema": {"type": "object", "properties": {}}}),
        json!({"name": "open_project", "description": "Open one of the person's projects by name (from list_projects) in the CapCraft window. The project open now is saved first.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}}),
        json!({"name": "list_captions", "description": "Every caption on one caption track, in time order: id, start and end (seconds) and words.", "inputSchema": {"type": "object", "properties": {"track": track}}}),
        json!({"name": "translate_captions", "description": "Translate one caption track (for example the English one) into another language, onto a new caption track with the same times and style. The track it came from is hidden unless hide_original is false. Waits until it's done (the words go to Google Translate online). Returns the new track's name and id.", "inputSchema": {"type": "object", "properties": {"track": track, "language": {"type": "string", "description": "The language to translate into: a name (\"Spanish\", \"Japanese\") or a code (\"es\", \"ja\"). See get_project for the list."}, "hide_original": {"type": "boolean", "default": true}}, "required": ["language"]}}),
        json!({"name": "set_track_hidden", "description": "Hide a track from the video (or show it again). Hidden tracks stay on the timeline.", "inputSchema": {"type": "object", "properties": {"track": track, "hidden": {"type": "boolean"}}, "required": ["track", "hidden"]}}),
        json!({"name": "edit_caption", "description": "Change one caption's words (by its id from list_captions). Its time and style stay.", "inputSchema": {"type": "object", "properties": {"id": {"type": "integer"}, "text": {"type": "string"}}, "required": ["id", "text"]}}),
        json!({"name": "add_caption", "description": "Add a caption at a time (seconds). It goes on the caption track shown when there's room, taking that track's style.", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}, "start": {"type": "number", "minimum": 0}, "duration": {"type": "number", "exclusiveMinimum": 0}}, "required": ["text", "start"]}}),
        json!({"name": "apply_caption_style", "description": "Put one of the person's saved caption styles (font, size, colours, effects and place; by name from get_project) on every caption of a track.", "inputSchema": {"type": "object", "properties": {"style": {"type": "string"}, "track": track}, "required": ["style"]}}),
        json!({"name": "export_captions", "description": "Save one caption track as a subtitle file (.srt) at an absolute path.", "inputSchema": {"type": "object", "properties": {"track": track, "path": {"type": "string"}}, "required": ["path"]}}),
        json!({"name": "seek", "description": "Move the playhead to a time (seconds).", "inputSchema": {"type": "object", "properties": {"seconds": {"type": "number", "minimum": 0}}, "required": ["seconds"]}}),
        json!({"name": "undo", "description": "Undo the last change in the CapCraft window (as Ctrl+Z).", "inputSchema": {"type": "object", "properties": {}}}),
    ]
}

/// Whether a tool is one of these (answered by the CapCraft window).
pub fn is_tool(name: &str) -> bool {
    tools().iter().any(|t| t["name"] == name)
}

// ------------------------------------------------------------ the --mcp side

/// Pass a tool on to the CapCraft window and wait for its answer, opening a window first when
/// none is listening.
pub fn call(tool: &str, args: &Value) -> Result<String, String> {
    let msg = |token: &str| json!({"token": token, "tool": tool, "args": args}).to_string();
    let stream = match connect() {
        Some(s) => s,
        None => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let before = std::fs::metadata(conn_file()).and_then(|m| m.modified()).ok();
            // opened by the desktop (Explorer), so the window shares none of this program's
            // lines to Claude and Claude sees them close when it's done with them
            #[cfg(windows)]
            let mut c = {
                let mut c = std::process::Command::new("explorer.exe");
                c.arg(&exe);
                c
            };
            #[cfg(not(windows))]
            let mut c = std::process::Command::new(&exe);
            c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            c.spawn().map_err(|e| format!("Couldn't open CapCraft: {e}"))?;
            let t0 = std::time::Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let fresh = std::fs::metadata(conn_file()).and_then(|m| m.modified()).ok() != before;
                if fresh {
                    if let Some(s) = connect() {
                        break s;
                    }
                }
                if t0.elapsed().as_secs() > OPEN_SECS {
                    return Err("CapCraft didn't open in time: open it, then try again".into());
                }
            }
        }
    };
    let (mut s, token) = stream;
    s.set_read_timeout(Some(Duration::from_secs(REPLY_SECS + 30))).ok();
    writeln!(s, "{}", msg(&token)).map_err(|e| format!("Couldn't reach CapCraft: {e}"))?;
    let mut line = String::new();
    BufReader::new(s.take(MESSAGE_MAX)).read_line(&mut line).map_err(|e| format!("CapCraft didn't answer: {e}"))?;
    let v: Value = serde_json::from_str(&line).map_err(|_| "CapCraft sent an answer that couldn't be read (is it still open?)".to_string())?;
    let text = v["text"].as_str().unwrap_or("").to_string();
    if v["ok"].as_bool() == Some(true) {
        Ok(text)
    } else {
        Err(text)
    }
}

/// A connection to the open window, with its key.
fn connect() -> Option<(TcpStream, String)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(conn_file()).ok()?).ok()?;
    let port = v["port"].as_u64()? as u16;
    let token = v["token"].as_str()?.to_string();
    let s = TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2)).ok()?;
    Some((s, token))
}

/// The Claude app's settings file on this computer (Claude Desktop).
pub fn claude_desktop_config() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Claude").join("claude_desktop_config.json"))
}

/// Settings with CapCraft added to the Claude app's MCP servers, everything else kept. Refuses
/// settings it can't read rather than lose them.
pub fn with_capcraft(old: Option<&str>, exe: &str) -> Result<String, String> {
    let mut v: Value = match old.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => serde_json::from_str(s).map_err(|_| "The Claude app's settings file couldn't be read, so it was left as it is".to_string())?,
        None => json!({}),
    };
    let o = v.as_object_mut().ok_or("The Claude app's settings file isn't what was expected, so it was left as it is")?;
    let servers = o.entry("mcpServers").or_insert_with(|| json!({}));
    let servers = servers.as_object_mut().ok_or("The Claude app's server list isn't what was expected, so it was left as it is")?;
    servers.insert("capcraft".into(), json!({"command": exe, "args": ["--mcp"]}));
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// Add CapCraft to the Claude app (a copy of its old settings is kept beside them).
pub fn add_to_claude_desktop() -> Result<String, String> {
    let f = claude_desktop_config().ok_or("The Claude app's folder wasn't found")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
    let old = std::fs::read_to_string(&f).ok();
    let new = with_capcraft(old.as_deref(), &exe)?;
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if let Some(o) = &old {
        std::fs::write(f.with_extension("json.bak"), o).map_err(|e| format!("Couldn't keep a copy of the Claude app's settings: {e}"))?;
    }
    std::fs::write(&f, new).map_err(|e| format!("Couldn't write the Claude app's settings: {e}"))?;
    Ok("CapCraft was added to the Claude app: quit Claude fully and open it again".into())
}

// ------------------------------------------------------------ the window side

/// One tool call waiting for the window.
pub struct Request {
    pub tool: String,
    pub args: Value,
    pub reply: mpsc::Sender<Result<String, String>>,
}

/// The window's listener: requests come in on `rx`.
pub struct Server {
    pub rx: mpsc::Receiver<Request>,
    pub port: u16,
}

/// A new secret key: 128 bits from the system's random seeds.
pub fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(i);
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.write_u32(std::process::id());
        out += &format!("{:016x}", h.finish());
    }
    out
}

/// Start listening for Claude's tools on this computer only. Each request wakes the window.
pub fn start(ctx: egui::Context) -> Option<Server> {
    let _ = std::fs::create_dir_all(crate::projects::settings_dir());
    start_with(ctx, Some(&conn_file()))
}

/// `start`, writing the port and key to `file` (none: a self-check that mustn't take over the
/// open window's file).
pub fn start_with(ctx: egui::Context, file: Option<&std::path::Path>) -> Option<Server> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = new_token();
    if let Some(f) = file {
        std::fs::write(f, json!({"port": port, "token": token, "pid": std::process::id()}).to_string()).ok()?;
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let tx = tx.clone();
            let ctx = ctx.clone();
            let token = token.clone();
            std::thread::spawn(move || serve(s, &token, &tx, &ctx));
        }
    });
    Some(Server { rx, port })
}

fn serve(s: TcpStream, token: &str, tx: &mpsc::Sender<Request>, ctx: &egui::Context) {
    let Ok(mut w) = s.try_clone() else { return };
    s.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let mut line = String::new();
    if BufReader::new(s.take(MESSAGE_MAX)).read_line(&mut line).is_err() {
        return;
    }
    let answer = |w: &mut TcpStream, r: Result<String, String>| {
        let (ok, text) = match r {
            Ok(t) => (true, t),
            Err(t) => (false, t),
        };
        let _ = writeln!(w, "{}", json!({"ok": ok, "text": text}));
    };
    let Ok(v) = serde_json::from_str::<Value>(&line) else { return };
    // only a message with this start's key is acted on
    if v["token"].as_str() != Some(token) {
        return answer(&mut w, Err("Wrong key".into()));
    }
    let (rtx, rrx) = mpsc::channel();
    let req = Request { tool: v["tool"].as_str().unwrap_or("").to_string(), args: v["args"].clone(), reply: rtx };
    if tx.send(req).is_err() {
        return answer(&mut w, Err("CapCraft is closing".into()));
    }
    ctx.request_repaint();
    let r = rrx.recv_timeout(Duration::from_secs(REPLY_SECS)).unwrap_or_else(|_| Err("CapCraft is still working on it; ask get_project in a while to see the result".into()));
    answer(&mut w, r);
}

/// A track's name for Claude and the person: caption tracks as the Captions tab names them,
/// the others by kind and place ("Main", "Overlay 1", "Sound 2", "Text 1").
pub fn track_name(p: &Project, ti: usize) -> String {
    if p.caption_tracks().contains(&ti) {
        return p.caption_track_name(ti);
    }
    let kind = p.tracks[ti].kind;
    let n = p.tracks[..=ti].iter().filter(|t| t.kind == kind).count();
    match kind {
        TrackKind::Main => "Main".into(),
        TrackKind::Overlay => format!("Overlay {n}"),
        TrackKind::Audio => format!("Sound {n}"),
        TrackKind::Text => format!("Text {n}"),
    }
}

/// The track a tool names: by id, by name, or for captions by language; `fallback` when
/// none is named.
pub fn find_track(p: &Project, v: &Value, fallback: Option<usize>) -> Result<usize, String> {
    if v.is_null() {
        return fallback.ok_or_else(|| "There are no captions yet: say which track".to_string());
    }
    let want = match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_string(),
        _ => return Err("Give the track as its id or name".into()),
    };
    if let Ok(id) = want.parse::<u64>() {
        if let Some(ti) = p.tracks.iter().position(|t| t.id == id) {
            return Ok(ti);
        }
    }
    let lw = want.to_lowercase();
    if let Some(ti) = (0..p.tracks.len()).find(|&ti| track_name(p, ti).to_lowercase() == lw) {
        return Ok(ti);
    }
    // a translated caption track by its language
    if let Some(code) = crate::translate::find_lang(&want) {
        let hits: Vec<usize> = p.caption_tracks().into_iter().filter(|&ti| p.tracks[ti].clips.iter().any(|c| c.text.as_ref().and_then(|s| s.lang.as_deref()) == Some(code))).collect();
        if let Some(&ti) = hits.first() {
            return Ok(ti);
        }
    }
    Err(format!("No track called \"{want}\" (see get_project for the tracks)"))
}

/// Why a track's clips can't be changed: it's locked, as the original's
/// TextClipUtils::isTrackLock (videoeditor.dll 0x182659680, bit `TRACK_ATTR_LOCK`) keeps text
/// on a locked track where it is. None when they can.
pub fn locked_note(p: &Project, ti: usize) -> Option<String> {
    (p.tracks[ti].attribute() & crate::model::TRACK_ATTR_LOCK != 0).then(|| format!("{} is locked: unlock it on the timeline first", track_name(p, ti)))
}

/// What a tool does in the window: an answer now, or later (a translation).
pub enum Reply {
    Now(Result<String, String>),
    Later,
}

impl App {
    /// Answer Claude's tools waiting for the window.
    pub fn poll_remote(&mut self, ctx: &egui::Context) {
        let reqs: Vec<Request> = match &self.remote {
            Some(s) => s.rx.try_iter().collect(),
            None => return,
        };
        for r in reqs {
            match self.remote_call(ctx, &r.tool, &r.args, r.reply.clone()) {
                Reply::Now(a) => {
                    let _ = r.reply.send(a);
                }
                Reply::Later => {}
            }
            ctx.request_repaint();
        }
    }

    fn remote_call(&mut self, ctx: &egui::Context, tool: &str, a: &Value, reply: mpsc::Sender<Result<String, String>>) -> Reply {
        let needs_project = !matches!(tool, "list_projects" | "open_project");
        if needs_project && self.home {
            return Reply::Now(Err("No project is open in CapCraft (its projects screen is showing): use list_projects and open_project first".into()));
        }
        let s = |k: &str| a.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let r = match tool {
            "get_project" => Ok(self.describe_project()),
            "list_projects" => {
                let l = crate::projects::list();
                if l.is_empty() {
                    Ok("No projects yet.".into())
                } else {
                    Ok(l.iter().map(|e| format!("- {} ({:.1} s, {} clips)", e.name, e.duration, e.clips)).collect::<Vec<_>>().join("\n"))
                }
            }
            "open_project" => {
                let want = s("name").to_lowercase();
                let l = crate::projects::list();
                match l.iter().find(|e| e.name.to_lowercase() == want).or_else(|| l.iter().find(|e| e.name.to_lowercase().contains(&want))) {
                    Some(e) if !want.is_empty() => {
                        let e = e.clone();
                        if !self.home {
                            self.save_now(true);
                        }
                        self.open_entry(ctx, &e);
                        Ok(format!("Opened \"{}\".\n\n{}", e.name, self.describe_project()))
                    }
                    _ => Err(format!("No project called \"{}\" (see list_projects)", s("name"))),
                }
            }
            "list_captions" => {
                let fb = self.caption_track_index();
                find_track(&self.project, &a["track"], fb).map(|ti| {
                    let caps = self.project.captions_on(ti);
                    let mut out = format!("{} ({} captions):\n", track_name(&self.project, ti), caps.len());
                    for (t, c) in caps {
                        let c = &self.project.tracks[t].clips[c];
                        let words = c.text.as_ref().map(|x| x.content.replace('\n', " / ")).unwrap_or_default();
                        let from = c.text.as_ref().and_then(|x| x.from_text.as_ref()).map(|f| format!(" (translated from: {})", f.replace('\n', " / "))).unwrap_or_default();
                        out += &format!("- id {} | {:.2}–{:.2} s | {}{}\n", c.id, c.start, c.end(), words, from);
                    }
                    out
                })
            }
            "translate_captions" => {
                let fb = self.caption_track_index();
                let ti = match find_track(&self.project, &a["track"], fb) {
                    Ok(ti) => ti,
                    Err(e) => return Reply::Now(Err(e)),
                };
                let Some(code) = crate::translate::find_lang(&s("language")) else {
                    return Reply::Now(Err(format!("CapCraft can't translate into \"{}\". It can: {}", s("language"), crate::translate::LANGS.iter().map(|l| l.1).collect::<Vec<_>>().join(", "))));
                };
                let hide = a.get("hide_original").and_then(|x| x.as_bool()).unwrap_or(true);
                self.translate_lang = code.to_string();
                // the answer comes when the new track is made (or the reason it couldn't be)
                self.start_translate(ti, code, hide, Some(reply));
                return Reply::Later;
            }
            "set_track_hidden" => {
                let fb = self.caption_track_index();
                find_track(&self.project, &a["track"], fb).map(|ti| {
                    let hidden = a.get("hidden").and_then(|x| x.as_bool()).unwrap_or(true);
                    self.project.tracks[ti].hidden = hidden;
                    format!("{} is {}.", track_name(&self.project, ti), if hidden { "hidden" } else { "shown" })
                })
            }
            "edit_caption" => {
                let id = a.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                if let Some(e) = self.project.find_clip(id).and_then(|(ti, _)| locked_note(&self.project, ti)) {
                    return Reply::Now(Err(e));
                }
                match self.project.clip_mut(id).and_then(|c| c.text.as_mut()) {
                    Some(t) => {
                        // the heard times follow the words still there (TextStyle's word spans)
                        t.content = s("text");
                        Ok(format!("Caption {id} now says: {}", t.content))
                    }
                    None => Err(format!("No caption with id {id} (see list_captions)")),
                }
            }
            "add_caption" => {
                let text = s("text");
                let start = a.get("start").and_then(|x| x.as_f64()).unwrap_or(self.playhead).max(0.0);
                if text.trim().is_empty() {
                    Err("Give the caption some words".into())
                } else {
                    self.add_text_at(TextStyle::new(&text, TextKind::Caption), start);
                    let id = match self.selection {
                        Selection::Clip(id) => id,
                        _ => 0,
                    };
                    if let Some(d) = a.get("duration").and_then(|x| x.as_f64()).filter(|d| *d > 0.0) {
                        if let Some(c) = self.project.clip_mut(id) {
                            c.duration = d;
                        }
                        self.project.relayout();
                    }
                    let place = self.project.find_clip(id).map(|(ti, _)| track_name(&self.project, ti)).unwrap_or_default();
                    Ok(format!("Added caption {id} at {start:.2} s on {place}."))
                }
            }
            "apply_caption_style" => {
                let want = s("style").to_lowercase();
                match self.caption_styles.iter().find(|st| st.name.to_lowercase() == want).cloned() {
                    None => Err(format!("No saved caption style called \"{}\" (see get_project)", s("style"))),
                    Some(st) => {
                        let fb = self.caption_track_index();
                        find_track(&self.project, &a["track"], fb).and_then(|ti| locked_note(&self.project, ti).map_or(Ok(ti), Err)).map(|ti| {
                            let t = self.playhead;
                            let caps = self.project.captions_on(ti);
                            for &(t2, c) in &caps {
                                crate::capstyles::apply_to_clip(&mut self.project.tracks[t2].clips[c], &st, t);
                            }
                            format!("\"{}\" put on {} captions of {}.", st.name, caps.len(), track_name(&self.project, ti))
                        })
                    }
                }
            }
            "export_captions" => {
                let fb = self.caption_track_index();
                let path = std::path::PathBuf::from(s("path"));
                if !path.is_absolute() {
                    Err("Give an absolute path for the .srt file".into())
                } else {
                    find_track(&self.project, &a["track"], fb).and_then(|ti| {
                        let cues: Vec<crate::srt::Cue> = self.project.captions_on(ti).iter().map(|&(t, c)| {
                            let c = &self.project.tracks[t].clips[c];
                            crate::srt::Cue { start: c.start, end: c.end(), text: c.text.as_ref().map(|x| x.shown()).unwrap_or_default() }
                        }).collect();
                        if cues.is_empty() {
                            return Err("That track has no captions".into());
                        }
                        std::fs::write(&path, crate::srt::write(&cues)).map_err(|e| format!("Couldn't save: {e}"))?;
                        Ok(format!("Saved {} captions of {} to {}.", cues.len(), track_name(&self.project, ti), path.display()))
                    })
                }
            }
            "seek" => {
                let t = a.get("seconds").and_then(|x| x.as_f64()).unwrap_or(0.0).max(0.0);
                self.seek(t);
                Ok(format!("The playhead is at {:.2} s.", self.playhead))
            }
            "undo" => {
                if self.can_undo() {
                    self.do_undo();
                    Ok("Undone.".into())
                } else {
                    Err("There's nothing to undo".into())
                }
            }
            _ => Err(format!("No tool called {tool}")),
        };
        if r.is_ok() && tool != "get_project" && tool != "list_projects" && tool != "list_captions" {
            self.notify(format!("Claude: {}", tool.replace('_', " ")));
        }
        Reply::Now(r)
    }

    /// The project as Claude reads it.
    pub fn describe_project(&mut self) -> String {
        let p = &self.project;
        let len = p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.end())).fold(0.0, f64::max);
        let mut out = format!("Project \"{}\": {:.1} s, {}×{} at {} fps. Playhead at {:.2} s.\nTracks (bottom to top):\n", p.name, len, p.width, p.height, p.fps, self.playhead);
        for ti in 0..p.tracks.len() {
            let t = &p.tracks[ti];
            out += &format!("- {} (id {}, {} clips{}{}{}, attribute {})", track_name(p, ti), t.id, t.clips.len(), if t.muted { ", sound off" } else { "" }, if t.hidden { ", hidden" } else { "" }, if t.locked { ", locked" } else { "" }, t.attribute());
            if p.caption_tracks().contains(&ti) {
                let first = t.clips.iter().find_map(|c| c.text.as_ref().map(|s| s.content.replace('\n', " "))).unwrap_or_default();
                out += &format!(": \"{}\"", first.chars().take(60).collect::<String>());
            }
            out += "\n";
        }
        let shown = self.caption_track_index().map(|ti| track_name(&self.project, ti));
        if let Some(s) = shown {
            out += &format!("The Captions tab shows {s}.\n");
        }
        if !self.caption_styles.is_empty() {
            out += &format!("Saved caption styles: {}.\n", self.caption_styles.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "));
        }
        out += &format!("Captions can be translated into: {}.", crate::translate::LANGS.iter().map(|l| format!("{} ({})", l.1, l.0)).collect::<Vec<_>>().join(", "));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Clip, Track};

    #[test]
    fn tracks_are_found_by_id_name_or_language_and_only_the_key_opens_the_door() {
        let mut p = Project::new("t");
        for (k, lang) in [(0u64, None), (1, Some("es"))] {
            let id = p.new_id();
            let mut c = Clip::new(500 + k, None, 0.0, 2.0);
            let mut s = TextStyle::new("hello", TextKind::Caption);
            s.lang = lang.map(|l| l.to_string());
            c.text = Some(s);
            p.tracks.push(Track { id, kind: TrackKind::Text, clips: vec![c], muted: false, hidden: false, locked: false });
        }
        let caps = p.caption_tracks();
        assert_eq!(track_name(&p, 0), "Main");
        assert_eq!(find_track(&p, &json!("captions 1"), None), Ok(caps[0]));
        assert_eq!(find_track(&p, &json!("Spanish"), None), Ok(caps[1]));
        assert_eq!(find_track(&p, &json!("es"), None), Ok(caps[1]));
        assert_eq!(find_track(&p, &json!(p.tracks[caps[1]].id), None), Ok(caps[1]));
        assert_eq!(find_track(&p, &Value::Null, Some(caps[0])), Ok(caps[0]));
        assert!(find_track(&p, &json!("Klingon"), None).is_err());
        assert!(is_tool("translate_captions") && !is_tool("design_voice"));
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        // the window answers on this computer only, and only to its key
        let ctx = egui::Context::default();
        let srv = start_with(ctx, None).expect("listens");
        let mut s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
        writeln!(s, "{}", json!({"token": "nope", "tool": "seek", "args": {}})).unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        assert!(line.contains("Wrong key"), "{line}");
        assert!(srv.rx.try_recv().is_err(), "nothing reached the window");
    }

    #[test]
    fn capcraft_joins_the_claude_apps_servers_and_keeps_the_rest() {
        let old = r#"{"mcpServers":{"other":{"command":"x"}},"theme":"dark"}"#;
        let v: Value = serde_json::from_str(&with_capcraft(Some(old), r"C:\Apps\CapCraft.exe").unwrap()).unwrap();
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["mcpServers"]["capcraft"]["command"], r"C:\Apps\CapCraft.exe");
        assert_eq!(v["mcpServers"]["capcraft"]["args"][0], "--mcp");
        let fresh: Value = serde_json::from_str(&with_capcraft(None, "c.exe").unwrap()).unwrap();
        assert_eq!(fresh["mcpServers"]["capcraft"]["command"], "c.exe");
        assert!(with_capcraft(Some("{broken"), "c.exe").is_err(), "unreadable settings are left alone");
        assert_eq!(crate::translate::find_lang("SPANISH"), Some("es"));
        assert_eq!(crate::translate::find_lang("ja"), Some("ja"));
        assert_eq!(crate::translate::find_lang("Klingon"), None);
    }
}
