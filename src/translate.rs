//! Translating a caption track into another language, onto a caption track of its own (the
//! person's request: from the English captions, a new track in Spanish or another language).
//! The words go online to Google Translate's free web address (no key, nothing else is sent);
//! each caption keeps its times and look, and only its words change.

use std::sync::{Arc, Mutex};

/// The languages offered, by Google Translate's code, Spanish first (the person's first pick).
pub const LANGS: [(&str, &str); 16] = [
    ("es", "Spanish"),
    ("en", "English"),
    ("th", "Thai"),
    ("fr", "French"),
    ("de", "German"),
    ("pt", "Portuguese"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("zh-CN", "Chinese"),
    ("vi", "Vietnamese"),
    ("id", "Indonesian"),
    ("ms", "Malay"),
    ("ru", "Russian"),
    ("ar", "Arabic"),
    ("hi", "Hindi"),
];

/// The language picked at first.
pub const LANG_DEFAULT: &str = "es";

/// A language's name from its code (the code itself when it isn't in the list).
pub fn lang_name(code: &str) -> String {
    LANGS.iter().find(|l| l.0.eq_ignore_ascii_case(code)).map(|l| l.1.to_string()).unwrap_or_else(|| code.to_string())
}

/// A language's code from its code or name, any case ("Spanish", "es", "ES").
pub fn find_lang(s: &str) -> Option<&'static str> {
    let s = s.trim();
    LANGS.iter().find(|l| l.0.eq_ignore_ascii_case(s) || l.1.eq_ignore_ascii_case(s)).map(|l| l.0)
}

/// Where the words go.
pub const URL: &str = "https://translate.googleapis.com/translate_a/single";

/// Most letters sent in one request (our own choice, well under what the address takes).
pub const CHUNK_CHARS: usize = 4000;

/// A translation in progress, shared with the screen.
#[derive(Default)]
pub struct State {
    pub stage: String,
    pub progress: f32,
    pub cancel: bool,
    pub done: Option<Result<Vec<String>, String>>,
}

/// Start translating `texts` (one per caption) into `lang` on a thread of its own.
pub fn start(texts: Vec<String>, lang: String) -> Arc<Mutex<State>> {
    let st = Arc::new(Mutex::new(State { stage: format!("Translating into {}…", lang_name(&lang)), ..Default::default() }));
    let s2 = st.clone();
    std::thread::spawn(move || {
        let cancel = || s2.lock().map(|g| g.cancel).unwrap_or(true);
        let progress = |p: f32| {
            if let Ok(mut g) = s2.lock() {
                g.progress = p;
            }
        };
        let r = translate_all(&texts, &lang, &cancel, &progress, &request);
        if let Ok(mut g) = s2.lock() {
            g.done = Some(r);
        }
    });
    st
}

/// Text written for a form body: letters, digits and `-_.~` stay, everything else is
/// `%XX` of its UTF-8 bytes.
pub fn encode(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o += &format!("%{b:02X}");
        }
    }
    o
}

/// The translated text in an answer: every piece of its first list joined.
pub fn parse(body: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|_| "Google Translate sent an answer that couldn't be read".to_string())?;
    let parts = v.get(0).and_then(|p| p.as_array()).ok_or("Google Translate sent no translation")?;
    Ok(parts.iter().filter_map(|p| p.get(0).and_then(|t| t.as_str())).collect())
}

/// The lines to send, with where each came from: every caption's lines, empty ones left out
/// (they stay empty).
pub fn lines_of(texts: &[String]) -> Vec<(usize, usize, String)> {
    let mut v = vec![];
    for (i, t) in texts.iter().enumerate() {
        for (k, l) in t.lines().enumerate() {
            let l = l.trim();
            if !l.is_empty() {
                v.push((i, k, l.to_string()));
            }
        }
    }
    v
}

/// The lines cut into requests of at most `max` letters (a longer line goes alone).
pub fn chunks(lines: &[String], max: usize) -> Vec<std::ops::Range<usize>> {
    let mut v = vec![];
    let mut s = 0;
    let mut n = 0;
    for (i, l) in lines.iter().enumerate() {
        let len = l.chars().count() + 1;
        if i > s && n + len > max {
            v.push(s..i);
            s = i;
            n = 0;
        }
        n += len;
    }
    if s < lines.len() {
        v.push(s..lines.len());
    }
    v
}

/// One request: `text` (lines joined by `\n`) into `lang`.
fn request(text: &str, lang: &str, cancel: &dyn Fn() -> bool) -> Result<String, String> {
    use crate::eleven::{curl_as, curl_tail, quoted};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let body = std::env::temp_dir().join(format!("capcraft-translate-{}-{n}.txt", std::process::id()));
    std::fs::write(&body, format!("q={}", encode(text))).map_err(|e| format!("Couldn't get the words ready: {e}"))?;
    let mut c = String::new();
    c += &format!("url = {}\n", quoted(&format!("{URL}?client=gtx&sl=auto&tl={}&dt=t", encode(lang))));
    c += &format!("header = {}\n", quoted("Content-Type: application/x-www-form-urlencoded;charset=utf-8"));
    c += &format!("data-binary = {}\n", quoted(&format!("@{}", body.display())));
    c += &curl_tail();
    let r = curl_as(&c, cancel, "Google Translate");
    let _ = std::fs::remove_file(&body);
    let (answer, code) = r?;
    match code {
        200 => parse(&answer),
        429 => Err("Google Translate is busy: try again in a few minutes".into()),
        c => Err(format!("Google Translate said no ({c})")),
    }
}

/// Translate every caption's words. `ask` sends one request; the lines go in chunks, and a
/// chunk whose answer doesn't come back line for line is sent again one line at a time.
pub fn translate_all(
    texts: &[String],
    lang: &str,
    cancel: &dyn Fn() -> bool,
    progress: &dyn Fn(f32),
    ask: &dyn Fn(&str, &str, &dyn Fn() -> bool) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let lines = lines_of(texts);
    let words: Vec<String> = lines.iter().map(|l| l.2.clone()).collect();
    let mut out: Vec<String> = vec![String::new(); words.len()];
    let parts = chunks(&words, CHUNK_CHARS);
    for (pi, r) in parts.iter().enumerate() {
        if cancel() {
            return Err("Stopped".into());
        }
        let got = ask(&words[r.clone()].join("\n"), lang, cancel)?;
        let back: Vec<String> = got.trim_end().split('\n').map(|s| s.trim().to_string()).collect();
        if back.len() == r.len() {
            for (k, t) in r.clone().zip(back) {
                out[k] = t;
            }
        } else {
            for k in r.clone() {
                if cancel() {
                    return Err("Stopped".into());
                }
                out[k] = ask(&words[k], lang, cancel)?.trim().replace('\n', " ");
            }
        }
        progress((pi + 1) as f32 / parts.len().max(1) as f32);
    }
    // back into each caption's lines
    let mut res: Vec<Vec<String>> = texts.iter().map(|t| vec![String::new(); t.lines().count().max(1)]).collect();
    for ((i, k, _), t) in lines.into_iter().zip(out) {
        res[i][k] = t;
    }
    Ok(res.into_iter().map(|l| l.join("\n").trim_matches('\n').to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_go_out_line_by_line_and_come_back_in_their_places() {
        assert_eq!(encode("Hi there, ¿qué?"), "Hi%20there%2C%20%C2%BFqu%C3%A9%3F");
        assert_eq!(lang_name("es"), "Spanish");
        assert_eq!(lang_name("xx"), "xx");
        let body = r#"[[["hola mundo\n","Hello world\n",null,null,3],["¿Cómo estás?","How are you?",null,null,3]],null,"en"]"#;
        assert_eq!(parse(body).unwrap(), "hola mundo\n¿Cómo estás?");
        assert!(parse("oops").is_err());
        let long: Vec<String> = (0..5).map(|_| "x".repeat(30)).collect();
        assert_eq!(chunks(&long, 70), vec![0..2, 2..4, 4..5]);
        // a pretend service that writes every line in capitals
        let upper = |t: &str, _: &str, _: &dyn Fn() -> bool| Ok(t.to_uppercase());
        let texts = vec!["hello\nworld".to_string(), String::new(), "bye".to_string()];
        let got = translate_all(&texts, "es", &|| false, &|_| {}, &upper).unwrap();
        assert_eq!(got, vec!["HELLO\nWORLD".to_string(), String::new(), "BYE".to_string()]);
        // an answer that loses a line: each line is asked again on its own
        let merging = |t: &str, _: &str, _: &dyn Fn() -> bool| Ok(t.replace('\n', " ").to_uppercase());
        let got = translate_all(&texts, "es", &|| false, &|_| {}, &merging).unwrap();
        assert_eq!(got[0], "HELLO\nWORLD");
        assert!(translate_all(&texts, "es", &|| true, &|_| {}, &upper).is_err());
    }
}
