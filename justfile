set windows-shell := ["pwsh.exe", "-NoLogo", "-NoProfile", "-Command"]

python := if os_family() == "windows" { "python" } else { "python3" }

# List available recipes.
default:
    @just --list

# Build the entire workspace in debug mode.
build:
    cargo build --workspace --locked

# Build the entire workspace in release mode.
build-release:
    cargo build --workspace --release --locked

# Build and package AWM for the current platform (Windows Inno Setup / macOS DMG).
pack *args:
    {{python}} scripts/pack.py {{args}}

# Preview a temporary or formal local package, or execute a reviewed preview.
release kind *args:
    {{python}} -B scripts/local_release.py {{kind}} {{args}}

# Run packaging script unit tests.
test-pack:
    {{python}} -m unittest discover -s scripts -p "test_*.py"

# Type-check all workspace targets.
check:
    cargo check --workspace --all-targets --locked

# Run the entire workspace test suite.
test:
    cargo test --workspace --locked

# Test Core and CLI without building the GUI.
test-core-cli:
    cargo test --package awm-core --package awm-cli --locked

# Test GUI logic without launching the desktop app.
test-gui:
    cargo test --package awm-gui --bin awm-gui --locked

# Launch and exercise the desktop app on macOS.
[macos]
test-gui-e2e:
    cargo test --package awm-gui --test gui_e2e --locked -- --ignored

# Format Rust code throughout the workspace.
fmt:
    cargo fmt --all

# Check Rust formatting.
fmt-check:
    cargo fmt --all -- --check

# Run Clippy for all workspace targets.
lint:
    cargo clippy --workspace --all-targets --locked

# Check formatting, run Clippy, run tests, and test the packaging scripts.
verify: fmt-check lint test test-pack

# Show the CLI commands and options.
cli-help:
    cargo run --package awm-cli --locked -- --help

# Launch the desktop app.
run-gui:
    cargo run --package awm-gui --locked

# Remove Cargo build artifacts.
clean:
    cargo clean
