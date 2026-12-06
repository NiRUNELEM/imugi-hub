# Security Policy

**English** | [ภาษาไทย](SECURITY.th.md)

## Supported Versions

| Version | Supported | Notes |
| :--- | :--- | :--- |
| `v1.1.x` (`v1.1.2+`) | Yes | Current Stable release line (Windows x64) |
| `v1.0.x` / older `alpha` builds | No | Upgrade to the latest `v1.1.x` release |

## Security Model

- **Signed Self-Updates:** App updates require valid offline Ed25519 signatures, pinned GitHub Release origins, PE x64 GUI binary validation, downgrade rejection, and pre-swap SHA-256 verification with `.bak` rollback.
- **Network & Path Isolation:** Remote sources require HTTPS (TLS 1.2+) with anti-SSRF IP/DNS/redirect validation. Mixed-slash UNC/device paths, Windows system directories, symlinks/junctions, and unsafe executables (LOLBins) are blocked.
- **Safe Patching & Atomic Backups:** Archives enforce entry/size limits and a strict non-executable allowlist (`.dll`, `.exe`, and scripts blocked). Original game files use content-addressed SHA-256 backups, fail-closed manifest checks, cross-version restore guards, and running-process checks.
- **Add-on Isolation & Compatibility:** Add-on workers run inside isolated staging directories under a Win32 Job Object (`KILL_ON_JOB_CLOSE`) before the Hub verifies and commits files. Packs support `min_hub_version` and `required_features` compatibility gates.

## Scope & Trust Boundaries

- **Windows x64 & Localization-Only:** Targets Windows x64 (`curl.exe` and PowerShell) with zero DLL/HybridCLR injection, zero kernel drivers, and zero Registry writes.
- **Third-Party Sources & Add-ons:** Official add-ons verify `bundle_sha256` and `exe_sha256` (plus Ed25519 `.sig` when configured); executed add-on workers run under the user's local account privileges. Only add sources and install add-ons from maintainers you trust.

## Reporting a Vulnerability

- **Private Report (Preferred):** [Open a Security Advisory](https://github.com/NiRUNELEM/imugi-hub/security/advisories/new)
- **Non-Sensitive Bugs:** [Open a GitHub Issue](https://github.com/NiRUNELEM/imugi-hub/issues)

Include reproduction steps, affected version, and relevant logs. Never upload game binaries, archives, decryption keys, or `.release-keys/`.
