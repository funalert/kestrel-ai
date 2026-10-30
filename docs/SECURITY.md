# Security defaults

These are enforced by the app, not settings.

1. The tunnel stays off until an admin account and a passkey exist (checked when the tunnel is set up and every time the server starts).
2. Ollama binds to localhost only. Kestrel itself listens on localhost until an admin turns on Wi-Fi access in Settings (this needs re-auth). That connection is plain HTTP, so use it on a network you trust.
3. Login is rate limited with lockout.
4. Sessions are short lived. Each device gets its own revocable token.
5. Secrets are stored in the macOS Keychain.
6. Risky admin actions (delete model, revoke device, change tunnel) require passkey re-auth.
7. Cloudflare Access in front of the tunnel is an optional toggle.

Passkeys are the primary login; a password is the fallback.

## How it works today

- Passkeys only register or sign in on `http://localhost` or the tunnel domain over HTTPS. Browsers reject IP addresses, so use `localhost`, not `127.0.0.1`.
- Re-auth lasts 5 minutes and covers revoking devices and adding or removing passkeys. Passkey sign-in is not subject to the password lockout.
- The lockout counter is global, since a per-IP counter means nothing behind a tunnel. Repeated wrong passwords lock password login for up to an hour; a passkey still works.
