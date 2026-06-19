# Contributing to Groove DSP

Thank you for your interest in contributing to **Groove DSP**! We want to make it easy for audio engineers, developers, and music lovers to help improve this real-time vinyl restoration system.

---

## 🛠️ Local Development Setup

To test changes or develop new features locally, follow these steps to build and run the components.

### 1. Rust LADSPA Plugin (`plugins/svnr`)
The Rust plugin requires the Cargo toolchain.

```bash
# Navigate to the plugin folder
cd plugins/svnr

# Format and lint your code
cargo fmt
cargo clippy

# Build the plugin in release mode
cargo build --release

# Deploy the compiled shared library to the LADSPA path
mkdir -p ~/.ladspa
cp target/release/libsvnr.so ~/.ladspa/svnr.so
```

### 2. Python Flask Server (`backend/`)
The web control interface runs under Flask.

```bash
# Setup virtual environment
python3 -m venv .venv
source .venv/bin/activate

# Install dependencies
pip install Flask jack-client
```

To run the web interface manually for debugging:
```bash
python3 backend/run_web.py
```

---

## 📐 Code Style Guidelines

### Rust
- Always run `cargo fmt` and `cargo clippy` before committing.
- **Math Explanations**: When adding or changing DSP routines in `lib.rs`, add concise comments detailing the physical or mathematical principle behind the change (e.g., filter coefficients, smoothing parameters).

### Python
- Follow PEP 8 guidelines.
- Keep configuration pathways XDG-compliant. Always read/write user-specific runtime states to `~/.config/groovedsp/`.

---

## 📥 Submitting Changes

1. **Fork the Repository** and create a feature branch (`git checkout -b feature/amazing-improvement`).
2. **Make Atomic Commits** with descriptive commit messages (e.g. `DSP: Fix low-pass roll-off in treble shelf`).
3. **Verify Functionality**: Run the build and test on a real or simulated audio stream using JACK loops.
4. **Open a Pull Request** describing what changes you made, why, and any measurements or audio samples demonstrating the improvement.
