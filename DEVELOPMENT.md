# On-Device Development & Testing Guide

If you are modifying the Groove DSP codebase on your laptop (Mac/Windows/Linux) and want to test your changes with real audio on your Raspberry Pi + HiFiBerry hardware, you need a workflow to deploy and run your code bypassing the official `.deb` installation.

This guide explains how to perform **Live On-Device Testing**.

---

## 1. Syncing Code to the Pi

The easiest way to develop is using **VS Code Remote-SSH** to edit files directly on the Pi. However, if you prefer to edit locally on your laptop, you can sync your changes to the Pi using `rsync`.

From your laptop's terminal (assuming your Pi's IP is `192.168.1.100` and user is `dubyte`):
```bash
rsync -avz --exclude '.git' --exclude 'target' --exclude 'venv' ./ dubyte@192.168.1.100:~/groovedsp-dev/
```

## 2. Stop the Production Services

If you already installed Groove DSP using the automated `install.sh` script or the `.deb` package, the production services are currently holding exclusive control over the JACK audio server and the HiFiBerry soundcard.

**You must stop them before testing your development code:**
```bash
sudo systemctl stop groovedsp groovedsp-web
```

*(Note: You do not need to uninstall the package. Stopping the services releases the audio hardware temporarily).*

## 3. Prepare the Development Environment (On the Pi)

SSH into your Raspberry Pi and navigate to your synced development folder:
```bash
ssh dubyte@192.168.1.100
cd ~/groovedsp-dev
```

**Compile the Rust Plugin Native to the Pi:**
```bash
cd plugins/svnr
cargo build --release
mkdir -p ~/.ladspa
cp target/release/libsvnr.so ~/.ladspa/svnr.so
cd ../..
```

**Set up the Python Virtual Environment:**
```bash
python3 -m venv venv
source venv/bin/activate
pip install -r requirements.txt
```

## 4. Run the Pipeline Manually

With the production services stopped and your code compiled, you can now run the pipeline in the foreground. This allows you to see all the standard output, DSP metrics, and error logs in real-time.

**Terminal 1 (The Audio Pipeline):**
```bash
# From the ~/groovedsp-dev directory
source venv/bin/activate
./run.sh
```
*Wait for the script to print `Pipeline active. Ready for vinyl playback.`*

**Terminal 2 (The Web Dashboard):**
```bash
# In a second SSH session
cd ~/groovedsp-dev
source venv/bin/activate
python backend/run_web.py
```

## 5. Testing and Iterating

At this point, you can play a vinyl record and open `http://<pi-ip-address>:5000` to test your changes. 

If you make further changes to the **Rust DSP code**, you must stop `./run.sh` (using `Ctrl+C`), re-run `cargo build --release` and copy the `.so` file, and then start `./run.sh` again.

If you make changes to the **Python backend**, you only need to restart the specific python script (`run_backend.py` via `run.sh`, or `run_web.py`).

## 6. Restoring Production Mode

When you are finished testing and want to return the appliance to its normal headless state, simply stop your manual scripts (`Ctrl+C`) and restart the system services:

```bash
sudo systemctl start groovedsp groovedsp-web
```
