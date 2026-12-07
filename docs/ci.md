# CI and Release Pipelines

Sources: `.github/workflows/ci.yml`, `.github/workflows/release.yml`, `scripts/ci-changes.mjs`.

## Change detection

The `changes` job runs on every trigger (push to `main`, `pull_request`, `workflow_dispatch`, `workflow_call`) and emits `code=true|false`.

`scripts/ci-changes.mjs` diffs the push event's `before..head` range or the pull request's `base...head` range, then classifies paths:

| Path | Docs-only |
| :--- | :--- |
| `README.md`, `README.xx.md` | yes |
| `AGENTS.md` (any directory) | yes |
| top-level `docs/**` and any `**/docs/**` under `src/` or `src-tauri/` | only `.md`/`.markdown`/image extensions |

Missing or unavailable base commits, manual runs, and nonempty `CI_REF` inputs force full validation (`code=true`). Invalid HEAD SHAs or diff errors fail `changes`, so the required gates cannot pass.

No `paths-ignore` exists on the trigger. Docs-only pushes and PRs run the `changes` job and the required aggregator gates; the heavy jobs skip, the gates report `success` against an expected `skipped`, so branch protection keeps a stable check set.

Workflow and script changes always require full validation. Editing only `docs/ci.md` runs the lightweight change detector and gates, not the heavy jobs.

## CI jobs

| Job | Runner | Runs when | Purpose |
| :--- | :--- | :--- | :--- |
| `changes` | ubuntu-24.04 | always | classify diff |
| `frontend` | ubuntu-24.04 | `code` | version check, `node --test` (release-version, ci-changes, command-surface), `npm run check` (Biome), `npm run check:types` (Svelte/TypeScript), Rust fmt (parent + helper), unit + component tests, `npm run build`, upload `frontend-${{ github.run_id }}` |
| `native-checks-windows` | windows-2022 | `code` | Clippy `-D warnings` + backend tests, both blocking |
| `native-checks-macos` | macos-15 | `code` | helper fetch/check/test/clippy, backend clippy + tests, GUI publication/signal shutdown (2 gated cases) |
| `native-package-windows` | windows-2022 | `code` | frontend artifact → NSIS build → exact-artifact assert |
| `native-package-macos` | macos-15 | `code` | frontend artifact → app + DMG, archive when `inputs.ref` set |
| `core-linux` | ubuntu-24.04 | `code` | `crates/mom-core` check/test/Clippy/MSRV 1.90.0/dependency tree on 1.96.0 |
| `core-macos` | macos-15 | `code` | same `mom-core` gate set on arm64 |
| `core-windows` | windows-2022 | `code` | same `mom-core` gate set on x86_64-msvc |
| `portable-http-cli` | ubuntu-24.04, macos-15, windows-2022 | `code` | 3-OS matrix: `mom-http`/`mom-cli` check/test/clippy/MSRV 1.90.0/dependency boundary, embedded-SPA boundary + build-failure isolation, CLI shutdown suite, standalone CLI without Node/checkout |
| `desktop-safety-windows` | windows-2022 | `code` | enumerate then run 6 required `native_http_safety` cases |
| `rust-msrv` | macos-15 | `code` | backend on 1.90.0, helper on 1.77.2 |
| `tauri-windows`, `tauri-macos` | ubuntu-24.04 | `always()` | required gates: frontend, `core-*`, `portable-http-cli`, `desktop-safety-windows`, platform checks/package and MSRV must be `success` (code) or `skipped` (docs-only) |

### mom-core gates

`core-linux`, `core-macos`, and `core-windows` are blocking jobs that run only when `code=true`. Each checks out the same ref, installs Rust 1.96.0 with Clippy plus Rust 1.90.0 for the MSRV step, caches under the root workspace (`. -> target`) with a per-job `shared-key` (`core-linux`, `core-macos`, `core-windows`), and runs the same five steps against `crates/mom-core/Cargo.toml`:

```bash
cargo +1.96.0 check --manifest-path crates/mom-core/Cargo.toml --locked
cargo +1.96.0 test --manifest-path crates/mom-core/Cargo.toml --locked
cargo +1.96.0 clippy --manifest-path crates/mom-core/Cargo.toml --all-targets --locked -- -D warnings
cargo +1.90.0 check --manifest-path crates/mom-core/Cargo.toml --locked
cargo +1.96.0 tree --manifest-path crates/mom-core/Cargo.toml --locked -e normal,build
```

The macOS and Windows jobs additionally add the `aarch64-apple-darwin` and `x86_64-pc-windows-msvc` targets to the toolchain. Each job has a 30-minute timeout. Both required aggregators (`tauri-windows`, `tauri-macos`) list all three as `needs` and assert each result equals `success` (`code=true`) or `skipped` (`code=false`), the same rule applied to `frontend`, the native checks/package jobs, and `rust-msrv`.

`native-checks-macos` has a GUI publication/signal step immediately after the backend tests. It lists the tests with `--features publication-test --test publication_signal -- --list`, asserts exactly two names — `real_process_joins_before_and_after_publication_on_signal` and `clean_graceful_shutdown_reports_no_spurious_http_or_proxy_cleanup_failure` — then runs them serially with `--test-threads=1`.

`desktop-safety-windows` enumerates six required `native_http_safety` case names, diffs the list, then runs them with `--features native-safety-test --test-threads=1` and asserts `6 passed; 0 failed`. It uses no real OS power policy; the safety cases are business-path tests on Windows.

`portable-http-cli` is a 3-OS matrix (`code` only, `fail-fast: false`) that reuses the `frontend` build artifact and runs, per OS, `mom-http` and `mom-cli` check/test/clippy/MSRV 1.90.0 plus `tree` dependency-boundary checks rejecting `tauri`, `wry` and `macos-helper`. Non-Windows runners also verify the embedded-SPA test, SPA build-script isolation, the 6-case CLI publication/shutdown suite, and the standalone release CLI without Node or a checkout. Both required aggregators include this job in `needs` and assert `success` (code) or `skipped` (docs-only).

The root `Cargo.toml` is the workspace: `members = ["src-tauri", "crates/mom-core", "crates/mom-http", "crates/mom-cli"]`, `default-members = ["src-tauri"]`, and `exclude = ["src-tauri/native/macos-helper"]`. The lockfile is root `Cargo.lock` and shared `target/` is at repository root. Each gate selects its crate by `--manifest-path` rather than relying on default members; the desktop manifest stays in `src-tauri/`.

`frontend` builds the SPA once; packaging jobs download that artifact and pass `--config '{"build":{"beforeBuildCommand":null}}'` rather than rebuilding Vite.

Artifact uploads use `overwrite: true`, so rerunning jobs in the same workflow run can replace their earlier outputs without name conflicts.

Concurrency: `pull_request` → `<workflow>-pr-<number>` with `cancel-in-progress: true` (unless `inputs.ref` is set); all other events → `run-<run_id>`, never cancelled.

### Caching

- Node: `actions/setup-node@v7` `cache: npm` on `package-lock.json`. `node_modules` is never cached; `npm ci` reinstalls.
- Rust: `Swatinem/rust-cache@v2`, per-job `workspaces`, per-target `shared-key`, `cache-bin: false`. `target/` is never uploaded as an artifact.
- Keys include the Rust toolchain id and the lockfile hash, so a toolchain or dependency bump writes fresh entries.
- `save-if: ${{ !inputs.ref || github.ref == 'refs/heads/main' }}` — ordinary CI and main-branch release validation can save Rust caches; tag-triggered reusable validation only restores them. Failed builds may save compiled dependencies with `cache-on-failure: true`.

Ten GB is the repository cache budget; eviction is repo-wide, not per lane. An unauthenticated audit measured ~2.82 GiB before this change; the post-change figure is unmeasured.

### Action runtimes

Every third-party action is pinned to a major that ships `runs.using: node24`, so
no job runs on a runtime GitHub has deprecated:

| Action | Major | Why |
| :--- | :--- | :--- |
| `actions/checkout` | `v7` | `v4` is `node20`; `v6`+ stores the persisted credential in `$RUNNER_TEMP` instead of `.git/config` |
| `actions/setup-node` | `v7` | `v4` is `node20`; `v6`+ limits automatic caching to npm |
| `actions/upload-artifact` | `v7` | `v4`/`v5` are `node20` |
| `actions/download-artifact` | `v8` | `v4`/`v5`/`v6` are `node20`; `v8` also defaults `digest-mismatch` to `error` |

Uploads and downloads of the same artifact must share a compatible backend;
this matrix uses `v7` upload with `v8` download. `Swatinem/rust-cache@v2` and
`dtolnay/rust-toolchain` are already `node24`/composite and stay on their majors.
`-D warnings` and the `Node.js 20 is deprecated` annotation are the check: after
this table holds, no job runs on a deprecated runtime. Residual Node
deprecation warnings (`DEP0005 Buffer()` in checkout v7 and download-artifact
v8, `DEP0169 url.parse()`) come from the actions' own bundled JavaScript, not
from this repository's code.

### Toolchain pinning

CI, packaging and release pin Rust 1.96.0. `rust-msrv` separately verifies the declared minimums: parent 1.90.0, standalone macOS helper 1.77.2. Never build the parent with the helper toolchain.

### Frontend type checking

The blocking `frontend` job runs `npm run check:types` after `npm run check`:

```bash
svelte-kit sync && svelte-check --tsconfig ./tsconfig.json
```

`svelte-check` is a dev dependency added for this gate. `svelte-check` fails on type errors and does not fail on warnings; the current baseline is 0 errors and 1 CSS warning.

`tsconfig.json` sets `skipLibCheck`. That skips type checking of dependency declaration files (`.d.ts`); project sources, Svelte components, and their imports are still checked. The limitation is explicit: type errors inside third-party declarations are not surfaced, so this gate covers project code, not the correctness of dependency typings. `skipLibCheck` is a coverage choice, not evidence for any specific dependency conflict; this document does not assert a cause for declaration-type issues.

This gate is separate from Biome; `npm run check` remains format and lint only.

## Release pipeline

Trigger: push to `main`, tag `v*`, or manual `workflow_dispatch`.

1. `prepare` (ubuntu): runs `scripts/release-version.test.mjs`, then `scripts/release-version.mjs prepare`, outputting `release`, `version`, `tag`, `sha`.
2. `validation`: calls this workflow via `uses: ./.github/workflows/ci.yml` with `ref: needs.prepare.outputs.sha`, validating the exact commit to be tagged.
3. `build` (macos-15-intel): `needs: [prepare, validation]` — waits for validation, then builds the Intel x64 DMG + app tarball from the validated frontend artifact (downloaded, not rebuilt).
4. `build-cli` (ubuntu-24.04, macos-15, macos-15-intel, windows-2022): `needs: [prepare, validation]`; four standalone CLI archives plus a `.sha` provenance file per target.
5. `publish` (ubuntu) waits on `prepare`, `validation`, `build` and `build-cli`, so one failing platform or gate publishes nothing. It downloads the Windows, macOS ARM, Intel GUI and four CLI artifacts, asserts `<tag>^{commit} == sha`, counts exactly 5 GUI files (two DMGs, two app tarballs, x64 NSIS), copies in the four CLI archives, then asserts exactly 9 files before creating the release and uploading.

Release concurrency: `release-prepare-<repo>` and `release-publish-<tag>`, `cancel-in-progress: false`, `queue: max` so a queued release waits instead of cancelling.

### History and timing

The last 35 runs (23 CI, 12 Release) hold 17 step details; the rest have expired. Recent CI: macOS job 15m24s, frontend build 36s, Clippy ~2m24s, backend tests ~3m37s, Tauri package ~7m05s, post-cache step ~43s. Last Release 20m05s: Intel build 19m29s, bundle step 17m41s. The warm-run bottleneck is unknown — no auth or logs were available to attribute it.

## Verification

`scripts/ci-local.sh` mirrors `ci.yml` lane by lane, so a green local run means the
same commands CI runs have passed instead of a hand-copied subset.

```bash
bash scripts/ci-local.sh                      # every lane this host can run
bash scripts/ci-local.sh cli http             # selected lanes
MOM_CI_LANES="frontend core" bash scripts/ci-local.sh
```

| Lane | Mirrors |
| :--- | :--- |
| `changes` | `changes` + the `node --test` and version-source steps of `frontend` |
| `frontend` | `frontend`: Biome, `check:types`, Rust fmt (parent + helper), unit + component tests, build |
| `core` | `core-linux`/`core-macos`/`core-windows`: check, test, Clippy, MSRV 1.90.0, dependency tree |
| `http` | `portable-http-cli`'s `mom-http` half, including embedded-SPA and SPA build isolation |
| `cli` | `portable-http-cli`'s `mom-cli` half, including the 6-case shutdown suite and the standalone release CLI |
| `backend` | `native-checks-*` backend half, plus the GUI publication/signal step on macOS |
| `helper` | macOS helper fetch/check/test/Clippy |
| `msrv` | `rust-msrv`: backend 1.90.0, helper 1.77.2 |
| `cross` | no CI equivalent: Clippy for `x86_64-pc-windows-gnu` and `x86_64-unknown-linux-gnu`, to compile the `cfg` branches a single host never builds |

The script always invokes Cargo through `rustup run <version>`, because a
`cargo` earlier on `PATH` (a fork, for example) can ignore `+toolchain` and
silently change the lint set.

`cross` needs `rustup target add --toolchain 1.96.0 x86_64-pc-windows-gnu`
(and the Linux target). The Linux target also needs a C toolchain for `cc`-built
dependencies; point `MOM_CI_LINUX_CC` at a clang or `zig cc` wrapper. Without
either the lane reports a skip, not a pass.

Lanes that cannot run on the host report a skip: the Tauri packaging jobs have
no local lane at all, and `backend`'s signal step plus `helper`/`msrv`'s 1.77.2
half are macOS-only. A green local run therefore covers the portable gates; the
three-OS matrix still needs the real runners.

```bash
# Workflows. The only ignore is GitHub's official `queue` key, unknown to actionlint 1.7.12.
actionlint -shellcheck= -ignore '^unexpected key "queue" for "concurrency" section' \
  .github/workflows/ci.yml .github/workflows/release.yml
```

`-shellcheck=` turns off ShellCheck: optional, not installed by default, not part of the gate. Add no other ignores; no other warning is expected.

## Caveats

- `queue: max` is a GitHub Actions concurrency feature. The `node --test` runner does not validate workflow concurrency.
- YAML frontmatter in agent Markdown is parsed with `yaml_serde`, not `serde_yaml`. `serde_yaml 0.9.34+deprecated` is unmaintained and warns on every `cargo tree`; `yaml_serde` is the fork the YAML Organization maintains, keeps the same `Value` enum and `from_str`, and is covered by the same `mom-core` tests. Do not reintroduce `serde_yaml`.
- `tauri.conf.json` omits `build.windows.staticVCRuntime` because it defaults to `true`. Tauri CLI 2.12.0 added `build.windows.staticVCRuntime` as an explicit config knob and marked the legacy `STATIC_VCRUNTIME` environment variable deprecated; the CLI is pinned at `2.13.0` to pick up that and later fixes.
- Frontend type checking is a gate: `npm run check:types` (`svelte-kit sync` then `svelte-check`) runs in the blocking `frontend` job. `npm run check` is Biome only and is not a type check. Warnings do not fail the gate; errors do.
