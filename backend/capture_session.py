#!/usr/bin/env python3
"""Extended dual-channel capture for Groove DSP tuning sessions.

Captures raw (system:capture) and processed (SVNR:Output) audio simultaneously
via JACK for a configurable duration. Saves stereo WAV files with timestamps
and a metadata sidecar. Designed for data‑driven DSP analysis — longer than
the quick capture_audio.py snapshots.

Usage:
    python capture_session.py --duration 60 --label voice_disc
    python capture_session.py --duration 30 --label music_disc --outdir /tmp/groovedsp_captures

Does not interfere with the running audio pipeline — connects passively as a
JACK client alongside the existing SVNR chain.
"""

import jack
import time
import wave
import struct
import os
import sys
import json
import re
import argparse
from datetime import datetime


def find_port(client, pattern, is_output=True):
    ports = client.get_ports(is_output=is_output, is_audio=True, is_midi=False, is_physical=True)
    for p in ports:
        if re.search(pattern, p.name, re.IGNORECASE):
            return p.name
    return None


def capture_session(duration=30, label="session", outdir="/tmp/groovedsp_captures"):
    timestamp = datetime.now().strftime("%Y%m%d_%H%M%S")
    session_dir = os.path.join(outdir, label)
    os.makedirs(session_dir, exist_ok=True)

    raw_path = os.path.join(session_dir, f"raw_{timestamp}.wav")
    proc_path = os.path.join(session_dir, f"processed_{timestamp}.wav")
    meta_path = os.path.join(session_dir, f"meta_{timestamp}.json")

    client = jack.Client(f"capture_{timestamp}")
    sample_rate = 48000  # JACK default; read from client if needed
    max_samples = int(duration * sample_rate)

    raw_l, raw_r, proc_l, proc_r = [], [], [], []

    in_raw_l = client.inports.register("in_raw_l")
    in_raw_r = client.inports.register("in_raw_r")
    in_proc_l = client.inports.register("in_proc_l")
    in_proc_r = client.inports.register("in_proc_r")

    @client.set_process_callback
    def process(frames):
        if len(raw_l) < max_samples:
            try:
                raw_l.extend(in_raw_l.get_array().tolist())
                raw_r.extend(in_raw_r.get_array().tolist())
                proc_l.extend(in_proc_l.get_array().tolist())
                proc_r.extend(in_proc_r.get_array().tolist())
            except Exception:
                pass

    try:
        client.activate()
        time.sleep(0.3)

        cap_l = find_port(client, r"system:capture_(1|left|L)", is_output=True)
        cap_r = find_port(client, r"system:capture_(2|right|R)", is_output=True)
        svnr_l = find_port(client, r"SVNR.*Output.*Left", is_output=True)
        svnr_r = find_port(client, r"SVNR.*Output.*Right", is_output=True)

        missing = []
        if not cap_l:
            missing.append("capture L")
        if not cap_r:
            missing.append("capture R")
        if not svnr_l:
            missing.append("SVNR L")
        if not svnr_r:
            missing.append("SVNR R")
        if missing:
            print(f"ERROR: port(s) not found: {', '.join(missing)}")
            print("Available ports:")
            for p in client.get_ports(is_audio=True, is_midi=False):
                direction = "OUT" if p.is_output else "IN "
                print(f"  [{direction}] {p.name}")
            client.deactivate()
            client.close()
            sys.exit(1)

        client.connect(cap_l, f"{client.name}:in_raw_l")
        client.connect(cap_r, f"{client.name}:in_raw_r")
        client.connect(svnr_l, f"{client.name}:in_proc_l")
        client.connect(svnr_r, f"{client.name}:in_proc_r")

        print(f"Capturing {duration}s from {label}...")
        time.sleep(duration + 0.5)

        client.deactivate()
        client.close()

    except Exception as e:
        print(f"ERROR: {e}")
        try:
            client.deactivate()
            client.close()
        except Exception:
            pass
        sys.exit(1)

    n = min(len(raw_l), len(proc_l))
    if n == 0:
        print("ERROR: no samples captured")
        sys.exit(1)

    raw_stereo = []
    proc_stereo = []
    for i in range(n):
        raw_stereo.append(raw_l[i])
        raw_stereo.append(raw_r[i])
        proc_stereo.append(proc_l[i])
        proc_stereo.append(proc_r[i])

    write_wav(raw_path, raw_stereo, sample_rate)
    write_wav(proc_path, proc_stereo, sample_rate)

    raw_rms = sum(x * x for x in raw_stereo) / len(raw_stereo) ** 0.5 if raw_stereo else 0
    proc_rms = sum(x * x for x in proc_stereo) / len(proc_stereo) ** 0.5 if proc_stereo else 0
    reduction = 20 * (raw_rms / proc_rms) ** 0.5 if raw_rms > 0 and proc_rms > 0 else 0
    import math  # ponytail: inline import; unused elsewhere in this module
    reduction_db = 20 * math.log10(proc_rms / raw_rms) if raw_rms > 0 else 0

    meta = {
        "timestamp": timestamp,
        "label": label,
        "duration": duration,
        "sample_rate": sample_rate,
        "samples": n,
        "raw_rms": round(raw_rms, 6),
        "processed_rms": round(proc_rms, 6),
        "reduction_db": round(reduction_db, 2),
        "raw_path": raw_path,
        "processed_path": proc_path,
    }

    with open(meta_path, "w") as f:
        json.dump(meta, f, indent=2)

    print(f"Raw:       {raw_path} ({n} samples)")
    print(f"Processed: {proc_path} ({n} samples)")
    print(f"Meta:      {meta_path}")
    print(f"RMS reduction: {reduction_db:.2f} dB")
    print("Done.")


def write_wav(path, data, sample_rate):
    with wave.open(path, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(sample_rate)
        packed = bytearray()
        for x in data:
            val = max(-32768, min(32767, int(x * 32767)))
            packed.extend(struct.pack("<h", val))
        w.writeframes(packed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Groove DSP dual-channel capture")
    parser.add_argument("--duration", type=float, default=30, help="Capture duration in seconds")
    parser.add_argument("--label", default="session", help="Label for this recording")
    parser.add_argument("--outdir", default="/tmp/groovedsp_captures", help="Output root directory")
    args = parser.parse_args()
    capture_session(duration=args.duration, label=args.label, outdir=args.outdir)
