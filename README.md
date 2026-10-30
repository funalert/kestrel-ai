# Kestrel AI

Run your own AI on your Mac and reach it from anywhere.

Kestrel sets up Ollama, puts your server on your own domain through a Cloudflare Tunnel, and locks it down. You chat from a web app or an iOS app. Your data stays on your machine.

Status: early scaffolding. Apple Silicon first, Windows later.

## Install (planned)

    brew install kestrel
    kestrel start

## Build from source

    cd web && npm install && npm run build   # the server embeds web/dist
    cd ../server && cargo build --release
    ./target/release/kestrel start           # http://127.0.0.1:8787

Run `kestrel start --tray` for a menu-bar icon. Other commands: `kestrel doctor`, `kestrel tunnel <domain>`, `kestrel service install`.

## Layout

- `server/` Rust server and CLI (`kestrel`), with a tray icon and launch at login
- `web/` React, TypeScript and Vite: setup, admin, chat
- `docs/` architecture, security notes, `openapi.yaml`

The iOS app lives in a separate private repo.

## License

Apache-2.0
