# Changelog

## 2.0.6 - 2026-12-17

- test: fix the provider state mock and gate the unix-only cli helper (#40)

## 2.0.5 - 2026-12-17

- ci: cut runner contention by merging lanes, collapsing the gates and pinning the supply chain (#37)
- fix(storage): evaluate the directory id once when validating metadata (#38)
- fix(desktop): enable macOS private API for tray builds
- docs: describe local management access
- refactor(management): simplify local console access
- refactor(web): load saved values in provider forms
- fix(web): render field help in a tooltip portal
- fix(island): preserve session status when request reads fail

## 2.0.4 - 2026-12-06

- refactor(web): drop partial-update intent actions from the model editor
- refactor(web): move inline field hints into a shared help tooltip
- feat(web): bound and auto-recover native management transport
- refactor(web): split editors and consolidate shared UI contracts
- refactor(rust): reorganize core, HTTP, and desktop modules
- fix(desktop): resolve deslop field-leaks, split long integration tests, migrate to Listener::bootstrap_token
- docs: refine review guidance and add interaction design skill
- refactor: extract OpenCode upgrade logic
- feat: add MCP close-unit dialog and config facade
- feat: add extracted Island window components
- feat: edit per-agent Slim extras and copy group settings
- feat: manage Slim presets and per-agent config
- refactor: split MCP proxy session into a module
- build: use Vite dev server for Tauri development
- feat: model rename migration, spell check setting and variant layout fix
- docs: update auth guidance and remove obsolete browser harness
- test: align suites with cookie session and auth policy
- refactor management transport and CLI web session auth
- docs: document workspace architecture and CLI console
- test: migrate and expand tests for workspace crates and console
- feat: add browser/CLI console with transport-based auth
- refactor: extract management API and domain crates
- build: extract Rust workspace and standalone CLI tooling

## 2.0.3 - 2026-11-12

- release: 2.0.3
- feat: preserve pagination across resource navigation
- test: cover malformed command frontmatter repair
- docs: condense feature summaries in both READMEs
- Update CHANGELOG.md

## 2.0.2 - 2026-11-12

- Preserve malformed commands for repair. (#16)
- Improve MCP Proxy diagnostics, forwarding, cleanup and process management. (#12, #13, #14, #15, #17)
- Support MCP enable toggles and project-scoped editing and deletion. (#11)
- Stream and cache large token usage histories. (#18)
- Check for updates automatically, refresh the Dashboard and confirm OpenCode restarts. (#19)
- Prevent model catalog error notification loops.
- Streamline notification documentation.

## 2.0.1 - 2026-11-10

- fix(release): repair the CI gates blocking the v2.0.1 release
- feat: reload OpenCode on tray group switch
- fix: fall back to model id when name is missing
- feat(console): improve provider and model workflows
- fix(config): omit absent fields and normalize group variants
- refactor(routes): update island, logs, plugins, settings, and tray views
- refactor(routes): update catalog and resource management views
- refactor(routes): update dashboard, groups, and core layout
- refactor(components): streamline shared components and shell controls
- refactor(config): refine config store, adapter, and test harnesses
- refactor(core): clean up types, constants, utils, and i18n dictionaries
- refactor(ui): remove unused components, obsolete styles, and update contracts
- refactor(backend): streamline tauri commands and internal modules
- feat(notifications): implement native system notifications and settings
- feat(island): enhance mini island geometry, perimeter light, and projection
- feat(groups): support group duplication and add new route verification
- ci: add change-detection script and improve workflow concurrency
- fix(macos): use an overlay titlebar and safe drag regions (#6)
- feat(logs): copy record details and retained operation traces (#5)
- fix(plugins): honor update acknowledgements and timeout budget (#4)
- fix(styles): use system UI fonts with CJK fallbacks (#3)
- fix(island): improve non-notched compact layout (#2)
