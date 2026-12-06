# Security Policy

**English** | [ภาษาไทย](SECURITY.th.md)

## Supported Versions

| Version | Supported | Notes |
| :--- | :--- | :--- |
| `v1.1.x` (`v1.1.2+`) | Yes | Current Stable release line (Windows x64) |
| `v1.0.x` / older `alpha` builds | No | Upgrade to the latest `v1.1.x` release |

## Verified Security Architecture (`v1.1.2`)

Imugi Hub enforces layered security boundaries across updates, network fetches, archive extraction, backup/restore, and add-on execution:

- **Offline-Signed Self-Updates (`updater_service.rs`, `security.rs`):**
  - App updates require strict Ed25519 signature verification (`verify_ed25519_release_sig` via `ed25519_dalek::VerifyingKey::verify_strict`) bound to `imugi-hub-release-v1`, target version, and lowercase 64-hex SHA-256 (`canonical_release_message`).
  - Release feeds and assets are pinned to official GitHub Releases origins (`api.github.com`, `github.com/NiRUNELEM/imugi-hub/releases/download/`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`), reject downgrades, validate the PE32+ x64 Windows GUI header (`validate_pe_x64_gui_exe`), and apply updates via an anti-TOCTOU PowerShell swapper (`apply_update.ps1`) that receives paths and expected SHA-256 through environment variables, re-verifies SHA-256 before `Move-Item`, and retains `.bak` rollback recovery.
- **HTTPS-Only Transport, Anti-SSRF & Path Isolation (`security.rs`, `instance.rs`):**
  - Remote fetches run through `%SystemRoot%\System32\curl.exe` with `--proto =https`, TLS 1.2+, hop-by-hop redirect re-validation (max 5 hops), and payload size caps (`2 MB` metadata, `150 MB` remote pack bundles, `250 MB` app releases).
  - `validate_https_url` and `enforce_origin_isolation` reject `http://`, `https://` -> `file://` pivots, backslashes, control characters, whitespace, embedded userinfo (`@`), private/loopback/link-local/CGNAT IPs (including IPv4-mapped IPv6 and non-canonical hex/octal/decimal notations), and DNS resolutions pointing to private addresses.
  - `is_unc_or_device_path` and `is_blocked_storage_path` block mixed-slash UNC/device paths (`\\host\share`, `/\`, `\/`, `/?/unc/`, `\\.\`, `/??/`) and Windows system directories (`\Windows`, `\System32`, `\SysWOW64`, `\Program Files`, `\ProgramData`).
- **Archive & Override Hardening (`security.rs`, `override_service.rs`, `addon_service.rs`):**
  - `safe_unzip_allowlisted` (`2,000` entries / `1 GiB` cap), `safe_unzip_addon_bundle` (`500` entries / `128 MiB` cap, `.exe` allowed only directly under `bin/`), and `safe_unzip_app_release` (`50` entries / `128 MiB` cap) reject `..`, `:`, and leading `/` or `\`.
  - Override commits (`collect_override_files`, `is_allowed_pack_ext`) block `.exe`, `.dll`, `.ps1`, `.bat`, scripts, and symlinks/junctions before touching any target directory.
- **Backup Integrity, Restore & Launcher Guards (`backup_service.rs`, `launcher_service.rs`):**
  - Original game files are stored as content-addressed SHA-256 blobs (`backup/blobs/<sha256>`) and re-verified before and after atomic replacement.
  - Restore and delete operations fail closed on corrupt `backup_manifest.json`, detect half-patched commits (`commit_started` / `patched_sha256`), block cross-version restores without explicit confirmation, check running game/launcher processes, and reject Windows symlinks and NTFS reparse points (`reject_symlink_or_reparse_in_tree`).
  - `validate_launcher_exe` blocks UNC/device paths, non-`.exe` targets, Windows system directories, and LOLBins (`cmd`, `powershell`, `pwsh`, `mshta`, `rundll32`, `regsvr32`, `msiexec`, `certutil`, etc.).
- **Add-on Lifecycle & Compatibility Gating (`addon_service.rs`, `package_store.rs`, `external_channel.rs`):**
  - Verified add-on workers (`validate_launcher_exe` + `exe_sha256` pin) run without a console window (`CREATE_NO_WINDOW`) and attach to a Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) so child processes terminate when the Hub exits.
  - `build-patch` workers write only to an isolated `.patch_staging_<ts>` directory prior to Hub extension allowlist checks and backup commit.
  - Package and channel manifests enforce `min_hub_version` and `required_features` (`v2_manifest`, `override_dir`, `addon_v1`, `thai_shaper_v2`) via `check_hub_compatibility`.

## Non-Goals & Trust Boundaries

- **Platform Scope:** Imugi Hub targets Windows x64 (`curl.exe` and Windows PowerShell); other operating systems are not supported.
- **Localization-Only Guarantee:** Imugi Hub uses zero DLL/HybridCLR injection, zero kernel drivers, and zero Windows Registry writes for patching. Live game directories are never modified during extraction or QA checks.
- **Add-ons & Third-Party Sources:** Official add-ons verify `bundle_sha256` and `exe_sha256` (plus Ed25519 `.sig` when `bundle_sig_url` is configured). Bundles without `bundle_sig_url` rely on GitHub HTTPS transport and published `SHA256SUMS.txt` digests. Add-on workers run under the user's Windows account privileges when executed, so only install add-ons and subscribe to catalog/registry URLs from maintainers you trust.

## Reporting a Vulnerability

- **Private Security Report (Preferred):** Open a GitHub Security Advisory at [https://github.com/NiRUNELEM/imugi-hub/security/advisories/new](https://github.com/NiRUNELEM/imugi-hub/security/advisories/new).
- **Non-Sensitive Bugs:** Open a standard issue at [https://github.com/NiRUNELEM/imugi-hub/issues](https://github.com/NiRUNELEM/imugi-hub/issues).

Include steps to reproduce, affected version, and relevant diagnostic logs. Never upload game binaries, game archives, decryption keys, or `.release-keys/`.
