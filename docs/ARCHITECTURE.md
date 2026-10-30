# Architecture

- One Rust binary (`kestrel`) serves the embedded web UI, the HTTP API and a CLI. A tray icon shows status.
- Ollama listens on localhost only. Only the server talks to it.
- Chat streams tokens over SSE.
- History lives in SQLite on the host. Single user in v1; the schema carries a user id so multi-user can follow.
- One admin API with three surfaces: CLI, host browser UI, client apps.
- One OpenAPI spec (`docs/openapi.yaml`) generates the TypeScript client here and the Swift client in the separate private `kestrel-ios` repo.
- Setup detects or installs Ollama (with consent), then logs into Cloudflare, picks a domain, and creates the tunnel and DNS record. A LAN-only mode skips the tunnel.

## Models

Admins pick which installed Ollama models appear in the client dropdown, a default, and display names. Any client admin can show or hide models. Pulling and deleting models happens on the host only (CLI or host UI).

## v1 scope

Chat, history, search. Later: projects, memory, attachments, voice, image generation.
