#!/usr/bin/env python3
"""Deep analysis toolkit for Groove DSP capture pairs.

Compares raw and processed WAV files and produces a comprehensive report:
spectrograms, transient analysis, octave-band reduction, crest factor,
spectral centroid shift, onset density, and more.

Usage:
    python analyze_captures.py /tmp/captures/raw_20260626.wav /tmp/captures/processed_20260626.wav --label voice_disc
    python analyze_captures.py raw.wav proc.wav --label music_disc --voice --outdir /tmp/reports
"""

import argparse
import json
import math
import os
import struct
import wave
from datetime import datetime

import numpy as np
from scipy import signal


def load_wav(path):
    """Load WAV as stereo numpy array (n_samples, n_channels) float32 [-1, 1]."""
    with wave.open(path, "rb") as w:
        nch = w.getnchannels()
        sw = w.getsampwidth()
        sr = w.getframerate()
        nframes = w.getnframes()
        raw = w.readframes(nframes)

    if sw == 2:
        fmt = f"<{nframes * nch}h"
        data = np.array(struct.unpack(fmt, raw), dtype=np.float32)
    elif sw == 4:
        fmt = f"<{nframes * nch}i"
        data_int = np.array(struct.unpack(fmt, raw), dtype=np.int32)
        data = data_int.astype(np.float32) / 2147483648.0
    else:
        raise ValueError(f"Unsupported sample width: {sw}")

    data = data.reshape(nframes, nch) / 32767.0 if sw == 2 else data.reshape(nframes, nch)
    return data, sr


def rms_windowed(data, window_s=1.0, sr=48000):
    """RMS per window for a mono signal."""
    win = int(window_s * sr)
    result = []
    for i in range(0, len(data), win):
        chunk = data[i : i + win]
        if len(chunk) > 0:
            result.append(float(np.sqrt(np.mean(chunk**2))))
    return np.array(result)


def find_onsets(waveform, sr=48000, height=None, distance=None):
    """Detect onsets using scipy peak finder on absolute amplitude."""
    abs_wave = np.abs(waveform)
    if height is None:
        height = np.percentile(abs_wave, 85)
    if distance is None:
        distance = int(sr * 0.01)  # 10ms min gap
    peaks, props = signal.find_peaks(abs_wave, height=height, distance=distance)
    return peaks, abs_wave[peaks]


def octave_bands():
    """Return octave band edges (low, high) in Hz."""
    centers = [63, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]
    return [(c / np.sqrt(2), c * np.sqrt(2)) for c in centers]


def band_rms(spectrum, freqs, low, high):
    """RMS in a frequency band."""
    mask = (freqs >= low) & (freqs <= high)
    if not np.any(mask):
        return 0.0
    return float(np.sqrt(np.mean(spectrum[mask] ** 2)))


def spectral_centroid(magnitude, freqs):
    """Weighted mean frequency."""
    total = np.sum(magnitude)
    if total == 0:
        return 0.0
    return float(np.sum(freqs * magnitude) / total)


def analyze(raw_path, proc_path, label="session", outdir=None, voice=False):
    """Run full analysis and write report."""
    if outdir is None:
        outdir = os.path.dirname(raw_path)
    os.makedirs(outdir, exist_ok=True)

    raw, sr = load_wav(raw_path)
    proc, _ = load_wav(proc_path)

    # Match lengths
    n = min(len(raw), len(proc))
    raw = raw[:n]
    proc = proc[:n]

    # Convert to mono (mean of channels)
    raw_mono = np.mean(raw, axis=1)
    proc_mono = np.mean(proc, axis=1)

    report = {
        "label": label,
        "timestamp": datetime.now().isoformat(),
        "raw_path": raw_path,
        "processed_path": proc_path,
        "sample_rate": sr,
        "duration_s": round(n / sr, 2),
        "metrics": {},
    }

    # --- RMS over time ---
    raw_rms = rms_windowed(raw_mono, 1.0, sr)
    proc_rms = rms_windowed(proc_mono, 1.0, sr)
    rms_diff = 20 * np.log10(np.maximum(proc_rms, 1e-10) / np.maximum(raw_rms, 1e-10))

    report["metrics"]["rms_over_time"] = {
        "avg_reduction_db": round(float(np.mean(rms_diff)), 2),
        "max_reduction_db": round(float(np.min(rms_diff)), 2),
        "min_reduction_db": round(float(np.max(rms_diff)), 2),
        "over_suppressed_windows": int(np.sum(rms_diff < -12)),
        "total_windows": len(rms_diff),
    }

    # --- Overall RMS ---
    raw_rms_total = float(np.sqrt(np.mean(raw_mono**2)))
    proc_rms_total = float(np.sqrt(np.mean(proc_mono**2)))
    report["metrics"]["overall"] = {
        "raw_rms": round(raw_rms_total, 6),
        "processed_rms": round(proc_rms_total, 6),
        "reduction_db": round(20 * math.log10(proc_rms_total / raw_rms_total), 2)
        if raw_rms_total > 0
        else 0.0,
        "raw_peak": round(float(np.max(np.abs(raw_mono))), 6),
        "processed_peak": round(float(np.max(np.abs(proc_mono))), 6),
    }

    # --- Crest factor ---
    raw_crest = float(np.max(np.abs(raw_mono))) / raw_rms_total if raw_rms_total > 0 else 0
    proc_crest = float(np.max(np.abs(proc_mono))) / proc_rms_total if proc_rms_total > 0 else 0
    report["metrics"]["crest_factor"] = {
        "raw": round(raw_crest, 2),
        "processed": round(proc_crest, 2),
        "drop": round(raw_crest - proc_crest, 2),
    }

    # --- Transient preservation ---
    raw_peaks, raw_vals = find_onsets(raw_mono, sr)
    proc_vals = np.abs(proc_mono)[raw_peaks]
    ratios = proc_vals / np.maximum(raw_vals, 1e-10)
    preserved = int(np.sum((ratios > 0.95) & (ratios < 1.05)))
    damaged = int(np.sum(ratios < 0.71))  # >3dB drop
    report["metrics"]["transients"] = {
        "raw_onset_count": len(raw_peaks),
        "preserved": preserved,
        "preserved_pct": round(100 * preserved / len(raw_peaks), 1) if len(raw_peaks) > 0 else 0,
        "damaged_gt_3db": damaged,
        "damaged_pct": round(100 * damaged / len(raw_peaks), 1) if len(raw_peaks) > 0 else 0,
    }

    # --- Onset density ---
    onset_density_raw = len(raw_peaks) / (n / sr) if n > 0 else 0
    proc_peaks, _ = find_onsets(proc_mono, sr)
    onset_density_proc = len(proc_peaks) / (n / sr) if n > 0 else 0
    report["metrics"]["onset_density"] = {
        "raw_per_sec": round(onset_density_raw, 2),
        "processed_per_sec": round(onset_density_proc, 2),
        "pct_missed": round(100 * max(0, onset_density_raw - onset_density_proc) / onset_density_raw, 1)
        if onset_density_raw > 0
        else 0,
    }

    # --- Noise floor ---
    win_rms = rms_windowed(raw_mono, 0.1, sr)
    quiet_thresh = np.percentile(win_rms, 10)
    quiet_mask = rms_windowed(raw_mono, 0.1, sr) <= quiet_thresh
    # ponytail: approximate noise floor with quietest segments
    quiet_idxs = np.argsort(win_rms)[: max(1, int(len(win_rms) * 0.1))]
    if len(quiet_idxs) > 0:
        raw_quiet = np.concatenate(
            [
                raw_mono[i * int(0.1 * sr) : (i + 1) * int(0.1 * sr)]
                for i in quiet_idxs
                if i * int(0.1 * sr) < n
            ]
        )
        proc_quiet = np.concatenate(
            [
                proc_mono[i * int(0.1 * sr) : (i + 1) * int(0.1 * sr)]
                for i in quiet_idxs
                if i * int(0.1 * sr) < n
            ]
        )
        raw_quiet_rms = float(np.sqrt(np.mean(raw_quiet**2)))
        proc_quiet_rms = float(np.sqrt(np.mean(proc_quiet**2)))
    else:
        raw_quiet_rms = proc_quiet_rms = 0
    report["metrics"]["noise_floor"] = {
        "raw_rms_quiet": round(raw_quiet_rms, 6),
        "processed_rms_quiet": round(proc_quiet_rms, 6),
        "reduction_db": round(20 * math.log10(proc_quiet_rms / raw_quiet_rms), 2)
        if raw_quiet_rms > 0
        else 0.0,
    }

    # --- Frequency band analysis ---
    raw_fft = np.abs(np.fft.rfft(raw_mono)) / n
    proc_fft = np.abs(np.fft.rfft(proc_mono)) / n
    freqs = np.fft.rfftfreq(n, 1 / sr)

    bands = {}
    for low, high in octave_bands():
        label_band = f"{int((low + high) / 2)}Hz"
        raw_b = band_rms(raw_fft, freqs, low, high)
        proc_b = band_rms(proc_fft, freqs, low, high)
        reduction = 20 * math.log10(proc_b / raw_b) if raw_b > 0 else 0
        bands[label_band] = {
            "raw_rms": round(raw_b, 6),
            "processed_rms": round(proc_b, 6),
            "reduction_db": round(reduction, 2),
        }

    over_suppressed_bands = [
        b for b, v in bands.items() if v["reduction_db"] < -3
    ]
    report["metrics"]["octave_bands"] = bands
    report["metrics"]["over_suppressed_bands"] = over_suppressed_bands

    # --- Maximum per-bin attenuation ---
    bin_reduction = 20 * np.log10(np.maximum(proc_fft, 1e-15) / np.maximum(raw_fft, 1e-15))
    max_atten_idx = int(np.argmin(bin_reduction))
    report["metrics"]["max_per_bin"] = {
        "frequency_hz": round(float(freqs[max_atten_idx]), 1),
        "attenuation_db": round(float(bin_reduction[max_atten_idx]), 2),
    }

    # --- Spectral centroid ---
    raw_centroid = spectral_centroid(raw_fft, freqs)
    proc_centroid = spectral_centroid(proc_fft, freqs)
    report["metrics"]["spectral_centroid"] = {
        "raw_hz": round(raw_centroid, 1),
        "processed_hz": round(proc_centroid, 1),
        "shift_hz": round(proc_centroid - raw_centroid, 1),
    }

    # --- Stereo phase coherence ---
    if raw.shape[1] >= 2 and proc.shape[1] >= 2:
        raw_corr = np.corrcoef(raw[:, 0], raw[:, 1])[0, 1]
        proc_corr = np.corrcoef(proc[:, 0], proc[:, 1])[0, 1]
        report["metrics"]["stereo_coherence"] = {
            "raw": round(float(raw_corr), 4),
            "processed": round(float(proc_corr), 4),
            "delta": round(float(raw_corr - proc_corr), 4),
        }

    # --- Voice check ---
    if voice:
        voice_mask = (freqs >= 300) & (freqs <= 8000)
        raw_voice = band_rms(raw_fft, freqs, 300, 8000)
        proc_voice = band_rms(proc_fft, freqs, 300, 8000)
        voice_reduction = 20 * math.log10(proc_voice / raw_voice) if raw_voice > 0 else 0
        report["metrics"]["voice_check"] = {
            "raw_rms_300_8000": round(raw_voice, 6),
            "processed_rms_300_8000": round(proc_voice, 6),
            "reduction_db": round(voice_reduction, 2),
            "warning": "Attenuation >1 dB in voice range — possible formant damage"
            if voice_reduction < -1
            else "OK",
        }

    # --- Spectrograms (PNG) ---
    try:
        import matplotlib

        matplotlib.use("Agg")
        import matplotlib.pyplot as plt

        fig, axes = plt.subplots(3, 1, figsize=(12, 10), sharex=True)

        for ax, data, title in [
            (axes[0], raw_mono, "Raw"),
            (axes[1], proc_mono, "Processed"),
            (axes[2], raw_mono - proc_mono, "Difference (raw - processed)"),
        ]:
            ax.specgram(
                data,
                NFFT=1024,
                Fs=sr,
                noverlap=512,
                scale="dB",
                cmap="inferno",
            )
            ax.set_ylabel("Freq (Hz)")
            ax.set_title(title)
            ax.set_ylim(20, sr / 2)
            ax.set_yscale("log")

        axes[-1].set_xlabel("Time (s)")
        png_path = os.path.join(outdir, f"spectrogram_{label}.png")
        fig.tight_layout()
        fig.savefig(png_path, dpi=100)
        plt.close(fig)
        report["spectrogram_png"] = png_path
    except ImportError:
        report["spectrogram_png"] = None

    # --- Write reports ---
    json_path = os.path.join(outdir, f"report_{label}.json")
    with open(json_path, "w") as f:
        json.dump(report, f, indent=2)

    md_path = os.path.join(outdir, f"report_{label}.md")
    write_markdown(report, md_path)

    print(f"Report: {json_path}")
    print(f"Summary: {md_path}")
    if report.get("spectrogram_png"):
        print(f"Spectrogram: {report['spectrogram_png']}")

    # Print quick summary
    print()
    m = report["metrics"]
    print(f"=== {label} Summary ===")
    print(f"Duration: {report['duration_s']}s")
    print(f"Noise reduction: {m['overall']['reduction_db']} dB")
    print(f"Noise floor reduction: {m['noise_floor']['reduction_db']} dB")
    print(
        f"Transients preserved: {m['transients']['preserved']}/{m['transients']['raw_onset_count']} "
        f"({m['transients']['preserved_pct']}%)"
    )
    print(f"Damaged (>3dB): {m['transients']['damaged_gt_3db']} ({m['transients']['damaged_pct']}%)")
    print(f"Onset density: {m['onset_density']['raw_per_sec']}/s → {m['onset_density']['processed_per_sec']}/s")
    print(f"Crest factor: {m['crest_factor']['raw']} → {m['crest_factor']['processed']} (drop: {m['crest_factor']['drop']})")
    print(f"Spectral centroid: {m['spectral_centroid']['raw_hz']} Hz → {m['spectral_centroid']['processed_hz']} Hz")
    if m.get("over_suppressed_bands"):
        print(f"Over-suppressed bands: {', '.join(m['over_suppressed_bands'])}")
    if m.get("voice_check"):
        print(f"Voice check: {m['voice_check']['reduction_db']} dB — {m['voice_check']['warning']}")
    return report


def write_markdown(report, path):
    m = report["metrics"]
    lines = [
        f"# Analysis Report — {report['label']}",
        f"**Timestamp:** {report['timestamp']}",
        f"**Duration:** {report['duration_s']}s",
        f"**Sample rate:** {report['sample_rate']} Hz",
        "",
        "## Overall Metrics",
        "| Metric | Raw | Processed | Δ |",
        "|--------|-----|-----------|---|",
        f"| RMS | {m['overall']['raw_rms']:.6f} | {m['overall']['processed_rms']:.6f} | {m['overall']['reduction_db']} dB |",
        f"| Peak | {m['overall']['raw_peak']:.6f} | {m['overall']['processed_peak']:.6f} | — |",
        f"| Crest factor | {m['crest_factor']['raw']} | {m['crest_factor']['processed']} | {m['crest_factor']['drop']} drop |",
        f"| Noise floor | {m['noise_floor']['raw_rms_quiet']:.6f} | {m['noise_floor']['processed_rms_quiet']:.6f} | {m['noise_floor']['reduction_db']} dB |",
        f"| Spectral centroid | {m['spectral_centroid']['raw_hz']} Hz | {m['spectral_centroid']['processed_hz']} Hz | {m['spectral_centroid']['shift_hz']} Hz shift |",
        "",
        "## Transients",
        f"- Raw onsets: {m['transients']['raw_onset_count']}",
        f"- Preserved (±0.5dB): {m['transients']['preserved']} ({m['transients']['preserved_pct']}%)",
        f"- Damaged (>3dB): {m['transients']['damaged_gt_3db']} ({m['transients']['damaged_pct']}%)",
        f"- Onset density: {m['onset_density']['raw_per_sec']}/s → {m['onset_density']['processed_per_sec']}/s ({m['onset_density']['pct_missed']}% missing)",
        "",
        "## Octave Bands",
        "| Band | Raw RMS | Processed RMS | Reduction |",
        "|------|---------|---------------|-----------|",
    ]
    for band, v in m["octave_bands"].items():
        lines.append(f"| {band} | {v['raw_rms']:.6f} | {v['processed_rms']:.6f} | {v['reduction_db']} dB |")

    if m.get("over_suppressed_bands"):
        lines.append(f"\n⚠️ Over-suppressed bands (>3dB): {', '.join(m['over_suppressed_bands'])}")

    lines += [
        "",
        "## Spectral Details",
        f"- Max per-bin attenuation: {m['max_per_bin']['attenuation_db']} dB at {m['max_per_bin']['frequency_hz']} Hz",
    ]

    if m.get("stereo_coherence"):
        lines += [
            f"- Stereo coherence: {m['stereo_coherence']['raw']} → {m['stereo_coherence']['processed']} (Δ={m['stereo_coherence']['delta']})",
        ]

    if m.get("voice_check"):
        lines += [
            "",
            "## Voice Check (300-8000 Hz)",
            f"- Reduction: {m['voice_check']['reduction_db']} dB",
            f"- Status: {m['voice_check']['warning']}",
        ]

    if report.get("spectrogram_png"):
        lines += [
            "",
            f"![Spectrogram]({report['spectrogram_png']})",
        ]

    with open(path, "w") as f:
        f.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Groove DSP capture analysis")
    parser.add_argument("raw", help="Path to raw WAV")
    parser.add_argument("processed", help="Path to processed WAV")
    parser.add_argument("--label", default="session", help="Label for this recording")
    parser.add_argument("--outdir", default=None, help="Output directory for reports")
    parser.add_argument("--voice", action="store_true", help="Enable voice-specific checks")
    args = parser.parse_args()
    analyze(args.raw, args.processed, label=args.label, outdir=args.outdir, voice=args.voice)
