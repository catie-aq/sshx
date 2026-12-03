# CLAUDE.md — sshx Project Guide

This file helps Claude Code navigate and extend the sshx codebase effectively.

## What is sshx?

**sshx** is a secure, web-based collaborative terminal sharing tool. Users run a CLI client (`sshx`) that connects to a server. A browser-based Svelte frontend lets others join the session, see live terminal output, and type input — all end-to-end encrypted.

Key capabilities:
- End-to-end encryption (Argon2id + AES-128-CTR); server never sees plaintext
- Real-time multi-user collaboration on an infinite canvas
- Live cursors, sticky notes, and window drag/resize
- Predictive echo (Mosh-like latency hiding)
- Optional Redis-backed distributed mesh for horizontal scaling

---

## Repository Layout

```
sshx/
├── CLAUDE.md                  # ← you are here
├── Cargo.toml                 # Rust workspace root
├── package.json               # Frontend (SvelteKit) root
├── crates/
│   ├── sshx-core/             # Shared proto + types (library)
│   ├── sshx/                  # CLI client binary
│   └── sshx-server/           # HTTP/WebSocket/gRPC server binary
├── src/                       # Svelte frontend (SvelteKit)
│   ├── lib/                   # Core logic and reusable components
│   │   ├── Session.svelte     # Central session component (main UI state machine)
│   │   ├── encrypt.ts         # Client-side E2E encryption
│   │   ├── srocket.ts         # Reconnecting WebSocket with CBOR-X
│   │   ├── protocol.ts        # TypeScript type aliases for WS protocol
│   │   ├── settings.ts        # Persisted user settings store
│   │   ├── arrange.ts         # Placement algorithm for new terminals
│   │   ├── lock.ts            # Async mutex for sequential encryption
│   │   ├── toast.ts           # Toast notification helpers
│   │   ├── typeahead.ts       # xterm.js typeahead addon
│   │   ├── action/            # Svelte custom actions (slide, touchZoom)
│   │   └── ui/                # All UI components (XTerm, Toolbar, StickyNote…)
│   └── routes/                # SvelteKit pages (+page.svelte, s/[id]/…)
├── scripts/                   # Build helpers (release.sh)
├── static/                    # Static assets served by the server
├── build/                     # Compiled frontend output (committed)
├── compose.yaml               # Docker Compose for local dev
├── Dockerfile                 # Production image
├── Tailscale.md               # Deployment notes for Tailscale
└── mprocs.yaml                # Multi-process dev runner config
```

---

## Architecture Overview

```
┌────────────────────────────────────────────────────────────┐
│  User's machine                                            │
│  sshx CLI (crates/sshx)                                   │
│    - Spawns a PTY shell                                    │
│    - Streams encrypted output via gRPC (Tonic)            │
│    - Accepts encrypted input from server                  │
└────────────────────┬───────────────────────────────────────┘
                     │ gRPC / HTTP2 (sshx.proto)
┌────────────────────▼───────────────────────────────────────┐
│  sshx-server (crates/sshx-server)                         │
│    - Axum HTTP server (port 8051)                         │
│    - gRPC endpoint for CLI clients                        │
│    - WebSocket endpoint for browsers (/api/s/{name})      │
│    - In-memory session store (DashMap)                    │
│    - Optional Redis mesh for horizontal scaling           │
│    - Serves compiled Svelte app from build/               │
└────────────────────┬───────────────────────────────────────┘
                     │ WebSocket + CBOR-X binary protocol
┌────────────────────▼───────────────────────────────────────┐
│  Browser (src/ — SvelteKit + Svelte)                      │
│    - Session.svelte: main state machine                   │
│    - xterm.js terminals on an infinite canvas             │
│    - Client-side decryption (same key, URL fragment)      │
│    - Real-time cursors, notes, resize/move                │
└────────────────────────────────────────────────────────────┘
```

---

## Key Files by Concern

### Encryption (end-to-end, symmetric)
| File | Role |
|---|---|
| `crates/sshx/src/encrypt.rs` | Rust: Argon2id KDF + AES-CTR encryption |
| `crates/sshx-core/src/lib.rs` | Rust: `Sid`, `Uid`, `IdCounter` shared types |
| `src/lib/encrypt.ts` | TS: Mirror encryption using Web Crypto API + argon2-browser |

Encryption key lives only in the URL fragment (`#<key>`) — never sent to server.

### Protocol
| File | Role |
|---|---|
| `crates/sshx-core/proto/sshx.proto` | gRPC service + message definitions |
| `crates/sshx-core/src/lib.rs` | Prost-generated types, `Sid`/`Uid` wrappers |
| `src/lib/protocol.ts` | TypeScript types mirroring WebSocket protocol |
| `crates/sshx-server/src/web/protocol.rs` | Rust `WsServer`/`WsClient` enum definitions |

### WebSocket layer (browser ↔ server)
| File | Role |
|---|---|
| `crates/sshx-server/src/web/socket.rs` | Server WebSocket handler |
| `src/lib/srocket.ts` | Client reconnecting WebSocket wrapper |
| `src/lib/Session.svelte` | Processes all incoming WS messages, dispatches WsClient |

WebSocket messages are serialized with **CBOR-X** (binary, compact). Close code `4404` = session not found, `4500` = server error.

### Session & State (server-side)
| File | Role |
|---|---|
| `crates/sshx-server/src/state.rs` | Global `ServerState`, session lookup, HMAC signing |
| `crates/sshx-server/src/session/session.rs` | Per-session: shells, users, broadcast channel |
| `crates/sshx-server/src/state/mesh.rs` | Redis pub/sub for distributed mesh |

### gRPC (CLI ↔ server)
| File | Role |
|---|---|
| `crates/sshx-server/src/grpc.rs` | `SshxService` implementation |
| `crates/sshx/src/controller.rs` | gRPC client, reconnect logic, heartbeat |
| `crates/sshx/src/runner.rs` | Terminal I/O streaming, rolling buffer |
| `crates/sshx/src/upload.rs` | Reassembles uploaded files into `.sshx/uploads/` |
| `crates/sshx/src/session_file.rs` | Crash-safe `.sshx/session.json` (atomic writes, backups, lock) |

### Frontend UI
| File | Role |
|---|---|
| `src/lib/Session.svelte` | **Main component**: canvas, state, all WS message handlers |
| `src/lib/ui/XTerm.svelte` | xterm.js terminal widget |
| `src/lib/upload.ts` / `src/lib/ui/UploadPanel.svelte` | Drag-and-drop file upload to the host + progress panel |
| `src/lib/ui/Toolbar.svelte` | Top menu bar |
| `src/lib/ui/LiveCursor.svelte` | Real-time cursor per user |
| `src/lib/ui/Settings.svelte` | User preference panel |
| `src/lib/ui/themes.ts` | xterm.js color themes |
| `src/routes/s/[id]/+page.svelte` | Session page route |

---

## Communication Protocols

### gRPC (CLI → Server)
```
Open(OpenRequest)                  → Creates session, returns session ID + HMAC token
Channel(stream ClientUpdate)       → Bidirectional: terminal data, sizes, pong
  ClientUpdate: chunks | newShell | closeShell | setWinsize | pong | fileUploadStatus
  ServerUpdate: chunks | newShell | closeShell | requestSync | ping | fileChunk
Close(CloseRequest)                → Graceful shutdown
```

### WebSocket (Browser → Server) — CBOR-X binary
```
Client → Server: Authenticate | SetName | SetCursor | SetFocus |
                 Create | Close | Move | Data | Subscribe | Ping | UploadChunk
Server → Client: Hello | InvalidAuth | Users | UserDiff | Shells |
                 Chunks | Hear | ShellLatency | Pong | Error | FileUploadStatus
```

---

## Important Constants & Defaults

| Constant | Value | Location |
|---|---|---|
| Server port | `8051` | `crates/sshx-server/src/main.rs` |
| Shell output buffer | 2 MB per shell | `crates/sshx-server/src/session/session.rs` |
| Client rolling buffer | 8–12 MB | `crates/sshx/src/runner.rs` |
| Session expiry (disconnected) | 5 minutes | `crates/sshx-server/src/state.rs` |
| Redis session expiry | 5 minutes | `crates/sshx-server/src/state/mesh.rs` |
| gRPC heartbeat | 2 seconds | `crates/sshx/src/controller.rs` |
| gRPC reconnect interval | 60 seconds | `crates/sshx/src/controller.rs` |
| Reconnect backoff | 2–60 seconds (exponential) | `crates/sshx/src/controller.rs` |
| WS broadcast buffer | 64 messages | `crates/sshx-server/src/session/session.rs` |
| Argon2 memory | 19×1024 KiB | `crates/sshx/src/encrypt.rs` |
| Upload chunk / in-flight window | 256 KiB / 2 MiB (server max chunk 1 MiB) | `src/lib/upload.ts`, `socket.rs` |
| Stalled upload cleanup (CLI) | 10 minutes | `crates/sshx/src/upload.rs` |

---

## Development Setup

```bash
# Start all services (backend + frontend watcher)
mprocs

# Or manually:
cargo run -p sshx-server              # Start server
npm run dev                           # Start Svelte dev server
cargo run -p sshx -- --server http://localhost:8051  # Test client

# Build frontend
npm run build

# Run tests
cargo test
```

See `mprocs.yaml` for exact dev commands and `Tailscale.md` for deployment notes.

---

## Extension Guide

### Adding a new WebSocket message type
1. Add variant to `WsServer` or `WsClient` in `crates/sshx-server/src/web/protocol.rs`
2. Mirror it in `src/lib/protocol.ts`
3. Handle it in `crates/sshx-server/src/web/socket.rs` (server side)
4. Handle it in `src/lib/Session.svelte` (client side)

### Adding a new gRPC message type
1. Edit `crates/sshx-core/proto/sshx.proto`
2. Run `cargo build -p sshx-core` to regenerate Prost types
3. Update `crates/sshx-server/src/grpc.rs` and `crates/sshx/src/controller.rs`

### Adding a new UI component
1. Create `src/lib/ui/MyComponent.svelte`
2. Import and use in `Session.svelte` or relevant parent
3. Style with Tailwind CSS (dark theme, zinc palette)

### Adding server-side session state
1. Extend `Session` struct in `crates/sshx-server/src/session/session.rs`
2. If it needs persistence/migration, update `SerializedSession` in the proto
3. Update `StorageMesh` snapshot logic in `crates/sshx-server/src/state/mesh.rs`

---

## UI Design Principles

The sshx frontend is built around a dark, dense, functional aesthetic — closer to a professional IDE than a consumer app. These principles govern all UI decisions.

### Visual language

- **Dark zinc palette** — `zinc-900` backgrounds, `zinc-800` panels, `zinc-700` borders, `zinc-300` text. Avoid pure black or pure white.
- **Opacity as depth** — idle panels sit at `opacity-90`; focused/hovered panels go `opacity-100`. Gives the canvas a layered feel without heavy shadows.
- **Rounded corners** — `rounded-lg` on all floating panels (terminals, image and IDE widgets). `rounded-xl` for the global `.panel` utility class.
- **`border border-zinc-700`** on every floating element — thin, subtle boundary that separates layers without shouting.

### Window chrome

All movable/floating elements share the same title-bar structure (mirroring macOS window chrome):

```
┌─────────────────────────────────────────┐
│  ● ● ●  │   centered title   │  (info)  │
│ circle  │   text-sm zinc-300  │  flex-1  │
│ buttons │   flex-grow-[4]     │  spacer  │
└─────────────────────────────────────────┘
```

- **CircleButtons** (red/yellow/green) on the left — red = close, yellow = collapse/shrink, green = expand. Implemented via `CircleButton` + `CircleButtons` components.
- **Centered title** — `w-0 flex-grow-[4]` so it expands into the middle; `overflow-hidden whitespace-nowrap text-ellipsis` for long paths.
- **Right slot** — symmetric `flex-1` spacer, optionally holds secondary info (file count, etc.).
- The entire title bar is the drag handle (`on:mousedown → dispatch("startMove")`).

This applies to: `XTerm.svelte`, `ImageWidget.svelte`, `IdeEditorWidget.svelte`.
Exception: `StickyNote.svelte` uses a colored post-it aesthetic by design.

### Fixed UI (HUD)

Panels that are **not** on the canvas (upload progress, network info, settings) are anchored to the viewport, outside the canvas transform:

- Containers are `pointer-events-none`; each panel inside is `pointer-events-auto`.
- Keep them clear of the toolbar (top) — the upload panel sits `absolute bottom-4 left-4`.

### Canvas interaction

- **Left-drag on the empty canvas** (mouse) or **middle-drag anywhere** = pan. Left-drags that start on a terminal, note or widget never pan (`#leftDragBlocked` in `touchZoom.ts`). use-gesture's `touch: true` is only set on touch-only devices (`hasFinePointer()`): on a touchscreen laptop it would make the mouse ignored entirely.
- **Ctrl/Meta + scroll** = zoom (fast: ~44% per mouse-wheel notch, smooth on trackpad).
- **Scroll** = pan vertically; **Shift + scroll** = pan horizontally (non-macOS).
- **Alt + scroll** = zoom (same path as ctrl).
- Zoom range: `MIN_ZOOM` to `MAX_ZOOM` (clamped), centered on the cursor position.

### Typography

- UI text: system font via Tailwind defaults.
- Terminal / code: `Fira Code VF` (variable font), `font-size: 14px`, loaded via `FontFaceObserver`.
- File paths and identifiers in panels: `font-mono`.

### Tone

- Panels are **small and dense** — pack information, avoid padding waste.
- Avoid decorative icons; prefer text labels or simple SVG primitives.
- Animations: `transition-opacity duration-200` for show/hide; no bouncy or playful effects.
- Error/status colors: `emerald-400` (ok), `red-400` (error), `indigo-400` (active/selected), `yellow-300` (warnings).

---

## Stable Links

A session keeps its URL across restarts of the client **and** of the server
(`crates/sshx/src/controller.rs`; the link file and its lock in `crates/sshx/src/session_file.rs`).

- **Saved link**: `.sshx/link.json` (mode 0600) holds the server, the session name, the token
  the server signed for it and the key of the URL fragment (plus the write password with
  `--enable-readers`). At start the client reuses them: same key, `custom_name` = saved name.
  Ignored when made for another server, another `--slug` or another readers mode.
- **Client restarted** (killed: the server still holds the session) → `open` answers
  `AlreadyExists`; the client `close`s it with the saved token (HMAC of the name with the
  server secret, so only its owner can) and opens it again, restored from `session.json`.
- **Server restarted, or the client disconnected longer than `DISCONNECTED_SESSION_EXPIRY`
  (5 min)** → `channel` answers `NotFound`. `Controller::reopen` opens it again under the
  same name with the same key and the last snapshot, clears the dead shells (the restored
  session asks for new ones where they were) and logs `session re-opened ➜ Link: <url>`.
  Before this, 0.5.x clients looped on "session not found" for ever and the link stayed dead.
- **The token outlives a server restart only if the secret does**: run `sshx-server` with
  `--secret` / `SSHX_SECRET`. With a random secret the name is still free after a restart
  (the session is gone), so re-opening works too — but a client restart against a server
  that still holds the session could not prove ownership: it then gets a new link.
- **New link** only when the name is refused, and never for a `--slug` given on the command line (that one is retried) (`AlreadyExists` / `InvalidArgument` /
  `Unauthenticated`); it is saved and logged with `Link:` like the first one, so whatever reads
  the journal (Plati's sshx link probe) picks it up. A server unreachable or failing is
  retried, never answered with a new link.
- **One owner per directory**: `.sshx/lock` is held (`File::try_lock`) for the life of the
  process — the same lock that guards `session.json`. A second sshx in the same directory —
  run by hand next to the service — gets a link of its own, leaves the saved one alone and
  does not save the canvas.
- **Old shells after a re-open**: their tasks end when the senders are dropped; until each one's
  `ClosedShell`, their messages are dropped (`abandoned_shells`), since the re-opened session
  may number a new shell alike.
- **`.sshx/.gitignore`** (`*`) is written if missing: `link.json` holds the key, it must never
  be committed with the project.
- `sshx --new-link` forgets the saved link (refused while another sshx owns it). A link
  handed out keeps giving access until then: that is the price of stability.
- Tests: `crates/sshx-server/tests/stable_link.rs`.

## Security Notes

- Encryption key is in the **URL fragment** — never sent to the server; the client prints it
  in its `Link:` line and keeps it in `.sshx/link.json` (0600) for stable links
- Server stores only encrypted ciphertext
- `encrypted_zeros` is the authentication proof (client has the key)
- Use **constant-time comparison** for all security-sensitive checks (see `socket.rs`)
- Write passwords are bcrypt-hashed server-side
- Token signing uses **HMAC-SHA256** with a per-server secret

---

## Removed Features

Slides, freehand drawing, text blocks (and the selection / undo / copy-paste that came with the old "edition mode"), chat, the Claude Code activity feed, the App overlay widget with its React / Next.js observability scripts (`sshx-overlay.js`, `sshx-connect.js`, component highlight), and the canvas workspace (file tree, FileCards, library cards, `sshx analyze`) were removed. The toolbar's note button (`N`) replaces edition mode; code browsing goes through the embedded VS Code (`sshx --ide`).

- **Wire compatibility**: removed gRPC fields are `reserved` in `sshx.proto`, so an old CLI's extra messages decode as empty heartbeats. `sshx --no-workspace` / `--no-claude-tracking` are hidden no-ops so existing scripts keep working.
- **Old `.sshx/session.json`**: `JsonSessionSnapshot` ignores the old `textBlocks` / `drawings` / `slides` fields and drops widgets of removed kinds (`deserialize_known_widgets` in `snapshot.rs`), so notes, images and IDE widgets still restore.
- **Offscreen browser is disabled, not deleted**: it is outside the current feature set. `sshx --with-browser` / `--browser-bin` are hidden and ignored with a warning (`WITH_BROWSER_ENABLED = false` in `crates/sshx/src/main.rs`); `sshx-browser`, `sshx-media` and the server-side video relay are kept.
- **Screen sharing is hidden, not deleted**: the toolbar button is behind `SCREEN_SHARE_ENABLED = false` in `Toolbar.svelte`; the WebRTC code in `Session.svelte`, `ScreenShareWidget.svelte`, the server relay and `sshx-media` / `sshx-browser` are kept.

---

## Canvas Persistence (`.sshx/session.json`)

The server keeps sessions in memory only; the canvas survives through the CLI, which writes every snapshot the server sends (every 30 s and after `sync_now`) to `.sshx/session.json` in its working directory and sends it back as `restore_snapshot` at the next launch. `session_file.rs` keeps that file from being lost:

- **Atomic writes**: `session.json.tmp` + fsync + rename, so a client killed mid-write (an update) never leaves an empty or truncated file.
- **Backups per launch**: at startup a non-empty `session.json` is copied to `session.json.1` (older ones shift to `.2`, `.3`; identical content and empty canvases are not backed up).
- **Fallback on load**: an empty or invalid `session.json` is skipped for the newest valid backup, with a warning. Restoring an old canvas by hand = copy `session.json.N` over `session.json` with the client stopped.
- **One writer per folder**: advisory lock on `.sshx/lock`. A second client in the same folder restores the canvas but never saves (warning at startup). Clients before 0.5.3 don't take the lock.

## File Upload (drag-and-drop) — Implementation Notes

Files dropped on the page are saved **on the host running the CLI**, not on the server.

- **Flow**: `upload.ts` reads the file in 256 KiB chunks, encrypts each with the session key (stream `0x300000000`, offset `encBase + pos`, `encBase` random 62-bit per upload) and sends `WsClient::UploadChunk`. `socket.rs` checks write permission and relays it unchanged as gRPC `FileChunk`; `upload.rs` decrypts, writes `.sshx/uploads/.partial/<id>`, then renames to `.sshx/uploads/<name>` (`name-1.ext`… if taken) and answers `FileUploadStatus` after every chunk. The server broadcasts it as `WsServer::FileUploadStatus`; only the browser that owns the random upload ID reacts.
- **Flow control**: the browser keeps at most 2 MiB unacknowledged per upload, so uploads don't delay terminal input sharing the same gRPC stream. No ack for 60 s → the upload fails.
- **Capability flag**: the CLI hello is `name,token[,ide],upload`. Without `upload` (older CLI) the server refuses chunks immediately instead of sending messages the CLI cannot decode. The flag is not reset when the channel closes (the CLI reconnects every 60 s).
- **Drop targets** (`Session.svelte`): terminal → upload, then the shell-quoted path is pasted via `XTerm.paste()` (bracketed paste aware); canvas → images use the existing image route (`/api/s/{name}/upload`, 2 MB limit, falls back to host upload on 413), other files go to the host. Folders are refused (no recursive upload). Pasting non-image files does the same, into the focused terminal.
- Without session persistence (`session_dir = None`, tests), files go to `$TMPDIR/sshx-uploads-<session>/`.

---

## Releases & Self-Update

`sshx update` (and a background check at session start, at most hourly) installs the latest client build published by the server it points to (`--server`, default baked in at build time via `SSHX_BUILD_URL`).

- **Version**: the workspace version in `Cargo.toml`, compared as `major.minor.patch`. Each publish bumps the patch (`--bump minor|major|none` otherwise); commit the bump afterwards.
- **Publishing**: `scripts/publish-release.sh` builds, gzips and writes `releases/manifest.json` (per-platform `version`, `url`, `sha256`); the server serves `./releases` at `/releases`. Keeps the last 3 builds per platform. The landing page (`src/routes/+page.svelte`) reads the manifest at runtime to show the latest version and download links.
- **Linux builds use glibc 2.28 via `cargo zigbuild`, not musl**: musl ignores nsswitch and cannot resolve Tailscale MagicDNS names when systemd-resolved is only reachable through nss-resolve.
- **Client logic**: `crates/sshx/src/update.rs`. Auto-update is skipped for binaries run from a cargo `target/` directory; opt out with `--no-auto-update` / `SSHX_NO_AUTO_UPDATE=1`.
- No client/server compatibility check is performed.
