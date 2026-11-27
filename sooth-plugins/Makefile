.PHONY: build test lint fmt

build:
	$(MAKE) -C .. build

test:
	cd .. && cargo test -p sooth-excalidraw -p sooth-kanban -p sooth-canvas

lint:
	cd .. && cargo clippy -p sooth-excalidraw -p sooth-kanban -p sooth-canvas --all-targets -- -D warnings

fmt:
	cd .. && cargo fmt -p sooth-excalidraw -p sooth-kanban -p sooth-canvas
