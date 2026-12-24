.PHONY: app-icon voice-helper help check fmt clippy test front ctx-lint ctx-drift cli app app-dev dmg hooks

help: ## Show the targets
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  %-10s %s\n", $$1, $$2}'

check: fmt clippy test front ctx-lint ctx-drift ## Everything the pre-push hook runs

fmt: ## Rust formatting
	cargo fmt --all --check

clippy: voice-helper ## Rust lints, warnings are errors
	cargo clippy --workspace --all-targets -- -D warnings

test: voice-helper ## Rust tests
	cargo test --workspace

front: ## Frontend type check and build
	cd app && npm run build

ctx-lint: ## ContextDoc lint (warnings only)
	@ctx-lint project.ctx crates app/src-tauri/src app/src || true

ctx-drift: ## ContextDoc: fails on a .ctx without its source
	@orphans=$$(find crates app/src-tauri/src app/src -name '*.ctx' | while read f; do [ -e "$${f%.ctx}" ] || echo "$$f"; done); \
	if [ -n "$$orphans" ]; then echo ".ctx without a source (rename it with its file):"; echo "$$orphans"; exit 1; fi
	@ctx-watch status . --ext rs,ts --ignore-dir target --ignore-dir node_modules --ignore-dir spike --ignore-dir .claude || true

cli: ## Release build of the myDive command line (target/release/mydive)
	cargo build --release -p mydive-cli

# The bundle builds in its own target dir: Tauri sets MACOSX_DEPLOYMENT_TARGET, which changes the
# release artifacts the CLI shares (see project.ctx on the macOS 27 linker).
# The identity myDive.app is signed with. Ad hoc ("-") by default: macOS then sees every build as
# a new app and asks for its permissions again. Sign with one that lasts (`security find-identity
# -v -p codesigning` lists them): make app SIGN="My Dev Cert", or export MYDIVE_SIGN.
SIGN ?= $(or $(MYDIVE_SIGN),-)

app: app-icon voice-helper ## myDive.app (target/bundle/release/bundle/macos/myDive.app); SIGN= identity
	cd app && APPLE_SIGNING_IDENTITY="$(SIGN)" CARGO_TARGET_DIR=$(CURDIR)/target/bundle npx tauri build --bundles app

# The download for a GitHub release: the app and a link to /Applications in a disk image. The
# image is not signed: macOS rejects a disk image signed by an identity it does not trust before
# it even opens, while an unsigned one opens and only the app is checked. Not notarized (no
# Developer ID): the first open of the app needs Open Anyway (docs/guide.md).
VERSION := $(shell sed -n 's/^  "version": "\(.*\)",/\1/p' app/src-tauri/tauri.conf.json)
DMG := $(CURDIR)/target/bundle/myDive-$(VERSION)-arm64.dmg
dmg: app ## Disk image for a release (target/bundle/myDive-VERSION-arm64.dmg)
	@rm -rf $(CURDIR)/target/bundle/dmg && mkdir -p $(CURDIR)/target/bundle/dmg
	cp -R $(CURDIR)/target/bundle/release/bundle/macos/myDive.app $(CURDIR)/target/bundle/dmg/
	ln -s /Applications $(CURDIR)/target/bundle/dmg/Applications
	hdiutil create -volname myDive -srcfolder $(CURDIR)/target/bundle/dmg -ov -format UDZO $(DMG)
	cd $(dir $(DMG)) && shasum -a 256 $(notdir $(DMG)) > $(DMG).sha256 && cat $(DMG).sha256

# The Dock icon: Icon Composer document -> asset catalog (needs Xcode 26+ for actool). macOS 26+
# shows a plain .icns on a grey plate; from the catalog it gets the system's own base.
ICONS := $(CURDIR)/app/src-tauri/icons
app-icon: ## Compile app/src-tauri/icons/AppIcon.icon into icons/build/Assets.car
	@mkdir -p $(ICONS)/build
	@# Absolute paths: actool resolves relative ones against its own service's directory.
	xcrun actool --compile $(ICONS)/build --app-icon AppIcon --platform macosx \
		--minimum-deployment-target 11.0 --target-device mac \
		--output-partial-info-plist $(ICONS)/build/partial.plist \
		$(ICONS)/AppIcon.icon >/dev/null
	@test -s $(ICONS)/build/Assets.car

# The ears: a Swift helper, because Apple's SpeechAnalyzer has no Objective-C API (experiments
# section 33). Tauri ships it as a sidecar; its build script wants the file even for clippy.
VOICE_BIN := $(CURDIR)/app/src-tauri/bin/mydive-listen-aarch64-apple-darwin
voice-helper: $(VOICE_BIN) ## Build the speech helper (app/voice/listen.swift)
$(VOICE_BIN): app/voice/listen.swift
	@mkdir -p $(dir $@)
	xcrun swiftc -O -swift-version 5 -target arm64-apple-macos26.0 -o $@ $<

app-dev: voice-helper ## Run the app with hot reload
	cd app && npx tauri dev

hooks: ## Install the git hooks (.githooks)
	git config core.hooksPath .githooks
