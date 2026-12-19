.PHONY: app-icon help check fmt clippy test front ctx-lint ctx-drift cli app app-dev hooks

help: ## Show the targets
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  %-10s %s\n", $$1, $$2}'

check: fmt clippy test front ctx-lint ctx-drift ## Everything the pre-push hook runs

fmt: ## Rust formatting
	cargo fmt --all --check

clippy: ## Rust lints, warnings are errors
	cargo clippy --workspace --all-targets -- -D warnings

test: ## Rust tests
	cargo test --workspace

front: ## Frontend type check and build
	cd app && npm run build

ctx-lint: ## ContextDoc lint (warnings only)
	@ctx-lint project.ctx crates app/src-tauri/src || true

ctx-drift: ## ContextDoc: fails on a .ctx without its source
	@orphans=$$(find crates app/src-tauri/src -name '*.ctx' | while read f; do [ -e "$${f%.ctx}" ] || echo "$$f"; done); \
	if [ -n "$$orphans" ]; then echo ".ctx without a source (rename it with its file):"; echo "$$orphans"; exit 1; fi
	@ctx-watch status . --ext rs,ts --ignore-dir target --ignore-dir node_modules --ignore-dir spike --ignore-dir .claude || true

cli: ## Release build of the myDive command line (target/release/mydive)
	cargo build --release -p mydive-cli

# The bundle builds in its own target dir: Tauri sets MACOSX_DEPLOYMENT_TARGET, which changes the
# release artifacts the CLI shares (see project.ctx on the macOS 27 linker).
app: app-icon ## myDive.app (target/bundle/release/bundle/macos/myDive.app)
	cd app && CARGO_TARGET_DIR=$(CURDIR)/target/bundle npx tauri build --bundles app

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

app-dev: ## Run the app with hot reload
	cd app && npx tauri dev

hooks: ## Install the git hooks (.githooks)
	git config core.hooksPath .githooks
