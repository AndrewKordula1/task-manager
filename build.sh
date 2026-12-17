#!/bin/sh
# Build Task Manager (GTK 4) in release mode and copy the binary
# to ./taskmgr-gtk next to this script.
set -e
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
cp target/release/taskmgr-gtk ./taskmgr-gtk
echo "Built ./taskmgr-gtk"
