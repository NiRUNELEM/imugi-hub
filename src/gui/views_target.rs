use crate::gui::theme::{self, LiveTheme};
use crate::gui::views::{browser_tab, glass_border, input_box};
use crate::gui::views_tabs::inst_display_label;
use crate::gui::{AppState, DraftProbeOutcome, ToolTab, WorkerAction};
use crate::instance::{GameInstance, LocalVersionRule, RemoteVersionProbe};
use crate::services::{addon_service::AddonManifest, local_repo, security};
use rune::tok::{motion, type_};
use rune::{Color, El, ScrollSpec, SurfaceFit, TextEdit, TextStyle, Transition, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Divider, Kit, State};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolTargetSubTab { SelectInstance, NewTarget, ImportExport }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolTargetFilter { All, ReadyPatched, ToolkitCompatible, CustomLocal }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolTargetEditorMode { Split, Form, RawJson }

pub(crate) const LOCAL_PROBE_KINDS: &[(&str, &str)] = &[
    ("auto", "crt-probe-auto"),
    ("yooasset_manifest", "crt-probe-yooasset"),
    ("addon", "crt-probe-addon"),
    ("unity_ggm", "crt-probe-unity-ggm"),
    ("steam_acf", "crt-probe-steam-acf"),
    ("json_file", "crt-probe-json-file"),
    ("regex_file", "crt-probe-regex-file"),
    ("pe_version", "crt-probe-pe-version"),
    ("file_sha256", "crt-probe-file-sha256"),
    ("static", "crt-probe-static"),
];

pub(crate) const REMOTE_PROBE_KINDS: &[(&str, &str)] = &[
    ("offline", "crt-remote-offline"),
    ("client_log", "crt-remote-client-log"),
    ("http_json", "crt-remote-http-json"),
    ("http_regex", "crt-remote-http-regex"),
    ("http_header", "crt-remote-http-header"),
];

pub(crate) fn remote_probe_placeholders(i18n: &crate::i18n::I18n, kind: &str) -> (String, String) {
    let target_ph = if kind.eq_ignore_ascii_case("client_log") {
        i18n.t("crt-remote-log-path-ph")
    } else {
        i18n.t("crt-remote-url-ph")
    };
    let sel_ph = match kind {
        "client_log" | "http_regex" => i18n.t("crt-remote-selector-regex-ph"),
        "http_header" => i18n.t("crt-remote-selector-header-ph"),
        _ => i18n.t("crt-remote-selector-json-ph"),
    };
    (target_ph, sel_ph)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoteProbeUiTarget {
    InstanceSettings,
    CreateInstance,
    ToolIde,
}

/// Shared live-service HTTP options for `RemoteVersionProbe` across Settings, Create Instance, and Target IDE.
pub struct RemoteProbeHttpOpts {
    pub method: String,
    pub headers: TextEdit,
    pub body: TextEdit,
    pub pattern: TextEdit,
    pub ttl: TextEdit,
}

impl RemoteProbeHttpOpts {
    pub fn new() -> Self {
        Self {
            method: String::new(),
            headers: TextEdit::new(""),
            body: TextEdit::new(""),
            pattern: TextEdit::new(""),
            ttl: TextEdit::new(""),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn effective_method(&self, kind: &str) -> &'static str {
        match self.method.trim().to_ascii_uppercase().as_str() {
            "POST" => "POST",
            "HEAD" => "HEAD",
            "GET" => "GET",
            _ => if kind.eq_ignore_ascii_case("http_header") { "HEAD" } else { "GET" },
        }
    }

    pub fn load_from_rule(&mut self, rule: Option<&RemoteVersionProbe>) {
        fn set_ed(ed: &mut TextEdit, v: &str) {
            if ed.text != v { ed.replace_text(v); }
        }
        let Some(r) = rule else {
            self.method.clear();
            set_ed(&mut self.headers, "");
            set_ed(&mut self.body, "");
            set_ed(&mut self.pattern, "");
            set_ed(&mut self.ttl, "");
            return;
        };
        self.method = r.method.as_deref().map(|m| m.trim().to_ascii_uppercase()).unwrap_or_default();
        set_ed(&mut self.headers, &format_headers_spec(&r.headers));
        set_ed(&mut self.body, r.body.as_deref().unwrap_or(""));
        let k = r.kind.trim().to_ascii_lowercase();
        let extra_pat = if matches!(k.as_str(), "http_json" | "http_header") {
            r.pattern.as_deref().unwrap_or("")
        } else {
            ""
        };
        set_ed(&mut self.pattern, extra_pat);
        let ttl_str = r.cache_ttl_secs.map(|v| v.to_string()).unwrap_or_default();
        set_ed(&mut self.ttl, &ttl_str);
    }
}

pub(crate) fn parse_headers_spec(raw: &str) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    for entry in raw.split([';', '\n']) {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        } else {
            // Preserve malformed entry with ':' in key so security::validate_http_probe_params flags it cleanly.
            map.insert(format!("{trimmed}:"), String::new());
        }
    }
    map
}

pub(crate) fn format_headers_spec(map: &std::collections::BTreeMap<String, String>) -> String {
    map.iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

pub(crate) fn build_local_probe_rule(kind: &str, path: &str, selector: &str) -> Option<LocalVersionRule> {
    let k = kind.trim().to_ascii_lowercase();
    let p = path.trim();
    let s = selector.trim();
    if k.is_empty() || (k == "auto" && p.is_empty() && s.is_empty()) {
        return None;
    }
    let mut rule = LocalVersionRule { kind: k.clone(), ..Default::default() };
    match k.as_str() {
        "json_file" => {
            if !p.is_empty() { rule.path = Some(p.to_string()); }
            if !s.is_empty() { rule.json_path = Some(s.to_string()); }
        }
        "regex_file" => {
            if !p.is_empty() { rule.path = Some(p.to_string()); }
            if !s.is_empty() { rule.pattern = Some(s.to_string()); }
        }
        "pe_version" | "file_sha256" if !p.is_empty() => {
            rule.path = Some(p.to_string());
        }
        "static" | "steam_acf" if !s.is_empty() => {
            rule.value = Some(s.to_string());
        }
        _ => {}
    }
    Some(rule)
}

pub(crate) fn split_local_probe_rule(rule: Option<&LocalVersionRule>) -> (String, String, String) {
    let Some(r) = rule else {
        return ("auto".into(), String::new(), String::new());
    };
    let k = r.kind.trim().to_ascii_lowercase();
    let kind = if k.is_empty() { "auto".to_string() } else { k };
    let path = r.path.clone().unwrap_or_default();
    let selector = match kind.as_str() {
        "json_file" => r.json_path.clone().unwrap_or_default(),
        "regex_file" => r.pattern.clone().unwrap_or_default(),
        "static" | "steam_acf" => r.value.clone().unwrap_or_default(),
        _ => String::new(),
    };
    (kind, path, selector)
}

pub(crate) fn build_remote_probe_rule(
    kind: &str,
    url: &str,
    selector: &str,
    opts: &RemoteProbeHttpOpts,
) -> Option<RemoteVersionProbe> {
    let k = kind.trim().to_ascii_lowercase();
    let u = url.trim();
    let s = selector.trim();
    if k.is_empty() || matches!(k.as_str(), "offline" | "none") {
        return None;
    }
    let mut probe = RemoteVersionProbe { kind: k.clone(), ..Default::default() };
    match k.as_str() {
        "client_log" => {
            if !u.is_empty() { probe.path = Some(u.to_string()); }
            if !s.is_empty() { probe.pattern = Some(s.to_string()); }
        }
        "http_json" => {
            if !u.is_empty() { probe.url = Some(u.to_string()); }
            if !s.is_empty() { probe.json_path = Some(s.to_string()); }
        }
        "http_regex" => {
            if !u.is_empty() { probe.url = Some(u.to_string()); }
            if !s.is_empty() { probe.pattern = Some(s.to_string()); }
        }
        "http_header" => {
            if !u.is_empty() { probe.url = Some(u.to_string()); }
            if !s.is_empty() { probe.header_name = Some(s.to_string()); }
        }
        _ => {
            if !u.is_empty() { probe.url = Some(u.to_string()); }
        }
    }
    if matches!(k.as_str(), "http_json" | "http_regex" | "http_header") {
        let m = opts.method.trim().to_ascii_uppercase();
        if !m.is_empty() {
            let default_m = if k == "http_header" { "HEAD" } else { "GET" };
            if m != default_m {
                probe.method = Some(m.clone());
            }
        }
        let hdrs = parse_headers_spec(&opts.headers.text);
        if !hdrs.is_empty() {
            probe.headers = hdrs;
        }
        let b = opts.body.text.trim();
        if opts.effective_method(&k) == "POST" && !b.is_empty() {
            probe.body = Some(b.to_string());
        }
        if matches!(k.as_str(), "http_json" | "http_header") {
            let ep = opts.pattern.text.trim();
            if !ep.is_empty() {
                probe.pattern = Some(ep.to_string());
            }
        }
        let ttl_raw = opts.ttl.text.trim();
        if !ttl_raw.is_empty() {
            probe.cache_ttl_secs = Some(ttl_raw.parse::<u64>().unwrap_or(0));
        }
    }
    Some(probe)
}

/// Shared UI builder for HTTP live-service options (method, TTL, regex extract, headers, POST body)
/// and path/placeholder hints across Instance Settings, Create Instance, and Target IDE.
pub(crate) fn remote_probe_extra_ui(
    s: &AppState,
    k: &Kit,
    lt: &LiveTheme,
    kind: &str,
    opts: &RemoteProbeHttpOpts,
    target: RemoteProbeUiTarget,
    input_bg: Color,
) -> Option<El> {
    let c = &k.c;
    let kl = kind.trim().to_ascii_lowercase();
    if kl == "client_log" {
        return Some(
            text(s.i18n.t("crt-probe-roots-hint"))
                .font(TextStyle { size: 10.0, ..type_::BODY.mono() })
                .color(c.text_faint)
                .wrap()
                .w_full(),
        );
    }
    if !matches!(kl.as_str(), "http_json" | "http_regex" | "http_header") {
        return None;
    }
    let prefix = match target {
        RemoteProbeUiTarget::InstanceSettings => "cfg-rprobe",
        RemoteProbeUiTarget::CreateInstance => "pending-rprobe",
        RemoteProbeUiTarget::ToolIde => "tool-ide-rprobe",
    };
    let eff_m = opts.effective_method(&kl);
    let methods: &[&str] = if kl == "http_header" { &["HEAD", "GET", "POST"] } else { &["GET", "POST"] };
    let mut top_row = row().w_full().center_y().gap(5.0).flex_wrap();
    for &m in methods {
        let on = eff_m == m;
        let m_str = m;
        top_row = top_row.child(
            Button::new(m)
                .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| match target {
                    RemoteProbeUiTarget::InstanceSettings => {
                        st.inst_rprobe_http.method = m_str.to_string();
                        st.inst_probe_test_status = None;
                    }
                    RemoteProbeUiTarget::CreateInstance => {
                        st.pending_remote_probe_http.method = m_str.to_string();
                        st.pending_probe_status = None;
                        st.sync_pending_form_to_json();
                    }
                    RemoteProbeUiTarget::ToolIde => {
                        st.tool_target_draft.remote_probe_http.method = m_str.to_string();
                        st.tool_target_draft.probe_status = None;
                        st.tool_target_draft.sync_form_to_json();
                    }
                })
                .build(k)
                .key(format!("btn-{prefix}-m-{m}")),
        );
    }

    let mk_input = |key: String, ed: &TextEdit, ph: String, getter: fn(&mut AppState) -> &mut TextEdit| -> El {
        let mut ti = rune::text_input(ed, TextStyle { size: 11.0, ..type_::BODY.mono() })
            .key(key)
            .single_line()
            .label(ph.clone())
            .placeholder(ph, c.text_faint)
            .color(c.text_base)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .on_edit(getter);
        ti = match target {
            RemoteProbeUiTarget::InstanceSettings => ti,
            RemoteProbeUiTarget::CreateInstance => ti.on_input_change(|st: &mut AppState, _| {
                st.pending_form_error = None;
                st.sync_pending_form_to_json();
            }),
            RemoteProbeUiTarget::ToolIde => ti.on_input_change(|st: &mut AppState, _| {
                st.tool_target_draft.sync_form_to_json();
            }),
        };
        row()
            .h(30.0)
            .px(9.0)
            .center_y()
            .radius(lt.r_control)
            .clip_rounded(lt.r_control)
            .fill(input_bg)
            .border(1.0, c.border_base)
            .child(ti)
    };

    let ttl_getter: fn(&mut AppState) -> &mut TextEdit = match target {
        RemoteProbeUiTarget::InstanceSettings => |st| &mut st.inst_rprobe_http.ttl,
        RemoteProbeUiTarget::CreateInstance => |st| &mut st.pending_remote_probe_http.ttl,
        RemoteProbeUiTarget::ToolIde => |st| &mut st.tool_target_draft.remote_probe_http.ttl,
    };
    let hdr_getter: fn(&mut AppState) -> &mut TextEdit = match target {
        RemoteProbeUiTarget::InstanceSettings => |st| &mut st.inst_rprobe_http.headers,
        RemoteProbeUiTarget::CreateInstance => |st| &mut st.pending_remote_probe_http.headers,
        RemoteProbeUiTarget::ToolIde => |st| &mut st.tool_target_draft.remote_probe_http.headers,
    };
    let body_getter: fn(&mut AppState) -> &mut TextEdit = match target {
        RemoteProbeUiTarget::InstanceSettings => |st| &mut st.inst_rprobe_http.body,
        RemoteProbeUiTarget::CreateInstance => |st| &mut st.pending_remote_probe_http.body,
        RemoteProbeUiTarget::ToolIde => |st| &mut st.tool_target_draft.remote_probe_http.body,
    };
    let pat_getter: fn(&mut AppState) -> &mut TextEdit = match target {
        RemoteProbeUiTarget::InstanceSettings => |st| &mut st.inst_rprobe_http.pattern,
        RemoteProbeUiTarget::CreateInstance => |st| &mut st.pending_remote_probe_http.pattern,
        RemoteProbeUiTarget::ToolIde => |st| &mut st.tool_target_draft.remote_probe_http.pattern,
    };

    top_row = top_row.child(
        mk_input(format!("{prefix}-ttl"), &opts.ttl, s.i18n.t("crt-remote-ttl-ph"), ttl_getter).w(128.0),
    );
    if matches!(kl.as_str(), "http_json" | "http_header") {
        top_row = top_row.child(
            mk_input(format!("{prefix}-pat"), &opts.pattern, s.i18n.t("crt-remote-extract-ph"), pat_getter)
                .grow(1.0)
                .shrink()
                .min_w(140.0),
        );
    }

    let mut box_col = col()
        .w_full()
        .gap(6.0)
        .child(top_row)
        .child(mk_input(format!("{prefix}-hdrs"), &opts.headers, s.i18n.t("crt-remote-headers-ph"), hdr_getter).w_full());
    if eff_m == "POST" {
        box_col = box_col.child(
            mk_input(format!("{prefix}-body"), &opts.body, s.i18n.t("crt-remote-body-ph"), body_getter).w_full(),
        );
    }
    box_col = box_col.child(
        text(s.i18n.t("crt-remote-placeholders-hint"))
            .font(TextStyle { size: 10.0, ..type_::BODY.mono() })
            .color(c.text_faint)
            .wrap()
            .w_full(),
    );
    Some(box_col)
}

pub(crate) fn split_remote_probe_rule(rule: Option<&RemoteVersionProbe>, legacy_url: Option<&str>, legacy_jp: Option<&str>) -> (String, String, String) {
    if let Some(r) = rule {
        let k = r.kind.trim().to_ascii_lowercase();
        if k.is_empty() || matches!(k.as_str(), "none" | "offline") {
            return ("offline".into(), String::new(), String::new());
        }
        let target = if k == "client_log" {
            r.path.clone().unwrap_or_default()
        } else {
            r.url.clone().unwrap_or_default()
        };
        let selector = match k.as_str() {
            "client_log" | "http_regex" => r.pattern.clone().unwrap_or_default(),
            "http_json" => r.json_path.clone().unwrap_or_default(),
            "http_header" => r.header_name.clone().unwrap_or_default(),
            _ => String::new(),
        };
        return (k, target, selector);
    }
    if let Some(u) = legacy_url.map(str::trim).filter(|s| !s.is_empty()) {
        return ("http_json".into(), u.to_string(), legacy_jp.unwrap_or("").to_string());
    }
    ("offline".into(), String::new(), String::new())
}

pub(crate) fn format_draft_probe_outcome(i18n: &crate::i18n::I18n, out: &DraftProbeOutcome) -> (bool, String) {
    let mut parts = Vec::new();
    if let Some(ref lp) = out.local {
        if let Some(ref v) = lp.game_version {
            parts.push(i18n.tf("crt-probe-detected", &[("ver", v), ("source", &lp.source_label)]));
        }
    }
    if let Some(ref rp) = out.remote {
        let src = match out.http_status {
            Some(code) => format!("HTTP {code} · {}", rp.source_label),
            None => rp.source_label.clone(),
        };
        parts.push(i18n.tf("crt-probe-detected", &[("ver", &rp.version), ("source", &src)]));
    } else if let Some(ref e) = out.error {
        if !parts.is_empty() {
            return (false, format!("{} · {e}", parts.join(" · ")));
        }
    }
    if !parts.is_empty() {
        (true, parts.join(" · "))
    } else if let Some(ref e) = out.error {
        (false, e.clone())
    } else {
        (false, i18n.t("crt-probe-not-found"))
    }
}

/// Bidirectional Form <-> Raw JSON draft state for the Tool Workspace `1. Target -> New Target` IDE.
pub struct ToolTargetDraft {
    pub display_name: TextEdit,
    pub id: TextEdit,
    pub server: TextEdit,
    pub executable_name: TextEdit,
    pub data_dir_name: TextEdit,
    pub game_dir: TextEdit,
    pub package_driver: String,
    pub engine: TextEdit,
    pub patcher_addon: TextEdit,
    pub source_lang: TextEdit,
    pub target_lang: TextEdit,
    pub cfg_vstring_pkg: TextEdit,
    pub cfg_table_pkg: TextEdit,
    pub cfg_static_pkg: TextEdit,
    pub local_probe_kind: String,
    pub local_probe_path: TextEdit,
    pub local_probe_selector: TextEdit,
    pub remote_probe_kind: String,
    pub remote_probe_url: TextEdit,
    pub remote_probe_selector: TextEdit,
    pub remote_probe_http: RemoteProbeHttpOpts,
    pub probe_status: Option<(bool, String)>,
    pub extra_driver_config: serde_json::Map<String, serde_json::Value>,
    pub extra_top_fields: serde_json::Map<String, serde_json::Value>,
    pub raw_json: TextEdit,
    pub json_error: Option<String>,
    pub form_error: Option<String>,
}

impl ToolTargetDraft {
    const FORM_KEYS: &[&str] = &[
        "id", "display_name", "server", "executable_name", "data_dir_name",
        "game_dir", "package_driver", "engine", "patcher_addon",
        "source_lang", "target_lang", "driver_config",
        "local_version_probe", "remote_version_probe",
    ];

    fn retain_extra_top_fields(&mut self, obj: &serde_json::Map<String, serde_json::Value>) {
        self.extra_top_fields.clear();
        for (k, v) in obj {
            if !Self::FORM_KEYS.contains(&k.as_str()) {
                self.extra_top_fields.insert(k.clone(), v.clone());
            }
        }
    }

    pub fn new() -> Self {
        let mut d = Self {
            display_name: TextEdit::new(""),
            id: TextEdit::new(""),
            server: TextEdit::new("GLOBAL"),
            executable_name: TextEdit::new(""),
            data_dir_name: TextEdit::new(""),
            game_dir: TextEdit::new(""),
            package_driver: "addon".into(),
            engine: TextEdit::new("Unity"),
            patcher_addon: TextEdit::new(""),
            source_lang: TextEdit::new("jp"),
            target_lang: TextEdit::new("th"),
            cfg_vstring_pkg: TextEdit::new(""),
            cfg_table_pkg: TextEdit::new(""),
            cfg_static_pkg: TextEdit::new(""),
            local_probe_kind: "auto".into(),
            local_probe_path: TextEdit::new(""),
            local_probe_selector: TextEdit::new(""),
            remote_probe_kind: "offline".into(),
            remote_probe_url: TextEdit::new(""),
            remote_probe_selector: TextEdit::new(""),
            remote_probe_http: RemoteProbeHttpOpts::new(),
            probe_status: None,
            extra_driver_config: serde_json::Map::new(),
            extra_top_fields: serde_json::Map::new(),
            raw_json: TextEdit::new("{}"),
            json_error: None,
            form_error: None,
        };
        d.sync_form_to_json();
        d
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn set_driver(&mut self, driver: &str) {
        self.package_driver = driver.to_string();
        self.sync_form_to_json();
    }

    pub fn set_local_probe_kind(&mut self, kind: &str) {
        self.local_probe_kind = kind.to_string();
        self.probe_status = None;
        self.sync_form_to_json();
    }

    pub fn set_remote_probe_kind(&mut self, kind: &str) {
        self.remote_probe_kind = kind.to_string();
        self.probe_status = None;
        self.sync_form_to_json();
    }

    pub fn build_probe_instance(&self) -> GameInstance {
        let obj = self.build_json_object();
        Self::deserialize_merged_instance(&obj).unwrap_or_else(|_| {
            let mut g = GameInstance::new_generic_template();
            g.display_name = self.display_name.text.trim().to_string();
            g.executable_name = self.executable_name.text.trim().to_string();
            g.data_dir_name = self.data_dir_name.text.trim().to_string();
            let gd = self.game_dir.text.trim();
            if !gd.is_empty() { g.game_dir = Some(gd.to_string()); }
            g.package_driver = self.package_driver.clone();
            let pa = self.patcher_addon.text.trim();
            if !pa.is_empty() { g.patcher_addon = Some(pa.to_string()); }
            g.local_version_probe = build_local_probe_rule(&self.local_probe_kind, &self.local_probe_path.text, &self.local_probe_selector.text);
            g.remote_version_probe = build_remote_probe_rule(&self.remote_probe_kind, &self.remote_probe_url.text, &self.remote_probe_selector.text, &self.remote_probe_http);
            g
        })
    }

    pub fn load_from_instance(&mut self, inst: &GameInstance) {
        fn set_ed(ed: &mut TextEdit, v: &str) {
            if ed.text != v { ed.replace_text(v); }
        }
        set_ed(&mut self.display_name, &inst.display_name);
        set_ed(&mut self.id, &inst.id);
        set_ed(&mut self.server, &inst.server);
        set_ed(&mut self.executable_name, &inst.executable_name);
        set_ed(&mut self.data_dir_name, &inst.data_dir_name);
        set_ed(&mut self.game_dir, inst.game_dir.as_deref().unwrap_or(""));
        self.package_driver = if inst.package_driver.trim().is_empty() { "file_override".into() } else { inst.package_driver.clone() };
        set_ed(&mut self.engine, if inst.engine.trim().is_empty() { "Unity" } else { &inst.engine });
        set_ed(&mut self.patcher_addon, inst.patcher_addon.as_deref().unwrap_or(""));
        set_ed(&mut self.source_lang, if inst.source_lang.trim().is_empty() { "jp" } else { &inst.source_lang });
        set_ed(&mut self.target_lang, if inst.target_lang.trim().is_empty() { "th" } else { &inst.target_lang });
        self.extra_driver_config.clear();
        self.extra_top_fields.clear();
        let (mut vs, mut tb, mut st) = (String::new(), String::new(), String::new());
        if let Some(obj) = inst.driver_config.as_object() {
            for (k, v) in obj {
                match k.as_str() {
                    "vstring_package" => vs = v.as_str().unwrap_or("").to_string(),
                    "table_package" => tb = v.as_str().unwrap_or("").to_string(),
                    "static_package" => st = v.as_str().unwrap_or("").to_string(),
                    _ => { self.extra_driver_config.insert(k.clone(), v.clone()); }
                }
            }
        }
        set_ed(&mut self.cfg_vstring_pkg, &vs);
        set_ed(&mut self.cfg_table_pkg, &tb);
        set_ed(&mut self.cfg_static_pkg, &st);
        let (lk, lp, ls) = split_local_probe_rule(inst.local_version_probe.as_ref());
        self.local_probe_kind = lk;
        set_ed(&mut self.local_probe_path, &lp);
        set_ed(&mut self.local_probe_selector, &ls);
        let (rk, ru, rs) = split_remote_probe_rule(
            inst.remote_version_probe.as_ref(),
            inst.remote_version_url.as_deref(),
            inst.remote_version_json_path.as_deref(),
        );
        self.remote_probe_kind = rk;
        set_ed(&mut self.remote_probe_url, &ru);
        set_ed(&mut self.remote_probe_selector, &rs);
        self.remote_probe_http.load_from_rule(inst.remote_version_probe.as_ref());
        self.probe_status = inst.detected_game_version.as_deref()
            .filter(|v| !v.trim().is_empty())
            .map(|v| (true, format!("Build {v}")));
        if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(inst) {
            self.retain_extra_top_fields(&map);
        }
        self.sync_form_to_json();
    }

    pub fn build_json_object(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut obj = serde_json::Map::new();
        let name = self.display_name.text.trim();
        let raw_id = self.id.text.trim();
        let id_val = if !raw_id.is_empty() {
            raw_id.to_string()
        } else if !name.is_empty() {
            local_repo::slugify_instance_id(name)
        } else {
            String::new()
        };
        obj.insert("id".into(), serde_json::Value::String(id_val));
        obj.insert("display_name".into(), serde_json::Value::String(name.to_string()));
        obj.insert("server".into(), serde_json::Value::String(self.server.text.trim().to_ascii_uppercase()));
        obj.insert("executable_name".into(), serde_json::Value::String(self.executable_name.text.trim().to_string()));
        obj.insert("data_dir_name".into(), serde_json::Value::String(self.data_dir_name.text.trim().to_string()));
        let gd = self.game_dir.text.trim();
        if !gd.is_empty() {
            obj.insert("game_dir".into(), serde_json::Value::String(gd.to_string()));
        }
        obj.insert("package_driver".into(), serde_json::Value::String(self.package_driver.clone()));
        obj.insert("engine".into(), serde_json::Value::String(self.engine.text.trim().to_string()));
        let pa = self.patcher_addon.text.trim();
        if self.package_driver == "addon" && !pa.is_empty() {
            obj.insert("patcher_addon".into(), serde_json::Value::String(pa.to_string()));
        }
        let src_l = self.source_lang.text.trim().to_ascii_lowercase();
        let tgt_l = self.target_lang.text.trim().to_ascii_lowercase();
        obj.insert("source_lang".into(), serde_json::Value::String(if src_l.is_empty() { "jp".into() } else { src_l }));
        obj.insert("target_lang".into(), serde_json::Value::String(if tgt_l.is_empty() { "th".into() } else { tgt_l }));

        let mut dcfg = self.extra_driver_config.clone();
        let vs = self.cfg_vstring_pkg.text.trim();
        let tb = self.cfg_table_pkg.text.trim();
        let st = self.cfg_static_pkg.text.trim();
        if !vs.is_empty() { dcfg.insert("vstring_package".into(), serde_json::Value::String(vs.to_string())); }
        if !tb.is_empty() { dcfg.insert("table_package".into(), serde_json::Value::String(tb.to_string())); }
        if !st.is_empty() { dcfg.insert("static_package".into(), serde_json::Value::String(st.to_string())); }
        if !dcfg.is_empty() {
            obj.insert("driver_config".into(), serde_json::Value::Object(dcfg));
        }
        if let Some(lp) = build_local_probe_rule(&self.local_probe_kind, &self.local_probe_path.text, &self.local_probe_selector.text) {
            if let Ok(v) = serde_json::to_value(&lp) {
                obj.insert("local_version_probe".into(), v);
            }
        }
        if let Some(rp) = build_remote_probe_rule(&self.remote_probe_kind, &self.remote_probe_url.text, &self.remote_probe_selector.text, &self.remote_probe_http) {
            if let Ok(v) = serde_json::to_value(&rp) {
                obj.insert("remote_version_probe".into(), v);
            }
        }

        for (k, v) in &self.extra_top_fields {
            if !obj.contains_key(k) {
                obj.insert(k.clone(), v.clone());
            }
        }
        obj
    }

    pub fn sync_form_to_json(&mut self) {
        let obj = self.build_json_object();
        if let Ok(pretty) = serde_json::to_string_pretty(&serde_json::Value::Object(obj)) {
            if self.raw_json.text != pretty {
                self.raw_json.replace_text(pretty);
            }
        }
        self.json_error = None;
        self.form_error = None;
    }

    pub fn sync_json_to_form(&mut self) {
        let parsed: serde_json::Value = match serde_json::from_str(&self.raw_json.text) {
            Ok(v) => v,
            Err(e) => {
                self.json_error = Some(e.to_string());
                return;
            }
        };
        let Some(obj) = parsed.as_object() else {
            self.json_error = Some("Root JSON value must be an object { ... }".into());
            return;
        };
        if let Some(dc) = obj.get("driver_config") {
            if !dc.is_object() && !dc.is_null() {
                self.json_error = Some("driver_config must be a JSON object or null".into());
                return;
            }
        }
        let merged = match Self::deserialize_merged_instance(obj) {
            Ok(g) => g,
            Err(e) => {
                self.json_error = Some(e);
                return;
            }
        };
        fn set_ed(ed: &mut TextEdit, v: &str) {
            if ed.text != v { ed.replace_text(v); }
        }
        let str_field = |k: &str| -> String {
            obj.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
        };
        set_ed(&mut self.display_name, &str_field("display_name"));
        set_ed(&mut self.id, &str_field("id"));
        set_ed(&mut self.server, &str_field("server"));
        set_ed(&mut self.executable_name, &str_field("executable_name"));
        set_ed(&mut self.data_dir_name, &str_field("data_dir_name"));
        set_ed(&mut self.game_dir, &str_field("game_dir"));
        let drv = str_field("package_driver");
        if !drv.trim().is_empty() {
            self.package_driver = drv;
        }
        set_ed(&mut self.engine, &str_field("engine"));
        set_ed(&mut self.patcher_addon, &str_field("patcher_addon"));
        set_ed(&mut self.source_lang, &str_field("source_lang"));
        set_ed(&mut self.target_lang, &str_field("target_lang"));

        self.extra_driver_config.clear();
        let (mut vs, mut tb, mut st) = (String::new(), String::new(), String::new());
        if let Some(dobj) = obj.get("driver_config").and_then(|v| v.as_object()) {
            for (k, v) in dobj {
                match k.as_str() {
                    "vstring_package" => vs = v.as_str().unwrap_or("").to_string(),
                    "table_package" => tb = v.as_str().unwrap_or("").to_string(),
                    "static_package" => st = v.as_str().unwrap_or("").to_string(),
                    _ => { self.extra_driver_config.insert(k.clone(), v.clone()); }
                }
            }
        }
        set_ed(&mut self.cfg_vstring_pkg, &vs);
        set_ed(&mut self.cfg_table_pkg, &tb);
        set_ed(&mut self.cfg_static_pkg, &st);
        let (lk, lp, ls) = split_local_probe_rule(merged.local_version_probe.as_ref());
        self.local_probe_kind = lk;
        set_ed(&mut self.local_probe_path, &lp);
        set_ed(&mut self.local_probe_selector, &ls);
        let (rk, ru, rs) = split_remote_probe_rule(
            merged.remote_version_probe.as_ref(),
            merged.remote_version_url.as_deref(),
            merged.remote_version_json_path.as_deref(),
        );
        self.remote_probe_kind = rk;
        set_ed(&mut self.remote_probe_url, &ru);
        set_ed(&mut self.remote_probe_selector, &rs);
        self.remote_probe_http.load_from_rule(merged.remote_version_probe.as_ref());

        self.retain_extra_top_fields(obj);
        self.json_error = None;
        self.form_error = None;
    }

    fn deserialize_merged_instance(obj: &serde_json::Map<String, serde_json::Value>) -> Result<GameInstance, String> {
        let mut base = serde_json::to_value(GameInstance::new_generic_template())
            .map_err(|e| e.to_string())?;
        let base_map = base.as_object_mut().ok_or_else(|| "Template must be a JSON object".to_string())?;
        for (k, v) in obj {
            base_map.insert(k.clone(), v.clone());
        }
        serde_json::from_value::<GameInstance>(base).map_err(|e| e.to_string())
    }

    pub fn to_game_instance(&self, existing: &[GameInstance]) -> Result<GameInstance, String> {
        if let Some(ref e) = self.json_error {
            return Err(format!("Invalid JSON: {e}"));
        }
        let parsed: serde_json::Value = serde_json::from_str(&self.raw_json.text)
            .map_err(|e| format!("Invalid JSON: {e}"))?;
        let obj = parsed.as_object().ok_or_else(|| "Root JSON value must be an object".to_string())?;
        let mut inst = Self::deserialize_merged_instance(obj)?;
        let name = inst.display_name.trim().to_string();
        if name.is_empty() {
            return Err("Display Name cannot be empty".into());
        }
        inst.display_name = name.clone();
        let base_id = if inst.id.trim().is_empty() {
            local_repo::slugify_instance_id(&name)
        } else {
            local_repo::slugify_instance_id(&inst.id)
        };
        inst.id = local_repo::unique_instance_id(&base_id, existing);
        if inst.game_key.trim().is_empty() {
            inst.game_key = inst.id.clone();
        }
        inst.server = inst.server.trim().to_ascii_uppercase();
        if inst.source_lang.trim().is_empty() { inst.source_lang = "jp".into(); }
        if inst.target_lang.trim().is_empty() { inst.target_lang = "th".into(); }
        if inst.engine.trim().is_empty() { inst.engine = "Unity".into(); }
        if inst.package_driver.trim().is_empty() { inst.package_driver = "file_override".into(); }
        inst.table_driver = "none".into();
        if inst.game_dir.as_deref().is_some_and(|s| s.trim().is_empty()) {
            inst.game_dir = None;
        }
        if inst.data_dir_name.trim().is_empty()
            && !inst.executable_name.trim().is_empty()
            && inst.package_driver == "generic_unity"
        {
            let stem = inst.executable_name.trim().trim_end_matches(".exe").trim_end_matches(".EXE");
            if !stem.is_empty() {
                inst.data_dir_name = format!("{stem}_Data");
            }
        }
        security::validate_recipe_exe_names(&inst.executable_name, &inst.launcher_exe_name)?;
        inst.validate()?;
        for u in &inst.package_sources {
            security::validate_catalog_source_url(u)?;
        }
        Ok(inst)
    }
}

/// Tool Workspace Tab 1 — Instance Manager-inspired Target Selector + Dual-Pane IDE + Import/Export.
pub fn tool_target_tab(s: &AppState, addon: &AddonManifest, addon_idx: usize, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let sel_inst = s.effective_tool_instance();
    let sub = s.tool_target_subtab;

    let sub_btn = |key_id: &'static str, lbl: String, tab: ToolTargetSubTab| {
        browser_tab(key_id, "tool-target-sub", lbl, None, sub == tab, 34.0, &lt, k, move |st: &mut AppState| {
            st.tool_target_subtab = tab;
        })
    };

    let top_bar = glass_border(
        row().key("tool-target-subtabs").w_full().px(8.0).py(4.0).radius(lt.r_card).clip_rounded(lt.r_card).center_y().gap(6.0)
            .fill(lt.inset_bg)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(sub_btn("nav-tool-target-select", s.i18n.t("tool-target-select-tab"), ToolTargetSubTab::SelectInstance))
        .child(sub_btn("nav-tool-target-new", s.i18n.t("tool-target-new-tab"), ToolTargetSubTab::NewTarget))
        .child(sub_btn("nav-tool-target-io", s.i18n.t("tool-target-io-tab"), ToolTargetSubTab::ImportExport))
        .child(spacer())
        .child(
            Button::new(s.i18n.t("nav-new")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(|st: &mut AppState| if !st.busy { st.open_new_instance_page(); })
                .build(k).key("btn-tool-open-inst-mgr"),
        )
        .child(
            Button::new(s.i18n.t("tool-continue-pipeline")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                .state(if sel_inst.is_some() { State::Rest } else { State::Disabled })
                .on_press(move |st: &mut AppState| st.open_tool_workspace(addon_idx, ToolTab::Workbench))
                .build(k).key("btn-tool-continue"),
        );

    let pane = match sub {
        ToolTargetSubTab::SelectInstance => tool_target_select_pane(s, addon, &lt, k),
        ToolTargetSubTab::NewTarget => tool_target_ide_pane(s, addon, &lt, k),
        ToolTargetSubTab::ImportExport => tool_target_io_pane(s, sel_inst.as_ref(), &lt, k),
    };

    col().w_full().gap(12.0).transition(Transition::none())
        .child(top_bar)
        .child(pane)
}

fn matches_tool_filter(
    s: &AppState,
    addon: &AddonManifest,
    idx: usize,
    inst: &GameInstance,
    filter: ToolTargetFilter,
) -> bool {
    match filter {
        ToolTargetFilter::All => true,
        ToolTargetFilter::ReadyPatched => {
            let dir_ok = inst.saved_game_dir().filter(|p| p.is_dir()).is_some();
            let patched_or_found = s.hub_summaries.get(idx)
                .is_some_and(|h| h.active_lang.is_some() || h.game_found);
            dir_ok || patched_or_found
        }
        ToolTargetFilter::ToolkitCompatible => {
            if inst.is_launcher_only() {
                return false;
            }
            if inst.patcher_addon.as_deref().is_some_and(|pa| pa.eq_ignore_ascii_case(&addon.id)) {
                return true;
            }
            if addon.engines.is_empty() {
                return inst.supports_patching();
            }
            let eng = inst.engine.to_ascii_lowercase();
            let drv = inst.package_driver.to_ascii_lowercase();
            let dcfg_eng = inst.driver_config.get("engine")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            inst.is_addon_driver() || addon.engines.iter().any(|e| {
                let el = e.to_ascii_lowercase();
                el == "generic" || eng.contains(&el) || drv.contains(&el) || dcfg_eng.contains(&el)
            })
        }
        ToolTargetFilter::CustomLocal => {
            !inst.official || s.local_repos.iter().any(|r| r.name.eq_ignore_ascii_case(&inst.source_repo))
        }
    }
}

/// Tab 1 (`Select Instance`): Instance Manager-style left filter sidebar + right local installed rows only.
fn tool_target_select_pane(s: &AppState, addon: &AddonManifest, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let is_custom = s.tool_custom_game_dir.is_some();
    let q = s.tool_target_search.text.trim().to_ascii_lowercase();

    let filtered: Vec<(usize, &GameInstance)> = s.instances.iter().enumerate()
        .filter(|(idx, inst)| {
            matches_tool_filter(s, addon, *idx, inst, s.tool_target_filter)
                && (q.is_empty()
                    || inst.display_name.to_ascii_lowercase().contains(&q)
                    || inst.id.to_ascii_lowercase().contains(&q)
                    || inst.effective_server().to_ascii_lowercase().contains(&q)
                    || inst.executable_name.to_ascii_lowercase().contains(&q)
                    || inst.package_driver.to_ascii_lowercase().contains(&q)
                    || inst.engine.to_ascii_lowercase().contains(&q)
                    || inst.game_dir.as_deref().unwrap_or("").to_ascii_lowercase().contains(&q))
        })
        .collect();

    let filter_row = |key_id: &'static str, lbl: String, target: ToolTargetFilter| {
        let active = s.tool_target_filter == target;
        let bar = if active {
            el().key("tool-filter-active-bar").w(3.0).h(16.0).radius(999.0).fill(lt.accent_fg)
                .matched("tool-filter-pill").matched_in_place().matched_motion(motion::REFLOW)
        } else {
            el().w(3.0).h(16.0).fill(Color::TRANSPARENT)
        };
        row().key(key_id).w_full().h(32.0).pl(6.0).pr(10.0).radius(lt.r_control).center_y().gap(7.0)
            .fill(if active { Color::p3a(1.0, 1.0, 1.0, 0.04) } else { Color::TRANSPARENT })
            .hover_fill(if active { Color::p3a(1.0, 1.0, 1.0, 0.055) } else { c.hover })
            .motion(motion::SNAPPY).press_scale(0.985).focusable(true)
            .on_press(move |st: &mut AppState| st.tool_target_filter = target)
            .child(bar)
            .child(text(lbl).font(TextStyle { size: 12.0, weight: 600.0, ..k.ty.small_medium }).color(if active { c.text_base } else { c.text_muted }).grow(1.0).shrink().min_w(0.0).truncate())
    };

    let mut sidebar = glass_border(
        col().key("tool-target-sidebar").w(232.0).padding(10.0).radius(lt.r_card).gap(6.0)
            .fill(lt.inset_bg)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(
            input_box(
                "tool-target-search", &s.tool_target_search,
                TextStyle { size: 12.0, ..k.ty.text_small },
                s.i18n.t("cat-search-placeholder"), s.i18n.t("cat-search-placeholder"),
                32.0, 10.0, lt.r_control, c.bg_deep, k,
                |st: &mut AppState| &mut st.tool_target_search,
            ).w_full(),
        )
        .child(Divider::horizontal().build(k))
        .child(filter_row("tool-filter-all", s.i18n.t("tool-filter-all"), ToolTargetFilter::All))
        .child(filter_row("tool-filter-ready", s.i18n.t("tool-filter-ready"), ToolTargetFilter::ReadyPatched))
        .child(filter_row("tool-filter-toolkit", s.i18n.t("tool-filter-toolkit"), ToolTargetFilter::ToolkitCompatible))
        .child(filter_row("tool-filter-custom", s.i18n.t("tool-filter-custom"), ToolTargetFilter::CustomLocal))
        .child(Divider::horizontal().build(k))
        .child(
            text(s.i18n.tf("tool-target-count", &[
                ("shown", &filtered.len().to_string()),
                ("total", &s.instances.len().to_string()),
            ]))
                .font(k.ty.small).color(c.text_faint).px(6.0),
        );

    if is_custom && !s.instances.is_empty() {
        sidebar = sidebar.child(
            Button::new(s.i18n.t("tool-clear-custom")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(|st: &mut AppState| st.clear_tool_custom_target())
                .build(k).key("btn-tool-clear-path"),
        );
    }

    let mut list = col().key("tool-target-card").grow(1.0).shrink().min_w(0.0).gap(10.0);
    if s.instances.is_empty() {
        list = list.child(
            glass_border(
                row().w_full().padding(18.0).radius(lt.r_card).center_y().gap(12.0).fill(lt.inset_bg),
                s, 1.0, c.border_base, None,
            )
                .child(text(s.i18n.t("tool-no-instances")).font(k.ty.small).color(c.text_muted).grow(1.0).shrink().min_w(0.0))
                .child(
                    Button::new(s.i18n.t("tool-target-new-tab")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| st.tool_target_subtab = ToolTargetSubTab::NewTarget)
                        .build(k).key("btn-tool-goto-new"),
                ),
        );
    } else if filtered.is_empty() {
        list = list.child(
            glass_border(
                row().w_full().padding(18.0).radius(lt.r_card).center_y().gap(12.0).fill(lt.inset_bg),
                s, 1.0, c.border_base, None,
            )
                .child(text(s.i18n.t("new-empty")).font(k.ty.small).color(c.text_muted).grow(1.0).shrink().min_w(0.0))
                .child(
                    Button::new(s.i18n.t("tool-target-reset-filter")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| {
                            st.tool_target_filter = ToolTargetFilter::All;
                            st.tool_target_search.replace_text("");
                        })
                        .build(k).key("btn-tool-reset-filter"),
                ),
        );
    } else {
        for (ii, inst) in filtered {
            let active = !is_custom && ii == s.tool_instance_idx;
            let icon_img = s.icon_for(&inst.id);
            let srv = inst.effective_server();
            let gdir_ok = inst.saved_game_dir().filter(|p| p.is_dir()).is_some();
            let dir_txt = inst.saved_game_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| s.i18n.t("hub-warn-no-path"));
            let exe_txt = if inst.executable_name.trim().is_empty() { "-" } else { inst.executable_name.as_str() };
            let subtitle = format!("{srv} · {exe_txt} · {dir_txt}");
            let patched_lang = s.hub_summaries.get(ii).and_then(|h| h.active_lang.clone());
            let driver_lbl = if !inst.engine.trim().is_empty() && !inst.engine.eq_ignore_ascii_case(&inst.package_driver) {
                format!("{} · {}", inst.package_driver, inst.engine)
            } else {
                inst.package_driver.clone()
            };

            let mut title_line = row().w_full().center_y().gap(6.0)
                .child(text(inst.display_name.clone()).font(k.ty.text_small_medium).color(if active { lt.accent_fg } else { c.text_base }).shrink().min_w(0.0).truncate());
            if !srv.is_empty() && !inst.display_name.to_ascii_uppercase().contains(&format!("({srv})")) {
                title_line = title_line.child(
                    row().px(5.0).h(17.0).center().radius(lt.r_chip).fill(c.layer_03).border(1.0, c.border_muted)
                        .child(text(srv.clone()).font(TextStyle { size: 9.5, weight: 700.0, ..k.ty.small_medium }).color(c.text_muted)),
                );
            }
            title_line = title_line.child(
                row().px(6.0).h(17.0).center().radius(lt.r_chip)
                    .fill(if active { lt.accent_bg } else { c.layer_02 })
                    .border(1.0, if active { lt.accent_border } else { c.border_muted })
                    .child(text(driver_lbl).font(TextStyle { size: 9.5, weight: 600.0, ..type_::BODY.mono() }).color(if active { lt.accent_fg } else { c.text_muted })),
            );
            if let Some(pl) = patched_lang {
                title_line = title_line.child(
                    row().px(6.0).h(17.0).center().radius(lt.r_chip).fill(c.success.bg).border(1.0, c.success.border)
                        .child(text(pl.to_ascii_uppercase()).font(TextStyle { size: 9.5, weight: 700.0, ..k.ty.small_medium }).color(c.success.fg)),
                );
            }

            let sel_btn = Button::new(if active { s.i18n.t("tool-target-selected-btn") } else { s.i18n.t("tool-target-select-btn") })
                .variant(if active { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(move |st: &mut AppState| if !st.busy { st.select_tool_instance(ii); })
                .build(k).key(format!("btn-tool-inst-sel-{ii}"));

            let card = glass_border(
                row().key(format!("btn-tool-inst-opt-{ii}")).w_full().padding(12.0).radius(lt.r_card).clip_rounded(lt.r_card).center_y().gap(12.0)
                    .fill(if active { lt.accent_bg } else { lt.inset_bg }),
                s, if active { 1.5 } else { 1.0 },
                if active { lt.accent_border } else { c.border_base },
                if active { Some(lt.accent_border) } else { None },
            )
                .hover_border(lt.accent_border)
                .motion(motion::SNAPPY).press_scale(0.99).focusable(!s.busy)
                .on_press(move |st: &mut AppState| if !st.busy { st.select_tool_instance(ii); })
                .child(
                    col().size(44.0, 44.0).radius(lt.r_control).clip_rounded(lt.r_control)
                        .fill(c.bg_deep).border(1.0, if active { lt.accent_border } else { c.border_muted })
                        .child(el().absolute(0.0, 0.0).w_full().h_full().pixels_fit(icon_img.pixels(), SurfaceFit::Fill)),
                )
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(3.0)
                        .child(title_line)
                        .child(text(subtitle).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(if gdir_ok { c.text_muted } else { c.warning.fg }).w_full().truncate()),
                )
                .child(sel_btn);

            list = list.child(card);
        }
    }

    row().w_full().gap(14.0).transition(Transition::none())
        .child(sidebar)
        .child(list)
}

#[allow(clippy::too_many_arguments)]
fn ide_input_box<F: for<'a> Fn(&'a mut AppState) -> &'a mut rune::TextEdit + 'static>(
    key: &'static str,
    edit: &rune::TextEdit,
    style: TextStyle,
    label: impl Into<String>,
    placeholder: impl Into<String>,
    radius: f32,
    k: &Kit,
    on_edit: F,
) -> El {
    let c = &k.c;
    row()
        .h(30.0).px(9.0).center_y().radius(radius).clip_rounded(radius)
        .fill(c.bg_deep).border(1.0, c.border_base)
        .child(
            rune::text_input(edit, style)
                .key(key)
                .single_line()
                .label(label.into())
                .placeholder(placeholder.into(), c.text_faint)
                .color(c.text_base)
                .grow(1.0).shrink().min_w(0.0)
                .on_edit(on_edit)
                .on_input_change(|st: &mut AppState, _| st.tool_target_draft.sync_form_to_json()),
        )
}

fn localize_ide_error(i18n: &crate::i18n::I18n, raw: &str) -> String {
    if raw.starts_with("Root JSON value must be an object") {
        i18n.t("tool-ide-err-root-object")
    } else if raw == "driver_config must be a JSON object or null" {
        i18n.t("tool-ide-err-driver-cfg")
    } else if raw == "Display Name cannot be empty" {
        i18n.t("tool-ide-err-empty-name")
    } else if let Some(detail) = raw.strip_prefix("Invalid JSON: ") {
        i18n.tf("tool-ide-err-invalid-json", &[("detail", detail)])
    } else {
        raw.to_string()
    }
}

/// Tab 2 (`New Target`): VS Code IDE-style Dual Pane (Structured Form + Live Bidirectionally Synced Raw JSON).
fn tool_target_ide_pane(s: &AppState, addon: &AddonManifest, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let d = &s.tool_target_draft;
    let mode = s.tool_target_editor_mode;
    let json_ok = d.json_error.is_none();
    let can_create = !s.busy && json_ok && !d.display_name.text.trim().is_empty();

    let mode_btn = |key_id: &'static str, lbl: String, target: ToolTargetEditorMode| {
        Button::new(lbl)
            .variant(if mode == target { ButtonVariant::Contrast } else { ButtonVariant::Outline })
            .control_size(ControlSize::Small)
            .on_press(move |st: &mut AppState| st.tool_target_editor_mode = target)
            .build(k).key(key_id)
    };

    let status_role = if json_ok { c.success } else { c.danger };
    let status_lbl = match &d.json_error {
        None => s.i18n.t("tool-ide-json-valid"),
        Some(err) => format!("{}: {}", s.i18n.t("tool-ide-json-invalid"), localize_ide_error(&s.i18n, err)),
    };

    let toolbar = glass_border(
        row().key("tool-ide-toolbar").w_full().px(10.0).py(7.0).radius(lt.r_card).center_y().gap(8.0).flex_wrap()
            .fill(lt.inset_bg).transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(
            row().center_y().gap(4.0)
                .child(mode_btn("btn-tool-ide-split", s.i18n.t("tool-ide-mode-split"), ToolTargetEditorMode::Split))
                .child(mode_btn("btn-tool-ide-form", s.i18n.t("tool-ide-mode-form"), ToolTargetEditorMode::Form))
                .child(mode_btn("btn-tool-ide-json", s.i18n.t("tool-ide-mode-json"), ToolTargetEditorMode::RawJson)),
        )
        .child(
            row().key("tool-ide-json-badge").px(8.0).h(24.0).radius(999.0).center_y().gap(5.0).shrink().min_w(0.0).max_w(360.0)
                .fill(status_role.bg).border(1.0, status_role.border)
                .child(el().w(6.0).h(6.0).radius(999.0).fill(status_role.fg))
                .child(text(status_lbl).font(TextStyle { size: 10.5, weight: 600.0, ..type_::BODY.mono() }).color(status_role.fg).shrink().min_w(0.0).truncate()),
        )
        .child(spacer())
        .child(
            Button::new(s.i18n.t("con-clear")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(|st: &mut AppState| st.tool_target_draft.reset())
                .build(k).key("btn-tool-ide-reset"),
        )
        .child(
            Button::new(s.i18n.t("tool-ide-create-btn")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                .state(if can_create { State::Rest } else { State::Disabled })
                .on_press(|st: &mut AppState| st.commit_tool_new_target())
                .build(k).key("btn-tool-create-target"),
        );

    let field_row = |lbl: String, field: El| {
        col().w_full().gap(4.0)
            .child(text(lbl).font(TextStyle { size: 10.5, weight: 600.0, ..k.ty.small_medium }).color(c.text_muted))
            .child(field)
    };

    let drv = d.package_driver.as_str();
    let drv_chip = |key_id: &'static str, lbl: String, val: &'static str| {
        let on = drv.eq_ignore_ascii_case(val);
        Button::new(lbl)
            .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
            .control_size(ControlSize::Small)
            .on_press(move |st: &mut AppState| st.tool_target_draft.set_driver(val))
            .build(k).key(key_id)
    };

    let mut form_fields = col().w_full().gap(9.0)
        .child(
            row().w_full().gap(8.0)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).child(field_row(
                        s.i18n.t("tool-ide-field-name"),
                        ide_input_box(
                            "tool-ide-name", &d.display_name,
                            TextStyle { size: 12.0, ..k.ty.text_small },
                            s.i18n.t("tool-ide-field-name"), s.i18n.t("cat-create-name-placeholder"),
                            lt.r_control, k, |st| &mut st.tool_target_draft.display_name,
                        ).w_full(),
                    )),
                )
                .child(
                    col().w(165.0).shrink().child(field_row(
                        s.i18n.t("tool-ide-field-id"),
                        ide_input_box(
                            "tool-ide-id", &d.id,
                            TextStyle { size: 11.5, ..type_::BODY.mono() },
                            s.i18n.t("tool-ide-field-id"), s.i18n.t("tool-ide-id-ph"),
                            lt.r_control, k, |st| &mut st.tool_target_draft.id,
                        ).w_full(),
                    )),
                ),
        )
        .child(
            row().w_full().gap(8.0)
                .child(
                    col().w(110.0).shrink().child(field_row(
                        s.i18n.t("tool-ide-field-server"),
                        ide_input_box(
                            "tool-ide-server", &d.server,
                            TextStyle { size: 11.5, ..type_::BODY.mono() },
                            s.i18n.t("tool-ide-field-server"), "JP / GLOBAL",
                            lt.r_control, k, |st| &mut st.tool_target_draft.server,
                        ).w_full(),
                    )),
                )
                .child(
                    col().grow(1.0).shrink().min_w(0.0).child(field_row(
                        s.i18n.t("tool-ide-field-exe"),
                        row().w_full().center_y().gap(6.0)
                            .child(
                                ide_input_box(
                                    "tool-ide-exe", &d.executable_name,
                                    TextStyle { size: 11.5, ..type_::BODY.mono() },
                                    s.i18n.t("tool-ide-field-exe"), "Game.exe",
                                    lt.r_control, k, |st| &mut st.tool_target_draft.executable_name,
                                ).grow(1.0).shrink(),
                            )
                            .child(
                                Button::new(s.i18n.t("set-browse")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                                    .state(if s.busy { State::Disabled } else { State::Rest })
                                    .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::BrowseToolGameExe))
                                    .build(k).key("btn-tool-browse-exe"),
                            ),
                    )),
                )
                .child(
                    col().grow(1.0).shrink().min_w(0.0).child(field_row(
                        s.i18n.t("tool-ide-field-datadir"),
                        ide_input_box(
                            "tool-ide-datadir", &d.data_dir_name,
                            TextStyle { size: 11.5, ..type_::BODY.mono() },
                            s.i18n.t("tool-ide-field-datadir"), "Game_Data",
                            lt.r_control, k, |st| &mut st.tool_target_draft.data_dir_name,
                        ).w_full(),
                    )),
                ),
        )
        .child(field_row(
            s.i18n.t("crt-field-folder"),
            row().w_full().center_y().gap(6.0)
                .child(
                    ide_input_box(
                        "tool-ide-gamedir", &d.game_dir,
                        TextStyle { size: 11.5, ..type_::BODY.mono() },
                        s.i18n.t("crt-field-folder"), s.i18n.t("crt-path-unset"),
                        lt.r_control, k, |st| &mut st.tool_target_draft.game_dir,
                    ).grow(1.0).shrink(),
                )
                .child(
                    Button::new(s.i18n.t("set-browse")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::BrowseToolGameDir))
                        .build(k).key("btn-tool-browse-dir"),
                ),
        ))
        .child(field_row(
            s.i18n.t("tool-ide-field-driver"),
            col().w_full().gap(6.0)
                .child(
                    row().w_full().center_y().gap(5.0).flex_wrap()
                        .child(drv_chip("btn-ide-drv-addon", s.i18n.t("tool-drv-addon"), "addon"))
                        .child(drv_chip("btn-ide-drv-override", s.i18n.t("tool-drv-override"), "file_override"))
                        .child(drv_chip("btn-ide-drv-unity", s.i18n.t("tool-drv-unity"), "generic_unity"))
                        .child(drv_chip("btn-ide-drv-launcher", s.i18n.t("tool-drv-launcher"), "launcher_only")),
                )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(
                            ide_input_box(
                                "tool-ide-engine", &d.engine,
                                TextStyle { size: 11.5, ..type_::BODY.mono() },
                                s.i18n.t("crt-engine-label"), "Unity / generic",
                                lt.r_control, k, |st| &mut st.tool_target_draft.engine,
                            ).grow(1.0).shrink(),
                        )
                        .child(
                            ide_input_box(
                                "tool-ide-patcher-addon", &d.patcher_addon,
                                TextStyle { size: 11.5, ..type_::BODY.mono() },
                                s.i18n.t("crt-field-patcher-addon"), addon.id.as_str(),
                                lt.r_control, k, |st| &mut st.tool_target_draft.patcher_addon,
                            ).grow(1.0).shrink(),
                        ),
                ),
        ))
        .child(field_row(
            s.i18n.t("crt-field-langs"),
            row().w_full().center_y().gap(8.0)
                .child(
                    ide_input_box(
                        "tool-ide-src-lang", &d.source_lang,
                        TextStyle { size: 11.5, ..type_::BODY.mono() },
                        s.i18n.t("crt-src-lang-label"), "jp",
                        lt.r_control, k, |st| &mut st.tool_target_draft.source_lang,
                    ).grow(1.0).shrink(),
                )
                .child(text("->").font(k.ty.small_medium).color(c.text_muted))
                .child(
                    ide_input_box(
                        "tool-ide-tgt-lang", &d.target_lang,
                        TextStyle { size: 11.5, ..type_::BODY.mono() },
                        s.i18n.t("crt-tgt-lang-label"), "th",
                        lt.r_control, k, |st| &mut st.tool_target_draft.target_lang,
                    ).grow(1.0).shrink(),
                ),
        ))
        .child(field_row(
            s.i18n.t("tool-ide-field-driver-cfg"),
            row().w_full().gap(6.0)
                .child(
                    ide_input_box(
                        "tool-ide-cfg-vstring", &d.cfg_vstring_pkg,
                        TextStyle { size: 11.0, ..type_::BODY.mono() },
                        "vstring_package", "vstring_package",
                        lt.r_control, k, |st| &mut st.tool_target_draft.cfg_vstring_pkg,
                    ).grow(1.0).shrink(),
                )
                .child(
                    ide_input_box(
                        "tool-ide-cfg-table", &d.cfg_table_pkg,
                        TextStyle { size: 11.0, ..type_::BODY.mono() },
                        "table_package", "table_package",
                        lt.r_control, k, |st| &mut st.tool_target_draft.cfg_table_pkg,
                    ).grow(1.0).shrink(),
                )
                .child(
                    ide_input_box(
                        "tool-ide-cfg-static", &d.cfg_static_pkg,
                        TextStyle { size: 11.0, ..type_::BODY.mono() },
                        "static_package", "static_package",
                        lt.r_control, k, |st| &mut st.tool_target_draft.cfg_static_pkg,
                    ).grow(1.0).shrink(),
                ),
        ));

    // Local Version Probe + Live Test / Auto-Detect
    let mut lp_chips = row().w_full().center_y().gap(5.0).flex_wrap();
    for (val, lbl_key) in LOCAL_PROBE_KINDS {
        let on = d.local_probe_kind.eq_ignore_ascii_case(val);
        let v_str = *val;
        lp_chips = lp_chips.child(
            Button::new(s.i18n.t(lbl_key))
                .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| st.tool_target_draft.set_local_probe_kind(v_str))
                .build(k).key(format!("btn-tool-ide-lprobe-{val}")),
        );
    }
    lp_chips = lp_chips.child(
        Button::new(s.i18n.t("crt-probe-test-btn"))
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .state(if s.busy { State::Disabled } else { State::Rest })
            .on_press(|st: &mut AppState| st.probe_tool_draft_version())
            .build(k).key("btn-tool-ide-probe-test"),
    );
    let mut lp_box = col().w_full().gap(6.0).child(lp_chips);
    match d.local_probe_kind.as_str() {
        "json_file" => {
            lp_box = lp_box.child(
                row().w_full().gap(6.0)
                    .child(ide_input_box("tool-ide-lprobe-path", &d.local_probe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), lt.r_control, k, |st| &mut st.tool_target_draft.local_probe_path).grow(1.0).shrink())
                    .child(ide_input_box("tool-ide-lprobe-sel", &d.local_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-pointer-ph"), s.i18n.t("crt-probe-pointer-ph"), lt.r_control, k, |st| &mut st.tool_target_draft.local_probe_selector).grow(1.0).shrink()),
            ).child(text(s.i18n.t("crt-probe-roots-hint")).font(TextStyle { size: 10.0, ..type_::BODY.mono() }).color(c.text_faint).wrap().w_full());
        }
        "regex_file" => {
            lp_box = lp_box.child(
                row().w_full().gap(6.0)
                    .child(ide_input_box("tool-ide-lprobe-path", &d.local_probe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), lt.r_control, k, |st| &mut st.tool_target_draft.local_probe_path).grow(1.0).shrink())
                    .child(ide_input_box("tool-ide-lprobe-sel", &d.local_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-pattern-ph"), s.i18n.t("crt-probe-pattern-ph"), lt.r_control, k, |st| &mut st.tool_target_draft.local_probe_selector).grow(1.0).shrink()),
            ).child(text(s.i18n.t("crt-probe-roots-hint")).font(TextStyle { size: 10.0, ..type_::BODY.mono() }).color(c.text_faint).wrap().w_full());
        }
        "pe_version" | "file_sha256" => {
            lp_box = lp_box.child(
                ide_input_box("tool-ide-lprobe-path", &d.local_probe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), lt.r_control, k, |st| &mut st.tool_target_draft.local_probe_path).w_full(),
            );
        }
        "static" => {
            lp_box = lp_box.child(
                ide_input_box("tool-ide-lprobe-sel", &d.local_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-value-ph"), s.i18n.t("crt-probe-value-ph"), lt.r_control, k, |st| &mut st.tool_target_draft.local_probe_selector).w_full(),
            );
        }
        "steam_acf" => {
            lp_box = lp_box.child(
                ide_input_box("tool-ide-lprobe-sel", &d.local_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-appid-ph"), s.i18n.t("crt-probe-appid-ph"), lt.r_control, k, |st| &mut st.tool_target_draft.local_probe_selector).w_full(),
            );
        }
        _ => {}
    }
    if let Some((ok, ref msg)) = d.probe_status {
        let role = if ok { c.success } else { c.warning };
        lp_box = lp_box.child(
            row().key("tool-ide-probe-status").w_full().px(8.0).py(5.0).radius(lt.r_control)
                .fill(role.bg).border(1.0, role.border)
                .child(text(msg.clone()).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(role.fg).w_full().truncate()),
        );
    }

    // Server / Upstream Check
    let mut rp_chips = row().w_full().center_y().gap(5.0).flex_wrap();
    for (val, lbl_key) in REMOTE_PROBE_KINDS {
        let on = d.remote_probe_kind.eq_ignore_ascii_case(val);
        let v_str = *val;
        rp_chips = rp_chips.child(
            Button::new(s.i18n.t(lbl_key))
                .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small)
                .on_press(move |st: &mut AppState| st.tool_target_draft.set_remote_probe_kind(v_str))
                .build(k).key(format!("btn-tool-ide-rprobe-{val}")),
        );
    }
    let mut rp_box = col().w_full().gap(6.0).child(rp_chips);
    if !matches!(d.remote_probe_kind.as_str(), "offline" | "none" | "") {
        let (target_ph, sel_ph) = remote_probe_placeholders(&s.i18n, &d.remote_probe_kind);
        rp_box = rp_box.child(
            row().w_full().gap(6.0)
                .child(ide_input_box("tool-ide-rprobe-url", &d.remote_probe_url, TextStyle { size: 11.0, ..type_::BODY.mono() }, target_ph.clone(), target_ph, lt.r_control, k, |st| &mut st.tool_target_draft.remote_probe_url).grow(1.0).shrink().min_w(0.0))
                .child(ide_input_box("tool-ide-rprobe-sel", &d.remote_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, sel_ph.clone(), sel_ph, lt.r_control, k, |st| &mut st.tool_target_draft.remote_probe_selector).grow(1.0).shrink().min_w(0.0)),
        );
        if let Some(extra) = remote_probe_extra_ui(s, k, lt, &d.remote_probe_kind, &d.remote_probe_http, RemoteProbeUiTarget::ToolIde, c.layer_01) {
            rp_box = rp_box.child(extra);
        }
    }
    form_fields = form_fields
        .child(field_row(s.i18n.t("crt-field-local-probe"), lp_box))
        .child(field_row(s.i18n.t("crt-field-remote-probe"), rp_box));

    if let Some(ref ferr) = d.form_error {
        form_fields = form_fields.child(
            row().key("tool-ide-form-error").w_full().px(10.0).py(7.0).radius(lt.r_control)
                .fill(c.danger.bg).border(1.0, c.danger.border)
                .child(text(localize_ide_error(&s.i18n, ferr)).font(k.ty.small_medium).color(c.danger.fg).wrap().w_full()),
        );
    }

    let form_pane = glass_border(
        col().key("tool-ide-form-pane").grow(1.0).shrink().min_w(0.0).padding(14.0).radius(lt.r_card).gap(10.0)
            .fill(lt.inset_bg).transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(text(s.i18n.t("tool-ide-form-title")).font(k.ty.text_small_medium).color(c.text_base))
        .child(Divider::horizontal().build(k))
        .child(form_fields);

    let line_cnt = d.raw_json.text.lines().count().max(1);
    let mut json_pane = glass_border(
        col().key("tool-ide-json-pane").grow(1.0).shrink().min_w(0.0).padding(12.0).radius(lt.r_card).gap(8.0)
            .fill(Color::p3a(0.045, 0.052, 0.075, 0.96)).transition(Transition::none()),
        s, 1.0, if json_ok { c.border_base } else { c.danger.border }, None,
    )
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(s.i18n.t("tool-ide-json-title")).font(TextStyle { size: 12.0, weight: 600.0, ..type_::BODY.mono() }).color(c.text_base))
                .child(spacer())
                .child(text(s.i18n.tf("tool-ide-lines", &[("count", &line_cnt.to_string())])).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(c.text_faint)),
        )
        .child(
            col().key("tool-ide-json-scroll").w_full().min_h(360.0).max_h(520.0).padding(10.0).radius(lt.r_control)
                .fill(Color::p3a(0.025, 0.030, 0.045, 0.98))
                .border(1.0, if json_ok { c.border_muted } else { c.danger.border })
                .scroll(ScrollSpec { stick_bottom: false })
                .child(
                    rune::text_input(&d.raw_json, TextStyle { size: 12.0, ..type_::BODY.mono() })
                        .key("tool-ide-raw-json")
                        .label(s.i18n.t("tool-ide-json-title"))
                        .placeholder("{ }", c.text_faint)
                        .color(c.text_base)
                        .line_home_end(true)
                        .reveal_caret_on_focus(true)
                        .w_full().min_h(330.0)
                        .on_edit(|st: &mut AppState| &mut st.tool_target_draft.raw_json)
                        .on_input_change(|st: &mut AppState, _| st.tool_target_draft.sync_json_to_form())
                        .on_submit(|st: &mut AppState, _| {
                            st.tool_target_draft.raw_json.insert("\n");
                            st.tool_target_draft.sync_json_to_form();
                        }),
                ),
        );

    if let Some(ref err) = d.json_error {
        json_pane = json_pane.child(
            row().key("tool-ide-json-error").w_full().px(10.0).py(6.0).radius(lt.r_control)
                .fill(c.danger.bg).border(1.0, c.danger.border)
                .child(text(localize_ide_error(&s.i18n, err)).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.danger.fg).wrap().w_full()),
        );
    }

    let body = match mode {
        ToolTargetEditorMode::Split => row().key("tool-target-card").w_full().gap(12.0).transition(Transition::none())
            .child(form_pane)
            .child(json_pane),
        ToolTargetEditorMode::Form => col().key("tool-target-card").w_full().transition(Transition::none())
            .child(form_pane),
        ToolTargetEditorMode::RawJson => col().key("tool-target-card").w_full().transition(Transition::none())
            .child(json_pane),
    };

    col().w_full().gap(10.0).transition(Transition::none())
        .child(toolbar)
        .child(body)
}

/// Tab 3 (`Import / Export`): Clean two-card layout reusing existing `AppState` / `WorkerAction` handlers.
fn tool_target_io_pane(
    s: &AppState,
    sel_inst: Option<&GameInstance>,
    lt: &LiveTheme,
    k: &Kit,
) -> El {
    let c = &k.c;
    let can_export = !s.busy && sel_inst.is_some();

    let import_card = glass_border(
        col().key("tool-io-import-card").grow(1.0).shrink().min_w(0.0).padding(16.0).radius(lt.r_card).gap(12.0)
            .fill(lt.inset_bg).transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(text(s.i18n.t("tool-io-import-title")).font(k.ty.text_small_medium).color(c.text_base))
        .child(text(s.i18n.t("tool-io-import-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full())
        .child(Divider::horizontal().build(k))
        .child(
            col().w_full().gap(8.0)
                .child(
                    Button::new(s.i18n.t("tool-io-scan-folder")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::InspectGameFolder))
                        .build(k).key("btn-tool-io-scan"),
                )
                .child(
                    Button::new(s.i18n.t("tool-io-import-json")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::InspectInstanceRecipe))
                        .build(k).key("btn-tool-io-import-json"),
                )
                .child(
                    Button::new(s.i18n.t("tool-io-import-zip")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger_for_tool_unbound(WorkerAction::ImportPack))
                        .build(k).key("btn-tool-io-import-zip"),
                ),
        );

    let target_summary = if let Some(inst) = sel_inst {
        row().w_full().px(10.0).py(8.0).radius(lt.r_control).center_y().gap(8.0)
            .fill(c.bg_deep).border(1.0, lt.accent_border)
            .child(
                col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                    .child(text(inst_display_label(inst)).font(k.ty.small_medium).color(c.text_base).w_full().truncate())
                    .child(text(format!("{} · {}", inst.id, inst.package_driver)).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(c.text_muted).w_full().truncate()),
            )
    } else {
        row().w_full().px(10.0).py(8.0).radius(lt.r_control).fill(c.bg_deep).border(1.0, c.border_muted)
            .child(text(s.i18n.t("tool-io-no-target")).font(k.ty.small).color(c.text_muted).wrap().w_full())
    };

    let export_card = glass_border(
        col().key("tool-io-export-card").grow(1.0).shrink().min_w(0.0).padding(16.0).radius(lt.r_card).gap(12.0)
            .fill(lt.inset_bg).transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(text(s.i18n.t("tool-io-export-title")).font(k.ty.text_small_medium).color(c.text_base))
        .child(text(s.i18n.t("tool-io-export-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full())
        .child(Divider::horizontal().build(k))
        .child(target_summary)
        .child(
            col().w_full().gap(8.0)
                .child(
                    Button::new(s.i18n.t("tool-io-export-json")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                        .state(if can_export { State::Rest } else { State::Disabled })
                        .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::ExportInstanceRecipe))
                        .build(k).key("btn-tool-io-export-json"),
                )
                .child(
                    Button::new(s.i18n.t("tool-io-export-zip")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
                        .state(if can_export { State::Rest } else { State::Disabled })
                        .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::ExportWorkspaceZip))
                        .build(k).key("btn-tool-io-export-zip"),
                ),
        );

    row().key("tool-target-card").w_full().gap(14.0).transition(Transition::none())
        .child(import_card)
        .child(export_card)
}

#[cfg(test)]
mod tests {
    use super::ToolTargetDraft;
    use crate::instance::GameInstance;

    #[test]
    fn load_from_instance_preserves_all_non_form_metadata() {
        let mut inst = GameInstance::new_generic_template();
        inst.id = "azur-test".into();
        inst.display_name = "Azur Test".into();
        inst.official = true;
        inst.pack_version = "2.4.0".into();
        inst.channel_url = Some("https://example.com/channel.json".into());
        inst.launch_mode = "game".into();
        inst.remote_version_url = Some("https://example.com/version.json".into());
        inst.cover_file = Some("cover.png".into());
        inst.icon_file = Some("icon.png".into());
        inst.dependencies = vec!["dep-a".into()];
        inst.backup_dir = "custom_backup".into();
        inst.package_sources = vec!["https://example.com/registry.json".into()];

        let mut draft = ToolTargetDraft::new();
        draft.load_from_instance(&inst);
        let saved = draft.to_game_instance(&[]).expect("roundtrip instance");
        assert!(saved.official);
        assert_eq!(saved.pack_version, "2.4.0");
        assert_eq!(saved.channel_url.as_deref(), Some("https://example.com/channel.json"));
        assert_eq!(saved.launch_mode, "game");
        assert_eq!(saved.remote_version_url.as_deref(), Some("https://example.com/version.json"));
        assert_eq!(saved.cover_file.as_deref(), Some("cover.png"));
        assert_eq!(saved.icon_file.as_deref(), Some("icon.png"));
        assert_eq!(saved.dependencies, vec!["dep-a".to_string()]);
        assert_eq!(saved.backup_dir, "custom_backup");
        assert_eq!(saved.package_sources, vec!["https://example.com/registry.json".to_string()]);
    }
}
