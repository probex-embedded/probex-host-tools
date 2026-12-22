#!/usr/bin/env bash
# SPDX-License-Identifier: BSD-3-Clause
set -euo pipefail

stage="${1:-m1}"
case "$stage" in
  --stage)
    stage="${2:-m1}"
    ;;
  m1|m2)
    ;;
  *)
    echo "usage: $0 [--stage m1|m2]" >&2
    exit 2
    ;;
esac

for tool in grep cargo; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "architecture: required tool '$tool' is unavailable" >&2
    exit 1
  fi
done

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

fail() {
  echo "architecture: $*" >&2
  exit 1
}

scan_rust() {
  local pattern="$1"
  shift
  local status=0
  grep -rnE --include='*.rs' -- "$pattern" "$@" || status=$?
  if ((status > 1)); then
    fail "Rust source scan failed for pattern '$pattern'"
  fi
  return "$status"
}

matches_file() {
  local pattern="$1"
  local file="$2"
  [[ -f "$file" ]] || fail "required manifest '$file' is missing"
  local status=0
  grep -qE -- "$pattern" "$file" || status=$?
  if ((status > 1)); then
    fail "manifest scan failed for '$file'"
  fi
  return "$status"
}

if scan_rust '#\[path[[:space:]]*=[[:space:]]*"\.\./' .; then
  fail "cross-parent #[path] modules are forbidden"
fi

if matches_file 'probex-gdbserver' cli/Cargo.toml; then
  fail "probex-cli must not depend on probex-gdbserver"
fi

if matches_file 'probex-gdbserver' crates/probex-mcp/Cargo.toml; then
  fail "probex-mcp must not depend on probex-gdbserver"
fi

if matches_file '^[[:space:]]*(gimli|object)[[:space:]]*=' crates/probex-mcp/Cargo.toml; then
  fail "probex-mcp must consume ELF/DWARF symbols through probex-symbols"
fi

if ! matches_file 'probex-symbols' crates/probex-mcp/Cargo.toml; then
  fail "probex-mcp must depend on probex-symbols"
fi

if matches_file 'probex-(core|runtime)|nusb' third_party/probex-backend/crates/probex-symbols/Cargo.toml; then
  fail "probex-symbols must stay free of USB/runtime dependencies"
fi

if matches_file 'probex-cortex' crates/probex-devices/Cargo.toml; then
  fail "probex-devices must not depend on probex-cortex"
fi

if scan_rust 'UsbTransport::open(_resolved)?' crates/probex-devices/src; then
  fail "probex-devices must obtain sessions through probex-runtime"
fi

if matches_file 'probex-runtime|probex-script' third_party/probex-backend/crates/probex-targets/Cargo.toml; then
  fail "probex-targets must stay device-description-only"
fi

if matches_file 'probex-devices' crates/probex-runtime/Cargo.toml; then
  fail "probex-runtime must not depend on probex-devices"
fi

if matches_file 'probex-cortex/(catalog|bundled-catalog)' crates/probex-runtime/Cargo.toml; then
  fail "probex-runtime must not enable cortex catalog assets"
fi

if [[ "$stage" == "m2" ]]; then
  if scan_rust 'UsbTransport::open(_resolved)?' cli/src crates/probex-gdbserver/src crates/probex-mcp/src desktop/src; then
    fail "frontends must not open UsbTransport directly"
  fi
  if scan_rust 'probex_core::Session|use probex_core::\{[^}]*Session' crates/probex-mcp/src; then
    fail "probex-mcp must use runtime GPIO/session services instead of a raw core Session"
  fi
  if scan_rust 'UsbTransport::open(_resolved)?|fn open\(' third_party/probex-backend/crates/probex-cortex/src/programmer.rs; then
    fail "probex-cortex must accept CortexWire instead of opening USB"
  fi
fi

for manifest in Cargo.toml crates/*/Cargo.toml cli/Cargo.toml; do
  [[ "$manifest" == crates/probex-device-picker/Cargo.toml ]] && continue
  if matches_file '^[[:space:]]*eframe[[:space:]]*=' "$manifest"; then
    fail "GUI dependency 'eframe' is only allowed in crates/probex-device-picker/Cargo.toml"
  fi
done

# Capture first so a failing cargo-tree command is never mistaken for an empty,
# GUI-free dependency graph by grep.
tree_out="$(cargo tree --workspace --no-default-features)"
if printf '%s\n' "$tree_out" | grep -qE 'eframe|wayland|x11|glow'; then
  fail "no-default-features workspace still pulls GUI/Wayland/X11 deps"
fi

echo "architecture: ok (stage ${stage})"
