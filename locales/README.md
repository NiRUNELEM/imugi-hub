# Localization (Mozilla Fluent `.ftl` Standard)

This application follows the **Mozilla Firefox / Fluent L10n** design:
- Source code (`src/**/*.rs`) contains **English only** for internal diagnostics/fallbacks and references UI text strictly by Fluent message IDs (`i18n.t("message-id")`).
- `locales/en-US/app.ftl` is the canonical fallback locale.
- Any missing key in another locale automatically falls back to `en-US` without crashing or breaking UI layout.

## Adding a New Language (Zero Code Changes)
1. Copy `locales/en-US/app.ftl` to `locales/<BCP-47-code>/app.ftl` (for example `locales/ja/app.ftl`, `locales/ko/app.ftl`, `locales/zh-CN/app.ftl`).
2. Update `locale-name` and `locale-short` at the top of the file.
3. Translate all values while keeping Fluent variables (`{$lang}`, `{$count}`, `{$ver}`, etc.) intact.
4. Restart the app — `src/i18n.rs` automatically discovers any new `locales/<code>/app.ftl` folder on disk and lists it in **Settings -> General -> Interface Language**.
