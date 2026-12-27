# Security Policy

## Threat Model & Built-in Defenses

XingYu IME is designed as an input method with strict security boundaries:

1. **Password Field Isolation**: Fail-closed password detection across Windows TSF (`IS_PASSWORD`), macOS (`IsSecureEventInputEnabled`), Android (`TYPE_TEXT_VARIATION_PASSWORD`), and iOS/iPadOS (`isSecureTextEntry`).
2. **Secret Hygiene**: Local AI bearer tokens (`ai.api_token`) are never uploaded by the sync client and are stripped server-side as defense-in-depth.
3. **Sync Server Hardening**: Argon2id password hashing with concurrency limiting and constant-time unknown-user rejection, per-IP and per-account sliding-window rate limits, JWT verification, strict payload size caps, bounded CRDT quotas, and atomic account deletion (`DELETE /v1/account/me`).
4. **Windows IPC Security**: Session-isolated Named Pipes (`\\.\pipe\XingYuIME_v1_S<session>`) with kernel-verified `GetNamedPipeClientProcessId` ownership and read-only seqlock shared memory.
5. **Supply Chain Hygiene**: Zero bundled third-party binaries in Git; hardened SHA-pinned GitHub Actions CI with `permissions: {}` and secret-free PR validation.

## Reporting a Vulnerability

Please do not open a public issue for undisclosed security vulnerabilities. Use GitHub Security Advisories ("Report a vulnerability") on this repository so maintainers can coordinate a verified fix before disclosure.
