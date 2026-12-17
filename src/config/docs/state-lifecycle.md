# Configuration state and mutation lifecycle

Source-relative paths below are relative to `src/config/`, not this docs directory.

## Mutations and lossless source snapshots

- **Provider/model editor writes**: `createProviderFields`/`updateProviderFields`/`createModelFields`/`updateModelFields` are tracked `run()` writes with a `null` payload snapshot, because the sent `fields` are `FieldOp` patches and the credential-bearing sections are fetched separately. The call resolves the returned `{ summary, revision }` instead of a saved record, and provider/model success still refreshes.

- **Section reads**: `getProviderSection`/`getModelSection` are untracked reads that require the caller's `expectedRevision`; a stale revision is a typed failure, not a silent reread. Secrets arrive only when a caller explicitly asks for that section, and they never enter `draftRecovery`, `error.detail`, or `localStorage`.

- **Mutation lifecycle**: Use `run(operation, payload, action)` for tracked writes; successful provider/model/agent/group writes then refresh, while MCP/skill writes return saved entries without a global refresh. Committed upstream mutations (plugin update/removal) keep their success across later target changes; see [update and removal target generations](command-contracts.md#update-and-removal-target-generations).

- **Error outcomes**: `serializeError` accepts only the five known `outcome.disposition` string values and drops anything else; the result keeps existing `code`/`message`/`detail` fields unchanged. Unknown dispositions fall back to absent rather than being guessed. The values live in an inline union on `CommandError`; no named TypeScript vocabulary is exported.

- **Committed subset**: `applied` means the mutation committed, not that the local readback succeeded. `reloadOpencode` uses it for refresh failure after a trusted ACK; provider/model editors use it for post-publication readback failure. Those editor workers mark returned pre-commit failures `not_applied`. A plain rejection or lost worker result is not evidence that nothing changed.

- **Agent snapshots**: Forward `mutation.expectedPath`/`expectedContent` unchanged from frozen backend `sources[].resolvedPath`/`content`; never rebuild the content token from JavaScript raw JSON. Updates require both fields; create is unchanged.

## Request and reload ownership

- **Request ownership**: Preserve separate state/catalog sequence counters; only the newest response updates values or errors. State loading uses an outstanding-request count; catalog loading belongs to its latest request.

- **Refresh failures**: Automatic refresh tolerates catalog failure after a successful mutation. Explicit `refreshAll` or reload rejects state or catalog failure and reports it only through `config.error`; automatic and local catalog reads report through `catalogError`. Failed catalog loads retain the previous catalog.

- **Store instance lifetime**: The transport gate creates one config store on the first successful management probe. A same-page 401 followed by session recovery reuses that store, so in-memory state such as the preference fence survives; a page reload or new tab builds a fresh store. This does not establish any cross-client coordination: different stores or clients in the same process are not synchronized and concurrent management remains last-writer-wins.

- **Reload lifecycle**: `reloadOpencode` invokes the selected service configuration reload before refreshing, prevents overlapping reloads, and holds the splash until completion. Initialization also waits for its catalog attempt. The two phases are distinct: a reload rejected before dispatch keeps its backend `outcome` unchanged, while a trusted successful ACK followed by a failed `refreshAll` still rejects and keeps the existing readback UX but reports the refresh error as `applied`. That annotation means the reload is committed and must not be replayed; only the local reread failed. See [update and removal target generations](command-contracts.md#update-and-removal-target-generations).

## Drafts and committed preferences

- **Draft recovery**: Snapshot non-secret failed payloads with `structuredClone`; `reloadKeepingDraft` preserves recovery and form versions. A failed refresh preserves recovery, and a successful full refresh clears it and resets forms only if no new recovery appeared during the read. Explicit discard clears recovery before refreshing.

- **Secret drafts**: MCP/skill/provider/model create/update failures retain no payload or error detail and use a generic message; leave sensitive content in its original form. A validated error `outcome` is preserved so the UI can still distinguish not-dispatched from unknown without exposing credentials.

- **Selection**: Apply `selectedGroupId` from app state, defaulting missing values to `null`; do not infer selection from `Group.isEnabled` or update it before refreshed state arrives.

- **Preferences**: Apply theme/locale optimistically to state and the document. On a failed save only `not_dispatched`, `not_applied`, or an untagged rejection restores the previous values; `unknown`/`partial` keeps the optimistic values and fences further preference writes in this store, and `applied` also fences writes until an authoritative read succeeds. A GET readback is observation only — it cannot rule out a delayed write and never clears an `unknown`/`partial` fence. An `unknown`/`partial` fence clears only when the store is rebuilt (page reload or new tab), never within the same store. No preference write is retried automatically.

## Explicit project resource scope

- **Project browsing**: Default `projects` to `[]` and `selectedProjectId` to `null`; normalize stale IDs to Global. Picker calls stay lazy; add/remove/select use independent `projectSaving` guards and commit only after persistence, without service reload/catalog refresh/draft recovery. Project versions protect local commits from older global snapshots.

- **Resource scope**: Agent/MCP/skill facades take optional explicit project IDs; absent/null means Global with unchanged IPC payloads. Never infer scope from shared selection or replace global `agents` with project reads. Writes may forward a project ID for backend rejection; Global writes keep their lifecycle.

## Regression harness

- **Regression harness**: Tests use `node:test`, injected adapters, and Vite `ssrLoadModule`; close each Vite server in `finally`. Pass `false` to `createConfigStore` when catalog work is intentionally excluded. Shared `__tests__/vite-harness.mjs` exports `createServer(options)`, `withServer(fn, options?)`, and `deferred()`: `withServer` runs the callback with a server and closes it in `finally`, so one callback may load several modules and existing file-level shared callbacks with subtests keep their lifetime.

## Implementation references

| Responsibility | File | Description |
| --- | --- | --- |
| Shared state | `store.svelte.ts` | `createConfigStore(adapter, catalogOnRefresh, initialize)` exposes reactive getters, actions, island facade methods, and operation-specific errors. |
| Context access | `context.ts` | `setConfig` and `getConfig` share the store through a private `Symbol('config-store')`. |
