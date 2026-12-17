# CI and Release Pipelines

Sources: `.github/workflows/ci.yml`, `.github/workflows/release.yml`, `scripts/ci-changes.mjs`.

## Change detection

The `changes` job runs on every trigger (push to `main`, `pull_request`, `workflow_dispatch`, `workflow_call`) and emits `code=true|false`.

`scripts/ci-changes.mjs` diffs the push event's `before..head` range or the pull request's `base...head` range, then classifies paths:

| Path | Docs-only |
| :--- | :--- |
| `README.md`, `README.xx.md` | yes |
| `AGENTS.md` (any directory) | yes |
| top-level `docs/**` and any `**/docs/**` under `src/`, `src-tauri/` or `crates/` | only `.md`/`.markdown`/image extensions |

Missing or unavailable base commits, manual runs, and nonempty `CI_REF` inputs force full validation (`code=true`). Invalid HEAD SHAs or diff errors fail `changes`, so the required gate cannot pass.

No `paths-ignore` exists on the trigger. Docs-only pushes and PRs run the `changes` job and the required gate; the heavy jobs skip, the gate reports `success` against an expected `skipped`, so branch protection keeps a stable check set.

Workflow and script changes always require full validation. Editing only `docs/ci.md` runs the lightweight change detector and the required gate, not the heavy jobs.

## CI jobs

| Job | Runner | Runs when | Purpose |
| :--- | :--- | :--- | :--- |
| `changes` | ubuntu-24.04 | always | classify diff |
| `frontend` | ubuntu-24.04 | `code` | version check, `node --test` (release-version, ci-changes, command-surface), `npm run check` (Biome), `npm run check:types` (Svelte/TypeScript), Rust fmt (parent + helper), unit + component tests, `npm run build`, upload `frontend-${{ github.run_id }}` |
| `native-checks-windows` | windows-2022, 75-minute timeout | `code` | merged Windows lane: backend Clippy `-D warnings` + backend tests, then the 6 required `native_http_safety` cases (enumerate, diff, run with `--test-threads=1`) |
| `native-checks-macos` | macos-15, 150-minute timeout | `code` | merged macOS lane: installs 1.96.0 with Clippy plus 1.90.0 and 1.77.2, then helper fetch/check/test/clippy, backend clippy + tests, GUI publication/signal shutdown (2 gated cases), both MSRV checks, and finally the frontend artifact → app + DMG build → exact-artifact assert → release archive and upload |
| `native-package-windows` | windows-2022 | `code` | frontend artifact → NSIS build → exact-artifact assert |
| `portable-http-cli` | ubuntu-24.04, macos-15, windows-2022, 60-minute timeout | `code` | 3-OS matrix: the five `mom-core` gates plus `mom-http`/`mom-cli` check/test/clippy/MSRV 1.90.0/dependency boundary, embedded-SPA boundary + build-failure isolation, CLI shutdown suite, standalone CLI without Node/checkout |
| `tauri-windows` | ubuntu-24.04 | `if: always()` | the single required gate (`Tauri Windows required gate`) requires `frontend`, `portable-http-cli`, `native-checks-windows`, `native-package-windows` and `native-checks-macos` to be `success` (code) or `skipped` (docs-only) |

`core-linux`, `core-windows`, `core-macos`, `rust-msrv`, `desktop-safety-windows` and `native-package-macos` are gone. A code run now starts 7 job definitions (9 job instances, three of them matrix legs) instead of 14 definitions (16 instances): the five `mom-core` gates run once per platform inside the `portable-http-cli` matrix, the six `native_http_safety` cases run at the end of `native-checks-windows`, and the macOS Tauri package runs at the end of `native-checks-macos`. Every step those jobs ran still runs, on the same platform, with the same command.

### mom-core gates

The five `mom-core` gates run inside the `portable-http-cli` matrix, so they run once on each of the three platforms the dedicated `core-linux`, `core-macos` and `core-windows` jobs used to cover. The matrix job checks out the same ref, installs Rust 1.96.0 with Clippy plus Rust 1.90.0 for the MSRV step, caches under the root workspace (`. -> target`), and runs the same five steps against `crates/mom-core/Cargo.toml`:

```bash
cargo +1.96.0 check --manifest-path crates/mom-core/Cargo.toml --locked
cargo +1.96.0 test --manifest-path crates/mom-core/Cargo.toml --locked
cargo +1.96.0 clippy --manifest-path crates/mom-core/Cargo.toml --all-targets --locked -- -D warnings
cargo +1.90.0 check --manifest-path crates/mom-core/Cargo.toml --locked
cargo +1.96.0 tree --manifest-path crates/mom-core/Cargo.toml --locked -e normal,build
```

The steps are unconditional, so every matrix leg runs them; the `mom-http` and `mom-cli` steps follow in the same job. The matrix has a 60-minute timeout.

`native-checks-macos` has a GUI publication/signal step immediately after the backend tests. It lists the tests with `--features publication-test --test publication_signal --locked -- --list`, asserts exactly two names — `real_process_joins_before_and_after_publication_on_signal` and `clean_graceful_shutdown_reports_no_spurious_http_or_proxy_cleanup_failure` — then runs them serially with `--test-threads=1`.

The same job then runs the MSRV checks and finishes with the macOS Tauri package: it installs the frontend dependencies, downloads the `frontend` artifact, builds the app and the DMG, asserts the exact artifact names and versions, archives the `.app` when `inputs.ref` is set, and uploads the release evidence.

`native-checks-windows` ends with the six required `native_http_safety` cases: it enumerates the case names, diffs the list against the expected six, then runs them with `--features native-safety-test --test-threads=1` and asserts `6 passed; 0 failed`. It uses no real OS power policy; the safety cases are business-path tests on Windows. The job runs under `shell: bash` because those steps use `set -euo pipefail`.

`portable-http-cli` is a 3-OS matrix (`code` only, `fail-fast: false`) that reuses the `frontend` build artifact and runs, per OS, the five `mom-core` gates, then `mom-http` and `mom-cli` check/test/clippy/MSRV 1.90.0, the embedded-SPA boundary test, the standalone CLI release build, plus `tree` dependency-boundary checks rejecting `tauri`, `wry` and `macos-helper`. The SPA build-script isolation, the 6-case CLI publication/shutdown suite and the standalone release CLI smoke test without Node or a checkout run on the non-Windows runners only. The single required gate includes this job in `needs` and asserts `success` (code) or `skipped` (docs-only).

### Required gates

The single gate runs on `ubuntu-24.04` with a 5-minute timeout and `if: always()`. Its `needs` list is:

| Gate | `needs` |
| :--- | :--- |
| `tauri-windows` | `changes`, `frontend`, `portable-http-cli`, `native-checks-windows`, `native-package-windows`, `native-checks-macos` |

The gate requires `changes` to succeed and every other dependency to match the expected result, which the change detector sets to `success` for a code change and `skipped` for a docs-only change. The per-platform `mom-core` results are folded into `PORTABLE_RESULT` and the `native_http_safety` results into `CHECKS_RESULT`, so a `mom-core` or safety failure still fails the gate through the job that runs them. The gate reads the macOS job as `MACOS_RUST_RESULT` and the Windows job as `CHECKS_RESULT`. The macOS job now also builds the macOS package, so a macOS packaging failure blocks the gate as well.

`if: always()` is what keeps the check set stable. On a docs-only push every heavy job is skipped, and the gate still runs and reports `success` against an expected `skipped`.

The root `Cargo.toml` is the workspace: `members = ["src-tauri", "crates/mom-core", "crates/mom-http", "crates/mom-cli"]`, `default-members = ["src-tauri"]`, and `exclude = ["src-tauri/native/macos-helper"]`. The lockfile is root `Cargo.lock` and shared `target/` is at repository root. Each gate selects its crate by `--manifest-path` rather than relying on default members; the desktop manifest stays in `src-tauri/`.

`frontend` builds the SPA once; packaging jobs download that artifact and pass `--config '{"build":{"beforeBuildCommand":null}}'` rather than rebuilding Vite.

Artifact uploads use `overwrite: true`, so rerunning jobs in the same workflow run can replace their earlier outputs without name conflicts.

Concurrency: `pull_request` → `<workflow>-pr-<number>` with `cancel-in-progress: true` (unless `inputs.ref` is set); all other events → `run-<run_id>`, never cancelled.

### Caching

- Node: `actions/setup-node@v7` `cache: npm` on `package-lock.json`. `node_modules` is never cached; `npm ci` reinstalls.
- Rust: `Swatinem/rust-cache@v2`, per-job `workspaces`, per-target `shared-key`, `cache-bin: false`. `target/` is never uploaded as an artifact.
- The `prefix-key` names the toolchain ids of its lane. `native-checks-windows` and `portable-http-cli` additionally fold in the root `Cargo.lock` hash, while `native-package-windows` and the release workflow's `build` job set no `prefix-key` and so share the upstream default `v0-rust`.
- `save-if: ${{ !inputs.ref && github.event_name == 'push' && github.ref == 'refs/heads/main' }}` — only a push to `main` with an empty `inputs.ref` may publish a cache. Pull requests, manual runs and tag-triggered reusable validation only restore it. Used by `native-checks-windows` and `portable-http-cli`.
- `save-if: ${{ !inputs.ref || github.ref == 'refs/heads/main' }}` — ordinary CI (empty `inputs.ref`) and a main-branch release run may publish a cache. Tag-triggered reusable validation only restores it. Used by `native-checks-macos` and `native-package-windows`.
- `save-if: ${{ github.ref == 'refs/heads/main' }}` — only a run on the `main` branch may publish a cache. Used by the release workflow's `build` job.
- Failed builds may save compiled dependencies with `cache-on-failure: true`.

The table lists all five Rust cache users:

| Job | `shared-key` | `prefix-key` | Save rule |
| :--- | :--- | :--- | :--- |
| `native-checks-windows` | `native-checks-x86_64-pc-windows-msvc` | `v0-rust-1.96.0-<root Cargo.lock hash>` | `save-if: ${{ !inputs.ref && github.event_name == 'push' && github.ref == 'refs/heads/main' }}`, `cache-on-failure: false` |
| `native-checks-macos` | `native-checks-macos-combined-aarch64-apple-darwin` | `v0-rust-1.96.0-1.90.0-1.77.2` | `save-if: ${{ !inputs.ref || github.ref == 'refs/heads/main' }}`, `cache-on-failure: true` |
| `native-package-windows` | `native-package-x86_64-pc-windows-msvc` | none (upstream default `v0-rust`) | `save-if: ${{ !inputs.ref || github.ref == 'refs/heads/main' }}`, `cache-on-failure: true` |
| `portable-http-cli` | `portable-${{ runner.os }}-${{ runner.arch }}` | `v0-rust-1.96.0-1.90.0-<root Cargo.lock hash>` | `save-if: ${{ !inputs.ref && github.event_name == 'push' && github.ref == 'refs/heads/main' }}`, `cache-on-failure: false` |
| `build` (release workflow) | `native-package-x86_64-apple-darwin` | none (upstream default `v0-rust`) | `save-if: ${{ github.ref == 'refs/heads/main' }}`, `cache-on-failure: true` |

`prefix-key` is the supported input for this. rust-cache ignores its `key` input whenever `shared-key` is set, while `prefix-key` is always the base of the key. The final key is the prefix, then the `shared-key`, then the runner OS and architecture, then rust-cache's own hashes of the installed Rust versions, the Cargo environment, the workspace manifests and the lockfiles, so the automatic per-platform, toolchain, manifest and lock hashing still keeps every lane separate. The merged macOS cache covers the root workspace and the helper workspace and names its three-toolchain compiler set in one entry. The Windows check cache and the portable cache keep their compiled dependency outputs with `cache-targets: true` and name their toolchains and the root `Cargo.lock` hash.

The Windows check cache and the portable cache save only on a push to `main` with an empty `inputs.ref`, and `cache-on-failure: false` keeps a failed build from publishing a cache a later run would trust. The macOS and Windows package caches keep `cache-on-failure: true` and the wider `save-if` rule.

`cache-workspace-crates` is not set in any job. Upstream `Swatinem/rust-cache@v2` defaults it to `false`, which caches the registry and the dependency crates and leaves the workspace's own artifacts — including the release CLI binary that `portable-http-cli` builds — out of the cache. The input is omitted because the upstream default already produces exactly that cache scope, so spelling it out would add nothing.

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

CI, packaging and release pin Rust 1.96.0. The declared minimums are verified inside `native-checks-macos`: parent 1.90.0, standalone macOS helper 1.77.2. Never build the parent with the helper toolchain.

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

The merge cuts a full code run from 16 job instances to 9 and from 14 job definitions to 7, and it cuts macOS runner requests from 5 to 2 and Windows runner requests from 5 to 3. Those counts are structural rather than measured. A pre-merge analysis of 14 CI runs, taken while the workflow still had 16 job instances, recorded 259.28 cumulative macOS scheduling minutes, 41.36% of the combined wait and execution, and 501.20 `portable-http-cli` runner minutes, 45.99% of the overall total. That baseline had a p50 wall clock of 22.34 min, a p90 of 52.27 min, a maximum of 71.53 min and a p50 of 74.29 runner minutes.

The first measurement of the merged workflow is CI run `49879861865`, the `pull_request` run of this branch. It took 27.82 min wall clock and 88.53 runner minutes, ran 10 job instances, waited at most 5.9 min for a macOS runner, and all 10 jobs succeeded with no runner acquisition failures. That run was measured before the single-gate consolidation, which removes one more job instance, so the current workflow starts 9 instances per code run. This is a single sample. Against the 14-run pre-merge baseline it cannot establish a distribution, and the point of the merge is to flatten the tail, not to lower the median.

## Verification

`scripts/ci-local.sh` mirrors `ci.yml` lane by lane, so a green local run means the
same commands CI runs have passed instead of a hand-copied subset.

```bash
bash scripts/ci-local.sh                      # every lane this host can run
bash scripts/ci-local.sh cli http             # selected lanes
bash scripts/ci-local.sh mac-rust             # the merged macOS lane, opt-in
bash scripts/ci-local.sh safety               # the Windows safety cases, opt-in
MOM_CI_LANES="frontend core" bash scripts/ci-local.sh
```

| Lane | Mirrors |
| :--- | :--- |
| `changes` | `changes` + the `node --test` and version-source steps of `frontend` |
| `frontend` | `frontend`: Biome, `check:types`, Rust fmt (parent + helper), unit + component tests, build |
| `core` | the `mom-core` half of `portable-http-cli`: check, test, Clippy, MSRV 1.90.0, dependency tree |
| `http` | `portable-http-cli`'s `mom-http` half, including embedded-SPA and SPA build isolation |
| `cli` | `portable-http-cli`'s `mom-cli` half, including the 6-case shutdown suite and the standalone release CLI |
| `backend` | `native-checks-*` backend half, plus the GUI publication/signal step on macOS |
| `helper` | macOS helper fetch/check/test/Clippy |
| `msrv` | the MSRV half of `native-checks-macos`: the backend 1.90.0 check runs on every host; on macOS the helper dependencies are fetched with 1.90.0 and 1.77.2 before the backend check, and the helper 1.77.2 check and test follow it |
| `mac-rust` | opt-in composite of the `native-checks-macos` job: `helper` → `backend` → `msrv` on macOS, skipped on other hosts. It is not in the default lane set, so a no-argument run is unchanged and does not repeat its constituent lanes |
| `safety` | opt-in composite of the `native_http_safety` half of `native-checks-windows`: enumerate, diff, run with `--test-threads=1`. Windows-only, skipped on other hosts, and not in the default lane set |
| `cross` | no CI equivalent: Clippy for `x86_64-pc-windows-gnu` and `x86_64-unknown-linux-gnu`, to compile the `cfg` branches a single host never builds |

The script always invokes Cargo through `rustup run <version>`, because a
`cargo` earlier on `PATH` (a fork, for example) can ignore `+toolchain` and
silently change the lint set.

`cross` needs `rustup target add --toolchain 1.96.0 x86_64-pc-windows-gnu`
(and the Linux target). The Linux target also needs a C toolchain for `cc`-built
dependencies; point `MOM_CI_LINUX_CC` at a clang or `zig cc` wrapper. Without
either the lane reports a skip, not a pass.

Lanes that cannot run on the host report a skip: the Tauri packaging jobs have
no local lane at all, `backend`'s signal step and the `helper` and `mac-rust`
lanes are macOS-only, and `msrv`'s helper half needs macOS. A green local run
therefore covers the portable gates; the three-OS matrix still needs the real
runners.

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
