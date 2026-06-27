import ctypes
import math
import time
import sys
import subprocess
import re

try:
    libjack = ctypes.CDLL("libjack.so.0")
except Exception as e:
    try:
        libjack = ctypes.CDLL("libjack.so")
    except Exception as e2:
        print(f"Could not load libjack: {e} / {e2}")
        sys.exit(1)

jack_nframes_t = ctypes.c_uint32
jack_options_t = ctypes.c_int
jack_status_t = ctypes.c_int

JackProcessCallback = ctypes.CFUNCTYPE(ctypes.c_int, jack_nframes_t, ctypes.c_void_p)

# Global variables to track phase and state
sample_rate = 48000
phase1 = 0.0
phase2 = 0.0
phase3 = 0.0
freq1 = 523.251  # C5
freq2 = 659.255  # E5
freq3 = 783.991  # G5

port1 = None
port2 = None

# Track frames for a smooth fade out at the end
frame_count = 0
duration_seconds = 1.2
fade_seconds = 0.3
total_duration_frames = int(duration_seconds * sample_rate)
fade_start_frame = int((duration_seconds - fade_seconds) * sample_rate)


@JackProcessCallback
def process(nframes, arg):
    global phase1, phase2, phase3, port1, port2, frame_count
    buf1 = libjack.jack_port_get_buffer(port1, nframes)
    buf2 = libjack.jack_port_get_buffer(port2, nframes)

    out1 = ctypes.cast(buf1, ctypes.POINTER(ctypes.c_float))
    out2 = ctypes.cast(buf2, ctypes.POINTER(ctypes.c_float))

    for i in range(nframes):
        current_frame = frame_count + i
        if current_frame >= total_duration_frames:
            vol = 0.0
        elif current_frame >= fade_start_frame:
            vol = 0.15 * (1.0 - (current_frame - fade_start_frame) / float(total_duration_frames - fade_start_frame))
        elif current_frame < 500:  # gentle fade-in, ~10ms
            vol = 0.15 * (current_frame / 500.0)
        else:
            vol = 0.15

        val = vol * (math.sin(phase1) + math.sin(phase2) + math.sin(phase3)) / 3.0
        out1[i] = val
        out2[i] = val
        phase1 += 2.0 * math.pi * freq1 / sample_rate
        phase2 += 2.0 * math.pi * freq2 / sample_rate
        phase3 += 2.0 * math.pi * freq3 / sample_rate
        if phase1 > 2.0 * math.pi:
            phase1 -= 2.0 * math.pi
        if phase2 > 2.0 * math.pi:
            phase2 -= 2.0 * math.pi
        if phase3 > 2.0 * math.pi:
            phase3 -= 2.0 * math.pi

    frame_count += nframes
    return 0


# Set up ctypes prototypes
libjack.jack_client_open.argtypes = [
    ctypes.c_char_p,
    jack_options_t,
    ctypes.POINTER(jack_status_t),
]
libjack.jack_client_open.restype = ctypes.c_void_p

libjack.jack_port_register.argtypes = [
    ctypes.c_void_p,
    ctypes.c_char_p,
    ctypes.c_char_p,
    ctypes.c_ulong,
    ctypes.c_ulong,
]
libjack.jack_port_register.restype = ctypes.c_void_p

libjack.jack_port_get_buffer.argtypes = [ctypes.c_void_p, jack_nframes_t]
libjack.jack_port_get_buffer.restype = ctypes.c_void_p

libjack.jack_set_process_callback.argtypes = [
    ctypes.c_void_p,
    JackProcessCallback,
    ctypes.c_void_p,
]
libjack.jack_set_process_callback.restype = ctypes.c_int

libjack.jack_activate.argtypes = [ctypes.c_void_p]
libjack.jack_activate.restype = ctypes.c_int

libjack.jack_client_close.argtypes = [ctypes.c_void_p]
libjack.jack_client_close.restype = ctypes.c_int

libjack.jack_get_sample_rate.argtypes = [ctypes.c_void_p]
libjack.jack_get_sample_rate.restype = ctypes.c_uint32

libjack.jack_connect.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_char_p]
libjack.jack_connect.restype = ctypes.c_int

# Open connection to running JACK server
status = jack_status_t()
client = libjack.jack_client_open(b"chime", 0, ctypes.byref(status))
if not client:
    sys.exit(1)

sample_rate = libjack.jack_get_sample_rate(client)
total_duration_frames = int(duration_seconds * sample_rate)
fade_start_frame = int((duration_seconds - fade_seconds) * sample_rate)

# Register output ports
port1 = libjack.jack_port_register(client, b"output_1", b"32 bit float mono audio", 0x2, 0)
port2 = libjack.jack_port_register(client, b"output_2", b"32 bit float mono audio", 0x2, 0)

# Set callback and activate
_process_ref = process
libjack.jack_set_process_callback(client, _process_ref, None)

if libjack.jack_activate(client) != 0:
    libjack.jack_client_close(client)
    sys.exit(1)


# Connect ports dynamically
def find_jack_port(pattern):
    try:
        res = subprocess.run(["jack_lsp"], capture_output=True, text=True)
        for line in res.stdout.splitlines():
            if re.search(pattern, line):
                return line.strip()
    except Exception:
        pass
    return None


out1 = find_jack_port(r"system:playback_(1|left|L|.*_1)") or "system:playback_1"
out2 = find_jack_port(r"system:playback_(2|right|R|.*_2)") or "system:playback_2"

libjack.jack_connect(client, b"chime:output_1", out1.encode("utf-8"))
libjack.jack_connect(client, b"chime:output_2", out2.encode("utf-8"))

# Let it run for the duration of the chime
time.sleep(duration_seconds + 0.1)

libjack.jack_client_close(client)
