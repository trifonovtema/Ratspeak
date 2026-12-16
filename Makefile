# Commands for this fork of Ratspeak. Guide: docs/fork/README.md.
# Run "make help" for the list.

APP_NAME ?= Tema Ratspeak
MAC_APP  := dist/debug/$(APP_NAME).app
TEST_PROFILE ?= $(abspath ..)/dev-data

.PHONY: help deps css mac mac-release mac-run mac-run-test ios android android-install \
	android-release check check-quick fmt fmt-check ci-scripts test test-dashboard \
	clippy clippy-ios msrv api sync-upstream i18n i18n-check

help:
	@echo "make deps            sibling repos (rsReticulum, rsLXMF, rsLXST, lrgp-rs) at the pinned commits"
	@echo "make mac             build the Mac app \"$(APP_NAME)\""
	@echo "make mac-release     the same, a release build (to hand out)"
	@echo "make mac-run         start it (its own data, apart from the official app)"
	@echo "make mac-run-test    start a second copy on the test profile $(TEST_PROFILE)"
	@echo "make ios             build and install on the iPhone on the cable"
	@echo "make android         debug APK"
	@echo "make android-install debug APK installed with adb"
	@echo "make android-release signed release APK into ../dist"
	@echo "make css             rebuild the dashboard CSS"
	@echo "make fmt             format the Rust code (fmt-check only checks)"
	@echo "make check-quick     format check, the db and runtime unit tests, dashboard tests"
	@echo "make ci-scripts      CI's script checks (shell syntax, release scripts, pins)"
	@echo "make test-dashboard  dashboard JS tests"
	@echo "make api             public API snapshots and manifests (needs cargo-public-api)"
	@echo "make test            CI's Rust tests (test job and macOS platform test)"
	@echo "make clippy          clippy for the workspace and the app (clippy-ios: iOS sim)"
	@echo "make check           CI's api, test, lint and iOS clippy jobs (long: run in the"
	@echo "                     background). Not in it: make msrv, Android clippy and"
	@echo "                     build checks, Linux/Windows tests. GitHub runs no CI here"
	@echo "make msrv            CI's MSRV jobs (Rust 1.90 and 1.85 installed)"
	@echo "make sync-upstream   fetch upstream Ratspeak and show what is new"
	@echo "make i18n            build the Russian catalog from fork/i18n/ru and check it"
	@echo "make i18n-check      strings upstream added or dropped since the catalog"

deps:
	bash fork/deps.sh

css:
	bash dashboard/build-css.sh

mac:
	bash fork/mac-build.sh

mac-release:
	bash fork/mac-build.sh release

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
	cargo fmt --all

fmt-check:
	cargo fmt --all -- --check

# ci.yml "test" job's script steps, plus fork/*.sh.
ci-scripts:
	@for s in dashboard/build-css.sh scripts/release/*.sh fork/*.sh; do bash -n "$$s" || exit 1; done
	python3 scripts/release/assert-android-jni-boundaries.py source
	python3 -m unittest discover -s scripts/release -p 'test_android_page_alignment.py'
	bash scripts/ci/check-workflow-dependency-pins.sh
	node --test scripts/release/*.test.mjs

test-dashboard:
	@for t in scripts/dashboard/test_*.js; do node "$$t" || exit 1; done

check-quick: fmt-check i18n-check test-dashboard
	cargo test -p ratspeak-db --locked
	cargo test -p ratspeak-runtime --lib --locked

test: css
	cargo test --workspace --features ratspeak-tauri/hardware --locked
	cargo test -p ratspeak-runtime -p ratspeak-tauri --features ratspeak-tauri/lxst-voice --locked
	cargo test --manifest-path src-tauri/Cargo.toml --locked
	cargo test -p ratspeak-runtime --lib --all-features --locked storage_namespace_

clippy:
	cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
	cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features --locked -- -D warnings

clippy-ios:
	cargo clippy --manifest-path src-tauri/Cargo.toml --target aarch64-apple-ios-sim --all-targets --all-features --locked -- -D warnings

# ci.yml "msrv" job and the 1.90 iOS gate of "mobile-rust-lint"; not in check.
msrv:
	cargo +1.90.0 clippy --workspace --all-targets --all-features --locked -- -D warnings
	cargo +1.90.0 clippy --manifest-path src-tauri/Cargo.toml --all-targets --all-features --locked -- -D warnings
	cargo +1.90.0 clippy --manifest-path src-tauri/Cargo.toml --target aarch64-apple-ios-sim --all-targets --all-features --locked -- -D warnings
	cargo +1.85.0 clippy -p rsnode-update --all-targets --all-features --locked -- -D warnings
	cargo +1.85.0 check -p rsnode-update --target thumbv7em-none-eabihf --locked

api:
	python3 tools/check-api-baseline.py
	python3 scripts/ci/check-btleplug-integration.py
	python3 tools/check-api-manifest.py
	python3 tools/check-api-compatibility.py
	bash scripts/release/assert-ios-project-metadata.sh .

check: fmt-check ci-scripts test-dashboard api test clippy clippy-ios

i18n:
	python3 fork/i18n/i18n.py build
	python3 fork/i18n/i18n.py check

i18n-check:
	python3 fork/i18n/i18n.py check

sync-upstream:
	bash fork/sync-upstream.sh
