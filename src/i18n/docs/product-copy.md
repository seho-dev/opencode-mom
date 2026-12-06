# Product terminology and security copy

Paths name source modules; `settings/SettingsSearch.svelte` is relative to `src/routes/`.

## App, CLI and service terminology

- **Project and update messages**: `header.*` covers the GitHub opener; `settings.*` covers manual version checks, macOS trust guidance, and optional Star support. Keep security steps/quarantine commands equivalent across locales; Star support never gates downloads.

- **CLI update messages**: `settings.opencode*` covers local installation details, the displayed method/reason strings, explicit stable checks, exact path/version confirmation, and separate command/readback failures. Keep local-only/no-sudo/no-service-restart warnings equivalent across locales; app updates stay separate.

- **Service operation messages**: Model catalog loading/errors and lid-monitor scope describe the selected local OpenCode service, not CLI transport. Keep CLI wording for installation, updates and Shared Service bootstrap only.

- **Service target messages**: `settings.service*` separates saved target, live backend identity and CLI version; explains direct V2 HTTP loopback APIs, Basic backend passwords, no-auth without a password, and no OpenChamber UI/Bearer fallback. Busy asks users to wait/retry; validation covers direct HTTP loopback URL, positive port and backend password without claiming authentication checked. Never require manual Mini Island/lid-protection disabling or power restoration; backend monitor refresh preserves enabled preferences. Errors omit private bodies. Keep Unix account-owned 0600 plaintext storage, Windows current-account DPAPI, dedicated backend-password guidance and no account-compromise protection equivalent across locales. Never expose credentials/claim verified Windows ACL protection; Windows-native DPAPI acceptance is outside macOS host tests.

## Resource and settings terminology

- **Resource scope copy**: `scope.*` covers list-only Global/project selection, exact-root read-only notices, separate Global comparison, and forgetting folders without deleting files; describe configuration files, never live MCP status or inherited runtime configuration.

- **Prompt assistance copy**: `promptGenerator.*` supplies the shared Agent, Command and Global behavior entry/dialog. Keep editor-specific titles and requirement placeholders in both locales; preview application replaces only the draft, and saving remains separate. Preserve provider-privacy and experimental-API warnings.

- **MOM HTTP copy**: `settings.http.*` covers the General tab listener port (default 18765), LAN access/security warning, saves, and shared token rotation/one-time copy. Rotation invalidates the old token and terminates active client connections, including MCP sessions; keep this warning equivalent across locales. `settings.proxy.httpHint` directs proxy users to General for port, LAN access, and the shared MOM HTTP token; proxy-only capacity/timeout controls retain `settings.proxy.*`.

- **Settings search**: `settings.search*` labels the local finder, placeholder, result list/count, clear action, and empty state (`settings.searchLabel`, `settings.searchPlaceholder`, `settings.searchClear`, `settings.searchResults`, `settings.searchCount`, `settings.searchEmpty`); keep both locales concise/action-oriented. `settings/SettingsSearch.svelte` explicitly indexes existing labels/descriptions and technical keys across dictionaries, never user values; preserve key identities.

- **Entity enable switches and toggle aria-labels**: Entity enable switches across forms (`GroupForm`, `AgentForm`, `ModelIdentitySection`, `ProxyServerForm`) use `common.enabled` (`Enabled` / `已启用`). Table `Switch` controls supply positive-polarity, state-describing accessible names: `groups.enabledAria` (`{name} enabled` / `{name} 已启用`) and `mcp.enabledAria` (`{name} enabled in {scope}` / `{scope}中的 {name} 已启用`); proxy server enable/disable action buttons use `mcp.proxy.enableAria` (`Enable {name}` / `启用 {name}`) and `mcp.proxy.disableAria` (`Disable {name}` / `禁用 {name}`). Keep placeholders matching across locales.

- **Notification permission**: `settings.notifications*` separates saved preferences from OS authorization and delivery. macOS may show the first native authorization dialog; Windows guides the installed app through system notification settings, not an equivalent dialog. Keep pending, denied, unavailable and unknown states explicit in both locales, with settings/manual-refresh guidance and fixed errors that never include backend content. Index permission guidance using static bilingual search keys.

## Dashboard and Island terminology

- **Dashboard copy**: `dashboard.*` covers runtime selection, Quick Actions, configured-resource counts, lazy MCP Proxy status, and independent usage periods. Translate input/output chart abbreviations; unavailable proxy readback never claims zero services or a running gateway.

- **Island copy**: `island.*` covers compact native UI, public messages, permissions/questions, unknown/disconnected status and explicit ambiguous/409 retry states; `island.compact.*` supplies non-notched short status/count labels with full accessible counts in existing keys. Every screen defaults compact; notch geometry changes density only. `settings.island*` covers the macOS-only switch and local V2 Shared Service; closing/disabling never means rejecting requests or interrupting sessions.

- **Dashboard MCP Proxy labels**: Reuse `mcp.proxy.running`/`mcp.proxy.stopped` for runtime state; `settings.proxy.*` is settings copy, not gateway state. Cover successful running/stopped rendering in both locales and unavailable readback.
