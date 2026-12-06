# Security Policy

**English** | [ภาษาไทย](SECURITY.th.md)

## Supported Versions

| Version | Supported | Notes |
| :--- | :--- | :--- |
| `1.2.x` | Yes | Current release line (Windows x64) |
| `< 1.2` | No | Upgrade to the latest release |

## Security Architecture

- **Release & Update Verification:** App releases and official add-ons verify offline Ed25519 signatures, PE x64 GUI structure, downgrade prevention, and SHA-256 checksums before swapping with `.bak` rollback.
- **Add-on Sandboxing:** Add-on workers run inside a zero-network Windows AppContainer with scoped folder permissions, a Win32 Job Object (`KILL_ON_JOB_CLOSE`), and shared-read binary locking.
- **Network & Path Isolation:** Remote sources require HTTPS (TLS 1.2+) with anti-SSRF and origin checks; recipes and archives enforce strict path/extension allowlists and reject traversal, symlinks, and system binaries.
- **Safe Patching & Backups:** Original game files are backed up by SHA-256 before writes, guarded against active processes, and locked against conflicting updates during file operations.

## Trust Boundaries

- Localization-only Windows x64 tool with zero DLL/HybridCLR injection, zero kernel drivers, and zero Registry writes.
- Third-party add-on sources require one-time risk acceptance; only subscribe to sources and archives from maintainers you trust.

## Reporting a Vulnerability

- **Private Report (Preferred):** [Open a Security Advisory](https://github.com/NiRUNELEM/imugi-hub/security/advisories/new)
- **Non-Sensitive Bugs:** [Open a GitHub Issue](https://github.com/NiRUNELEM/imugi-hub/issues)

Include reproduction steps, affected version, and relevant logs. Never upload game files, decryption keys, or `.release-keys/`.
