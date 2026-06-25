#!/usr/bin/env python3
import sys
import os
import time
import signal
import json

# Add Carla frontend path to sys.path to load carla_backend
HOME_DIR = os.path.expanduser("~")
sys.path.append(os.path.join(HOME_DIR, "Downloads/builds/Carla/source/frontend"))
from carla_backend import *

CONFIG_DIR = os.path.join(HOME_DIR, ".config/groovedsp")
OSC_INFO_PATH = os.path.join(CONFIG_DIR, "osc_info.json")
CONFIG_PATH = os.path.join(CONFIG_DIR, "config.json")

VST_DIR = os.path.join(HOME_DIR, ".vst")


def read_config():
    """Read the current configuration for plugin selection."""
    try:
        with open(CONFIG_PATH, "r") as f:
            return json.load(f)
    except Exception:
        return {"plugin": "DeCrackle.so"}


shutdown_requested = False


def signal_handler(signum, frame):
    global shutdown_requested
    print(f"Received signal {signum}, shutting down Carla standalone backend...")
    shutdown_requested = True


signal.signal(signal.SIGINT, signal_handler)
signal.signal(signal.SIGTERM, signal_handler)


def main():
    global shutdown_requested
    print("Starting Carla Standalone C++ Backend (via ctypes)...")
    
    try:
        if os.path.exists("/tmp/groovedsp_last_mode"):
            os.remove("/tmp/groovedsp_last_mode")
    except Exception as e:
        print(f"Warning: could not remove last_mode file: {e}")

    # Initialize standalone host
    host = CarlaHostDLL("/usr/local/lib/carla/libcarla_standalone2.so", False)

    # Read configuration for plugin selection
    engine_name = "DeCrackle"
    if not host.engine_init("JACK", engine_name):
        print("Error: Failed to initialize JACK engine")
        sys.exit(1)

    # Always load DeCrackle at index 0 (Stage 1a: pops and clicks)
    decrackle_path = os.path.join(VST_DIR, "DeCrackle.so")
    print(f"Loading base DeCrackle VST plugin at index 0 from {decrackle_path}")
    if not host.add_plugin(BINARY_NATIVE, PLUGIN_VST2, decrackle_path, "DeCrackle", "DeCrackle", 0, None, 0):
        print("Error: Failed to add base DeCrackle VST plugin")
        host.engine_close()
        sys.exit(1)
    host.set_active(0, True)

    # Always load SVNR LADSPA plugin (Stage 2: noise reduction) at index 1
    svnr_path = os.path.join(HOME_DIR, ".ladspa/svnr.so")
    if not os.path.exists(svnr_path):
        svnr_path = "/usr/lib/ladspa/svnr.so"
        
    print(f"Loading SVNR LADSPA plugin from {svnr_path}...")
    if not host.add_plugin(BINARY_NATIVE, PLUGIN_LADSPA, svnr_path, "SVNR", "svnr", 0, None, 0):
        print("Error: Failed to add SVNR LADSPA plugin. Exiting...")
        host.engine_close()
        sys.exit(1)
    host.set_active(1, True)

    # Always load DeBess at index 2 (Stage 1b: sibilance and micro-clicks)
    debess_path = os.path.join(VST_DIR, "DeBess.so")
    print(f"Loading DeBess VST plugin at index 2 from {debess_path}")
    if not host.add_plugin(BINARY_NATIVE, PLUGIN_VST2, debess_path, "DeBess", "DeBess", 2, None, 0):
        print("Error: Failed to add DeBess VST plugin at index 2")
        host.engine_close()
        sys.exit(1)
    host.set_active(2, True)

    # Idle a bit to allow ports to register and OSC server to start
    for _ in range(10):
        host.engine_idle()
        time.sleep(0.1)

    # Retrieve OSC URL
    osc_url = host.get_host_osc_url_udp()

    if osc_url:
        if isinstance(osc_url, bytes):
            osc_url = osc_url.decode("utf-8")
        print(f"OSC UDP URL: {osc_url}")

        # Parse port and client name
        try:
            port = int(osc_url.split(":")[-1].split("/")[0])
            client_name = osc_url.split("/")[-1]

            # Write OSC info for apply_settings.py
            os.makedirs(CONFIG_DIR, exist_ok=True)
            with open(OSC_INFO_PATH, "w") as f:
                json.dump(
                    {
                        "port": port,
                        "client_name": client_name,
                        "plugin": "DeCrackle.so",
                        "plugin_name": "DeCrackle",
                        "param_count": 5,
                    },
                    f,
                )
            print(f"Wrote OSC info: port={port}, client_name={client_name}")
        except Exception as e:
            print(f"Error parsing OSC URL: {e}")
    else:
        print("Warning: OSC UDP URL not available")

    print("Carla Backend active and running. Entering idle loop...")
    last_print_time = 0
    last_learn_check_time = 0
    while not shutdown_requested:
        try:
            host.engine_idle()

            # Periodically print active parameter values
            now = time.time()
            if now - last_print_time >= 5.0:
                try:
                    params_0 = [host.get_current_parameter_value(0, i) for i in range(5)]
                    params_2 = [host.get_current_parameter_value(2, i) for i in range(5)]
                    print(f"[STATUS] DeCrackle VST parameters: {', '.join([f'{p:.2f}' for p in params_0])}")
                    print(f"[STATUS] DeBess VST parameters: {', '.join([f'{p:.2f}' for p in params_2])}")
                except Exception as e:
                    print(f"[STATUS] VST parameters: Error reading params: {e}")

                try:
                    svnr_params = [host.get_current_parameter_value(1, i) for i in range(8)]
                    print(
                        f"[STATUS] SVNR parameters (Bypass, Learn, Strength, Floor, Click, Crackle, Gain, Adapt): {', '.join([f'{p:.2f}' for p in svnr_params])}"
                    )
                except Exception as e:
                    print(f"[STATUS] SVNR parameters: Error reading params: {e}")
                last_print_time = now

            # Check if SVNR is done learning (param 1 is SVNR_LEARN)
            if now - last_learn_check_time >= 1.0:
                try:
                    learn_val = host.get_current_parameter_value(1, 1)
                    if learn_val < 0.5:
                        config = read_config()
                        if float(config.get("svnr_learn", 0.0)) >= 0.5:
                            config["svnr_learn"] = 0.0
                            with open(CONFIG_PATH, "w") as f:
                                json.dump(config, f, indent=4)
                            print("[STATUS] SVNR learning completed. Reset svnr_learn in config.json.")
                except Exception:
                    pass
                last_learn_check_time = now

            time.sleep(0.05)
        except KeyboardInterrupt:
            break
        except Exception as e:
            print(f"Error in engine idle loop: {e}")
            time.sleep(1)

    print("Closing engine...")
    host.engine_close()
    print("Carla Backend stopped successfully.")


if __name__ == "__main__":
    main()
