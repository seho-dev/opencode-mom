# opencode-mom

## Overview

Cross-platform desktop app for switching Oh My OpenAgent model groups. It stores named groups (native / slim / OMO) plus provider, agent, MCP, and skill metadata in its own config, then merges the selected group into target application configs. Tauri 2 is the shell; the Svelte 5 SPA is the management console; the Rust backend owns config persistence, projection, backups, and macOS/Windows power behavior. README.md is the authoritative user-facing behavior reference.

## Architecture

GUI and CLI embed the same Rust management and domain crates in separate processes. Each owns its own listener and runtime state; the CLI does not attach to the GUI.

```mermaid
flowchart TB
  subgraph GUI[Desktop app]
    W["Tauri WebView · Svelte SPA"]
    T["Tauri host · platform actions"]
    GH["mom-http · 127.0.0.1:18766"]
    GC["mom-core"]
    W -->|Bootstrap and platform IPC| T
    W -->|Bearer HTTP| GH
    T -->|Owns listener and provides desktop hooks| GH
    GH --> GC
  end
  B["System browser · same Svelte SPA"]
  subgraph CLI[CLI process]
    S["web · embedded SPA"]
    O["doctor · one-shot"]
    CH["mom-http · 127.0.0.1 · own port"]
    CC["mom-core"]
    S -->|Owns listener| CH
    O -->|Bearer HTTP to its temporary listener| CH
    CH --> CC
  end
  B <-->|Same-origin HTTP| CH
  GC --> F["Local configuration and selected OpenCode service"]
  CC --> F
```

- `mom-http` owns Axum routing, Host/Origin checks, and per-owner authentication. `mom-core` owns configuration persistence, projection, resource management, and OpenCode integration.
- Management HTTP binds only to loopback and is separate from the MCP Proxy listener and key. GUI and CLI are independent product lines; do not add mixed-use compatibility or coordination.

### Management authentication

```mermaid
flowchart LR
  W["Tauri WebView"] -->|IPC| I["management_bootstrap · validate window and URL"]
  I --> S["Per-window Bearer token from the desktop listener"]
  B["CLI browser"] -->|Same-origin request| L["CLI mom-http · 127.0.0.1, unauthenticated"]
  C["One-shot CLI"] --> A["Own one-shot authenticated listener"]
  S --> R["Management /api/v1"]
  A --> R
  L --> R
```

Desktop starts its own management listener and authenticates every window automatically with a per-window Bearer token that lives as long as the process and is replaced on window bootstrap; there is no idle expiry.

CLI Web is personal and local-only: no pairing, no session cookie, no terminal login, no API key, and no idle reconnection. `web` prints its URL and lets you open it in a browser manually, reports that URL in `--json` output, keeps working across browser refreshes, and shuts its listener down at exit. The listener binds to `127.0.0.1` only, enforces the exact `Host` header, rejects forwarded headers, and checks same-origin browser requests for reads and writes. While the CLI runs, local programs and other local OS users that can reach the port are treated as trusted; there is no remote access.

`doctor` uses a separate one-shot authenticated listener internally and shuts it down after use. The external MCP Proxy keeps its own listener and its own dedicated key.

## Stack

- Frontend: SvelteKit 2, Svelte 5 (runes), TypeScript strict, Tailwind CSS 4, Bits UI, Vitest, Biome.
- Backend: Tauri 2, Rust edition 2021 (main crate MSRV 1.90; standalone macOS helper MSRV 1.77.2; CI/release pin 1.96.0).
- Toolchain: Node 22.23.0 and npm. SvelteKit uses the static adapter with `ssr = false` (SPA fallback `index.html`).

## Layout

```
Cargo.toml / Cargo.lock   # Root Cargo workspace; crates share target/
crates/
  mom-core/               # Config persistence, projection, resources, OpenCode domain
  mom-http/               # Axum management API, Host/Origin checks, sessions, embedded SPA
  mom-cli/                # Standalone CLI (web, doctor)
src-tauri/                # Tauri 2 desktop host manifest and platform services; no nested crates/
src/routes/               # Pages: / (dashboard), providers, models, agents, groups, mcp, skills, settings, logs, island, tray popup
src/config/               # Typed HTTP transport and runes config store
src/shell/                # App chrome: shell, sidebar, header, mobile nav, splash, toasts
src/components/           # Bits UI wrappers + shared components (button, dialog, combobox, table, ...)
src/types/                # Shared wire and domain types
src/utils/                # Domain constants (single source for unions/options) + helpers
src/i18n/                 # en/zh dictionaries, locale context
shared/                   # Builtin agent catalog JSON imported by the frontend
```

The desktop manifest stays in `src-tauri/`; the Cargo workspace root and its `target/` are at repository root. Do not reference `src-tauri/crates/`, `src-tauri/Cargo.lock`, or `src-tauri/target/` as source locations.

## Conventions

- **Documentation**: Write all repository documentation in English; `README.md` is the canonical README. This does not change the app's supported UI languages.
- **Svelte 5 runes only**: `$state`/`$derived`/`$props`/`$effect`; no Svelte stores.
- **Transport boundary**: Business operations go through the loopback management API (`mom-http`) via `src/config/transport.ts` (per-window Bearer for the Tauri WebView; same-origin unauthenticated requests for the local CLI browser). The frontend `CommandAdapter` maps typed calls onto those HTTP routes; Tauri IPC is reserved for the 12 bootstrap/platform commands (window, tray, power, autostart, folder picker, notification settings/logs openers). See `scripts/command-surface.test.mjs`.
- **i18n**: route every user-visible string through keys in `en.ts` and `zh.ts`; keep both dictionaries in sync. Code comments in English.
- **Backend errors**: return `AppError` codes (`not_found`, `references_blocked`, `validation_failed`, `configuration_failed`); the frontend `CommandError` mirrors them.
- **Tests**: `.test.ts` (Vitest + jsdom, `src/test-utils/`) for component behavior, `.test.mjs` (node `--test`) for pure logic; Rust tests live in module `tests.rs` files or `src-tauri/tests/`.
- **Accessibility**: use semantic controls (Bits UI) and preserve keyboard interaction.
- **README Sync**: The README should always be in sync with README.zh-CN.

## Agent Team

Delegate through the `subagent` tool; do not perform these tasks directly:

- Documentation drafting or revision (reports, guides, README updates) → launch agent `doc`.
- Test design, authoring, execution, or review → launch agent `test`.
