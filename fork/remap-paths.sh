# Sourced by the fork's build scripts (mac-build.sh, android-build.sh,
# ios-device.sh), not run on its own.
#
# Rust writes the paths of its source files into the binaries: panic
# messages, file!(), debug info. Without this, every app handed out
# carries the build Mac's home folder, and with it the user name, as in
# /Users/<name>/.cargo/registry/... . Here every path under the home
# folder is written as ~/... instead.
#
# CARGO_ENCODED_RUSTFLAGS (arguments split by 0x1f) is used instead of
# RUSTFLAGS so a home folder with a space in it stays one argument. Flags
# already set in either variable are kept.
fork_remap_paths() {
  local sep=$'\x1f' flags=${CARGO_ENCODED_RUSTFLAGS-}
  if [ -z "$flags" ] && [ -n "${RUSTFLAGS-}" ]; then
    local -a words
    read -ra words <<<"$RUSTFLAGS"
    flags=$(IFS=$sep; printf '%s' "${words[*]}")
  fi
  CARGO_ENCODED_RUSTFLAGS="${flags:+$flags$sep}--remap-path-prefix=$HOME=~"
  export CARGO_ENCODED_RUSTFLAGS
  unset RUSTFLAGS
}
fork_remap_paths
