# Commands for this fork of Ratspeak. Guide: docs/fork/README.md.
# Run "make help" for the list.

APP_NAME ?= Tema Ratspeak
MAC_APP  := src-tauri/target/debug/bundle/macos/$(APP_NAME).app
TEST_PROFILE ?= $(abspath ..)/dev-data

.PHONY: help deps css mac mac-run mac-run-test ios android android-install \
	android-release check check-quick fmt test test-dashboard clippy api sync-upstream

help:
	@echo "make deps            sibling repos (rsReticulum, rsLXMF, rsLXST, lrgp-rs) at the pinned commits"
	@echo "make mac             build the Mac app \"$(APP_NAME)\""
	@echo "make mac-run         start it (its own data, apart from the official app)"
	@echo "make mac-run-test    start a second copy on the test profile $(TEST_PROFILE)"
	@echo "make ios             build and install on the iPhone on the cable"
	@echo "make android         debug APK"
	@echo "make android-install debug APK installed with adb"
	@echo "make android-release signed release APK into ../dist"
	@echo "make check-quick     format check, the db and runtime unit tests, dashboard tests"
	@echo "make api             public API snapshots match the code (tools/check-api-*.py)"
	@echo "make check           everything CI runs on desktop (long: run in the background)"
	@echo "make sync-upstream   fetch upstream Ratspeak and show what is new"

deps:
	bash fork/deps.sh

css:
	bash dashboard/build-css.sh

mac:
	bash fork/mac-build.sh

mac-run:
	open "$(MAC_APP)"

mac-run-test:
	open -n "$(MAC_APP)" --env RATSPEAK_DATA_DIR="$(TEST_PROFILE)" --env RATSPEAK_ALLOW_SECOND_INSTANCE=1

ios:
	bash fork/ios-device.sh

android:
	bash fork/android-build.sh

android-install:
	INSTALL=1 bash fork/android-build.sh

android-release:
	RELEASE=1 bash fork/android-build.sh

fmt:
	cargo fmt --all -- --check

test-dashboard:
	@for t in scripts/dashboard/test_*.js; do node "$$t" || exit 1; done

check-quick: fmt test-dashboard
	cargo test -p ratspeak-db --locked
	cargo test -p ratspeak-runtime --lib --locked

test: css
	cargo test --workspace --features ratspeak-tauri/hardware --locked
	cargo test -p ratspeak-runtime -p ratspeak-tauri --features ratspeak-tauri/lxst-voice --locked
	cargo test --manifest-path src-tauri/Cargo.toml --locked

clippy:
	cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
	cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features --locked -- -D warnings

api:
	python3 tools/check-api-baseline.py
	python3 tools/check-api-manifest.py
	python3 tools/check-api-compatibility.py

check: fmt test-dashboard api test clippy

sync-upstream:
	bash fork/sync-upstream.sh
