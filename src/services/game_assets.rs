use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use std::fmt;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct PackCheckItem {
    pub label: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub ok: bool,
}

#[derive(Clone, Debug)]
pub struct MasterStats {
    pub total: usize,
    pub translated: usize,
}

fn needs_translation_for_lang(source: &str, source_lang: Option<&str>) -> bool {
    match source_lang.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("jp" | "ja") => source
            .chars()
            .any(|c| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF)),
        Some("cn" | "zh" | "tw") => source
            .chars()
            .any(|c| matches!(c as u32, 0x3400..=0x9FFF | 0xF900..=0xFAFF)),
        Some("kr" | "ko") => source
            .chars()
            .any(|c| matches!(c as u32, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F)),
        _ => true,
    }
}

/// Language-aware streaming counter: counts an entry as translated when `target` is non-empty AND either
/// `target != source` or `source` contains zero characters of `source_lang` (e.g. keybinds, URLs, symbols, Roman numerals).
pub fn read_master_stats_for_lang(
    path: &Path,
    source_lang: Option<&str>,
) -> Result<MasterStats, String> {
    #[derive(serde::Deserialize)]
    struct EntryLite {
        #[serde(default)]
        source: String,
        #[serde(default)]
        target: String,
    }
    struct EntriesCounter<'a>(Option<&'a str>);
    impl<'de> Visitor<'de> for EntriesCounter<'_> {
        type Value = MasterStats;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("entries map")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MasterStats, A::Error> {
            let (mut total, mut translated) = (0usize, 0usize);
            while let Some((_k, v)) = map.next_entry::<IgnoredAny, EntryLite>()? {
                total += 1;
                if !v.target.trim().is_empty()
                    && (v.target != v.source || !needs_translation_for_lang(&v.source, self.0))
                {
                    translated += 1;
                }
            }
            Ok(MasterStats { total, translated })
        }
    }
    struct EntriesField<'a>(Option<&'a str>);
    impl<'de> serde::de::DeserializeSeed<'de> for EntriesField<'_> {
        type Value = MasterStats;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<MasterStats, D::Error> {
            d.deserialize_map(EntriesCounter(self.0))
        }
    }
    struct RootVisitor<'a>(Option<&'a str>);
    impl<'de> Visitor<'de> for RootVisitor<'_> {
        type Value = MasterStats;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("master json root")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<MasterStats, A::Error> {
            let mut stats = MasterStats {
                total: 0,
                translated: 0,
            };
            while let Some(key) = map.next_key::<String>()? {
                if key == "entries" {
                    stats = map.next_value_seed(EntriesField(self.0))?;
                } else {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
            Ok(stats)
        }
    }
    let file = File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    if let Ok(buf) = std::io::BufRead::fill_buf(&mut reader) {
        if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
            std::io::BufRead::consume(&mut reader, 3);
        }
    }
    let mut de = serde_json::Deserializer::from_reader(reader);
    de.deserialize_map(RootVisitor(source_lang))
        .map_err(|e| format!("Failed to parse {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn streaming_read_master_stats_counts_accurately_without_full_dom() {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("imugi_stream_stats_{ns}.json"));
        let sample = r#"{
            "format": "azure-imugi-master-v1",
            "entries": {
                "a": {"kind": "gameplay", "hash": 1, "source": "日本語1", "target": "TH1"},
                "b": {"kind": "gameplay", "hash": 2, "source": "日本語2", "target": ""},
                "c": {"kind": "gameplay", "hash": 3, "source": "F10", "target": "F10"},
                "d": {"kind": "static_ui", "hash": 4, "source": "日本語4", "target": "TH4"},
                "e": {"kind": "gameplay", "hash": 5, "source": "未翻訳", "target": "未翻訳"}
            }
        }"#;
        fs::write(&p, sample).unwrap();
        let st = read_master_stats_for_lang(&p, None).unwrap();
        assert_eq!(st.total, 5);
        assert_eq!(st.translated, 2);
        let st_jp = read_master_stats_for_lang(&p, Some("jp")).unwrap();
        assert_eq!(st_jp.total, 5);
        assert_eq!(
            st_jp.translated, 3,
            "non-JP token F10==F10 counts as covered while untranslated JP remains uncovered"
        );
        let _ = fs::remove_file(&p);
    }
}
