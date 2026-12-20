//! Firefox-standard Mozilla Fluent (`.ftl`) localization loader with BCP-47 locale discovery
//! and automatic fallback to `en-US`. Dropping `locales/<bcp47>/app.ftl` adds a new language automatically.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

const BUILTIN_EN_US: &str = include_str!("../locales/en-US/app.ftl");
const BUILTIN_TH: &str = include_str!("../locales/th/app.ftl");

#[cfg(windows)]
extern "system" {
    fn GetUserDefaultUILanguage() -> u16;
}

/// Maps a Windows LANGID to our initial supported locale: Thai (`0x1E`) -> `"th"`, everything else -> `"en-US"`.
pub fn map_lang_id_to_locale(lang_id: u16) -> &'static str {
    if (lang_id & 0x03FF) == 0x001E { "th" } else { "en-US" }
}

/// Detects the user's OS language on first launch (Thai -> `th`, English or any other OS language -> `en-US`).
pub fn detect_os_locale() -> &'static str {
    #[cfg(windows)]
    {
        map_lang_id_to_locale(unsafe { GetUserDefaultUILanguage() })
    }
    #[cfg(not(windows))]
    {
        let raw = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default();
        if raw.to_ascii_lowercase().starts_with("th") { "th" } else { "en-US" }
    }
}

#[derive(Clone, Debug)]
pub struct LocaleInfo {
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct I18n {
    pub active: String,
    pub available: Vec<LocaleInfo>,
    bundles: BTreeMap<String, HashMap<String, String>>,
}

/// Parses a standard Mozilla Fluent (`.ftl`) resource into message key -> template map.
pub fn parse_ftl(src: &str) -> HashMap<String, String> {
    let src = crate::services::version_probe::strip_utf8_bom(src);
    let mut map = HashMap::new();
    let mut cur_key: Option<String> = None;
    let mut cur_val = String::new();
    let flush = |m: &mut HashMap<String, String>, k: &mut Option<String>, v: &mut String| {
        if let Some(key) = k.take() {
            m.insert(key, v.trim().to_string());
            v.clear();
        }
    };
    for raw in src.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if raw.starts_with(' ') || raw.starts_with('\t') {
            if cur_key.is_some() {
                if !cur_val.is_empty() { cur_val.push('\n'); }
                cur_val.push_str(trimmed);
            }
            continue;
        }
        if let Some((k, v)) = raw.split_once('=') {
            let key = k.trim();
            if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
                flush(&mut map, &mut cur_key, &mut cur_val);
                cur_key = Some(key.to_string());
                cur_val.push_str(v.trim());
            }
        }
    }
    flush(&mut map, &mut cur_key, &mut cur_val);
    map
}

impl I18n {
    pub fn load(app_root: &Path, preferred: Option<&str>) -> Self {
        let mut bundles: BTreeMap<String, HashMap<String, String>> = BTreeMap::new();
        bundles.insert("en-US".into(), parse_ftl(BUILTIN_EN_US));
        bundles.insert("th".into(), parse_ftl(BUILTIN_TH));

        // Dynamically discover / override from <app_root>/locales/<bcp47>/app.ftl
        let locales_dir = app_root.join("locales");
        if let Ok(ents) = fs::read_dir(&locales_dir) {
            for ent in ents.flatten() {
                let p = ent.path();
                if !p.is_dir() { continue; }
                let ftl_path = p.join("app.ftl");
                let Some(code) = p.file_name().and_then(|n| n.to_str()).map(String::from) else { continue; };
                if let Ok(raw) = fs::read_to_string(&ftl_path) {
                    let parsed = parse_ftl(&raw);
                    if !parsed.is_empty() {
                        bundles.entry(code).or_default().extend(parsed);
                    }
                }
            }
        }

        let available: Vec<LocaleInfo> = bundles
            .iter()
            .map(|(code, m)| LocaleInfo {
                code: code.clone(),
                name: m.get("locale-name").cloned().unwrap_or_else(|| code.clone()),
            })
            .collect();

        let active = preferred
            .and_then(|pref| bundles.keys().find(|k| k.eq_ignore_ascii_case(pref)).cloned())
            .unwrap_or_else(|| detect_os_locale().into());

        Self { active, available, bundles }
    }

    pub fn set_locale(&mut self, code: &str) -> bool {
        if let Some(found) = self.bundles.keys().find(|k| k.eq_ignore_ascii_case(code)).cloned() {
            self.active = found;
            true
        } else {
            false
        }
    }

    pub fn t(&self, key: &str) -> String {
        self.bundles
            .get(&self.active)
            .and_then(|m| m.get(key))
            .or_else(|| self.bundles.get("en-US").and_then(|m| m.get(key)))
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }

    pub fn tf(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut out = self.t(key);
        for (k, v) in args {
            out = out.replace(&format!("{{${k}}}"), v);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_fluent_and_discovers_extra_locale_on_disk() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("imugi_ftl_{ns}"));
        let ja_dir = tmp.join("locales").join("ja");
        fs::create_dir_all(&ja_dir).unwrap();
        fs::write(ja_dir.join("app.ftl"), "# Japanese\nlocale-name = 日本語\nlocale-short = JA\nnav-app = アプリ\n").unwrap();

        let mut i18n = I18n::load(&tmp, Some("en-US"));
        assert_eq!(i18n.t("nav-packages"), "Packages");
        assert_eq!(i18n.tf("status-patched", &[("lang", "TH")]), "PATCHED · TH");
        assert!(i18n.available.iter().any(|l| l.code == "ja" && l.name == "日本語"));

        assert!(i18n.set_locale("ja"));
        assert_eq!(i18n.t("nav-app"), "アプリ");
        // Missing keys in ja fall back to en-US automatically (Firefox Fluent standard!)
        assert_eq!(i18n.t("nav-packages"), "Packages");

        assert!(i18n.set_locale("th"));
        assert_eq!(i18n.t("card-play"), "เล่น");
        assert_eq!(map_lang_id_to_locale(0x041E), "th");
        assert_eq!(map_lang_id_to_locale(0x0409), "en-US");
        assert_eq!(map_lang_id_to_locale(0x0411), "en-US");
        // UTF-8 BOM at start of .ftl must not drop the first key
        let bom_map = parse_ftl("\u{feff}first-key = Hello\nsecond-key = World\n");
        assert_eq!(bom_map.get("first-key").map(String::as_str), Some("Hello"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn builtin_ftl_locales_have_key_parity_and_valid_placeholders() {
        use std::collections::BTreeSet;

        let en = parse_ftl(BUILTIN_EN_US);
        let th = parse_ftl(BUILTIN_TH);

        let en_keys: BTreeSet<&str> = en.keys().map(String::as_str).collect();
        let th_keys: BTreeSet<&str> = th.keys().map(String::as_str).collect();
        let missing_in_th: Vec<&str> = en_keys.difference(&th_keys).copied().collect();
        let extra_in_th: Vec<&str> = th_keys.difference(&en_keys).copied().collect();
        assert!(missing_in_th.is_empty(), "keys missing in th/app.ftl: {missing_in_th:?}");
        assert!(extra_in_th.is_empty(), "extra keys in th/app.ftl: {extra_in_th:?}");

        for (name, src) in [("en-US", BUILTIN_EN_US), ("th", BUILTIN_TH)] {
            for (idx, raw) in src.lines().enumerate() {
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                if !raw.starts_with(' ') && !raw.starts_with('\t') {
                    let Some((k, _)) = raw.split_once('=') else {
                        panic!("{name}/app.ftl line {} dropped (unindented line without '='): {raw:?}", idx + 1);
                    };
                    let key = k.trim();
                    assert!(
                        !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')),
                        "{name}/app.ftl line {} has invalid key {key:?}",
                        idx + 1
                    );
                }
                assert!(
                    !raw.contains("{ $"),
                    "{name}/app.ftl line {} has spaced placeholder '{{ $... }}': {raw:?}",
                    idx + 1
                );
                let mut rest = raw;
                while let Some(pos) = rest.find("{$") {
                    let after = &rest[pos + 2..];
                    let end = after.find('}').unwrap_or_else(|| {
                        panic!("{name}/app.ftl line {} has unclosed placeholder: {raw:?}", idx + 1)
                    });
                    let var = &after[..end];
                    assert!(
                        !var.is_empty() && var.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                        "{name}/app.ftl line {} has malformed placeholder '{{${var}}}': {raw:?}",
                        idx + 1
                    );
                    rest = &after[end + 1..];
                }
            }
        }

        assert!(en["cfm-wipe-blocked-body"].contains("{$list}"));
        assert!(th["cfm-wipe-blocked-body"].contains("{$list}"));
        assert!(en["tool-pub-master-ready"].contains("{$size}"));
        assert!(th["tool-pub-master-ready"].contains("{$size}"));
    }
}
