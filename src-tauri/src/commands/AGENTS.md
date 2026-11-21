# Tauri Commands

## Overview

Domain modules provide shared operations and a small set of Tauri handlers for bootstrap and native platform actions. Handlers validate requests, adapt wire DTOs, and delegate backend work. This directory owns those platform commands and desktop owner hooks, not business IPC exposure, persistence, native policy, or OpenCode transport implementations.

## Directory Structure

```text
commands/
├── mod.rs          # Platform exports and blocking task boundary
├── app.rs          # Folder picker and preferences owner hook
├── autostart.rs    # Platform autostart
├── logging.rs      # Native log-directory opener
├── notifications.rs # Native notification settings opener
├── opencode.rs     # Service-target owner hook
├── power.rs        # Managed power boundary
└── updates.rs      # Fixed project-page opener
```

## Key Files

| Responsibility | File | Description |
| :--- | :--- | :--- |
| Command exposure | `mod.rs` | Re-export the small platform command set registered by the crate root and shared functions used by HTTP owner hooks and regression tests. |
| App boundary | `app.rs` | Open the native folder picker and apply saved preferences to desktop services. |
| Local service | `opencode.rs` | Reconcile native monitors after a service-target change. |

## Conventions

- **Exposure**: The crate root registers 12 Tauri IPC commands: `management_bootstrap` plus open-notification-settings, open-logs-directory, pick-project-folder, open-project-page, lid-protection read/write, tray/window open/hide/quit, and autostart read/write. Everything else is exposed through the authenticated loopback management API with desktop owner hooks. Keep platform handlers in their domain module, re-export them through `mod.rs`, and register snake_case commands in the crate root without moving persistence into IPC code. Desktop owner hooks are ordinary Rust functions, not IPC handlers.
- **Results**: Return the shared AppError contract and stable wire DTOs; validate inputs and referenced resources before invoking mutations, preserving missing, stale, and busy distinctions.
- **Resource safety**: Reject project-scoped writes before filesystem access; existing agent updates must echo backend source/content snapshots unchanged rather than regenerating JSON through JavaScript.
- **Blocking work**: Offload blocking filesystem, HTTP, chooser, and opener work through existing task helpers; retain owned publication and teardown inside the service that commits the mutation.
- **Island actions**: Require the caller's connection generation, preserve cancellation through action completion, and never retry writes or claim that cancellation withdrew an already-accepted POST.
- **Service settings**: Keep backend credentials private, preserve committed target saves despite refresh failures, and separate application-wide HTTP settings from revision-guarded proxy configuration and runtime readback.
- **Notifications**: Notify only after successful persistence or authoritative native readback; log notification failures without failing committed mutations, and test boundaries without launching native UI or real upgrades.

## Details

| Topic | File |
| --- | --- |
| Commands, DTOs and resource guards | [Command contracts](docs/command-contracts.md) |
| Service targets, Island and proxy lifecycle | [Service IPC](docs/service-ipc.md) |

## Sync

Keep this guide and linked docs in sync with changes to this directory.
