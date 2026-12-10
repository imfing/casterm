BIN      := casterm
PREFIX   ?= $(HOME)/.local
TARGET   := target/release/$(BIN)
WEB_SRC  := $(wildcard web/src/*.ts) web/tsconfig.json
ASSETS   := $(shell find web/public assets/fonts -type f ! -name app.js)

.PHONY: all build web wasm fonts check test dev run install uninstall clean

all: build

build: $(TARGET)

$(TARGET): web/public/app.js $(ASSETS) Cargo.toml Cargo.lock $(wildcard src/*.rs)
	cargo build --release --locked
	@ls -lh $@ | awk '{print "built " $$9 " (" $$5 ")"}'

web: web/public/app.js

web/node_modules: web/package.json web/package-lock.json
	cd web && npm ci
	@touch $@

web/public/app.js: web/node_modules $(WEB_SRC)
	cd web && npm run -s check && npm run -s lint && npm run -s build

wasm:
	scripts/fetch-wasm.sh

fonts:
	scripts/fetch-fonts.sh

check: web/node_modules
	cd web && npm run -s check && npm run -s lint
	cargo fmt --all --check
	cargo clippy --all-targets --locked -- -D warnings

test: web/public/app.js
	node --test tests/*.test.mjs
	cargo test --locked

# Debug build; rust-embed reads web/public from disk so frontend rebuilds show up on reload.
dev: web
	cargo run --locked

run: build
	./$(TARGET)

install: build
	install -d $(PREFIX)/bin
	install -m 755 $(TARGET) $(PREFIX)/bin/$(BIN)

uninstall:
	rm -f $(PREFIX)/bin/$(BIN)

clean:
	cargo clean
	rm -rf web/node_modules
