#!/usr/bin/env python3
import json
import os
import socket
import struct
import subprocess
import time


HOME_DIR = os.path.expanduser("~")
CONFIG_PATH = os.path.join(HOME_DIR, ".config/groovedsp/config.json")
OSC_INFO_PATH = os.path.join(HOME_DIR, ".config/groovedsp/osc_info.json")


def read_config():
    try:
        with open(CONFIG_PATH, "r") as f:
            return json.load(f)
    except Exception:
        return {"current_mode": "decrackle"}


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

    commands = [
        "jack_disconnect system:capture_1 system:playback_1",
        "jack_disconnect system:capture_2 system:playback_2",
        "jack_disconnect system:capture_1 'SVNR:Input Left'",
        "jack_disconnect system:capture_2 'SVNR:Input Right'",
        "jack_disconnect 'SVNR:Output Left' system:playback_1",
        "jack_disconnect 'SVNR:Output Right' system:playback_2",
    ]
    if mode == "pass-through":
        # Keep capture -> SVNR:Input connected so Learn Noise / auto-calibration
        # receives real ADC audio instead of zeros during pass-through mode.
        commands.extend(
            [
                "jack_connect system:capture_1 system:playback_1",
                "jack_connect system:capture_2 system:playback_2",
                "jack_connect system:capture_1 'SVNR:Input Left'",
                "jack_connect system:capture_2 'SVNR:Input Right'",
            ]
        )
    else:
        commands.extend(
            [
                "jack_connect system:capture_1 'SVNR:Input Left'",
                "jack_connect system:capture_2 'SVNR:Input Right'",
                "jack_connect 'SVNR:Output Left' system:playback_1",
                "jack_connect 'SVNR:Output Right' system:playback_2",
            ]
        )

    # Run all commands in a single shell invocation to minimize subprocess overhead, ignore errors for disconnects
    script = " ; ".join(f"{cmd} 2>/dev/null" if "disconnect" in cmd else cmd for cmd in commands)
    subprocess.run(["sh", "-c", script])

    try:
        tmp_file = last_mode_file + ".tmp"
        with open(tmp_file, "w") as f:
            f.write(mode)
        os.replace(tmp_file, last_mode_file)
    except Exception:
        pass


def apply_osc_settings(config):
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
    svnr_path = f"/{osc_client}/0/set_parameter_value"

    cartridge_peak = float(config.get("cartridge_peak", 1.0))

    # 7. Map restoration_level to SVNR (Index 0)
    # If a learn cycle is in progress, bypass MUST be 0.0 so the DSP loop runs
    if svnr_learn > 0.0:
        effective_svnr_bypass = 0.0
    else:
        effective_svnr_bypass = 1.0 if mode == "pass-through" else 0.0

    # Strength scaling: 0-100% maps to 0.0-4.0 (previously 10.0)
    # A strength of 4.0 provides a max alpha of 1.0 in the Rust DSP.
    svnr_strength_scaled = level_pct * 4.0

    # Noise floor: a tiny bit of residual noise (masking) sounds more natural.
    # We scale from 1e-3 (high floor) down to 1e-5 (low floor) based on the slider.
    # E.g., at 50%, the floor will be higher than at 100%.
    residual_floor = 10.0 ** (-3.0 - (level_pct * 2.0))
    svnr_floor = residual_floor * cartridge_peak

    # Tie click and crackle sensitivity directly to the master slider if not explicitly set
    svnr_click = float(config.get("svnr_click", level_pct))
    svnr_crackle = float(config.get("svnr_crackle", level_pct))
    svnr_gain = float(config.get("svnr_gain", 0.0))
    svnr_adapt = float(config.get("svnr_adapt", 0.35))

    profile = config.get("restoration_profile", "full_restore")
    if profile == "gentle_clean":
        svnr_strength_scaled *= 0.6
        svnr_click *= 0.6
        svnr_crackle *= 0.6
    elif profile == "click_only":
        svnr_strength_scaled = 0.0
    elif profile == "noise_only":
        svnr_click = 0.0
        svnr_crackle = 0.0

    print(
        f"Sending SVNR settings: Bypass={effective_svnr_bypass}, Learn={svnr_learn}, Strength={svnr_strength_scaled:.2f}, Floor={svnr_floor}, Click={svnr_click}, Crackle={svnr_crackle}, Gain={svnr_gain}, Adapt={svnr_adapt}"
    )
    send_osc_message(osc_port, svnr_path, "if", 0, effective_svnr_bypass)
    send_osc_message(osc_port, svnr_path, "if", 1, svnr_learn)
    send_osc_message(osc_port, svnr_path, "if", 2, svnr_strength_scaled)
    send_osc_message(osc_port, svnr_path, "if", 3, svnr_floor)
    send_osc_message(osc_port, svnr_path, "if", 4, svnr_click)
    send_osc_message(osc_port, svnr_path, "if", 5, svnr_crackle)
    send_osc_message(osc_port, svnr_path, "if", 6, svnr_gain)
    send_osc_message(osc_port, svnr_path, "if", 7, svnr_adapt)
    print(f"Applied Stage 2 (SVNR) settings via OSC path {svnr_path} on port {osc_port}")


def main():
    config = read_config()
    mode = config.get("current_mode", "decrackle")
    apply_jack_routing(mode)
    apply_osc_settings(config)


if __name__ == "__main__":
    main()
