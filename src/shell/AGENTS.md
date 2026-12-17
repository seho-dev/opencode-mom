# App Shell

## Overview

Provides persistent application chrome, desktop/mobile navigation, appearance controls, feedback,
and the loading overlay. `AppShell` renders route content; `src/routes/+layout.svelte` supplies
the route content to `TransportGate`, which establishes the management session before mounting
the console. Desktop connection failures retry native bootstrap. The local-only CLI browser console
requires no sign-in.

## Directory Structure

```text
shell/
├── TransportGate.svelte       # Management session and connection recovery
├── AppShell.svelte            # Chrome, route composition, update polling
├── AppHeader.svelte           # Mobile menu, appearance, GitHub
├── AppSidebar.svelte          # Desktop links, version, new-version hint
├── MobileNavigation.svelte    # Focus-managed navigation drawer
├── navigation.ts              # Shared routes and active matching
├── AppearanceControls.svelte  # OpenCode restart, theme, locale
├── ConfigFeedback.svelte      # Errors and notices to toasts
├── toast.svelte.ts            # Reactive queue and dismissal
├── Toaster.svelte             # Keyed rendering and exit state
├── SplashScreen.svelte        # Reusable loading overlay
└── __tests__/                 # Context-backed shell coverage
```

## Key Files

| Responsibility | File | Description |
| :--- | :--- | :--- |
| Composition | `AppShell.svelte` | Owns route-content framing and shared feedback mounting. |
| Routing | `navigation.ts`, `MobileNavigation.svelte` | Change route definitions and drawer behavior together. |
| Preferences | `AppearanceControls.svelte` | Restarts OpenCode after confirmation, and changes theme/locale. |
| Feedback | `ConfigFeedback.svelte`, `toast.svelte.ts`, `Toaster.svelte` | Connects command recovery and notices to the shared toast queue. |

## Conventions

- **Shared navigation**: Change routes through `navigationItems`; both navigation components use
  `isNavigationItemActive` for `aria-current`. Preserve exact-root and slash-delimited descendant matching.
- **Build version**: Sidebar and mobile drawer import `version` from root `package.json` and render it bare via
  `header.version` (no `VERSION` prefix); no native request is needed.
- **Update hint**: `AppShell` checks updates once ~5 seconds after mount and then every 2 hours, storing the
  result in `config.updateCheck`; failures are silent. The sidebar shows a hint only when
  `updateCheck.updateAvailable` is true, and it opens the release page — nothing is downloaded or installed.
  Reload OpenCode lives in the header via the leading `AppearanceControls` icon (`config.reloadOpencode`),
  which confirms first because it can cancel pending requests; the Dashboard has no reload action.
- **Shell composition**: Keep `ConfigFeedback` and `Toaster` at shell scope, not inside individual pages;
  the route layout owns the separate `SplashScreen` instance.
- **Control guards**: Disable the header restart during `reloading`, `switching`, or an open confirmation;
  disable the update hint while its open request is in flight; change theme and locale through config methods.
  See the linked interaction contracts for exact guards.
- **Accessible interactions**: Preserve drawer focus restoration, keyboard trapping, and navigation
  completion; guard duplicate GitHub opens, toast failures, and invalidate late responses on teardown.
- **Feedback ownership**: Preserve conflict-specific recovery actions and consume success notices once;
  use the toast API rather than mutating the reactive queue.
- **Component tests**: Render with `Harness` and `wrapperProps: { config }`; assert translated accessible
  roles and invoke captured recovery callbacks in feedback tests.

## Details

| Section | File |
| --- | --- |
| Interaction and feedback contracts | [docs/interaction-lifecycle.md](docs/interaction-lifecycle.md) |

## Sync

Keep this guide and linked docs in sync with changes to this directory.
