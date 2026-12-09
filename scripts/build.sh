#!/usr/bin/env bash
# Copyright (c) 2026 DraftCraft Engineering Ventures {D.E.V.} and contributors.
# SPDX-License-Identifier: MIT OR Apache-2.0
# Builds the plugin's component and its installable package, target/drawing-importer.zip, with the
# NOTICE and licences the linked Apache-2.0 crates ask a distribution to carry.
# Needs Rust with the wasm32-unknown-unknown target, wasm-tools and zip.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --target wasm32-unknown-unknown
wasm-tools component new target/wasm32-unknown-unknown/release/drawing_importer.wasm -o drawing-importer/drawing-importer.wasm
rm -f target/drawing-importer.zip
(cd drawing-importer && zip -q ../target/drawing-importer.zip plugin.json drawing-importer.wasm) && zip -q target/drawing-importer.zip NOTICE LICENSE-APACHE LICENSE-MIT
echo "target/drawing-importer.zip"
