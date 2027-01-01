WINC ?= $(if $(wildcard /Applications/winc.app/Contents/MacOS/winc),/Applications/winc.app/Contents/MacOS/winc,winc)
CARGO_TARGET_DIR ?= target
export CARGO_TARGET_DIR
PLUGIN := plugins/oime-imc
PROGRAM := $(PLUGIN)/.winc-bin/winc-imc
SYSTEM := $(shell uname -s | tr '[:upper:]' '[:lower:]' | sed 's/darwin/macos/')
ARCH := $(shell uname -m | sed 's/aarch64/arm64/;s/x86_64/x64/')
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
PACKAGE := dist/oime.imc-$(VERSION)-$(SYSTEM)-$(ARCH).zip
NATIVE := dist/winc-imc-$(SYSTEM)-$(ARCH).zip

.PHONY: build test check pack native offline

build:
	cargo build --release --locked
	mkdir -p "$(dir $(PROGRAM))"
	cp "$(CARGO_TARGET_DIR)/release/winc-imc" "$(PROGRAM).new"
	mv -f "$(PROGRAM).new" "$(PROGRAM)"

test: build
	cargo fmt --check
	cargo clippy --locked --offline --all-targets -- -D warnings
	cargo test --locked --offline
	WINC_IMC_FIXTURES=$(PLUGIN)/examples cargo test --locked --offline real_configs -- --ignored

check: test
	"$(WINC)" plugin check "$(PLUGIN)"

# Winc 市场把程序 ZIP 的内容直接解压到插件目录下的 .winc-bin。
native: test
	mkdir -p dist
	@set -eu; folder=$$(mktemp -d "$${TMPDIR:-/tmp}/Imc 测试.XXXXXX"); \
	trap 'rm -rf "$$folder"' EXIT; \
	zip -q -X -j "$$folder/program.zip" "$(PROGRAM)"; \
	cp "$(PLUGIN)/plugin.json" "$$folder/"; \
	unzip -q "$$folder/program.zip" -d "$$folder/.winc-bin"; \
	WINC_IMC_PACKAGE="$$folder" cargo test --locked --offline packaged_plugin -- --ignored; \
	mv "$$folder/program.zip" "$(NATIVE)"

# 离线安装包使用普通 bin 目录，避免安装时触发下载。
pack: check
pack offline: test
	mkdir -p dist
	@set -eu; folder=$$(mktemp -d "$${TMPDIR:-/tmp}/Imc 测试.XXXXXX"); \
	trap 'rm -rf "$$folder"' EXIT; \
	python3 scripts/package.py offline "$$folder/plugin"; \
	if [ "$@" = pack ]; then \
		"$(WINC)" plugin pack "$$folder/plugin" -o "$$folder/plugin.zip"; \
	else \
		(cd "$$folder/plugin" && zip -q -X -r ../plugin.zip .); \
	fi; \
	unzip -q "$$folder/plugin.zip" -d "$$folder/install"; \
	WINC_IMC_PACKAGE="$$folder/install" cargo test --locked --offline packaged_plugin -- --ignored; \
	mv "$$folder/plugin.zip" "$(PACKAGE)"
