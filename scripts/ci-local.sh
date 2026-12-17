#!/usr/bin/env bash
# Local mirror of .github/workflows/ci.yml.
#
# The toolchain is pinned by rust-toolchain.toml, but a developer `cargo` on
# PATH may be a fork that ignores `+toolchain`, so every Cargo step goes
# through `rustup run <version>` to select the same toolchains as CI.
#
# Usage: bash scripts/ci-local.sh [lane ...]
#   Lanes: changes frontend core http cli backend helper msrv cross safety mac-rust
#   Default: individual lanes this host can run (see `host_skip`).
#   Env:   MOM_CI_LANES="core cli" is equivalent to positional args.
set -uo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." || exit 1

C96="rustup run 1.96.0 cargo"
C90="rustup run 1.90.0 cargo"
C77="rustup run 1.77.2 cargo"
FAILED=()

step() { printf '\n\033[1m== %s\033[0m\n' "$*"; }

run() {
  local label=$1
  shift
  printf -- '-- %s\n' "$label"
  if ! "$@"; then
    printf '\033[31mFAIL: %s\033[0m\n' "$label" >&2
    FAILED+=("$label")
  fi
}

# The CI jobs reject a dependency tree that reaches a desktop-only crate.
boundary() {
  local manifest=$1 tree
  tree=$($C96 tree --manifest-path "$manifest" --locked -e normal,build) || return 1
  if grep -Ei '(^|[^[:alnum:]_-])(tauri|wry|macos-helper)([[:space:]]|$)' <<<"$tree"; then
    printf 'dependency boundary violation in %s\n' "$manifest" >&2
    return 1
  fi
}

# Cross-compiling Clippy only needs the target std, never a linker.
cross_clippy() {
  local target=$1 manifest=$2
  rustup target list --installed --toolchain 1.96.0 | grep -qx "$target" || {
    printf 'skip %s (%s target std not installed: rustup target add --toolchain 1.96.0 %s)\n' \
      "$manifest" "$target" "$target"
    return 0
  }
  $C96 clippy --manifest-path "$manifest" --all-targets --target "$target" --locked -- -D warnings
}

host_skip() {
  case "$(uname -s)" in
    Darwin) echo "package" ;;
    *) echo "package helper" ;;
  esac
}

# The native safety cases are Windows-only in CI (native-checks-windows).
lane_safety() {
  step "native safety cases (Windows-only in CI)"
  case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*) ;;
    *) printf 'skip safety (needs a Windows runner)\n'; return 0 ;;
  esac
  local failures_before=${#FAILED[@]}
  run "enumerate" bash -c '
    set -euo pipefail
    '"$C96"' test --manifest-path src-tauri/Cargo.toml \
      --features native-safety-test --test native_http_safety --locked -- --list > native-safety-list.txt
    printf "%s\n" \
      "bootstrap_accepts_native_labels_and_origins_but_rejects_foreign_port_and_userinfo_then_closes: test" \
      "management_bind_fails_fast_when_port_already_occupied: test" \
      "persist_failure_with_parent_as_file_leaves_snapshot_and_generations_unchanged_without_finish: test" \
      "preparation_busy_leaves_target_absent_snapshot_and_all_generations_unchanged_not_dispatched: test" \
      "repeated_bootstrap_for_same_window_does_not_exhaust_session_pool: test" \
      "successful_target_commits_before_finish_with_generations_incremented_and_no_transition_lock: test" \
      | sort > expected-safety-list.txt
    grep ": test$" native-safety-list.txt | sort > actual-safety-list.txt
    diff -u expected-safety-list.txt actual-safety-list.txt'
  # run already records a failed enumeration, so stop without counting it twice.
  [ ${#FAILED[@]} -eq "$failures_before" ] || return 0
  run "run required cases" bash -c '
    set -euo pipefail
    '"$C96"' test --manifest-path src-tauri/Cargo.toml \
      --features native-safety-test --test native_http_safety --locked -- --test-threads=1 \
      | tee native-safety-results.txt
    grep -E "^test result: ok\. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;" native-safety-results.txt'
}

lane_changes() {
  step "changes + version sources"
  run "node --test scripts" node --test scripts/release-version.test.mjs \
    scripts/ci-changes.test.mjs scripts/command-surface.test.mjs
  run "verifyVersions" node --input-type=module -e \
    'import { verifyVersions } from "./scripts/release-version.mjs";
     console.log(verifyVersions(process.cwd()));'
}

lane_frontend() {
  step "frontend"
  run "biome check" npm run check
  run "svelte-check" npm run check:types
  run "rust fmt (workspace)" $C96 fmt --manifest-path src-tauri/Cargo.toml --all -- --check
  run "rust fmt (helper)" $C96 fmt --manifest-path src-tauri/native/macos-helper/Cargo.toml --all -- --check
  run "test:unit" npm run test:unit
  run "test:components" npm run test:components
  run "build" npm run build
}

lane_core() {
  step "core (mom-core, 3-OS gate set)"
  run "check" $C96 check --manifest-path crates/mom-core/Cargo.toml --locked
  run "test" $C96 test --manifest-path crates/mom-core/Cargo.toml --locked
  run "clippy" $C96 clippy --manifest-path crates/mom-core/Cargo.toml --all-targets --locked -- -D warnings
  run "msrv 1.90 check" $C90 check --manifest-path crates/mom-core/Cargo.toml --locked
  run "dependency tree" $C96 tree --manifest-path crates/mom-core/Cargo.toml --locked -e normal,build
}

lane_http() {
  step "mom-http"
  [ -f build/index.html ] || npm run build || return 1
  run "check" $C96 check --manifest-path crates/mom-http/Cargo.toml --locked
  run "test" $C96 test --manifest-path crates/mom-http/Cargo.toml --locked
  run "embedded SPA" $C96 test --manifest-path crates/mom-http/Cargo.toml \
    --features embedded-spa --test spa --locked
  run "SPA build isolation" env CARGO="$C96" \
    bash crates/mom-http/tests/build-script-isolation.sh
  run "clippy" $C96 clippy --manifest-path crates/mom-http/Cargo.toml --all-targets --locked -- -D warnings
  run "msrv 1.90 check" $C90 check --manifest-path crates/mom-http/Cargo.toml --locked
  run "dependency boundary" boundary crates/mom-http/Cargo.toml
}

lane_cli() {
  step "mom-cli"
  run "check" $C96 check --manifest-path crates/mom-cli/Cargo.toml --locked
  run "test" $C96 test --manifest-path crates/mom-cli/Cargo.toml --locked -- --test-threads=1
  run "publication/shutdown suite" bash -c '
    set -euo pipefail
    '"$C96"' test --manifest-path crates/mom-cli/Cargo.toml \
      --features publication-test --test shutdown --locked -- --list > /tmp/mom-shutdown-list.txt
    printf "%s\n" \
      "pty::barrier::post_publication_barrier_preserves_committed_config_on_shutdown: test" \
      "pty::barrier::publication_barrier_past_soft_deadline_joins_on_signal: test" \
      "pty::barrier::repeated_signals_do_not_exit_before_barrier_release: test" \
      "pty::peer::sigterm_owned_peer_processes_terminate_and_ports_release: test" \
      "pty::sigint_closes_cleanly_and_releases_ports: test" \
      "pty::sigterm_closes_cleanly_and_releases_ports: test" | sort > /tmp/mom-shutdown-expected.txt
    grep ": test$" /tmp/mom-shutdown-list.txt | sort > /tmp/mom-shutdown-actual.txt
    diff -u /tmp/mom-shutdown-expected.txt /tmp/mom-shutdown-actual.txt
    '"$C96"' test --manifest-path crates/mom-cli/Cargo.toml \
      --features publication-test --test shutdown --locked -- --test-threads=1 \
      | tee /tmp/mom-shutdown-results.txt
    grep -E "^test result: ok\. 6 passed; 0 failed" /tmp/mom-shutdown-results.txt'
  run "clippy" $C96 clippy --manifest-path crates/mom-cli/Cargo.toml --all-targets --locked -- -D warnings
  run "msrv 1.90 check" $C90 check --manifest-path crates/mom-cli/Cargo.toml --locked
  run "standalone release build" $C96 build --manifest-path crates/mom-cli/Cargo.toml --release --locked
  run "standalone CLI without Node" python3 crates/mom-cli/tests/release-cli-standalone.py \
    target/release/opencode-mom-cli
  run "dependency boundary" boundary crates/mom-cli/Cargo.toml
}

lane_backend() {
  step "src-tauri backend"
  run "clippy" $C96 clippy --manifest-path src-tauri/Cargo.toml --all-targets --locked -- -D warnings
  run "test" $C96 test --manifest-path src-tauri/Cargo.toml --locked
  if [ "$(uname -s)" = Darwin ]; then
    run "GUI publication/signal shutdown" bash -c '
      set -euo pipefail
      '"$C96"' test --manifest-path src-tauri/Cargo.toml --features publication-test \
        --test publication_signal --locked -- --list > /tmp/mom-signal-list.txt
      test "$(grep -c ": test$" /tmp/mom-signal-list.txt)" -eq 2
      grep -Fx "real_process_joins_before_and_after_publication_on_signal: test" /tmp/mom-signal-list.txt
      grep -Fx "clean_graceful_shutdown_reports_no_spurious_http_or_proxy_cleanup_failure: test" /tmp/mom-signal-list.txt
      '"$C96"' test --manifest-path src-tauri/Cargo.toml --features publication-test \
        --test publication_signal --locked -- --test-threads=1'
  else
    printf 'skip GUI publication/signal (macOS-only, as in ci.yml)\n'
  fi
}

lane_helper() {
  step "macos-helper"
  [ "$(uname -s)" = Darwin ] || { printf 'skip (macOS-only helper)\n'; return 0; }
  run "fetch" $C96 fetch --manifest-path src-tauri/native/macos-helper/Cargo.toml \
    --locked --target aarch64-apple-darwin
  run "check" $C96 check --manifest-path src-tauri/native/macos-helper/Cargo.toml \
    --all-targets --offline --locked
  run "test" $C96 test --manifest-path src-tauri/native/macos-helper/Cargo.toml --offline --locked
  run "clippy" $C96 clippy --manifest-path src-tauri/native/macos-helper/Cargo.toml \
    --all-targets --offline --locked -- -D warnings
}

lane_msrv() {
  step "Rust minimum supported versions"
  local host
  host=$(uname -s) || return 1
  if [ "$host" = Darwin ]; then
    run "helper 1.90 fetch" $C90 fetch --manifest-path src-tauri/native/macos-helper/Cargo.toml \
      --locked --target aarch64-apple-darwin
    run "helper 1.77 fetch" $C77 fetch --manifest-path src-tauri/native/macos-helper/Cargo.toml \
      --locked --target aarch64-apple-darwin
  fi
  run "backend 1.90" $C90 check --manifest-path src-tauri/Cargo.toml --all-targets --locked
  [ "$host" = Darwin ] || { printf 'skip helper 1.77 (macOS-only)\n'; return 0; }
  run "helper 1.77 check" $C77 check --manifest-path src-tauri/native/macos-helper/Cargo.toml \
    --all-targets --offline --locked
  run "helper 1.77 test" $C77 test --manifest-path src-tauri/native/macos-helper/Cargo.toml \
    --offline --locked
}

lane_mac-rust() {
  step "macOS Rust checks"
  [ "$(uname -s)" = Darwin ] || { printf 'skip (macOS-only)\n'; return 0; }
  # Fetch helper dependencies before the backend builds the helper offline.
  lane_helper
  lane_backend
  lane_core
  lane_msrv
}

# CI runs these targets on their own runners; the local substitute is a
# cross-target Clippy, which compiles every `cfg` branch without linking.
# Linux still needs a C toolchain for `cc`-built deps, so a zig/clang wrapper
# can be supplied: MOM_CI_LINUX_CC=/path/to/clang (zig cc works).
lane_cross() {
  step "cross-target clippy (Windows/Linux cfg coverage)"
  for manifest in crates/mom-core crates/mom-http crates/mom-cli; do
    run "$manifest windows-gnu" cross_clippy x86_64-pc-windows-gnu "$manifest/Cargo.toml"
    if [ -n "${MOM_CI_LINUX_CC:-}" ]; then
      export CC_x86_64_unknown_linux_gnu="$MOM_CI_LINUX_CC"
      export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$MOM_CI_LINUX_CC"
      run "$manifest linux-gnu" cross_clippy x86_64-unknown-linux-gnu "$manifest/Cargo.toml"
      unset CC_x86_64_unknown_linux_gnu CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER
    else
      printf 'skip %s linux-gnu (set MOM_CI_LINUX_CC to a clang/zig-cc wrapper)\n' "$manifest"
    fi
  done
}

DEFAULT_LANES=(changes frontend core http cli backend helper msrv cross safety)
ALL_LANES=("${DEFAULT_LANES[@]}" mac-rust)
lanes=("$@")
[ ${#lanes[@]} -eq 0 ] && lanes=(${MOM_CI_LANES:-${DEFAULT_LANES[@]}})

for skip in $(host_skip); do
  for index in "${!lanes[@]}"; do
    [ "${lanes[$index]}" = "$skip" ] || continue
    printf 'skip lane %s (needs a %s runner)\n' "$skip" "$skip"
    lanes[$index]=''
  done
done

for lane in "${lanes[@]}"; do
  [ -n "$lane" ] || continue
  if ! declare -F "lane_$lane" >/dev/null; then
    printf '\033[31mci-local: unknown lane %s\033[0m\n' "$lane" >&2
    printf 'lanes: %s\n' "${ALL_LANES[*]}" >&2
    exit 2
  fi
  "lane_$lane" || {
    printf '\033[31mFAIL: lane %s\033[0m\n' "$lane" >&2
    FAILED+=("lane $lane")
  }
done

printf '\n'
if [ ${#FAILED[@]} -eq 0 ]; then
  printf '\033[32mci-local: all gates passed\033[0m\n'
  exit 0
fi
printf '\033[31mci-local: %d failing step(s)\033[0m\n' "${#FAILED[@]}"
printf '  %s\n' "${FAILED[@]}"
exit 1
