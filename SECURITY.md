# Security Policy

**English** | [ภาษาไทย](SECURITY.th.md)

## Supported Versions

| Version | Supported | Notes |
| :--- | :--- | :--- |
| `v1.2.x` (`v1.2.0+`) | Yes | Current Stable release line (Windows x64) |
| `v1.1.x` / `v1.0.x` / older `alpha` builds | No | Upgrade to the latest `v1.2.x` release |

## Security Model

- **Signed Self-Updates & Active-Use Guards:** App updates require valid offline Ed25519 signatures, pinned GitHub Release origins, PE x64 GUI validation, downgrade rejection, and pre-swap SHA-256 verification with `.bak` rollback. Self-updates and add-on mutations/uninstalls are blocked while any add-on worker or I/O operation is active.
- **AppContainer Add-on Sandbox & Anti-TOCTOU:** Add-on workers run inside a zero-network Windows AppContainer (`CapabilityCount=0`) with scoped temporary read-only/read-write DACLs, explicit `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` handle whitelisting, a pre-resume Win32 Job Object (`KILL_ON_JOB_CLOSE`), and a `FILE_SHARE_READ`-only binary lock verified by streaming SHA-256 before launch.
- **Signed Official Add-ons & Atomic Swaps:** Official add-ons from `NiRUNELEM/imugi-addons` require mandatory Ed25519 `.sig` verification alongside `bundle_sha256` and `exe_sha256` pinning; third-party add-ons support optional self-signed verification via `bundle_pubkey_hex`. Updates install via atomic directory swap with rollback on failure.
- **Network, Recipe & Archive Isolation:** Remote sources require HTTPS (TLS 1.2+) with anti-SSRF IP/DNS/redirect checks and origin isolation. Instance recipes reject UNC/device paths, traversal in `driver_config`/`patcher_addon`, LOLBins, and unsafe URLs. Archives enforce entry/byte caps and a strict non-executable allowlist (`.exe`, `.dll`, scripts, and symlinks/junctions blocked).
- **Safe Patching & Atomic Backups:** Original game files use content-addressed SHA-256 backups, fail-closed manifest checks, cross-version restore guards, and running-process checks. Packs support `min_hub_version` and `required_features` compatibility gates.

## Scope & Trust Boundaries

- **Windows x64 & Localization-Only:** Targets Windows x64 (`curl.exe` and PowerShell) with zero DLL/HybridCLR injection, zero kernel drivers, and zero Registry writes.
- **Third-Party Add-on Sources & Risk Acceptance:** Adding non-official Add-on sources (HTTPS or local) or importing local `.imugi-addon.zip` bundles requires passing a one-time Third-Party Add-on Risk Acceptance gate. Only install add-ons from maintainers you trust.

## Reporting a Vulnerability

- **Private Report (Preferred):** [Open a Security Advisory](https://github.com/NiRUNELEM/imugi-hub/security/advisories/new)
- **Non-Sensitive Bugs:** [Open a GitHub Issue](https://github.com/NiRUNELEM/imugi-hub/issues)

Include reproduction steps, affected version, and relevant logs. Never upload game binaries, archives, decryption keys, or `.release-keys/`.
