# Rex Silvae

A LAN board game about forest kingdoms: lead your heroes, gather what the forest
piles up, and hold the Heartwood at the end of five rounds to be crowned King of
the Forest. Rules: `ProjectDescription/GameDesignSpec.md`.

## Play (browser)

```sh
nix develop                     # toolchain, wasm-bindgen, graphics libs
tools/build_web.sh              # build the browser client into web/pkg (once per change)
cargo run -p rexsilvae-server   # serves everything on port 7979
```

Everyone on the network opens `http://<server-ip>:7979`, enters a name and
creates or joins a game — no install needed. The host picks settings and
presses **Start** in the game lobby.

Server environment: `REX_PORT` (default 7979), `REX_BIND`, `REX_ASSETS`,
`REX_DATA` (save files, one TOML per lobby, resumed on restart), `REX_WEB`.

## Native client (optional)

```sh
cargo run -p rexsilvae-client -- --server 127.0.0.1:7979 --name You [--lobby CODE]
```

Windows build (cross-compiled from Linux with Nix): `tools/build_windows.sh`
writes `dist/RexSilvae-windows.zip`. Unzip it and run `rexsilvae-client.exe`.

## Layout

- `crates/shared` — asset schemas, rules engine, combat, protocol (`cargo test -p rexsilvae-shared`;
  balance report: `cargo test -p rexsilvae-shared --test balance -- --ignored --nocapture`)
- `crates/server` — authoritative game server + LAN website + static file server
- `crates/client` — Bevy client (native and wasm32)
- `assets/` — every card, hero, item, tile, ruin and faction as editable TOML + art
  (`tools/generate_assets.py` paints missing placeholder pictures)
