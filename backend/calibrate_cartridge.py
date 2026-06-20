import jack
import time
import math
import sys
import os
import json

CONFIG_PATH = os.path.expanduser("~/.config/groovedsp/config.json")

client = jack.Client("AudioCalibrator")
in_raw = client.inports.register("in_raw")

raw_data = []

@client.set_process_callback
def process(frames):
    global raw_data
    try:
        raw_arr = in_raw.get_array()
        # Cap capture at 5 seconds (240000 samples at 48kHz)
        if len(raw_data) < 240000:
            raw_data.extend(raw_arr.tolist())
    except Exception:
        pass

client.activate()
time.sleep(0.2)

try:
    client.connect("system:capture_1", "AudioCalibrator:in_raw")
except Exception as e:
    print(f"Connection error: {e}")
    client.deactivate()
    client.close()
    sys.exit(1)

print("Capturing 5 seconds of audio for calibration...")
time.sleep(5.5)  # Wait for buffer to fill

client.deactivate()
client.close()

if not raw_data:
    print("Error: Captured empty buffer.")
    sys.exit(1)

# Calculate Peak Absolute Amplitude
peak = max(abs(x) for x in raw_data)

# Clamp peak to avoid zero-multiplication issues if there was dead silence
if peak < 0.05:
    peak = 0.05
if peak > 1.0:
    peak = 1.0

print(f"Measured Peak: {peak:.4f}")

# Read existing config
config = {}
try:
    if os.path.exists(CONFIG_PATH):
        with open(CONFIG_PATH, "r") as f:
            config = json.load(f)
except Exception:
    pass

# Update config with cartridge peak
config["cartridge_peak"] = peak

# Write back
os.makedirs(os.path.dirname(CONFIG_PATH), exist_ok=True)
with open(CONFIG_PATH, "w") as f:
    json.dump(config, f, indent=4)

print("Calibration saved successfully.")
sys.exit(0)
