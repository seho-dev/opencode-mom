# OpenCode Integration

## Overview

Integrates CLI discovery and guarded upgrades with one selected local OpenCode service. Shared transport supplies catalogs, reload, active work, usage, prompt assistance, and Mini Island without exposing credentials to the frontend.

## Directory Structure

```text
opencode/
├── mod.rs                  # Public boundary and DTO exports
├── binary.rs               # Ordered CLI discovery
├── active/                 # Validated running-session map and service tests
├── command/                # Bounded child-output collection and tests
├── generate/               # One-shot prompt assistance and tests
├── installation/           # Ownership inspection, upgrades, and tests
├── island/                 # Async Island API: projection, SSE, and synthetic tests
├── models/                 # Service catalog, configured metadata, and tests
├── plugins/                # Plugin spec, global/removal helpers, and tests
├── reload/                 # Non-retried reload and tests
├── target/                 # Private target persistence, revisions, and runtime
│   ├── mod.rs              # Statics, free fns, JsonObject, re-exports
│   ├── persistence.rs      # Selection, load/persist/validate/updated
│   ├── runtime.rs          # State, TargetRuntime, SideEffectReservation, Snapshot
│   ├── windows.rs          # Windows-specific file protection (cfg(windows))
│   └── tests.rs            # Target tests
├── token_usage/            # Bounded paging, fork attribution, cache, and tests
└── transport/              # Pinned authenticated local HTTP and tests
```

All portable OpenCode modules now live in `crates/mom-core/src/opencode`. The desktop uses these modules directly, sharing the target transition and upgrade locks. Native monitor preparations remain in desktop owner hooks.

The core modules include:

- `binary.rs` — Ordered CLI discovery
- `command/` — Bounded child-output collection
- `installation/` — Ownership inspection and upgrades
- `active/` — Strict shared active-session JSON parser
- `target/`, `transport/` — Target publication, identity reservations and authenticated transport
- `models/`, `reload/`, `plugins/`, `token_usage/` — Portable service operations
- `generate/`, `island/` — Tokio-based prompt and Island API clients

The desktop active-session service uses the shared parser. The upgrade lock is owned by mom-core.

## Key Files

| Responsibility | File | Description |
| :--- | :--- | :--- |
| Target authority | `target/`, `transport/` | Persist private selections and pin validated identity, credentials, and revision. |
| CLI ownership | `binary.rs`, `installation/`, `command/` | Resolve binaries and bound inspection, collection, and explicit upgrades. |
| Service reads | `models/`, `active/`, `token_usage/` | Validate catalog, active-work, and usage responses. |
| Mutating requests | `reload/`, `generate/` | Perform explicit bounded operations without automatic write retries. |
| Island lane | `island/` | Project public data and preserve cancellation through asynchronous actions and SSE. |

## Conventions

- **Target authority**: Use captured local selections and shared transport; fixed endpoints never fall back or bootstrap, and malformed private configuration fails closed without disabling management.
- **Credentials**: Keep passwords backend-only, use validated private-file or platform protection, and wrap temporary secret bytes immediately; never include secrets or raw response bodies in public failures.
- **Publication**: Prepare monitor guards before durable target publication, invalidate only after commit, and release transition locks before network or native work; active reservations must block conflicting target changes.
- **Identity**: Pin endpoint, authentication, backend identity, and revision across operations; validate registration and health without redirects, proxies, implicit restarts, or credential fallback.
- **Write safety**: Guard fresh identities and cancellation through dispatch, never retry possibly accepted writes or billable generation, and require explicit consent plus fresh server state for privileged answers.
- **Bounded data**: Apply shared deadlines, response and concurrency limits, validated identifiers, and fork-aware attribution; fail rather than publish partial usage, malformed state, or private provider/tool data.
- **Installation**: Upgrade only explicitly requested, proven supported installations with expected path/version guards; never use sudo, upgrade bundled binaries, alter service lifecycle, or run real upgrades in tests.
- **Installation location**: `binary.rs`, `command/`, and `installation/` live in `crates/mom-core/src/opencode`. The upgrade lock is owned by mom-core.

## Details

| Topic | File |
| --- | --- |
| Selection, credentials and transport ownership | [Target lifecycle](docs/target-lifecycle.md) |
| CLI, HTTP, Island and usage contracts | [Service operations](docs/service-operations.md) |
| Unsafe shortcuts | [Anti-patterns](docs/anti-patterns.md) |

## Sync

Keep this guide and linked docs in sync with changes to this directory.
