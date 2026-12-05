use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::SystemTime;

use laravel::embed::Embedded;
use laravel::http::Request;

/// All 64 Filament languages bundled with Larakit. See `protocol/locales.json`.
pub const LOCALES: &[&str] = &[
    "am", "ar", "az", "bg", "bn", "bs", "ca", "ckb", "cs", "da", "de", "el", "en", "es", "et",
    "eu", "fa", "fi", "fil", "fr", "he", "hi", "hr", "hu", "hy", "id", "it", "ja", "ka", "km",
    "ko", "ku", "lt", "lus", "lv", "mk", "mn", "ms", "my", "nb", "ne", "nl", "pl", "pt", "pt_BR",
    "ro", "ru", "sk", "sl", "sq", "sr_Cyrl", "sr_Latn", "sv", "sw", "tg", "th", "tr", "uk", "ur",
    "uz", "vi", "zh_CN", "zh_HK", "zh_TW",
];

pub const RTL_LOCALES: &[&str] = &["ar", "ckb", "fa", "he", "ur"];

pub type LocaleBy = Arc<dyn Fn(&Request) -> String + Send + Sync>;
pub type TranslationsBy = Arc<dyn Fn(&Request, &str) -> HashMap<String, String> + Send + Sync>;

macro_rules! embed_locales {
    ($($code:literal),* $(,)?) => {
        &[$(($code, include_str!(concat!("../locales/", $code, ".json")))),*]
    };
}

const EMBEDDED: &[(&str, &str)] = embed_locales![
    "am", "ar", "az", "bg", "bn", "bs", "ca", "ckb", "cs", "da", "de", "el", "en", "es", "et",
    "eu", "fa", "fi", "fil", "fr", "he", "hi", "hr", "hu", "hy", "id", "it", "ja", "ka", "km",
    "ko", "ku", "lt", "lus", "lv", "mk", "mn", "ms", "my", "nb", "ne", "nl", "pl", "pt", "pt_BR",
    "ro", "ru", "sk", "sl", "sq", "sr_Cyrl", "sr_Latn", "sv", "sw", "tg", "th", "tr", "uk", "ur",
    "uz", "vi", "zh_CN", "zh_HK", "zh_TW",
];

struct CachedFile {
    modified: Option<SystemTime>,
    len: u64,
    entries: HashMap<String, String>,
}

static BUILT_IN: OnceLock<HashMap<&'static str, HashMap<String, String>>> = OnceLock::new();
static DISK_CACHE: OnceLock<RwLock<HashMap<PathBuf, CachedFile>>> = OnceLock::new();

fn built_in() -> &'static HashMap<&'static str, HashMap<String, String>> {
    BUILT_IN.get_or_init(|| {
        EMBEDDED
            .iter()
            .map(|(code, raw)| {
                let parsed: HashMap<String, String> = serde_json::from_str(raw)
                    .unwrap_or_else(|e| panic!("larakit: invalid embedded locale {code}: {e}"));
                (*code, parsed)
            })
            .collect()
    })
}

fn safe_code(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn canonical_built_in(candidate: &str) -> Option<&'static str> {
    let lower = candidate.to_ascii_lowercase();
    LOCALES
        .iter()
        .copied()
        .find(|code| code.to_ascii_lowercase() == lower)
}

pub(crate) fn bcp47(code: &str) -> String {
    code.replace('_', "-")
}

pub(crate) fn active_lang_dir(configured: Option<&str>) -> Option<PathBuf> {
    match configured {
        Some("-") => None,
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => [Path::new("lang/vendor/larakit"), Path::new("lang/larakit")]
            .into_iter()
            .find(|p| p.is_dir())
            .map(Path::to_path_buf),
    }
}

fn read_lang_file(path: &Path) -> Result<Option<HashMap<String, String>>, String> {
    let meta = match fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("larakit: {}: {e}", path.display())),
    };
    let modified = meta.modified().ok();
    let len = meta.len();
    let cache = DISK_CACHE.get_or_init(|| RwLock::new(HashMap::new()));
    if let Ok(guard) = cache.read()
        && let Some(hit) = guard.get(path)
        && hit.modified == modified
        && hit.len == len
    {
        return Ok(Some(hit.entries.clone()));
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("larakit: {}: {e}", path.display()))?;
    let parsed: HashMap<String, String> = serde_json::from_str(&raw)
        .map_err(|e| format!("larakit: invalid locale file {}: {e}", path.display()))?;
    if let Ok(mut guard) = cache.write() {
        guard.insert(
            path.to_path_buf(),
            CachedFile {
                modified,
                len,
                entries: parsed.clone(),
            },
        );
    }
    Ok(Some(parsed))
}

fn read_lang_fs(
    fs: Option<Embedded>,
    code: &str,
) -> Result<Option<HashMap<String, String>>, String> {
    let Some(fs) = fs else {
        return Ok(None);
    };
    for rel in [
        format!("{code}.json"),
        format!("vendor/larakit/{code}.json"),
    ] {
        if let Some(raw) = fs.get(&rel) {
            let parsed: HashMap<String, String> = serde_json::from_slice(raw)
                .map_err(|e| format!("larakit: invalid locale file {rel}: {e}"))?;
            return Ok(Some(parsed));
        }
    }
    Ok(None)
}

#[derive(Clone)]
pub(crate) struct LocaleConfig {
    pub locale: String,
    pub locale_by: Option<LocaleBy>,
    pub lang_fs: Option<Embedded>,
    pub lang_dir: Option<String>,
    pub translations: HashMap<String, HashMap<String, String>>,
    pub translations_by: Option<TranslationsBy>,
}

impl Default for LocaleConfig {
    fn default() -> Self {
        Self {
            locale: "en".into(),
            locale_by: None,
            lang_fs: None,
            lang_dir: None,
            translations: HashMap::new(),
            translations_by: None,
        }
    }
}

impl LocaleConfig {
    fn has_override(&self, code: &str) -> bool {
        if !safe_code(code) {
            return false;
        }
        if let Some(fs) = self.lang_fs
            && (fs.get(&format!("{code}.json")).is_some()
                || fs.get(&format!("vendor/larakit/{code}.json")).is_some())
        {
            return true;
        }
        if let Some(dir) = active_lang_dir(self.lang_dir.as_deref()) {
            let p = dir.join(format!("{code}.json"));
            if p.is_file() {
                return true;
            }
        }
        self.translations.contains_key(code)
    }

    fn resolve_code(&self, raw: &str) -> (String, bool) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return ("en".into(), true);
        }
        let norm = trimmed.replace('-', "_");
        if !safe_code(&norm) {
            return (norm, false);
        }
        if let Some(code) = canonical_built_in(&norm) {
            return (code.into(), true);
        }
        if self.has_override(&norm) {
            return (norm, true);
        }
        if let Some((base, _)) = norm.split_once('_') {
            if let Some(code) = canonical_built_in(base) {
                return (code.into(), true);
            }
            if self.has_override(base) {
                return (base.into(), true);
            }
        }
        (norm, false)
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        let _ = built_in();
        if self.lang_fs.is_some() {
            let mut candidates: Vec<String> = LOCALES.iter().map(|c| (*c).to_owned()).collect();
            let norm = self.locale.trim().replace('-', "_");
            if !norm.is_empty() {
                if let Some((base, _)) = norm.split_once('_') {
                    candidates.push(base.to_owned());
                }
                candidates.push(norm);
            }
            for key in self.translations.keys() {
                candidates.push(key.replace('-', "_"));
            }
            for code in candidates {
                if safe_code(&code) {
                    let _ = read_lang_fs(self.lang_fs, &code)?;
                }
            }
        }
        if let Some(dir) = active_lang_dir(self.lang_dir.as_deref()) {
            match fs::read_dir(&dir) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_file()
                            && path.extension().and_then(|e| e.to_str()) == Some("json")
                        {
                            let _ = read_lang_file(&path)?;
                        }
                    }
                }
                Err(e) if self.lang_dir.is_some() => {
                    return Err(format!("larakit: lang_dir {}: {e}", dir.display()));
                }
                Err(_) => {}
            }
        }
        if !self.locale.is_empty() {
            let (_, ok) = self.resolve_code(&self.locale);
            if !ok {
                return Err(format!("larakit: unknown locale {:?}", self.locale));
            }
        }
        for key in self.translations.keys() {
            if !safe_code(&key.replace('-', "_")) {
                return Err(format!(
                    "larakit: invalid locale key {key:?} in translations"
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn resolve(
        &self,
        request: Option<&Request>,
    ) -> (String, String, &'static str, HashMap<String, String>) {
        let map = built_in();
        let chosen = request
            .and_then(|r| self.locale_by.as_ref().map(|f| f(r)))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.locale.clone());
        let raw = if chosen.trim().is_empty() {
            "en"
        } else {
            chosen.trim()
        };
        let (code, known) = self.resolve_code(raw);
        let code = if known { code } else { "en".into() };

        let mut out = map["en"].clone();
        if let Some(m) = map.get(code.as_str()) {
            out.extend(m.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let Ok(Some(m)) = read_lang_fs(self.lang_fs, &code) {
            out.extend(m);
        }
        if let Some(dir) = active_lang_dir(self.lang_dir.as_deref())
            && let Ok(Some(m)) = read_lang_file(&dir.join(format!("{code}.json")))
        {
            out.extend(m);
        }
        if let Some(m) = self.translations.get(&code) {
            out.extend(m.iter().map(|(k, v)| (k.clone(), v.clone())));
        } else if raw != code
            && let Some(m) = self.translations.get(raw)
        {
            out.extend(m.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let (Some(req), Some(f)) = (request, &self.translations_by) {
            out.extend(f(req, &code));
        }

        let mut dir = if RTL_LOCALES.contains(&code.as_str()) {
            "rtl"
        } else {
            "ltr"
        };
        if let Some(custom) = out.get("_dir").map(String::as_str) {
            if custom == "rtl" {
                dir = "rtl";
            } else if custom == "ltr" {
                dir = "ltr";
            }
        }
        out.remove("_dir");

        let lang = bcp47(&code);
        (code, lang, dir, out)
    }
}

/// The English text with this key.
pub(crate) fn english(key: &str) -> Option<String> {
    built_in().get("en").and_then(|m| m.get(key).cloned())
}
