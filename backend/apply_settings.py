#!/usr/bin/env python3
import json
import os
import socket
import struct
import subprocess
import time

# Plugin parameter schemas: maps semantic names to indices and defaults
# This prevents parameter mismatch issues.
PLUGIN_SCHEMAS = {
    "DeCrackle.so": {
        "filter": {"index": 0, "default": 0.4, "range": (0.0, 1.0)},
        "window": {"index": 1, "default": 0.5, "range": (0.0, 1.0)},
        "threshold": {"index": 2, "default": 0.5, "range": (0.0, 1.0)},
        "surface": {"index": 3, "default": 0.25, "range": (0.0, 1.0)},
        "dry_wet": {"index": 4, "default": 1.0, "range": (0.0, 1.0)},
    },
    "DeBess.so": {
        "intense": {"index": 0, "default": 0.0, "range": (0.0, 1.0)},
        "sharp": {"index": 1, "default": 0.5, "range": (0.0, 1.0)},
        "depth": {"index": 2, "default": 0.5, "range": (0.0, 1.0)},
        "filter": {"index": 3, "default": 0.5, "range": (0.0, 1.0)},
        "sense": {"index": 4, "default": 0.0, "range": (0.0, 1.0)},
    },
}


def send_plugin_param(port, path, plugin_name, param_name, value):
    """Send an OSC parameter using the plugin schema. Validates index exists."""
    schema = PLUGIN_SCHEMAS.get(plugin_name, {})
    param = schema.get(param_name)
    if param is None:
        print(f"WARNING: Parameter '{param_name}' not found in schema for {plugin_name}")
        return False
    send_osc_message(port, path, "if", param["index"], value)
    return True


def send_plugin_default(port, path, plugin_name, param_name):
    """Send the default value for a parameter from the schema."""
    schema = PLUGIN_SCHEMAS.get(plugin_name, {})
    param = schema.get(param_name)
    if param is None:
        print(f"WARNING: Parameter '{param_name}' not found in schema for {plugin_name}")
        return False
    send_osc_message(port, path, "if", param["index"], param["default"])
    return True


HOME_DIR = os.path.expanduser("~")
CONFIG_PATH = os.path.join(HOME_DIR, ".config/groovedsp/config.json")
OSC_INFO_PATH = os.path.join(HOME_DIR, ".config/groovedsp/osc_info.json")

PROFILE_MAPS = {
    "full_restore": {
        "decrackle_threshold_mul": 1.0,
        "decrackle_drywet": 1.0,
        "debess_intense_mul": 0.4,
        "debess_sense_mul": 0.5,
        "svnr_strength_mul": 1.0,
        "svnr_bypass": 0.0,
    },
    "gentle_clean": {
        "decrackle_threshold_mul": 0.6,
        "decrackle_drywet": 1.0,
        "debess_intense_mul": 0.15,
        "debess_sense_mul": 0.2,
        "svnr_strength_mul": 0.6,
        "svnr_bypass": 0.0,
    },
    "click_only": {
        "decrackle_threshold_mul": 1.0,
        "decrackle_drywet": 1.0,
        "debess_intense_mul": 0.0,
        "debess_sense_mul": 0.0,
        "svnr_strength_mul": 0.0,
        "svnr_bypass": 1.0,
    },
    "noise_only": {
        "decrackle_threshold_mul": 0.0,
        "decrackle_drywet": 1.0,
        "debess_intense_mul": 0.0,
        "debess_sense_mul": 0.0,
        "svnr_strength_mul": 1.0,
        "svnr_bypass": 0.0,
    },
}


def read_config():
    try:
        with open(CONFIG_PATH, "r") as f:
            return json.load(f)
    except Exception:
        return {"current_mode": "decrackle", "threshold": 0.5}


def send_osc_message(port, address, types, *args):
    osc_data = address.encode("utf-8") + b"\x00"
    osc_data += b"\x00" * ((4 - len(osc_data) % 4) % 4)

    types_data = ("," + types).encode("utf-8") + b"\x00"
    types_data += b"\x00" * ((4 - len(types_data) % 4) % 4)

    osc_data += types_data

    for t, val in zip(types, args):
        if t == "i":
            osc_data += struct.pack(">i", val)
        elif t == "f":
            osc_data += struct.pack(">f", val)
        elif t == "s":
            s_data = val.encode("utf-8") + b"\x00"
            s_data += b"\x00" * ((4 - len(s_data) % 4) % 4)
            osc_data += s_data

    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(1.0)
    try:
        sock.sendto(osc_data, ("127.0.0.1", port))
    except Exception as e:
        print(f"OSC send error: {e}")
    finally:
        sock.close()


def find_jack_client_name(name):
    """Find the registered JACK client name starting with a specific name prefix."""
    try:
        result = subprocess.run(["jack_lsp"], capture_output=True, text=True)
        if result.returncode == 0:
            for line in result.stdout.splitlines():
                if line.startswith(name):
                    return line.split(":")[0]
    except Exception as e:
        print(f"Error finding client {name}: {e}")
    return name


def apply_jack_routing(mode):
    client_0 = find_jack_client_name("DeCrackle")
    client_2 = find_jack_client_name("DeBess")

    last_mode_file = "/tmp/groovedsp_last_mode"
    last_mode = None
    if os.path.exists(last_mode_file):
        try:
            with open(last_mode_file, "r") as f:
                last_mode = f.read().strip()
        except Exception:
            pass

    if mode == last_mode:
        # Avoid dropping JACK connections if we are just adjusting sliders
        return

    print(f"Routing JACK client_0 (DeCrackle): {client_0}")
    print(f"Routing JACK client_2 (DeBess): {client_2}")

    # Disconnect everything first to clear the graph
    subprocess.run(
        ["jack_disconnect", "system:capture_1", "system:playback_1"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", "system:capture_2", "system:playback_2"],
        stderr=subprocess.DEVNULL,
    )

    subprocess.run(
        ["jack_disconnect", "system:capture_1", f"{client_0}:input_1"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", "system:capture_2", f"{client_0}:input_2"],
        stderr=subprocess.DEVNULL,
    )

    subprocess.run(
        ["jack_disconnect", f"{client_0}:output_1", f"{client_2}:input_1"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", f"{client_0}:output_2", f"{client_2}:input_2"],
        stderr=subprocess.DEVNULL,
    )

    subprocess.run(
        ["jack_disconnect", "system:capture_1", f"{client_2}:input_1"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", "system:capture_2", f"{client_2}:input_2"],
        stderr=subprocess.DEVNULL,
    )

    subprocess.run(
        ["jack_disconnect", f"{client_2}:output_1", "system:playback_1"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", f"{client_2}:output_2", "system:playback_2"],
        stderr=subprocess.DEVNULL,
    )

    subprocess.run(
        ["jack_disconnect", f"{client_2}:output_1", "SVNR:Input Left"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", f"{client_2}:output_2", "SVNR:Input Right"],
        stderr=subprocess.DEVNULL,
    )

    subprocess.run(
        ["jack_disconnect", f"{client_0}:output_1", "system:playback_1"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", f"{client_0}:output_2", "system:playback_2"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", f"{client_0}:output_1", "SVNR:Input Left"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", f"{client_0}:output_2", "SVNR:Input Right"],
        stderr=subprocess.DEVNULL,
    )

    subprocess.run(
        ["jack_disconnect", "system:capture_1", "SVNR:Input Left"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", "system:capture_2", "SVNR:Input Right"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", "SVNR:Output Left", "system:playback_1"],
        stderr=subprocess.DEVNULL,
    )
    subprocess.run(
        ["jack_disconnect", "SVNR:Output Right", "system:playback_2"],
        stderr=subprocess.DEVNULL,
    )

    if mode == "pass-through":
        # Direct connection (dry bypass)
        subprocess.run(["jack_connect", "system:capture_1", "system:playback_1"])
        subprocess.run(["jack_connect", "system:capture_2", "system:playback_2"])
    elif mode == "delta":
        # Serial chaining: capture -> Stage 1a (DeCrackle) -> Stage 1b (DeBess) -> Stage 2 (SVNR) -> playback
        subprocess.run(["jack_connect", "system:capture_1", f"{client_0}:input_1"])
        subprocess.run(["jack_connect", "system:capture_2", f"{client_0}:input_2"])
        subprocess.run(["jack_connect", f"{client_0}:output_1", f"{client_2}:input_1"])
        subprocess.run(["jack_connect", f"{client_0}:output_2", f"{client_2}:input_2"])
        subprocess.run(["jack_connect", f"{client_2}:output_1", "SVNR:Input Left"])
        subprocess.run(["jack_connect", f"{client_2}:output_2", "SVNR:Input Right"])
        subprocess.run(["jack_connect", "system:capture_1", "SVNR:Raw Input Left"])
        subprocess.run(["jack_connect", "system:capture_2", "SVNR:Raw Input Right"])
        subprocess.run(["jack_connect", "SVNR:Output Left", "system:playback_1"])
        subprocess.run(["jack_connect", "SVNR:Output Right", "system:playback_2"])
    else:
        # Serial chaining: capture -> Stage 1a (DeCrackle) -> Stage 1b (DeBess) -> Stage 2 (SVNR) -> playback
        subprocess.run(["jack_connect", "system:capture_1", f"{client_0}:input_1"])
        subprocess.run(["jack_connect", "system:capture_2", f"{client_0}:input_2"])
        subprocess.run(["jack_connect", f"{client_0}:output_1", f"{client_2}:input_1"])
        subprocess.run(["jack_connect", f"{client_0}:output_2", f"{client_2}:input_2"])
        subprocess.run(["jack_connect", f"{client_2}:output_1", "SVNR:Input Left"])
        subprocess.run(["jack_connect", f"{client_2}:output_2", "SVNR:Input Right"])
        subprocess.run(["jack_connect", "system:capture_1", "SVNR:Raw Input Left"])
        subprocess.run(["jack_connect", "system:capture_2", "SVNR:Raw Input Right"])
        subprocess.run(["jack_connect", "SVNR:Output Left", "system:playback_1"])
        subprocess.run(["jack_connect", "SVNR:Output Right", "system:playback_2"])

    try:
        with open(last_mode_file, "w") as f:
            f.write(mode)
    except Exception:
        pass


def main():
    config = read_config()
    mode = config.get("current_mode", "decrackle")

    # Read the single Restoration Level slider (0 to 100)
    restoration_level = float(config.get("restoration_level", 50.0))
    if restoration_level < 0.0:
        restoration_level = 0.0
    if restoration_level > 100.0:
        restoration_level = 100.0
    level_pct = restoration_level / 100.0

    # Read SVNR learn state
    svnr_learn = float(config.get("svnr_learn", 0.0))

    profile_id = config.get("restoration_profile", "full_restore")
    if profile_id not in PROFILE_MAPS:
        profile_id = "full_restore"
    pmap = PROFILE_MAPS[profile_id]
    print(f"Using restoration profile: {profile_id}")

    # 1. Apply JACK connections
    apply_jack_routing(mode)

    # 2. Wait a split second for Carla to be ready to receive OSC
    time.sleep(0.1)

    # 3. Load dynamic OSC port and client name
    osc_port = 19735
    osc_client = "Carla"
    if os.path.exists(OSC_INFO_PATH):
        try:
            with open(OSC_INFO_PATH, "r") as f:
                info = json.load(f)
                osc_port = info.get("port", 19735)
                osc_client = info.get("client_name", "Carla")
                print(f"Loaded dynamic OSC config: port={osc_port}, client_name={osc_client}")
        except Exception as e:
            print(f"Error reading dynamic OSC config: {e}")

    # 4. Construct OSC paths
    vst0_path = f"/{osc_client}/0/set_parameter_value"
    svnr_path = f"/{osc_client}/1/set_parameter_value"
    vst2_path = f"/{osc_client}/2/set_parameter_value"

    cartridge_peak = float(config.get("cartridge_peak", 1.0))

    # 5. Map restoration_level to DeCrackle (Index 0)
    base_thresh = 1.0 - level_pct * 0.7 * pmap["decrackle_threshold_mul"]
    decrackle_threshold = base_thresh * cartridge_peak
    send_plugin_param(osc_port, vst0_path, "DeCrackle.so", "filter", 0.4)
    send_plugin_param(osc_port, vst0_path, "DeCrackle.so", "window", 0.5)
    send_plugin_param(osc_port, vst0_path, "DeCrackle.so", "threshold", decrackle_threshold)
    send_plugin_param(osc_port, vst0_path, "DeCrackle.so", "surface", 0.25)

    if mode == "pass-through":
        dry_wet_val = 0.0
    else:
        dry_wet_val = pmap["decrackle_drywet"]
    send_plugin_param(osc_port, vst0_path, "DeCrackle.so", "dry_wet", dry_wet_val)
    print(f"Applied DeCrackle parameters: threshold={decrackle_threshold:.2f}, dry_wet={dry_wet_val}")

    # 6. Map restoration_level to DeBess (Index 2)
    # If mode is pass-through, we bypass DeBess by setting Intensity and Sense to 0.0.
    if mode == "pass-through":
        debess_intensity = 0.0
        debess_sense = 0.0
    else:
        debess_intensity = level_pct * pmap["debess_intense_mul"]
        debess_sense = level_pct * pmap["debess_sense_mul"]

    send_plugin_param(osc_port, vst2_path, "DeBess.so", "intense", debess_intensity)
    send_plugin_param(osc_port, vst2_path, "DeBess.so", "sharp", 0.5)
    send_plugin_param(osc_port, vst2_path, "DeBess.so", "depth", 0.5)
    send_plugin_param(osc_port, vst2_path, "DeBess.so", "filter", 0.5)
    send_plugin_param(osc_port, vst2_path, "DeBess.so", "sense", debess_sense)
    print(f"Applied DeBess parameters: Intense={debess_intensity:.2f}, Sense={debess_sense:.2f}")

    # 7. Map restoration_level to SVNR (Index 1)
    # If a learn cycle is in progress, bypass MUST be 0.0 so the DSP loop runs
    if svnr_learn > 0.0:
        effective_svnr_bypass = 0.0
    else:
        effective_svnr_bypass = 1.0 if (mode == "pass-through") else pmap["svnr_bypass"]

    svnr_strength_scaled = level_pct * 10.0 * pmap["svnr_strength_mul"]
    svnr_floor = 0.02 * cartridge_peak

    print(
        f"Sending SVNR settings: Bypass={effective_svnr_bypass}, Learn={svnr_learn}, Strength={svnr_strength_scaled:.2f}, Floor={svnr_floor}"
    )
    svnr_delta = 1.0 if mode == "delta" else 0.0
    send_osc_message(osc_port, svnr_path, "if", 0, effective_svnr_bypass)
    send_osc_message(osc_port, svnr_path, "if", 1, svnr_learn)
    send_osc_message(osc_port, svnr_path, "if", 2, svnr_strength_scaled)
    send_osc_message(osc_port, svnr_path, "if", 3, svnr_floor)
    send_osc_message(osc_port, svnr_path, "if", 4, svnr_delta)

    print(f"Applied Stage 2 (SVNR) settings via OSC path {svnr_path} on port {osc_port} (Delta={svnr_delta})")


if __name__ == "__main__":
    main()
