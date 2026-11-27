PREFIX ?= $(HOME)/.local
BIN := $(PREFIX)/bin
APPS := $(PREFIX)/share/applications
ICONS := $(PREFIX)/share/icons/hicolor/256x256/apps
PLUGINS := $(PREFIX)/share/sooth/plugins
VAULT ?=
VERSION ?= 0.1.0
RELEASE ?= target/release
DIST := dist/sooth-$(VERSION)-linux-x86_64

.PHONY: build run test lint fmt install uninstall dist clean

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
	rm -f $(BIN)/truth $(BIN)/truth-asr-server $(BIN)/truth-mcp $(APPS)/truth.desktop $(ICONS)/truth.png
	install -d $(BIN) $(APPS) $(ICONS) $(PLUGINS)
	install -m 755 target/release/sooth $(BIN)/sooth
	install -m 755 target/release/sooth-asr-server $(BIN)/sooth-asr-server
	install -m 755 target/release/sooth-mcp $(BIN)/sooth-mcp
	install -m 644 target/release/libsooth_*.so $(PLUGINS)/
	install -m 644 sooth/crates/sooth-app/assets/icon.png $(ICONS)/sooth.png
	sed "s|@BIN@|$(BIN)|g" sooth/packaging/sooth.desktop > $(APPS)/sooth.desktop

uninstall:
	rm -f $(BIN)/sooth $(BIN)/sooth-asr-server $(BIN)/sooth-mcp $(APPS)/sooth.desktop $(ICONS)/sooth.png
	rm -f $(PLUGINS)/libsooth_*.so

dist:
	rm -rf $(DIST) $(DIST).tar.gz
	install -d $(DIST)/bin/plugins $(DIST)/share
	install -m 755 $(RELEASE)/sooth $(RELEASE)/sooth-mcp $(RELEASE)/sooth-asr-server $(DIST)/bin/
	install -m 644 $(RELEASE)/libsooth_*.so $(DIST)/bin/plugins/
	install -m 644 sooth/crates/sooth-app/assets/icon.png $(DIST)/share/sooth.png
	install -m 644 sooth/packaging/sooth.desktop $(DIST)/share/sooth.desktop
	install -m 755 sooth/packaging/install.sh $(DIST)/install.sh
	tar -C dist -czf $(DIST).tar.gz $(notdir $(DIST))
	cd dist && sha256sum $(notdir $(DIST)).tar.gz > $(notdir $(DIST)).tar.gz.sha256

clean:
	cargo clean
