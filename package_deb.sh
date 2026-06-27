#!/bin/bash
# Groove DSP — Debian Packaging Tool
# Automates compiling the Rust plugin, structuring a Debian staging tree, and building a .deb package.

set -e

# Dynamically locate the script directory
SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" &> /dev/null && pwd)
cd "$SCRIPT_DIR"

TARGET_ARCH="aarch64-unknown-linux-gnu"
echo "=== Step 1: Compiling Rust SVNR LADSPA Plugin for $TARGET_ARCH ==="
cd plugins/svnr
# Use environment variable to set the cross-compiler linker for cargo
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc RUSTFLAGS="-C target-cpu=cortex-a76" cargo build --release --target "$TARGET_ARCH"
cd "$SCRIPT_DIR"

echo "=== Step 2: Building Carla Standalone for $TARGET_ARCH ==="
chmod +x "$SCRIPT_DIR/scripts/build_carla.sh"
"$SCRIPT_DIR/scripts/build_carla.sh"

echo "=== Step 3: Setting up Debian Staging Directory ==="
STAGE_DIR="build_deb"
rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR/DEBIAN"
mkdir -p "$STAGE_DIR/usr/lib/ladspa"
mkdir -p "$STAGE_DIR/opt/groovedsp"
mkdir -p "$STAGE_DIR/lib/systemd/system"
mkdir -p "$STAGE_DIR/etc/systemd/system/groovedsp.service.d"
mkdir -p "$STAGE_DIR/opt/groovedsp/lib"
mkdir -p "$STAGE_DIR/opt/groovedsp/frontend"
mkdir -p "$STAGE_DIR/usr/share/doc/groovedsp/examples"

echo "=== Step 4: Copying Binaries and Application Code ==="
# Copy Rust compiled LADSPA library
cp plugins/svnr/target/"$TARGET_ARCH"/release/libsvnr.so "$STAGE_DIR/usr/lib/ladspa/svnr.so"

# Copy Carla standalone (cross-compiled for aarch64) — may be absent on non-ARM64 hosts
if [ -f "$SCRIPT_DIR/build_carla/lib/libcarla_standalone2.so" ]; then
    cp "$SCRIPT_DIR/build_carla/lib/libcarla_standalone2.so" "$STAGE_DIR/opt/groovedsp/lib/"
    cp -r "$SCRIPT_DIR/build_carla/frontend/"* "$STAGE_DIR/opt/groovedsp/frontend/"
    echo "Bundled Carla standalone."
else
    echo "Carla not bundled (not built for this architecture)."
fi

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
Environment="CARLA_FRONTEND_PATH=/opt/groovedsp/frontend"
Environment="LD_LIBRARY_PATH=/opt/groovedsp/lib"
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
Version: 2.1.0
Section: sound
Priority: optional
Maintainer: Sinuhe Tellez <dubyte@gmail.com>
Architecture: arm64
Depends: jackd2, libjack-jackd2-0, python3, python3-pip, python3-venv, alsa-utils, libsndfile1
Description: Headless real-time vinyl restoration appliance
 Groove DSP is a real-time, low-latency audio restoration system
 designed for the Raspberry Pi 5 with a HiFiBerry DAC2 ADC Pro.
 It includes a bundled Carla standalone host (cross-compiled for
 aarch64), a Rust LADSPA plugin (Ephraim-Malah MMSE estimator),
 and a Flask web dashboard.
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

# Fix file permissions for compiled assets and configurations first
chmod -R 755 /opt/groovedsp
chown -R groovedsp:groovedsp /opt/groovedsp
chmod 755 /usr/lib/ladspa/svnr.so

# Set up dedicated python virtual environment as the groovedsp user
echo "Setting up Python virtual environment in /opt/groovedsp/venv..."
su -s /bin/bash groovedsp -c "python3 -m venv /opt/groovedsp/venv"
su -s /bin/bash groovedsp -c "/opt/groovedsp/venv/bin/pip install --no-cache-dir --upgrade pip"
su -s /bin/bash groovedsp -c "/opt/groovedsp/venv/bin/pip install --no-cache-dir -r /opt/groovedsp/requirements.txt"

# Reload systemd configuration and enable services
systemctl daemon-reload
systemctl enable --now groovedsp.service
systemctl enable --now groovedsp-web.service

echo ""
echo "=========================================================="
echo " Groove DSP 0.1.0 successfully installed!"
echo "=========================================================="
echo "The audio pipeline and web dashboard services have been"
echo "enabled and started automatically."
echo ""
echo "You can check their status with:"
echo "  systemctl status groovedsp groovedsp-web"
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
