# Sourced by the fork's build scripts (mac-build.sh, android-build.sh,
# ios-device.sh), not run on its own; they then call the function:
#
#   . "$REPO/fork/remap-paths.sh"
#   fork_remap_paths [extra rustc flag...]
#
# (A sourced file sees the calling script's own arguments, such as
# "release", so the call is left to the script.)
#
# Rust writes the paths of its source files into the binaries: panic
# messages, file!(), debug info. Without this, every app handed out
# carries the build Mac's home folder, and with it the user name, as in
# /Users/<name>/.cargo/registry/... . Here every path under the home
# folder is written as ~/... instead.
#
# CARGO_ENCODED_RUSTFLAGS (arguments split by 0x1f) is used instead of
# RUSTFLAGS so a home folder with a space in it stays one argument, and
# because the Tauri CLI hands CARGO_* on to the Rust build it starts from
# Xcode and Gradle. Flags already set in either variable are kept.
#
# It also replaces Cargo's per-target flags (CARGO_TARGET_<triple>_RUSTFLAGS,
# target.<triple>.rustflags), which the Tauri CLI sets for Android to link
# libandroid, liblog and libOpenSLES; android-build.sh passes those as extra
# flags so they are not lost.
fork_remap_paths() {
  local sep=$'\x1f' flags=${CARGO_ENCODED_RUSTFLAGS-} home=${HOME%/} word
  if [ -z "$flags" ] && [ -n "${RUSTFLAGS-}" ]; then
    # Word splitting as Cargo does for RUSTFLAGS (bash 3.2 safe: no arrays).
    for word in $RUSTFLAGS; do
      flags="${flags:+$flags$sep}$word"
    done
  fi
  for word in "$@" "--remap-path-prefix=$home=~"; do
    flags="${flags:+$flags$sep}$word"
  done
  CARGO_ENCODED_RUSTFLAGS=$flags
  export CARGO_ENCODED_RUSTFLAGS
  unset RUSTFLAGS
}
