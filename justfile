set shell := ["bash", "-cu"]
set lazy := true

import? ".env.just"

root := env_var_or_default("ROOT", invocation_directory())

default:
  just build

build:
  cargo build --release

build-armv7l:
  nix build .#ttycnc-armv7l

run *args:
  cargo run -- {{args}}

# Refresh the README images using an isolated simulator and X server.
screenshots:
  cargo build
  bash scripts/screenshots.sh

lint: lint-rust lint-meta

lint-rust:
  cargo clippy --all-targets -- -D warnings

lint-meta:
  treefmt --fail-on-change

fmt:
  treefmt

test:
  cargo test

check: lint test
