<div align="center">
  <img src="assets/icon.png" alt="Imugi Hub" width="76" />
  <h1>Imugi Hub</h1>
  <p>Generic game localization, backup, and add-on manager for Windows (x64).</p>
  <p>
    <a href="https://github.com/NiRUNELEM/imugi-hub/releases/latest">
      <img src="https://img.shields.io/github/v/release/NiRUNELEM/imugi-hub?label=Release&style=flat-square&cacheSeconds=300" alt="Latest Release" />
    </a>
  </p>
  <p>
    <strong>English</strong>
    &nbsp;|&nbsp;
    <a href="README.th.md">ภาษาไทย</a>
  </p>
  <p>
    <a href="https://github.com/NiRUNELEM/imugi-hub/releases/latest"><strong>Download</strong></a>
    &nbsp;&middot;&nbsp;
    <a href="https://github.com/NiRUNELEM/imugi-instances">Instances</a>
    &nbsp;&middot;&nbsp;
    <a href="https://github.com/NiRUNELEM/imugi-lang-packs">Language Packs</a>
    &nbsp;&middot;&nbsp;
    <a href="https://github.com/NiRUNELEM/imugi-addons">Add-ons</a>
    &nbsp;&middot;&nbsp;
    <a href="SECURITY.md">Security</a>
    &nbsp;&middot;&nbsp;
    <a href="LICENSE">MIT License</a>
  </p>
</div>

---

## Ecosystem

| Repository | Purpose |
| :--- | :--- |
| [NiRUNELEM/imugi-hub](https://github.com/NiRUNELEM/imugi-hub) | Generic Windows hub and [Releases](https://github.com/NiRUNELEM/imugi-hub/releases/latest) |
| [NiRUNELEM/imugi-instances](https://github.com/NiRUNELEM/imugi-instances) | Game instance recipes, region configs, and catalog metadata |
| [NiRUNELEM/imugi-lang-packs](https://github.com/NiRUNELEM/imugi-lang-packs) | Language pack channels and distributions |
| [NiRUNELEM/imugi-addons](https://github.com/NiRUNELEM/imugi-addons) | Engine-specific add-ons and patchers ([Imugi Toolkit](https://github.com/NiRUNELEM/imugi-addons/releases/latest)) |

## Features

- **Instances**: Manage multiple games and regions in one window via catalog recipes, folder scans, or manual setup
- **Backup & Restore**: Automatic original-file backups before patching, 1-click pack switching, running-game checks, and build-mismatch warnings
- **Engine Add-ons**: Delegates engine-specific patching to separate add-ons using a staging folder before writing to the game directory
- **Local Import & Online Sources**: Import `.imugi.zip`, `.zip`, or `.json` packs locally, or subscribe to `registry.json` URLs
- **Built-in App Updates**: Verifies release files before updating, with `Stable` and `Alpha` release channels
- **UI Languages**: Thai (`th`) and English (`en-US`)

### Optional Add-on ([Imugi Toolkit](https://github.com/NiRUNELEM/imugi-addons/releases/latest))

Installed automatically when needed, or managed from **Add-on Manager**. See [Imugi Add-ons](https://github.com/NiRUNELEM/imugi-addons) and [Architecture Notes](https://github.com/NiRUNELEM/imugi-addons/blob/alpha/docs/ARCHITECTURE.md) for CLI tools, build-time Thai shaping, and patching details.

## Quick Start

1. Download the `.exe` and `SHA256SUMS.txt` from [Releases](https://github.com/NiRUNELEM/imugi-hub/releases/latest).
2. Verify the checksum:
   ```powershell
   Get-FileHash .\imugi-hub-v*-windows-x64.exe -Algorithm SHA256
   ```
3. Run the `.exe`, add or scan a game instance, choose a language pack, and apply.

App data defaults to `%APPDATA%\ImugiHub` and can be moved in **Settings > Storage**.

## Build from Source

Requires Rust 1.80+ (`x86_64-pc-windows-msvc`): run `cargo test` and `cargo build --release` to produce `target\release\imugi-hub.exe`.

## Note

I built Imugi Hub for personal use with a narrow focus on localization, keeping changes to game files as minimal and reversible as possible while still leaving room for optional add-ons. Along the way, it has grown into an ongoing practice project for software architecture, ecosystem design, application security and Windows sandboxing, performance tuning, desktop UX/UI, and Rust GPU interface work.

## Disclaimer

Imugi Hub works only with legally installed game copies already owned by the user. This repository does not bundle game executables, game archives, decryption keys, or DLL/code-injection hooks. All game titles, trademarks, and artwork belong to their respective copyright holders.

## Security

See [SECURITY.md](SECURITY.md) ([นโยบายความปลอดภัยภาษาไทย](SECURITY.th.md)) for supported versions, Ed25519 update verification, SSRF/path/backup guards, trust boundaries, and vulnerability reporting.

## License

[MIT](LICENSE)
