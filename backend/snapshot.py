"""Lightweight JACK snapshot capture — used by the /capture_snapshot web endpoint.

Creates a temporary JACK client, connects to system capture and SVNR output ports,
collects N seconds of audio, computes basic metrics, disconnects, and returns
results. Designed to not interfere with the running audio pipeline.
"""

import jack
import math
import time


def take_snapshot(duration: float = 5.0, sample_rate: int = 48000) -> dict:
    """Capture raw and processed audio simultaneously and return basic metrics.

    Args:
        duration: capture length in seconds (default 5.0)
        sample_rate: JACK sample rate (default 48000)

    Returns:
        dict with keys: raw_rms, processed_rms, reduction_db, raw_peak,
        processed_peak, crest_raw, crest_processed, samples_captured,
        timestamp, error (if any)
    """
    result = {
        "raw_rms": 0.0,
        "processed_rms": 0.0,
        "reduction_db": 0.0,
        "raw_peak": 0.0,
        "processed_peak": 0.0,
        "crest_raw": 0.0,
        "crest_processed": 0.0,
        "samples_captured": 0,
        "timestamp": time.time(),
        "error": None,
    }

    client_name = f"snapshot_{int(time.time())}"
    try:
        client = jack.Client(client_name)
    except Exception as e:
        result["error"] = f"JACK client creation failed: {e}"
        return result

    raw_buf_l = []
    proc_buf_l = []
    raw_buf_r = []
    proc_buf_r = []

    in_raw_l = client.inports.register("in_raw_l")
    in_raw_r = client.inports.register("in_raw_r")
    in_proc_l = client.inports.register("in_proc_l")
    in_proc_r = client.inports.register("in_proc_r")
    max_samples = int(duration * sample_rate)

    @client.set_process_callback
    def process(frames):
        if len(raw_buf_l) < max_samples:
            try:
                raw_buf_l.extend(in_raw_l.get_array().tolist())
                raw_buf_r.extend(in_raw_r.get_array().tolist())
                proc_buf_l.extend(in_proc_l.get_array().tolist())
                proc_buf_r.extend(in_proc_r.get_array().tolist())
            except Exception:
                pass

    try:
        client.activate()
        time.sleep(0.3)

        # Find ports dynamically
        ports = client.get_ports(is_audio=True, is_midi=False)
        raw_l = _find(ports, r"system:capture_(1|left|L)", is_output=True)
        raw_r = _find(ports, r"system:capture_(2|right|R)", is_output=True)
        proc_l = _find(ports, r"SVNR.*Output.*Left", is_output=True)
        proc_r = _find(ports, r"SVNR.*Output.*Right", is_output=True)

        if not all([raw_l, raw_r, proc_l, proc_r]):
            missing = []
            if not raw_l:
                missing.append("capture Left")
            if not raw_r:
                missing.append("capture Right")
            if not proc_l:
                missing.append("SVNR output Left")
            if not proc_r:
                missing.append("SVNR output Right")
            result["error"] = f"Ports not found: {', '.join(missing)}"
            client.deactivate()
            client.close()
            return result

        client.connect(raw_l, f"{client_name}:in_raw_l")
        client.connect(raw_r, f"{client_name}:in_raw_r")
        client.connect(proc_l, f"{client_name}:in_proc_l")
        client.connect(proc_r, f"{client_name}:in_proc_r")

        time.sleep(duration + 0.5)

        client.deactivate()
        client.close()

    except Exception as e:
        result["error"] = f"Capture failed: {e}"
        try:
            client.deactivate()
            client.close()
        except Exception:
            pass
        return result

    # Compute metrics on stereo mean
    n = min(len(raw_buf_l), len(proc_buf_l))
    if n == 0:
        result["error"] = "No samples captured"
        return result

    raw_mean = [(raw_buf_l[i] + raw_buf_r[i]) * 0.5 for i in range(n)]
    proc_mean = [(proc_buf_l[i] + proc_buf_r[i]) * 0.5 for i in range(n)]

    raw_rms = math.sqrt(sum(x * x for x in raw_mean) / n)
    proc_rms = math.sqrt(sum(x * x for x in proc_mean) / n)
    raw_peak = max(abs(x) for x in raw_mean)
    proc_peak = max(abs(x) for x in proc_mean)

    result["samples_captured"] = n
    result["raw_rms"] = round(raw_rms, 6)
    result["processed_rms"] = round(proc_rms, 6)
    result["raw_peak"] = round(raw_peak, 6)
    result["processed_peak"] = round(proc_peak, 6)
    result["crest_raw"] = round(raw_peak / raw_rms, 2) if raw_rms > 0 else 0.0
    result["crest_processed"] = round(proc_peak / proc_rms, 2) if proc_rms > 0 else 0.0

    if raw_rms > 0:
        result["reduction_db"] = round(20 * math.log10(proc_rms / raw_rms), 2)

    return result


def _find(ports, pattern, is_output=True):
    """Find first JACK port matching a regex pattern."""
    import re

    for p in ports:
        if p.is_output == is_output and re.search(pattern, p.name, re.IGNORECASE):
            return p.name
    return None
