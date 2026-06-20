#!/bin/bash
# Groove DSP — Debian Packaging Tool
# Automates compiling the Rust plugin, structuring a Debian staging tree, and building a .deb package.

set -e

# Dynamically locate the script directory
SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" &> /dev/null && pwd)
cd "$SCRIPT_DIR"

echo "=== Step 1: Compiling Rust SVNR LADSPA Plugin ==="
cd plugins/svnr
cargo build --release
cd "$SCRIPT_DIR"

echo "=== Step 2: Setting up Debian Staging Directory ==="
STAGE_DIR="build_deb"
rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR/DEBIAN"
mkdir -p "$STAGE_DIR/usr/lib/ladspa"
mkdir -p "$STAGE_DIR/opt/groovedsp"
mkdir -p "$STAGE_DIR/lib/systemd/system"
mkdir -p "$STAGE_DIR/etc/systemd/system/groovedsp.service.d"
mkdir -p "$STAGE_DIR/usr/share/doc/groovedsp/examples"

echo "=== Step 3: Copying Binaries and Application Code ==="
# Copy Rust compiled LADSPA library
cp plugins/svnr/target/release/libsvnr.so "$STAGE_DIR/usr/lib/ladspa/svnr.so"

# Copy python backend, requirements, and startup scripts
cp -r backend "$STAGE_DIR/opt/groovedsp/"
cp run.sh "$STAGE_DIR/opt/groovedsp/"
cp requirements.txt "$STAGE_DIR/opt/groovedsp/"
cp config.txt "$STAGE_DIR/usr/share/doc/groovedsp/examples/config.txt"

# Make sure all scripts are executable
chmod +x "$STAGE_DIR/opt/groovedsp/run.sh"
chmod +x "$STAGE_DIR/opt/groovedsp/backend/"*.py

echo "=== Step 4: Structuring Systemd Service Files ==="
# Write service files configured specifically for /opt/groovedsp package location
cat << 'EOF' > "$STAGE_DIR/lib/systemd/system/groovedsp.service"
[Unit]
Description=Groove DSP Real-Time Vinyl Restoration Pipeline
After=sound.target
Wants=sound.target

[Service]
Type=simple
User=groovedsp
Environment="HOME=/var/lib/groovedsp"
Environment="JACK_NO_AUDIO_RESERVATION=1"
WorkingDirectory=/opt/groovedsp
ExecStart=/opt/groovedsp/run.sh
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
EOF

cat << 'EOF' > "$STAGE_DIR/lib/systemd/system/groovedsp-web.service"
[Unit]
Description=Groove DSP Web Control Panel
After=network.target

[Service]
Type=simple
User=groovedsp
Environment="HOME=/var/lib/groovedsp"
WorkingDirectory=/opt/groovedsp
ExecStart=/opt/groovedsp/venv/bin/python3 /opt/groovedsp/backend/run_web.py
Restart=always
RestartSec=10

[Install]
WantedBy=multi-user.target
EOF

# Copy systemd realtime configuration override
cp systemd/groovedsp.service.d/realtime.conf "$STAGE_DIR/etc/systemd/system/groovedsp.service.d/realtime.conf"

echo "=== Step 5: Generating Debian Control File ==="
cat << 'EOF' > "$STAGE_DIR/DEBIAN/control"
Package: groovedsp
Version: 0.1.0
Section: sound
Priority: optional
Maintainer: Sinuhe Tellez <dubyte@gmail.com>
Architecture: arm64
Depends: jackd2, libjack-jackd2-0, python3, python3-pip, python3-venv, alsa-utils
Description: Headless real-time vinyl restoration appliance
 Groove DSP is a real-time, low-latency audio restoration system
 designed for the Raspberry Pi 5 with a HiFiBerry DAC2 ADC Pro.
 It features transient de-clicking, sibilance reduction, and
 surface noise reduction using an Ephraim-Malah MMSE estimator
 written in Rust.
EOF

echo "=== Step 6: Creating Post-Installation Script ==="
cat << 'EOF' > "$STAGE_DIR/DEBIAN/postinst"
#!/bin/bash
set -e

# Create groovedsp group and user if they don't exist
if ! getent group groovedsp >/dev/null; then
    groupadd -r groovedsp
fi
if ! getent passwd groovedsp >/dev/null; then
    useradd -r -g groovedsp -G audio -d /var/lib/groovedsp -m -s /sbin/nologin -c "Groove DSP Daemon" groovedsp
fi

# Ensure home directory has correct ownership
mkdir -p /var/lib/groovedsp
chown -R groovedsp:groovedsp /var/lib/groovedsp

# Set up dedicated python virtual environment in /opt/groovedsp
echo "Setting up Python virtual environment in /opt/groovedsp/venv..."
python3 -m venv /opt/groovedsp/venv
/opt/groovedsp/venv/bin/pip install --upgrade pip
/opt/groovedsp/venv/bin/pip install -r /opt/groovedsp/requirements.txt

# Fix file permissions for compiled assets and configurations
chmod -R 755 /opt/groovedsp
chown -R groovedsp:groovedsp /opt/groovedsp
chmod 755 /usr/lib/ladspa/svnr.so

# Reload systemd configuration
systemctl daemon-reload

echo ""
echo "=========================================================="
echo " Groove DSP 0.1.0 successfully installed!"
echo "=========================================================="
echo "To start the audio pipeline, run:"
echo "  sudo systemctl enable --now groovedsp"
echo ""
echo "To start the web dashboard, run:"
echo "  sudo systemctl enable --now groovedsp-web"
echo "=========================================================="
EOF
chmod 755 "$STAGE_DIR/DEBIAN/postinst"

echo "=== Step 7: Creating Pre-Removal Script ==="
cat << 'EOF' > "$STAGE_DIR/DEBIAN/prerm"
#!/bin/bash
set -e

# Stop and disable system services before removal
echo "Stopping and disabling services..."
systemctl disable --now groovedsp.service 2>/dev/null || true
systemctl disable --now groovedsp-web.service 2>/dev/null || true
EOF
chmod 755 "$STAGE_DIR/DEBIAN/prerm"

echo "=== Step 8: Compiling Debian Package ==="
dpkg-deb --build "$STAGE_DIR" groovedsp.deb

echo "=== Step 9: Cleaning Up Staging Files ==="
rm -rf "$STAGE_DIR"

echo "=== Done! Generated: groovedsp.deb ==="
