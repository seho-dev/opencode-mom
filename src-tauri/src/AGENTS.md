# Rust Backend Modules

## Overview

Rust crate root for configuration persistence, resource management, group projection, and desktop lifecycle. Domain modules own operations; a small set of `commands/` handlers exposes Tauri bootstrap and platform actions, while business operations use the authenticated loopback management HTTP API. `lib.rs` initializes shared services and coordinates shutdown.

## Directory Structure

```text
src/
├── lib.rs               # Tauri initialization and shutdown
├── logging/             # Opt-in local diagnostic recording, retention and bounded queries
├── commands/            # Bootstrap/native platform commands and domain code shared with HTTP owners
├── (models, paths)      # Migrated to mom-core; re-exported by lib.rs
├── agents.rs            # Agent discovery and mutations
├── groups.rs            # Group lifecycle
├── (projection)         # Migrated to mom-core; re-exported by lib.rs
├── http_server.rs       # Application-wide HTTP listener
├── mcp_proxy/           # MCP gateway service
├── notifications.rs     # Native OS notifications for OpenCode events
├── island/              # Native Mini Island
└── power/               # Lid protection
```

## Key Files

| Responsibility | File | Description |
| :--- | :--- | :--- |
| Desktop ownership | `lib.rs` | Initialize captured state and coordinate service shutdown. |
| Persistence | `crates/mom-core/src/models.rs` | Own app config types and serialized writes; holds the single `config_write_lock`. Re-exported as `pub use mom_core::models`. |
| Native notifications | `notifications.rs`, `notifications/permission.rs` | Monitor OpenCode events; separate saved preferences from native OS authorization and fixed settings actions. |
| Scope authority | `crates/mom-core/src/paths.rs` | Resolve Global sources and isolated project roots. Re-exported as `pub use mom_core::paths`; `paths/tests.rs` split is pending in the test lane. |
| Preserving edits | `crates/mom-core/src/document.rs`, `crates/mom-core/src/jsonc.rs` | Choose plain writes or JSONC path patches. |
| Resource publication | `crates/mom-core/src/resource_file.rs` | Validate source snapshots and retain recovery backups on failure. Re-exported into the desktop crate as `pub(crate) use mom_core::resource_file`, so it stays crate-private there. |
| Group application | `src-tauri/src/groups.rs`, `crates/mom-core/src/projection.rs` | Persist selections and project group-owned mappings. `projection` is re-exported as `pub use mom_core::projection`. |

## Conventions

- **Ownership**: Keep domain work outside thin platform handlers and initialize captured paths once; the crate root registers only 12 Tauri IPC commands (management bootstrap plus notification-settings/log/project openers, lid protection, tray/window control, and autostart). Business operations are served through authenticated management HTTP with desktop owner hooks; use the [command](commands/AGENTS.md), [OpenCode](../../crates/mom-core/src/opencode/AGENTS.md), [Island](island/AGENTS.md), and [power](power/AGENTS.md) guides for their contracts.
- **Persistence**: Share the existing app-config write lock and atomic save path; preserve unrelated selection fields, symlink targets, and modes rather than replacing document ownership rules.
- **Resource scope**: Keep project resources exact-root and read-only; omitted scope remains Global, and forgetting a project must never delete filesystem content or change Global paths.
- **Mutation safety**: Echo backend source/content snapshots unchanged, reject stale sources and protected references, and use checked resource publication with recovery backups for existing-file edits.
- **Document edits**: Patch only owned JSONC paths, preserving unrelated comments and residual mappings; distinguish plain document writes from guarded resource replacement before choosing a write API.
- **Service boundaries**: Reuse the selected local transport and backend-only credential handling; never rediscover service targets or expose secrets through frontend state, errors, logs, or events.
- **Completion semantics**: Publish runtime changes only after persistence; notification or post-commit cleanup errors must not misrepresent a successful save as rollback or discard a rotated key.
- **Validation**: Follow the documented main/helper toolchain boundaries and narrow test seams; use temporary paths and mocks, never native policy or real service mutations in automated coverage.

## Details

| Topic | File |
| --- | --- |
| Configuration and resource safety | [Configuration contracts](docs/config-contracts.md) |
| Desktop ownership and validation | [Runtime lifecycle](docs/runtime-lifecycle.md) |
| Local diagnostic logs | [Logging contracts](logging/AGENTS.md) |

## Sync

Keep this guide and linked docs in sync with changes to this directory.
