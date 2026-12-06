# Lazy command and service contracts

Source-relative paths below are relative to `src/config/`, not this docs directory.

## Ownership

This directory connects typed command calls to shared application state and Svelte context. The adapter translates backend payloads; the store coordinates initialization, mutations, refreshes, preferences, and failed-draft recovery. Resource, app metadata, and manual-update facades remain lazy rather than becoming part of the global configuration snapshot. `getMomHttpSettings`/`setMomHttpSettings` are lazy, untracked pass-throughs for application-wide `{ port, allowLan }`; revision-guarded MCP proxy settings exclude these fields, and neither HTTP nor proxy saves refresh global config or retain failed drafts.

## Command translation and lazy tools

- **Adapter injection**: `createTauriAdapter` translates the native/platform command subset. The runtime adapter is `createTransportBootstrap`: business operations use the authenticated loopback management HTTP API, while only native/platform actions use Tauri IPC. Do not target the unregistered legacy command names for business operations.

- **Manual updates**: `getAppInfo`, `checkForUpdates`, and `openProjectPage` pass through typed results/errors without tracked mutations, snapshot fields, refreshes, or startup prefetch; only `openProjectPage` carries `{ page }`.

- **OpenCode CLI**: `getOpenCodeInstallation`/`checkOpenCodeUpdate`/`upgradeOpenCode` lazily pass through to `opencode_get_installation`/`opencode_check_update`/`opencode_upgrade`; upgrade sends `expectedBinaryPath`, `expectedVersion`, and `targetVersion`. Preserve results/errors without global mutation tracking, refresh, retries, or startup checks.

- **Prompt generation**: `generatePrompt(request)` forwards to `opencode_generate_prompt` through the service-target guard, without `run()`, refresh, retries, draft recovery or retained input/output. Rust owns preset instructions; applying generated text and saving remain separate form actions.

- **Provider/model editors and sections**: `getProviderEditor(id)` → `get_provider_editor`, `getProviderSection(id, expectedRevision, section)` → `get_provider_section`, `getModelEditor(ref)` → `get_model_editor`, `getModelSection(ref, expectedRevision, section)` → `get_model_section`. Editors return `{ summary, revision }` with an opaque revision. Sections are `package | api_key | base_url | headers` for providers and `settings | headers | variants` for models; each requires the caller's `expectedRevision` and returns `Option<unknown>`. These are explicit revision-gated reads of local files, not an authenticated HTTP surface, and they do not refresh global config or enter mutation tracking.

- **Provider/model field writes**: `createProviderFields({ name, fields })`, `updateProviderFields({ id, expectedRevision, fields })`, `createModelFields({ providerId, id, fields })`, `updateModelFields({ ref, expectedRevision, fields })` map to `create_provider_fields`, `update_provider_fields`, `create_model_fields`, `update_model_fields`; model wires are `modelRef`-cased. They run through `run()` because global state holds providers/models, return the resulting editor, and never send a whole `ProviderDef`/`ModelDef`. The legacy `create_provider`/`update_provider`/`create_model`/`update_model` commands still exist in the backend but are not registered, so the adapter must not target them.

- **Field operations**: `FieldOp<T>` (owned by `src/types/editor.ts`) is `{ op: 'preserve' } | { op: 'replace', value: T } | { op: 'clear' }`. Omitted fields and `preserve` keep stored values; `clear` removes optional fields except for the documented model-name normalization. Returned pre-commit editor errors carry `not_applied`; post-commit readback failures carry `applied`. A lost worker result may have no outcome and must not be treated as a confirmed rejection.

- **Plugin package updates**: `updatePluginPackage(target)` forwards to backend `update_plugin_package` with Global-only scope. Updating validates Global eligibility and health before dispatch; HTTP 204 from the runtime confirms success and resolves void. The subsequent UI runtime list query is an independent read where status-unavailable warnings do not alter the confirmed update. On network timeout or bad HTTP status, the outcome is unknown without automatic retries. Safe diagnostic categories surface as `detail` strings on the existing `configuration_failed` code. See [update and removal target generations](#update-and-removal-target-generations).

- **Mutation outcome evidence**: Errors may carry optional `outcome: { disposition }`. The Rust enum is `MutationDisposition` (`not_dispatched | not_applied | applied | partial | unknown`); the frontend type is a plain inline string union on `CommandError.outcome`. The backend sets it from dispatch evidence, the store validates and preserves it, and secret-draft normalization keeps the disposition while dropping payload detail. Editor forms prevent resubmission after `unknown` or `partial` and treat `applied` as already saved; no automatic retry is performed.

- **Editor versus upstream evidence**: Provider/model editor workers annotate returned pre-commit errors as `not_applied` and preserve existing outcomes. Plugin update/removal use their upstream dispatch evidence; an untagged error or lost worker result must not be treated as confirmed no-change.

- **Native OS notifications**: `getNotificationSettings()` and `setNotificationSettings(settings)` lazily forward to backend `get_notification_settings` / `set_notification_settings` with typed `NotificationSettings` (`{ enabled, agentCompleted, approvalRequired, agentError }`). They are untracked pass-throughs without `AppState`, snapshots, recovery, prefetch, or `localStorage`; `enabled` defaults `false` and the three categories default `true` but have no effect when off. Failure surfaces as `CommandError`, matching the frontend type. OS notification settings and DND / Focus modes govern delivery; Windows requires the installed app.

- **Notification permission**: No-argument `getNotificationPermission`, `requestNotificationPermission`, and `openNotificationSettings` map to `get_notification_permission`, `request_notification_permission`, and `open_notification_settings`. Get/request accept only `prompt | granted | denied | unavailable | unsupported`; malformed results fail with a fixed `configuration_failed` message. Permission stays outside saved preferences and global state. Reads never request authorization or open settings. Only explicit user actions request permission; a master off-to-on change saves successfully before requesting, while categories, disabling, failed saves and stale completions never request. Authorization failure cannot roll back a confirmed preference save.

## Local diagnostic logs

`getLoggingState`, `setLoggingEnabled`, `queryLogs`, `openLogsDirectory` and `clearLogs` are lazy, untracked adapter pass-throughs. They neither prefetch at startup nor enter `AppState`, `AppPreferences`, draft recovery or localStorage. Enablement is persisted by Rust as `state.loggingEnabled`, independently of theme/locale preferences.

`setLoggingEnabled` forwards only `{ enabled }`; `queryLogs` forwards `{ query }` with the type/status/time/operation filters and opaque cursor unchanged. Other logging commands have no payload. Never wrap all IPC calls in a payload/error logger: request bodies and raw errors can contain credentials or private content. The Settings section owns confirmed switch readback; `/logs` owns its bounded pages and operation detail requests.

## Service targets and monitor readback

- **Service target**: Keep `getOpenCodeServiceStatus`/`setOpenCodeServiceTarget(url, password?)` lazy and outside global mutation/draft tracking; preserve omitted/null/empty password IPC semantics. Pending saves block catalog/usage reads; success increments read-only reactive `serviceTargetVersion`, invalidates old catalog/usage responses and clears only catalog data, never config/preferences/form versions. Island/lid sections reread native status on that version without remounting/toggling preferences, reject old-version readback and defer one latest read through pending reads/saves. Failure preserves version, catalog/global state and drafts; never retain passwords/private failures.

- **Lid target readback**: Successful target-version changes clear target-local errors while preserving the confirmed enabled preference and queue one latest native read through pending reads or saves. The switch reflects only that preference; the frontend does not display protection phases or session counts, or claim that protection is active.

## HTTP and MCP Proxy payloads

- **HTTP and Proxy facades**: `getMomHttpSettings`, `setMomHttpSettings`, `rotateMomHttpKey`, `getMcpProxyState`, `getMcpProxySettings`, `saveMcpProxySettings`, `getMcpProxyServer`, `createMcpProxyServer`, `updateMcpProxyServer`, `deleteMcpProxyServer`, `importMcpProxyServer`, and `closeMcpProxyUnit` stay lazy adapter pass-throughs: no `run()`, `AppState`, global `draftRecovery`, localStorage, or catalog/config refreshes. Listener writes carry only `{ settings: { port, allowLan } }`; proxy writes carry only enabled, idleTimeout, maxUnits, revision, and expectedRevision.

- **Shared HTTP token**: `rotateMomHttpKey()` invokes `rotate_mom_http_key` without arguments and returns the generated string directly. Rotation is independent of Proxy enablement and reads, and neither results nor failures enter shared state or recovery. HTTP settings remain `{ port, allowLan }`, without a token or revision. The General dialog alone owns one-time display and cleanup.

## Island wire contracts

- **Island facade**: Keep Island commands lazy and outside global mutations; `initialize = false` avoids startup app/catalog reads, and Island preferences apply without persistence. `setIslandView` forwards shared `IslandView` (`compact`/`peek`/`expanded`) to `set_island_view` as `{ view }`. Permission decisions use shared `once`/`always`/`reject`; Always requires explicit consent, backend-owned pending identity/save-rule validation, and no custom rule payload/MOM persistence. Propagate ambiguous/409 failures unchanged; never retry writes or treat conflicts as success.

- **Island generation guard**: Messages/send/permission reply/question reply/cancel/interruption require the caller's displayed generation as the final numeric argument; forward exact `expectedConnectionGeneration` without defaults/current-state autofill. Backend rejects stale epochs before target reads/mutations; propagate conflicts without new-generation retries. Cache snapshot/refresh/view calls stay unchanged.

## Update and removal target generations

- **Committed upstream mutations**: `updatePluginPackage(target)` and `removePluginDeclaration(plan)` run through the service-target guard with `committedMutation` set. A validated generation snapshot is still required before dispatch, but the post-call check is skipped: an acknowledged runtime write stays committed even when the service target changes mid-flight.

- **Reads stay strict**: Every other guarded call, including the plugin runtime list read that follows an update, still revalidates the generation and discards stale responses. Post-commit target movement never rewrites the confirmed write as failure.

- **Reload ACK versus refresh failure**: `reloadOpencode` separates two phases. Phase 1 is `adapter.opencodeReload()`; a resolved promise is a trusted backend ACK (`204`, or `applied` outcome) and commits the reload. Phase 2 is `refreshAll()`. If phase 1 fails, the backend error is reported unchanged — including `not_dispatched` versus `unknown`. If phase 1 succeeds and phase 2 fails, the call still rejects and the normal readback/recovery UX still runs (the store keeps `config.error`, `reloading` clears in `finally`, and form/draft state is untouched by the `refresh` failure), but the reported error is the refresh error with `outcome: { disposition: 'applied' }`.

- **No replay**: `applied` means the reload already landed on the service; the failed part is only the local reread. Retrying the reload would re-dispatch an acknowledged mutation. The correct user action is a plain refresh/readback (`refreshAll`, `reloadKeepingDraft`, or route-level refresh), never a second `reloadOpencode`. UI and future callers must treat `applied` as "do not replay this mutation", which is distinct from `unknown` (may have landed, verify by read before deciding) and `not_dispatched` (safe to re-attempt).

- **Store-side evidence**: Plugin update/removal errors carry outcome only from the backend dispatch path (`not_dispatched`, `unknown`); their success resolves void and no `applied` is emitted for them. Removal has no outcome tagging at all beyond those inherited backend errors.

## Implementation references

| Responsibility | File | Description |
| --- | --- | --- |
| Command boundary | `adapter.ts`, `transport.ts` | `CommandAdapter` defines operations; `createTauriAdapter(invoke)` maps the native/platform command subset, and `createTransportBootstrap` routes business operations to the authenticated loopback HTTP API. |
| Compatibility | `adapter.ts` | `groupTypeToWire` writes `opencode`/`slim`/`oh-my-openagent`; `groupTypeFromWire` accepts only frozen wire types `opencode`/`slim`/`oh-my-openagent` and rejects unknown/legacy values (`native`/`omo`). |
| Shared pure core | `crates/mom-core/` | `mom-core` crate re-exported through `src-tauri/src/lib.rs`: `error` (codes, `MutationDisposition`, `MutationOutcome`, `AppError`) plus `jsonc` and `agents_md`. No Tauri dependency, so its check/clippy/dependency tree run without the desktop crate. |

## Prompt regression coverage

`__tests__/prompt-generation.test.mjs` covers one-shot generation IPC, private-state isolation and service-target guards.

`__tests__/resources-bridge.test.mjs` covers resource-write refresh isolation and, separately, provider/model create/update recovery redaction: failed payloads set `draftRecovery.payload` to `null`, `error.detail` is undefined, the validated `outcome` survives, and the canaries never appear in serialized `[store.error, store.draftRecovery]`. That proves the store recovery path only; it is not evidence that provider/model handling is secret-safe end to end.

### Token usage snapshots

`loadTokenUsageSnapshot(refresh, knownRevision)` uses the service-target read guard. The backend owns the five-minute cache and background single-flight refresh. `updatedAt: null` means no successful data; an empty record array with a matching `resultRevision` means unchanged data. Poll only while refreshing, stop on unmount, and discard responses after target changes.
