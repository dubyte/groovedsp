# Build from Source Guide (Linux & macOS)

This guide is intended for developers who want to compile, modify, and run the GrooveDSP pipeline locally on their Linux or Mac systems, bypassing the Raspberry Pi Debian package.

## 1. System Dependencies

Before building the project, ensure you have the following system-level dependencies installed:

*   **Rust Toolchain:** Install via [rustup](https://rustup.rs/).
*   **Python 3.11+:** For the Flask backend and control logic.
*   **JACK Audio Connection Kit:** (`jackd2`, `libjack-jackd2-0`, `libjack-jackd2-dev`)
*   **Build Tools:** `build-essential`, `make`, `gcc`, `g++`, `pkg-config`

**On Debian/Ubuntu:**
```bash
sudo apt update
sudo apt install build-essential pkg-config libjack-jackd2-dev jackd2 python3-venv python3-pip alsa-utils
```

## 2. Compile Carla Standalone Host

GrooveDSP relies on the Carla Standalone C++ host to manage the JACK engine and load the LADSPA plugin dynamically. You must compile it from source.

1.  Clone the Carla repository:
    ```bash
    git clone https://github.com/falkTX/Carla.git
    cd Carla
    ```
2.  Build the project. You only need the standalone host and frontend features:
    ```bash
    make features
    make
    ```
3.  Install the libraries to your system (this will place `libcarla_standalone2.so` in `/usr/local/lib/carla/` which our backend expects):
    ```bash
    sudo make install
    ```
4.  **Important:** Take note of the absolute path to your cloned Carla repository, specifically the `source/frontend` directory. You will need it to run the backend.

## 3. Compile the SVNR Rust Plugin

The digital signal processing is handled by our custom Ephraim-Malah MMSE Rust plugin.

1.  Navigate to the plugin directory and compile it for release:
    ```bash
    cd plugins/svnr
    cargo build --release
    ```
2.  Create a local LADSPA directory and copy the compiled `.so` file into it so Carla can find it at index 0:
    ```bash
    mkdir -p ~/.ladspa
    cp target/release/libsvnr.so ~/.ladspa/svnr.so
    ```

## 4. Setup the Python Backend

Set up a virtual environment for the Flask web server and backend scripts:

```bash
cd /path/to/groovedsp
python3 -m venv venv
source venv/bin/activate
pip install --upgrade pip
pip install -r requirements.txt
```

## 5. Running the Pipeline Locally

Because GrooveDSP operates as a JACK client, **the JACK server must be running before you start the backend.**

1.  **Start JACK:** You can start it via `qjackctl` (GUI) or from the terminal:
    ```bash
    jackd -d alsa -d hw:0 -r 48000 -p 128 -n 2 &
    ```
2.  **Start the Carla Backend:** Ensure you set the `CARLA_FRONTEND_PATH` variable so the script can locate the Python bindings you compiled in Step 2.
    ```bash
    export CARLA_FRONTEND_PATH="/path/to/your/cloned/Carla/source/frontend"
    python backend/run_backend.py
    ```
3.  **Start the Web Dashboard:** In a new terminal window (with the venv activated):
    ```bash
    python backend/run_web.py
    ```
    The web interface will be accessible at `http://localhost:5000`.

## 6. Audio Routing

By default, the `backend/apply_settings.py` script manages JACK routing. If you are developing locally without the HiFiBerry hardware, you may need to manually connect your system capture ports to the `SVNR` input ports using `qjackctl` or a terminal tool like `jack_connect`.
