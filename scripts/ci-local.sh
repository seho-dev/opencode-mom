#!/usr/bin/env bash
# Local mirror of .github/workflows/ci.yml.
#
# The toolchain is pinned by rust-toolchain.toml, but a developer `cargo` on
# PATH may be a fork that ignores `+toolchain`, so every Cargo step goes
# through `rustup run <version>` exactly like the CI runners do.
#
# Usage: bash scripts/ci-local.sh [lane ...]
#   Lanes: changes frontend core http cli backend helper msrv cross
#   Default: every lane this host can run (see `host_skip`).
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

is_windows() {
  case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) return 0 ;;
    *) return 1 ;;
  esac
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
    Darwin) ;;
    *) echo "helper" ;;
  esac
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
  [ -f build/index.html ] || npm run build || return 1
  run "check" $C96 check --manifest-path crates/mom-cli/Cargo.toml --locked
  run "test" $C96 test --manifest-path crates/mom-cli/Cargo.toml --locked -- --test-threads=1
  if ! is_windows; then
    run "publication/shutdown suite" bash -c '
      set -euo pipefail
      tmp=$(mktemp -d "${TMPDIR:-/tmp}/mom-ci-shutdown.XXXXXX")
      trap '\''rm -rf "$tmp"'\'' EXIT
      '"$C96"' test --manifest-path crates/mom-cli/Cargo.toml \
        --features publication-test --test shutdown --locked -- --list > "$tmp/list.txt"
      printf "%s\n" \
        "pty::barrier::post_publication_barrier_preserves_committed_config_on_shutdown: test" \
        "pty::barrier::publication_barrier_past_soft_deadline_joins_on_signal: test" \
        "pty::barrier::repeated_signals_do_not_exit_before_barrier_release: test" \
        "pty::peer::sigterm_owned_peer_processes_terminate_and_ports_release: test" \
        "pty::sigint_closes_cleanly_and_releases_ports: test" \
        "pty::sigterm_closes_cleanly_and_releases_ports: test" | sort > "$tmp/expected.txt"
      grep ": test$" "$tmp/list.txt" | sort > "$tmp/actual.txt"
      diff -u "$tmp/expected.txt" "$tmp/actual.txt"
      '"$C96"' test --manifest-path crates/mom-cli/Cargo.toml \
        --features publication-test --test shutdown --locked -- --test-threads=1 \
        | tee "$tmp/results.txt"
      grep -E "^test result: ok\. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;" "$tmp/results.txt"'
  else
    printf 'skip publication/shutdown suite (non-Windows only, as in ci.yml)\n'
  fi
  run "clippy" $C96 clippy --manifest-path crates/mom-cli/Cargo.toml --all-targets --locked -- -D warnings
  run "msrv 1.90 check" $C90 check --manifest-path crates/mom-cli/Cargo.toml --locked
  run "standalone release build" $C96 build --manifest-path crates/mom-cli/Cargo.toml --release --locked
  if ! is_windows; then
    run "standalone CLI without Node" python3 crates/mom-cli/tests/release-cli-standalone.py \
      target/release/opencode-mom-cli
  else
    printf 'skip standalone CLI without Node (non-Windows only, as in ci.yml)\n'
  fi
  run "dependency boundary" boundary crates/mom-cli/Cargo.toml
}

lane_backend() {
  step "src-tauri backend"
  run "clippy" $C96 clippy --manifest-path src-tauri/Cargo.toml --all-targets --locked -- -D warnings
  run "test" $C96 test --manifest-path src-tauri/Cargo.toml --locked
  if [ "$(uname -s)" = Darwin ]; then
    run "GUI publication/signal shutdown" bash -c '
      set -euo pipefail
      tmp=$(mktemp -d "${TMPDIR:-/tmp}/mom-ci-signal.XXXXXX")
      trap '\''rm -rf "$tmp"'\'' EXIT
      '"$C96"' test --manifest-path src-tauri/Cargo.toml --features publication-test \
        --test publication_signal --locked -- --list > "$tmp/list.txt"
      test "$(grep -c ": test$" "$tmp/list.txt")" -eq 2
      grep -Fx "real_process_joins_before_and_after_publication_on_signal: test" "$tmp/list.txt"
      grep -Fx "clean_graceful_shutdown_reports_no_spurious_http_or_proxy_cleanup_failure: test" "$tmp/list.txt"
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
  step "rust-msrv"
  run "backend 1.90" $C90 check --manifest-path src-tauri/Cargo.toml --all-targets --locked
  [ "$(uname -s)" = Darwin ] || { printf 'skip helper 1.77 (macOS-only)\n'; return 0; }
  run "helper 1.77 fetch" $C77 fetch --manifest-path src-tauri/native/macos-helper/Cargo.toml \
    --locked --target aarch64-apple-darwin
  run "helper 1.77 check" $C77 check --manifest-path src-tauri/native/macos-helper/Cargo.toml \
    --all-targets --offline --locked
  run "helper 1.77 test" $C77 test --manifest-path src-tauri/native/macos-helper/Cargo.toml \
    --offline --locked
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

ALL_LANES=(changes frontend core http cli backend helper msrv cross)
lanes=("$@")
[ ${#lanes[@]} -eq 0 ] && lanes=(${MOM_CI_LANES:-${ALL_LANES[@]}})

skip_list=$(host_skip)
filtered_lanes=()
for lane in "${lanes[@]}"; do
  skipped=0
  for skip in $skip_list; do
    if [ "$lane" = "$skip" ]; then
      printf 'skip lane %s (unsupported on %s)\n' "$lane" "$(uname -s)"
      skipped=1
      break
    fi
  done
  [ "$skipped" -eq 0 ] && filtered_lanes+=("$lane")
done

for lane in ${filtered_lanes[@]+"${filtered_lanes[@]}"}; do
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
