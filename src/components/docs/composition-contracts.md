# Page, resource and dashboard composition

Source-relative paths below are relative to `src/components/`, not this docs directory.

## Ownership

Reusable controls, overlays, feedback, and app-level table, form, dashboard, and configuration components. Bits UI powers selected headless primitives; other families wrap native HTML or Lucide icons. Domain-aware dashboard components sit alongside otherwise prop-driven UI building blocks.

## Forms, controls, and tables

- **Table and heading ownership**: `DataTable` (`DataTable.svelte`) receives `label`, a table-content snippet, `total`, optional `pageSize` (default `5`), and optional `tableClass` for per-table minimum width overrides (default `840px` from `.data-table` in `../styles/table.css`; e.g., `min-w-[600px]` for 3-column builtin agents, `min-w-[720px]` for 4-column tables, `min-w-[980px]` for 6-column `skills`/`mcp`); callers own row selection. Use `.table-badge` / `.table-badge-muted` (`white-space: nowrap`, `--radius-sm`) for inline pill badges, and apply `[overflow-wrap:anywhere]` only on bounded long-text wrappers inside cells so narrow badge/type/status/numeric columns are never crushed. `PageHead` retains explicit `actions` snippet precedence over `children`, while routes unify on `{#snippet children()}` for header actions. Detail pages render `PageHead` directly without wrapping it in redundant Tailwind override `<div>`s (`head.css` already owns header wrapping and title overflow).

- **Form ownership**: Wrap headings/editors in `FormPage`; `active={false}` keeps read-only details in normal flow without remounting children. Keep `.form-body`/`FormActions` siblings inside native forms so only fields/notices scroll and submit/keyboard behavior stays native; dialog editors reuse this boundary within available height. Ordinary help uses `.field-hint`/`.form-hint`; safety feedback retains separate semantics.

- **Partial-update field actions**: `FieldIntentActions.svelte` renders the shared per-field action bar for `Clear {field}` and `Keep existing` (`edit` mode) / `Discard changes` (`copy` mode), plus optional status text, lazy-load action (`Load existing {field}`), and inline load-error alert. It is hidden when `mode === 'new'`.

- **Switches and checkboxes**: Single boolean toggles use `Switch` (`switch/switch.svelte`), which supports `bind:checked`, `onchange`, and `onCheckedChange?: (checked: boolean) => void`. Always use positive-polarity labeling (ON = enabled/visible; never invert labels to "Disabled" or "Hidden"—negate backing fields such as `disabled`/`hidden` at the binding boundary). Pair form switches (`id`) with `<label for="...">`; table-cell switches supply a state-describing `aria-label` (e.g. `groups.enabledAria`, `mcp.enabledAria`). Multi-select option sets (such as model modalities or Island multiselect questions) use `Checkbox` (`checkbox/checkbox.svelte`).

- **Select and Combobox truncation**: `Select` (`Select.svelte`) and `Combobox` (`combobox/combobox.svelte`) must keep `min-width: 0` on their root/trigger/input containers and wrap displayed labels in inner text elements (`.select-label-text` inside `.option-label`/`.select-label` in `Select.svelte`; `.combo-list button > span` in `combobox/combobox.svelte`) with `min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;` so long labels ellipsis cleanly without forcing grid or row overflow.

- **Dialogs and Toasts**: `Dialog.Content` (`dialog/dialog-content.svelte`) enforces a viewport height cap (`max-h-[calc(100dvh-32px)] overflow-y-auto`) so tall modal content scrolls safely within the viewport, and `Dialog.Footer` (`dialog/dialog-footer.svelte`) wraps actions cleanly (`flex-col-reverse` on narrow viewports, `sm:flex-row sm:flex-wrap sm:items-center sm:justify-end`). `Toast` (`toast/toast.svelte`) renders an inline single action beside untitled descriptions, wraps `actions` (or titled single actions) into a `flex-wrap items-center justify-end` action row, and wraps long titles/descriptions with `[overflow-wrap:anywhere]`.

## Resource and prompt workflows

- **Scope picker**: Select supports opt-in always-search, pinned choice, stacked path hints, and globe icons. ResourceScope persists only through config, restores confirmed selection on failure, treats native picker cancellation as a no-op, and disables management during writes, not list reads. Forgetting a folder never deletes files.

- **Prompt generation**: `PromptGenerator.svelte` shares one entry and preview dialog across Agent, Command and Settings Global behavior editors; it reads model options only while open and replaces the local draft only after confirmation, without saving. Global behavior uses the `behavior` kind and cannot apply previews while inactive or during document reads/saves.

## Dashboard hierarchy

- **Dashboard hierarchy**: Keep runtime tiles compact/readable when switching is unavailable; the featured workbench owns current-group identity/bindings. `RuntimeCard` has exactly two variants, `tile` and `featured`. Telemetry panels retain independent controls and panel-boundary alignment; responsive changes preserve Heatmap scrolling and roving keyboard focus.

## Implementation references

| Responsibility | File | Description |
| --- | --- | --- |
| Resource browsing | `ResourceScope.svelte`, `ResourceScopeNotice.svelte`, `GlobalDestination.svelte` | Saved root selection shared only by MCP/Agent/Skill lists; read-only details and explicit Global forms. |
| Table composition | `DataTable.svelte`, `Pagination.svelte`, `EmptyTableRow.svelte` | Table contents come from callers (`tableClass` sets per-table min-width floors); pagination controls do not slice rows. |
| Page/form composition | `PageHead.svelte`, `FormPage.svelte`, `FormActions.svelte`, `FieldIntentActions.svelte` | Snippet-based heading (`{#snippet children()}`), available-height page frame, in-flow footer, and shared partial-update field actions. |
| Boolean and multiselect controls | `switch/switch.svelte`, `checkbox/checkbox.svelte` | Positive-polarity `Switch` (`onCheckedChange`) for single boolean toggles; `Checkbox` for multi-select option sets. |
| Pickers and overlays | `Select.svelte`, `combobox/combobox.svelte`, `dialog/dialog-content.svelte`, `dialog/dialog-footer.svelte`, `toast/toast.svelte` | Ellipsis-safe pickers (`min-w-0` + inner text wrapper), viewport-capped scrolling dialogs with wrapping footers, and wrapping multi-action toasts. |
| Dashboard | `dashboard/RuntimeCard.svelte`, `dashboard/SwitchGroupDialog.svelte`, `dashboard/ActivityHeatmap.svelte`, `dashboard/TokenUsageChart.svelte` | Runtime switching with `RuntimeCard` variants `tile` and `featured`, activity-calendar display, and token trend visualization. |
| Configuration feedback | `configuration/Diagnostics.svelte`, `configuration/read-error.ts` | Diagnostic messages and inspection of unknown errors. |
