#!/usr/bin/env python3
"""Capture a raw-ADC reference WAV for the §6 synthetic ground-truth harness.

Records `duration` seconds of `system:capture_1` (raw ADC, mono, 48 kHz, int16)
to the given `--out` path. This is the clean reference the defect generator
injects into (so the music is real-record content). No SVNR, no processing.

Usage:
  /opt/groovedsp/venv/bin/python3 capture_ref.py --out ref_nearnew.wav --duration 25
"""

import argparse
import struct
import time
import wave

import jack

SR = 48000


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--duration", type=float, default=25.0)
    args = ap.parse_args()

    n_target = int(args.duration * SR)
    cap = []

    client = jack.Client("RefCapture")

    @client.set_process_callback
    def process(frames):
        if len(cap) < n_target:
            cap.extend(inport.get_array().tolist())

    inport = client.inports.register("in")

    client.activate()
    time.sleep(0.2)
    client.connect("system:capture_1", "RefCapture:in")

    print(f"Capturing {args.duration}s raw ADC → {args.out} ...")
    while len(cap) < n_target:
        time.sleep(0.1)

    client.deactivate()
    client.close()

    cap = cap[:n_target]
    with wave.open(args.out, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SR)
        clipped = b"".join(struct.pack("<h", max(-32768, min(32767, int(x * 32767)))) for x in cap)
        w.writeframes(clipped)

    rms = (sum(x * x for x in cap) / len(cap)) ** 0.5
    peak = max(abs(x) for x in cap)
    print(
        f"done: {n_target} frames, RMS={rms:.5f} ({20 * __import__('math').log10(max(rms, 1e-9)):+.1f} dBFS), peak={peak:.4f}"
    )


if __name__ == "__main__":
    main()
