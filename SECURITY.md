# Security Policy

## Supported Versions

Inkroom is currently pre-1.0 (`v0.x`, heading to `v1.0.0-rc.1`). Security fixes are applied to the `main` branch and the latest tagged release.

| Version | Supported |
|---|---|
| `main` / latest `v0.14.x`+ | Yes |
| `< v0.14.0` | No |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues, discussions, or pull requests.**

If you discover a security issue in Inkroom, please report it privately using **GitHub Private Vulnerability Reporting** (`Security` tab → `Advisories` → `Report a vulnerability`) or by contacting the repository maintainer directly.

Please include:

- A description of the vulnerability and its potential impact.
- Step-by-step reproduction instructions or a minimal proof-of-concept.
- Affected crate(s), endpoint(s), or frontend module(s), if known.

### Response Timeline

- **Acknowledgment:** within 48 hours of receipt.
- **Triage & assessment:** within 5 business days.
- **Fix & coordinated disclosure:** as soon as a patch is verified and released, with credit to the reporter if desired.

## Security Architecture & Audit

- Threat model and security controls (`S-01`–`S-32`): [docs/SECURITY.md](docs/SECURITY.md)
- Phase 19 security review, fuzzing results, ZAP scan, and accepted risks: [docs/SECURITY_REVIEW.md](docs/SECURITY_REVIEW.md)
