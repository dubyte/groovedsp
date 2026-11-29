#!/usr/bin/env python3
import sys
import os
import time
import signal
import json

APP_ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

# Attempt to load carla_backend globally first, then check bundled and standard install locations
try:
    from carla_backend import *
except ImportError:
    _candidates = [
        os.environ.get("CARLA_FRONTEND_PATH"),
        os.path.join(APP_ROOT, "frontend"),
        "/usr/local/share/carla/frontend",
        "/usr/share/carla",
        os.path.expanduser("~/Downloads/builds/Carla/source/frontend"),
    ]
    for _cand in _candidates:
        if _cand and os.path.isdir(_cand):
            sys.path.insert(0, _cand)
            try:
                from carla_backend import *
            except ImportError:
                sys.path.pop(0)
            else:
                break
    else:
        print("Error: 'carla_backend' Python module not found in standard or CARLA_FRONTEND_PATH locations.")
        sys.exit(1)

HOME_DIR = os.path.expanduser("~")

CONFIG_DIR = os.path.join(HOME_DIR, ".config/groovedsp")
OSC_INFO_PATH = os.path.join(CONFIG_DIR, "osc_info.json")
CONFIG_PATH = os.path.join(CONFIG_DIR, "config.json")


def read_config():
    """Read the current configuration for plugin selection."""
    try:
        with open(CONFIG_PATH, "r") as f:
            return json.load(f)
    except Exception:
        return {"plugin": "SVNR.so"}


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

    # Initialize standalone host — try bundled path first, then standard system/source locations
    _lib_candidates = [
        os.path.join(APP_ROOT, "lib", "libcarla_standalone2.so"),
        "/usr/local/lib/carla/libcarla_standalone2.so",
        "/usr/lib/carla/libcarla_standalone2.so",
        "/usr/lib/aarch64-linux-gnu/carla/libcarla_standalone2.so",
    ]
    carla_lib = next((p for p in _lib_candidates if os.path.exists(p)), _lib_candidates[1])
    host = CarlaHostDLL(carla_lib, False)

    # Read configuration for plugin selection
    engine_name = "GrooveDSP"
    if not host.engine_init("JACK", engine_name):
        print("Error: Failed to initialize JACK engine")
        sys.exit(1)

    # Stage 1: SVNR LADSPA plugin (unified processing)
    svnr_path = os.path.join(HOME_DIR, ".ladspa/svnr.so")
    if not os.path.exists(svnr_path):
        svnr_path = "/usr/lib/ladspa/svnr.so"

    print(f"Loading SVNR LADSPA plugin from {svnr_path}...")
    if not host.add_plugin(BINARY_NATIVE, PLUGIN_LADSPA, svnr_path, "SVNR", "svnr", 0, None, 0):
        print("Error: Failed to add SVNR LADSPA plugin. Exiting...")
        host.engine_close()
        sys.exit(1)
    host.set_active(0, True)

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
            tmp_info_path = OSC_INFO_PATH + ".tmp"
            with open(tmp_info_path, "w") as f:
                json.dump(
                    {
                        "port": port,
                        "client_name": client_name,
                        "plugin": "SVNR.so",
                        "plugin_name": "SVNR",
                        "param_count": 8,
                    },
                    f,
                )
            os.replace(tmp_info_path, OSC_INFO_PATH)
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
                    svnr_params = [host.get_current_parameter_value(0, i) for i in range(8)]
                    print(
                        f"[STATUS] SVNR parameters (Bypass, Learn, Strength, Floor, Click, Crackle, Gain, Adapt): {', '.join([f'{p:.2f}' for p in svnr_params])}"
                    )
                except Exception as e:
                    print(f"[STATUS] SVNR parameters: Error reading params: {e}")
                last_print_time = now

            # Check if SVNR is done learning (param 1 is SVNR_LEARN)
            if now - last_learn_check_time >= 1.0:
                try:
                    learn_val = host.get_current_parameter_value(0, 1)
                    if learn_val < 0.5:
                        config = read_config()
                        if float(config.get("svnr_learn", 0.0)) >= 0.5:
                            config["svnr_learn"] = 0.0
                            tmp_config_path = CONFIG_PATH + ".tmp"
                            with open(tmp_config_path, "w") as f:
                                json.dump(config, f, indent=4)
                            os.replace(tmp_config_path, CONFIG_PATH)
                            if config.get("current_mode") == "pass-through":
                                host.set_parameter_value(0, 0, 1.0)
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
