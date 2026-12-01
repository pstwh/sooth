PREFIX ?= $(HOME)/.local
BIN := $(PREFIX)/bin
APPS := $(PREFIX)/share/applications
HICOLOR := $(PREFIX)/share/icons/hicolor
ICONS := $(HICOLOR)/512x512/apps
OLD_ICON := $(HICOLOR)/256x256/apps/sooth.png
REFRESH_ICONS = touch $(HICOLOR); if [ -f $(HICOLOR)/icon-theme.cache ] && command -v gtk-update-icon-cache >/dev/null 2>&1; then gtk-update-icon-cache -f -t -q $(HICOLOR) || true; fi
PLUGINS := $(PREFIX)/share/sooth/plugins
LIBS := $(PREFIX)/lib/sooth
VAULT ?=
VERSION ?= 0.4.3
RELEASE ?= target/release
DIST := dist/sooth-$(VERSION)-linux-x86_64
DOCKER ?= docker
BUILD_IMAGE ?= rust:1.97-bullseye
SMOKE_IMAGE ?= ubuntu:22.04
RELEASE_OUT ?= target/docker-release

.PHONY: build run test lint fmt install uninstall dist release smoke clean

build:
	cargo build --release --workspace

run: build
	target/release/sooth $(VAULT)

test:
	cargo test --workspace

lint:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings

fmt:
	cargo fmt --all

install: build
	rm -f $(BIN)/truth $(BIN)/truth-asr-server $(BIN)/truth-mcp $(APPS)/truth.desktop $(HICOLOR)/256x256/apps/truth.png
	install -d $(BIN) $(APPS) $(ICONS) $(PLUGINS) $(LIBS)
	install -m 755 target/release/sooth $(BIN)/sooth
	install -m 755 target/release/sooth-asr-server $(BIN)/sooth-asr-server
	install -m 755 target/release/sooth-mcp $(BIN)/sooth-mcp
	install -m 644 target/release/libsooth_*.so $(PLUGINS)/
	install -m 644 target/release/libsoothpw.so $(LIBS)/
	install -m 644 sooth/crates/sooth-app/assets/icon.png $(ICONS)/sooth.png
	rm -f $(OLD_ICON)
	$(REFRESH_ICONS)
	git archive --format=tar.gz -o $(PREFIX)/share/sooth/source.tar.gz HEAD
	sed "s|@BIN@|$(BIN)|g" sooth/packaging/sooth.desktop > $(APPS)/sooth.desktop

uninstall:
	rm -f $(BIN)/sooth $(BIN)/sooth-asr-server $(BIN)/sooth-mcp $(APPS)/sooth.desktop $(ICONS)/sooth.png $(OLD_ICON)
	$(REFRESH_ICONS)
	rm -f $(PLUGINS)/libsooth_*.so $(LIBS)/libsoothpw.so $(PREFIX)/share/sooth/source.tar.gz

dist:
	rm -rf $(DIST) $(DIST).tar.gz
	install -d $(DIST)/bin/plugins $(DIST)/lib/sooth $(DIST)/share
	install -m 755 $(RELEASE)/sooth $(RELEASE)/sooth-mcp $(RELEASE)/sooth-asr-server $(DIST)/bin/
	install -m 644 $(RELEASE)/libsooth_*.so $(DIST)/bin/plugins/
	install -m 644 $(RELEASE)/libsoothpw.so $(DIST)/lib/sooth/
	install -m 644 sooth/crates/sooth-app/assets/icon.png $(DIST)/share/sooth.png
	install -m 644 sooth/packaging/sooth.desktop $(DIST)/share/sooth.desktop
	install -m 755 sooth/packaging/install.sh $(DIST)/install.sh
	git archive --format=tar.gz -o $(DIST)/share/source.tar.gz HEAD
	tar -C dist -czf $(DIST).tar.gz $(notdir $(DIST))
	cd dist && sha256sum $(notdir $(DIST)).tar.gz > $(notdir $(DIST)).tar.gz.sha256

release:
	install -d $(RELEASE_OUT)
	$(DOCKER) run --rm -v $(CURDIR):/src:ro -v $(abspath $(RELEASE_OUT)):/out \
		-v sooth-cargo-registry:/usr/local/cargo/registry \
		-e HOST_UID=$$(id -u) -e HOST_GID=$$(id -g) \
		$(BUILD_IMAGE) bash /src/sooth/packaging/release/build.sh
	$(MAKE) dist RELEASE=$(RELEASE_OUT)/bin VERSION=$(VERSION)

smoke:
	$(DOCKER) run --rm -v $(CURDIR)/dist:/dist:ro -v $(CURDIR)/sooth/packaging/release/smoke.sh:/smoke.sh:ro \
		-e VERSION=$(VERSION) $(SMOKE_IMAGE) bash /smoke.sh

clean:
	cargo clean
