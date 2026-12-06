# Shared Styles

## Overview

Defines application-wide design tokens and semantic CSS for shell layout, headings, tables, forms,
feedback, and search. `src/app.css` composes these sheets in Tailwind's base layer so utilities
can override defaults; component-local styles remain outside this directory.

## Directory Structure

```text
styles/            # Shared sheets imported by src/app.css
├── tokens.css     # Fonts, spacing/radius scales, and theme properties
├── base.css       # Elements, focus, panel, muted helpers
├── layout.css     # Shell grid, chrome, content scrolling
├── head.css       # Headings, eyebrows, introductions
├── table.css      # Tables, badges, sticky actions, pagination
├── feedback.css   # Terminal blocks and state banners (.error, .warning, .success)
├── search.css     # Toolbar and flexible inputs
├── forms.css      # Fields, .form-grid, .form-stack, pinned actions, variants, limits, permission rows
├── roster.css     # Architecture cards
├── scrollbar.css  # Standard and WebKit scrolling containers (including desktop .sidebar)
└── responsive.css # Mobile (1024px), short viewport (600px), drawer, reduced motion
```

## Key Files

| Responsibility | File | Description |
| :--- | :--- | :--- |
| Theme and defaults | `tokens.css`, `base.css` | Native proportional UI font with CJK fallbacks, dedicated monospace code font, spacing (`--space-1`..`--space-7`) and radius (`--radius-sm`, `--radius`) scales, semantic tokens, app defaults, inherited form fonts, and visible focus. |
| Scroll ownership | `layout.css`, `forms.css`, `scrollbar.css` | Viewport-height shell, `.header` vertical padding, pinned form headings with in-flow `.form-actions`, `.form-grid`/`.num-grid` alignment, `.check-row.control-height`, and unified standard/WebKit scrollbars including `.sidebar`. |
| Table geometry | `table.css` | Separate borders, `840px` default min-width (`tableClass` overrides), non-crushing `td` wrapping, `.table-badge`/`.table-badge-muted` pills, and sticky actions on opaque panel backgrounds. |
| Search and feedback | `search.css`, `feedback.css` | Direct `.search-toolbar input` styling and `.state-banner` variants (`.error`, `.warning`, `.success`). |
| Adaptation | `responsive.css` | Shared compact-width (`1024px`: `.form-grid`/`.limits-grid`, `.permission-rule-row`, `.search-toolbar input`, `.header`), short-viewport (`600px`), and reduced-motion overrides. |

## Conventions

- **Composition**: Import shared sheets through `src/app.css` with `layer(base)`, after `tailwindcss` and
  `tw-animate-css`; keep `tokens.css` first and `responsive.css` last.
- **Theme contract**: Reuse shared semantic tokens (`--space-1`..`--space-7`, `--radius-sm`, `--radius`,
  surface/text/border/accent/status) instead of equivalent literals (avoid literal `2px`/`3px` radii and
  `rounded-[2px]`/`rounded-[3px]`); add shared values in `tokens.css` and extend both dark and light
  definitions for color-bearing tokens.
- **File ownership**: Extend the sheet matching the semantic selector's responsibility; keep page
  heading, search, feedback, form, table, and architecture-card rules out of shell `layout.css`.
- **Scroll boundaries**: Preserve `min-width: 0` on workspace/content and `min-height: 0` on flexing
  scroll regions; shell/workspace hide overflow while `.content` scrolls vertically.
- **Form boundaries**: Keep form headings visible, body content scrollable, and actions in flow rather
  than viewport-fixed; use `.form-grid` (`align-items: start`) for 2-column grids (with `.field.full, .form-grid > .full` for
  full-width spans that reset at `max-width: 1024px`) and `.form-stack` for single-column stacked forms
  (`ModelForm`, `CommandForm`, `SkillForm`, `Behavior`); preserve the same body/actions boundary in
  height-constrained dialog editors.
- **Table and search contracts**: Keep `.data-table` horizontal scroll floors via `DataTable` `tableClass`
  (`840px` default) rather than a global mobile `min-width` override; keep `overflow-wrap: break-word` on
  `td` and reserve `[overflow-wrap:anywhere]` for bounded long-text wrappers so narrow badge/type/status
  columns stay readable. Style `.search-toolbar input` in `search.css` and remove `max-width` at `<= 1024px`.
- **Safety feedback**: Keep ordinary help short and action-oriented; never mute `.state-banner.warning`/`.error`,
  credential notices, read-only state, or overwrite risks into ordinary field help.
- **Selector contracts**: Preserve `[aria-current="page"]` navigation, `.error`/`.warning`/`.success` banners,
  `.table-badge`/`.table-badge-muted`, and `.active` architecture cards together with their consumers when
  changing shared styles.
- **Adaptive coverage**: Keep shared compact-width (`1024px`—including `.limits-grid`, `.permission-rule-row`,
  and `.search-toolbar input`) and short-viewport (`600px`) overrides together and update standard/WebKit
  scrollbar selectors together (including desktop `.sidebar`); preserve drawer button display overrides
  against the Button primitive's utilities.

## Anti-patterns

- Do not import shared sheets without `layer(base)`; unlayered rules override Tailwind's layered
  utilities, including link-button colors.
- Do not make `td.row-actions` a flex container; it breaks table column-width calculation and sticky
  action alignment.

## Details

| Section | File |
| --- | --- |
| Layout and presentation contracts | [docs/layout-contracts.md](docs/layout-contracts.md) |

## Sync

Keep this guide and linked docs in sync with changes to this directory.
