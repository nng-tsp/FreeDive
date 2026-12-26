# FreeDive build and verification entry points (Arch Linux / CachyOS + Niri)
PY := .venv/bin/python
CLIENTS := clients/Cargo.toml

.PHONY: help venv build run appimage fmt lint test test-rust test-python clean

help:
	@echo "make venv        Create .venv and install Python dependencies"
	@echo "make build       Build release binaries (freedive GUI + freedive-linux client)"
	@echo "make run         Launch the FreeDive GUI"
	@echo "make appimage    Build .scratch/appimage/FreeDive-x86_64.AppImage"
	@echo "make fmt         Format Rust code (cargo fmt)"
	@echo "make lint        Check formatting and run clippy with -D warnings"
	@echo "make test        Run Rust and Python tests"
	@echo "make clean       Remove .venv and Rust target output"

venv:
	@if [ ! -x $(PY) ]; then uv venv --quiet --python 3.12 .venv; fi
	uv pip install --quiet --python $(PY) -e '.[dev]' sherpa-onnx==2.0.4

build:
	cargo build --release --locked --manifest-path $(CLIENTS) -p freedive -p freedive-linux -p freedive-local --features pipewire

run: build
	clients/target/release/freedive

appimage:
	bash clients/linux/packaging/build-appimage.sh

fmt:
	cargo fmt --manifest-path $(CLIENTS) --all

lint:
	cargo fmt --manifest-path $(CLIENTS) --all --check
	cargo clippy --locked --manifest-path $(CLIENTS) -p freedive-client-core -p freedive-linux -p freedive-local -p freedive --features freedive-linux/pipewire --all-targets -- -D warnings

test: test-rust test-python

test-rust:
	cargo test --locked --manifest-path $(CLIENTS) -p freedive-client-core -p freedive-linux -p freedive-local -p freedive --features freedive-linux/pipewire

test-python:
	$(PY) -m pytest -p no:cacheprovider tests/test_freedive_desktop.py tests/test_voice_shutdown.py tests/test_voice_local.py tests/test_local_router.py tests/test_instant*.py

clean:
	rm -rf .venv clients/target build dist
