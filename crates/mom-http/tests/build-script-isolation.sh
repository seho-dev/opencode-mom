#!/usr/bin/env bash
# Compile-time validation of the real mom-http/build.rs in a throwaway fixture.
# Only build.rs is copied from the repo; SPA files, workspace, and target dir are
# synthetic, so the repository build/ and the shared Cargo target cache are safe.
#
# Usage: bash tests/build-script-isolation.sh [path/to/candidate/build.rs]
#        KEEP_FIXTURE=1 ...  # keep temp dirs for inspection
#        CARGO="rustup run 1.96.0 cargo" ...  # override the cargo used for the fixture
set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
BUILD_RS=${1:-"$SCRIPT_DIR/../build.rs"}
if [[ ! -f "$BUILD_RS" ]]; then
  echo "build.rs not found: $BUILD_RS" >&2
  exit 2
fi
BUILD_RS="$(cd -- "$(dirname -- "$BUILD_RS")" && pwd)/$(basename -- "$BUILD_RS")"

# Some environments put a nonstandard `cargo` first on PATH (a fork that
# redirects the target dir); let the caller select the toolchain.
CARGO=${CARGO:-cargo}

TMP_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/spa-embed-check.XXXXXX")
if [[ ${KEEP_FIXTURE:-0} == 1 ]]; then
  echo "fixture: $TMP_ROOT"
else
  trap 'rm -rf "$TMP_ROOT"' EXIT
fi

PASS=0
FAIL=0

scaffold() {
  local root=$1
  mkdir -p "$root/crates/mom-http/src"
  cp "$BUILD_RS" "$root/crates/mom-http/build.rs"
  # build.rs includes the shared workspace-version helper from the crates/ dir.
  cp "$SCRIPT_DIR/../../workspace-version.rs" "$root/crates/workspace-version.rs"
  cat > "$root/Cargo.toml" <<'EOF'
[workspace]
members = ["crates/mom-http"]
resolver = "2"

[workspace.package]
version = "9.9.9"
EOF
  cat > "$root/crates/mom-http/Cargo.toml" <<'EOF'
[package]
name = "mom-http-fixture"
version = "0.0.0"
edition = "2021"
build = "build.rs"

[features]
embedded-spa = []

[build-dependencies]
base64 = "0.22"
sha2 = "0.10"

EOF
  cat > "$root/crates/mom-http/src/lib.rs" <<'EOF'
include!(concat!(env!("OUT_DIR"), "/spa_assets.rs"));
const _: () = assert!(matches!(env!("MOM_APP_VERSION").as_bytes(), b"9.9.9"));
EOF
  mkdir -p "$root/build/_app/immutable/assets" "$root/build/_app/immutable/entry"
}

write_index() { printf '%s' "$2" > "$1/build/index.html"; }
asset() {
  mkdir -p "$1/build/$(dirname "$2")"
  printf 'ok\n' > "$1/build/$2"
}

run_case() {
  local name=$1 expect=$2 log_pattern=$3 generated_pattern=${4:-}
  local root="$TMP_ROOT/$name"
  scaffold "$root"
  "setup_$name" "$root"

  local log="$root/cargo.log" code=0
  CARGO_TARGET_DIR="$root/target" $CARGO check \
    --manifest-path "$root/crates/mom-http/Cargo.toml" \
    --features embedded-spa --offline >"$log" 2>&1 || code=$?

  local generated=""
  generated=$(find "$root/target" -name spa_assets.rs -print -quit 2>/dev/null)

  local ok=1 reason=""
  if [[ $expect == ok ]]; then
    if (( code != 0 )); then ok=0; reason="expected success, got exit $code"; fi
    if [[ -z "$generated" ]]; then ok=0; reason="$reason; no spa_assets.rs"; fi
    if [[ -n "$generated_pattern" ]] && [[ -n "$generated" ]]; then
      grep -Eq -- "$generated_pattern" "$generated" || {
        ok=0; reason="$reason; generated manifest missing /$generated_pattern/"
      }
    fi
  else
    if (( code == 0 )); then ok=0; reason="expected failure, build passed"; fi
    if [[ -n "$generated" ]]; then
      ok=0; reason="$reason; validation failed but spa_assets.rs was still emitted"
    fi
    if [[ -n "$log_pattern" ]]; then
      grep -Eqi -- "$log_pattern" "$log" || {
        ok=0; reason="$reason; cargo output missing /$log_pattern/"
      }
    fi
  fi

  if (( ok )); then
    echo "PASS $name"
    PASS=$((PASS + 1))
  else
    echo "FAIL $name: $reason"
    echo "  log: $log"
    tail -12 "$log" | sed 's/^/  | /'
    FAIL=$((FAIL + 1))
  fi
}

setup_valid() {
  local root=$1
  asset "$root" _app/immutable/assets/app.css
  asset "$root" _app/immutable/entry/start.js
  write_index "$root" '<!doctype html><html><head><link rel="stylesheet" href="/_app/immutable/assets/app.css"></head><body><script>window.__mom_boot=1;</script><script type="module" src="/_app/immutable/entry/start.js"></script></body></html>'
}

setup_missing_asset() {
  local root=$1
  asset "$root" _app/immutable/assets/app.css
  write_index "$root" '<!doctype html><html><head><link rel="stylesheet" href="/_app/immutable/assets/gone.css"></head><body><script>window.__mom_boot=1;</script></body></html>'
}

setup_duplicate_boot_script() {
  local root=$1
  asset "$root" _app/immutable/assets/app.css
  write_index "$root" '<!doctype html><html><head><link rel="stylesheet" href="/_app/immutable/assets/app.css"></head><body><script>window.__mom_boot=1;</script><script>window.__mom_boot=2;</script></body></html>'
}

setup_no_build_dir() {
  rm -rf "$1/build"
}

setup_traversal_reference() {
  local root=$1
  asset "$root" _app/immutable/assets/app.css
  asset "$root" outside.js
  write_index "$root" '<!doctype html><html><head><link rel="stylesheet" href="/_app/immutable/assets/app.css"></head><body><script>window.__mom_boot=1;</script><script type="module" src="/_app/../outside.js"></script></body></html>'
}

setup_no_app_assets() {
  write_index "$1" '<!doctype html><html><head></head><body><script>window.__mom_boot=1;</script></body></html>'
}

setup_symlink_asset() {
  local root=$1
  printf 'outside\n' > "$root/outside.txt"
  ln -s "$root/outside.txt" "$root/build/_app/immutable/assets/link.txt"
  write_index "$root" '<!doctype html><html><head></head><body><script>window.__mom_boot=1;</script><script type="module" src="/_app/immutable/assets/link.txt"></script></body></html>'
}

run_case valid ok '' '_app/immutable/assets/app.css'
run_case missing_asset fail 'missing|invalid|not found'
run_case duplicate_boot_script fail 'exactly one|bootstrap|script'
run_case no_build_dir fail 'Missing SPA build|index.html|No such file'
run_case traversal_reference fail 'missing|invalid'
run_case no_app_assets fail 'no application assets|asset'
run_case symlink_asset fail 'symlink'

echo "summary: $PASS passed, $FAIL failed"
(( FAIL == 0 ))
