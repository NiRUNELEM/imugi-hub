//! Generic polymorphic manifest adapter for Online & Local package sources.
//! Supports: (1) Native multi-package `registry.json`, (2) Native single-package `channel.json`,
//! and (3) External upstream `channel.json` bundles (e.g. `{ data: { version, url, sha256 }, game_content }`)
//! without hardcoding any specific repository, author, or game.

use crate::services::instance_service::{ChannelDoc, RegistryDoc, RegistryEntry};
use serde_json::Value;

fn infer_repo_meta(url: &str) -> (String, String, String) {
    let trimmed = url.trim().trim_start_matches("https://").trim_start_matches("file://");
    let parts: Vec<&str> = trimmed.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    if parts.len() >= 3 && (parts[0].contains("githubusercontent") || parts[0].contains("github.com")) {
        let owner = parts[1].to_string();
        let repo = parts[2].to_string();
        return (owner.clone(), repo.clone(), format!("{owner}/{repo}"));
    }
    let stem = parts
        .last()
        .map(|s| s.trim_end_matches(".json"))
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("channel") && !s.eq_ignore_ascii_case("registry"))
        .or_else(|| parts.iter().rev().nth(1).copied())
        .unwrap_or("external-pack");
    let clean: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    ("external".into(), clean.trim_matches('-').to_string(), stem.to_string())
}

fn humanize_slug(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut ch = w.chars();
            match ch.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), ch.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn infer_target_lang(slug: &str, bundle_url: &str) -> String {
    let low = format!("{slug} {bundle_url}").to_ascii_lowercase();
    for (needle, code) in [
        ("thai", "th"), ("english", "en"), ("vietnamese", "vi"),
        ("indonesian", "id"), ("korean", "ko"), ("chinese", "zh"),
    ] {
        if low.contains(needle) { return code.into(); }
    }
    "en".into()
}

pub fn infer_server_tag(hint: &str) -> String {
    let low = hint.to_ascii_lowercase();
    for (needles, tag) in [
        (&["jp", "japan"][..], "JP"),
        (&["tw", "taiwan", "hk"][..], "TW"),
        (&["kr", "korea"][..], "KR"),
        (&["cn", "china"][..], "CN"),
    ] {
        if needles.iter().any(|n| low.contains(n)) { return tag.into(); }
    }
    "GLOBAL".into()
}

/// Parses any supported package source URL payload into a unified `RegistryDoc`.
pub fn parse_source_manifest(url: &str, bytes: &[u8]) -> Result<RegistryDoc, String> {
    let bytes = crate::services::version_probe::strip_utf8_bom_bytes(bytes);
    let val: Value = serde_json::from_slice(bytes).map_err(|e| format!("Invalid JSON manifest: {e}"))?;
    // 1. Native multi-package registry.json
    if val.get("instances").is_some_and(Value::is_array) {
        return serde_json::from_value(val).map_err(|e| format!("Invalid registry JSON: {e}"));
    }
    let (owner, slug, source_name) = infer_repo_meta(url);
    // 2. Native single-package channel.json
    if let Ok(ch) = serde_json::from_value::<ChannelDoc>(val.clone()) {
        if !ch.bundle_url.trim().is_empty() {
            let id = if ch.id.trim().is_empty() { slug.clone() } else { ch.id.clone() };
            return Ok(RegistryDoc {
                schema_version: "imugi-channel-v1".into(),
                registry_name: source_name,
                instances: vec![RegistryEntry {
                    id: id.clone(),
                    name: humanize_slug(&id),
                    author: owner,
                    verified: false,
                    engine: "Unity".into(),
                    target_instance_id: String::new(),
                    game_key: String::new(),
                    game_exe: String::new(),
                    source_lang: "jp".into(),
                    target_lang: infer_target_lang(&id, &ch.bundle_url),
                    target_game_version: ch.target_game_version,
                    pack_version: ch.pack_version,
                    server: infer_server_tag(&format!("{id} {url}")),
                    description: format!("Direct channel package ({})", ch.bundle_url),
                    status: String::new(),
                    channel_url: url.trim().to_string(),
                    master_sha256: ch.master_sha256,
                    source_label: String::new(),
                    is_local_source: url.trim().starts_with("file://"),
                }],
            });
        }
    }
    // 3. Generic external data-bundle channel.json (`data.url` + `data.sha256`)
    if let Some(data) = val.get("data").and_then(Value::as_object) {
        let data_url = data.get("url").and_then(Value::as_str).unwrap_or("");
        let data_sha = data.get("sha256").and_then(Value::as_str).unwrap_or("");
        if !data_url.is_empty() && !data_sha.is_empty() {
            let ver = data.get("version").and_then(Value::as_str).unwrap_or("1.0.0").to_string();
            let size_mb = data.get("size").and_then(Value::as_u64).unwrap_or(0) as f64 / 1_048_576.0;
            let tgt_ver = val
                .pointer("/game_content/packages/raw_base_package")
                .and_then(|x| x.as_u64().map(|n| n.to_string()).or_else(|| x.as_str().map(String::from)))
                .or_else(|| val.pointer("/game_content/launcher_version").and_then(Value::as_str).map(String::from))
                .unwrap_or_default();
            let reason = val.get("reason").and_then(Value::as_str).unwrap_or("").trim();
            let sha_short: String = data_sha.chars().take(12).collect();
            let desc = if reason.is_empty() {
                format!("External upstream bundle ({size_mb:.1} MB · SHA-256 {sha_short}...)")
            } else {
                format!("{reason} ({size_mb:.1} MB · SHA-256 {sha_short}...)")
            };
            return Ok(RegistryDoc {
                schema_version: "external-channel-v1".into(),
                registry_name: source_name,
                instances: vec![RegistryEntry {
                    id: slug.clone(),
                    name: humanize_slug(&slug),
                    author: owner,
                    verified: false,
                    engine: "Unity / External Catalog".into(),
                    target_instance_id: String::new(),
                    game_key: String::new(),
                    game_exe: String::new(),
                    source_lang: "jp".into(),
                    target_lang: infer_target_lang(&slug, data_url),
                    target_game_version: tgt_ver,
                    pack_version: ver,
                    server: infer_server_tag(&format!("{slug} {url}")),
                    description: desc,
                    status: String::new(),
                    channel_url: url.trim().to_string(),
                    master_sha256: Some(data_sha.to_string()),
                    source_label: String::new(),
                    is_local_source: url.trim().starts_with("file://"),
                }],
            });
        }
    }
    Err("Unsupported manifest format (expected registry.json or channel.json)".into())
}

/// Parses either a native `ChannelDoc` or an external `{ data: { version, url, sha256 } }` channel.
pub fn parse_channel_doc(url: &str, bytes: &[u8]) -> Result<ChannelDoc, String> {
    let bytes = crate::services::version_probe::strip_utf8_bom_bytes(bytes);
    if let Ok(ch) = serde_json::from_slice::<ChannelDoc>(bytes) {
        if !ch.bundle_url.trim().is_empty() {
            return Ok(ch);
        }
    }
    let val: Value = serde_json::from_slice(bytes).map_err(|e| format!("Invalid channel JSON: {e}"))?;
    let data = val.get("data").and_then(Value::as_object).ok_or_else(|| "Missing bundle_url or data.url in channel.json".to_string())?;
    let bundle_url = data.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| "Missing data.url".to_string())?;
    let bundle_sha256 = data.get("sha256").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| "Missing data.sha256".to_string())?;
    let pack_version = data.get("version").and_then(Value::as_str).unwrap_or("1.0.0").to_string();
    let target_game_version = val
        .pointer("/game_content/packages/raw_base_package")
        .and_then(|x| x.as_u64().map(|n| n.to_string()).or_else(|| x.as_str().map(String::from)))
        .unwrap_or_default();
    let min_hub_version = val
        .get("min_hub_version")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let required_features = val
        .get("required_features")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let (_, slug, _) = infer_repo_meta(url);
    Ok(ChannelDoc {
        id: slug,
        pack_version,
        target_game_version,
        bundle_url: bundle_url.to_string(),
        bundle_sha256: bundle_sha256.to_string(),
        master_sha256: Some(bundle_sha256.to_string()),
        min_hub_version,
        required_features,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_generic_external_channel_without_hardcoding_repo() {
        let sample = br#"{
            "schema": 1,
            "reason": "Updated battle labels.",
            "data": {
                "version": "20261130",
                "url": "https://github.com/SomeAuthor/sample-game-english-patch/releases/download/v1/en.zip",
                "size": 10485760,
                "sha256": "095ee822e4eb1a0318a5e8820c171e88847c34e96414508e53460018fdbd907f"
            },
            "game_content": { "packages": { "raw_base_package": 3273853 } }
        }"#;
        let url = "https://raw.githubusercontent.com/SomeAuthor/sample-game-english-patch/main/channel.json";
        let reg = parse_source_manifest(url, sample).unwrap();
        assert_eq!(reg.registry_name, "SomeAuthor/sample-game-english-patch");
        assert_eq!(reg.instances.len(), 1);
        assert_eq!(reg.instances[0].id, "sample-game-english-patch");
        assert_eq!(reg.instances[0].name, "Sample Game English Patch");
        assert_eq!(reg.instances[0].target_game_version, "3273853");
        assert_eq!(reg.instances[0].target_lang, "en");

        let ch = parse_channel_doc(url, sample).unwrap();
        assert_eq!(ch.pack_version, "20261130");
        assert_eq!(ch.bundle_sha256.len(), 64);
        assert!(ch.min_hub_version.is_none() && ch.required_features.is_empty());

        let gated = br#"{
            "id": "gated-pack",
            "pack_version": "1.0.0",
            "bundle_url": "https://github.com/org/repo/releases/download/v1/pack.imugi.zip",
            "bundle_sha256": "095ee822e4eb1a0318a5e8820c171e88847c34e96414508e53460018fdbd907f",
            "min_hub_version": "0.1.0",
            "required_features": ["v2_manifest", "thai_shaper_v2"]
        }"#;
        let ch_gated = parse_channel_doc(url, gated).unwrap();
        assert_eq!(ch_gated.min_hub_version.as_deref(), Some("0.1.0"));
        assert_eq!(ch_gated.required_features, vec!["v2_manifest", "thai_shaper_v2"]);
    }
}
