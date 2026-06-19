import jack
import time
import math
import wave
import sys
import os
import struct

client = jack.Client("AudioCapture")
in_raw = client.inports.register("in_raw")
in_clean = client.inports.register("in_clean")

raw_data = []
clean_data = []


@client.set_process_callback
def process(frames):
    global raw_data, clean_data
    try:
        raw_arr = in_raw.get_array()
        clean_arr = in_clean.get_array()
        # Cap capture at 5 seconds (240000 samples at 48kHz)
        if len(raw_data) < 240000:
            raw_data.extend(raw_arr.tolist())
            clean_data.extend(clean_arr.tolist())
    except Exception:
        pass


client.activate()
time.sleep(0.2)

try:
    client.connect("system:capture_1", "AudioCapture:in_raw")
    client.connect("SVNR:Output Left", "AudioCapture:in_clean")
except Exception as e:
    print(f"Connection error: {e}")
    client.deactivate()
    client.close()
    sys.exit(1)

print("Capturing 5 seconds of audio...")
time.sleep(5.5)  # Sleep slightly longer than 5s to ensure buffer fills

client.deactivate()
client.close()

print(f"Captured raw: {len(raw_data)} samples, clean: {len(clean_data)} samples.")

if len(raw_data) == 0 or len(clean_data) == 0:
    print("Error: Captured empty buffer.")
    sys.exit(1)


def write_wav(filename, data):
    with wave.open(filename, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(48000)
        # Convert float [-1.0, 1.0] to int16 bytes
        packed_data = bytearray()
        for x in data:
            val = int(x * 32767)
            if val > 32767:
                val = 32767
            elif val < -32768:
                val = -32768
            packed_data.extend(struct.pack("<h", val))
        w.writeframes(packed_data)


# Save to dynamic XDG config directory captures/ folder
CAPTURES_DIR = os.path.expanduser("~/.config/groovedsp/captures")
os.makedirs(CAPTURES_DIR, exist_ok=True)

raw_path = os.path.join(CAPTURES_DIR, "raw.wav")
clean_path = os.path.join(CAPTURES_DIR, "clean.wav")

write_wav(raw_path, raw_data)
write_wav(clean_path, clean_data)
print(f"Saved {raw_path} and {clean_path} successfully.")

# Calculate RMS
raw_rms = math.sqrt(sum(x * x for x in raw_data) / len(raw_data))
clean_rms = math.sqrt(sum(x * x for x in clean_data) / len(clean_data))
print(f"Raw RMS: {raw_rms:.6f}")
print(f"Clean RMS: {clean_rms:.6f}")
print(f"Reduction: {(raw_rms - clean_rms) / (raw_rms if raw_rms > 0 else 1) * 100:.1f}%")
