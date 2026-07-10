# Groove DSP — Real-Time Vinyl Restoration for Raspberry Pi

**Groove DSP** removes pops, clicks, surface crackle, and hiss from your vinyl records — in real time, as you play them. It sits between your turntable and amplifier on a Raspberry Pi 5, cleaning up the audio before it reaches your speakers.

No computer required during playback. Control everything from a web dashboard on your phone, tablet, or laptop.

---

## What You'll Hear

- **Fewer pops and clicks** — Sharp transient noises from dust and scratches are softened
- **Less surface crackle** — The continuous "frying" sound of worn grooves is reduced
- **Preserved music** — Bass, vocals, and cymbals stay intact; only the damage is removed
- **Adjustable strength** — Dial restoration up or down from the web interface to match your record condition

---

## What You'll Need

| Item | What It Is | Why It Matters |
|:---|:---|:---|
| **Raspberry Pi 5** (4GB or 8GB) | The small computer that runs everything | Needs the official Active Cooler and 27W USB-C power supply. Undervolting causes audio dropouts |
| **HiFiBerry DAC2 ADC Pro HAT** | A sound card that adds analog inputs and outputs to the Pi | Captures your turntable's audio and sends restored audio to your amplifier |
| **Turntable + Phono Pre-amplifier** | Your existing vinyl setup | The pre-amp must have a line-level output (not "phono" output) |
| **Audio Amplifier + Speakers** | Your existing stereo | Receives the restored line-level signal |
| **RCA-to-3.5mm adapter** | Connects your pre-amp to the HiFiBerry | The HiFiBerry's 3.5mm jack is the **input**; the RCA jacks are the **output** |

> [!IMPORTANT]
> **Wiring:** Connect your phono pre-amplifier's output to the **3.5mm jack** on the HiFiBerry HAT (using an RCA-to-3.5mm cable). Connect the HiFiBerry's **RCA jacks** to your amplifier's input.

---

## How It Works (The Simple Version)

Your turntable's signal goes into the Raspberry Pi, gets converted to digital audio, runs through three cleaning stages, then converts back to analog and goes to your amplifier. The whole process takes less than 3 milliseconds — you won't hear any delay.

The web dashboard lets you turn restoration on or off, adjust how aggressive the cleaning is, and run calibration tools.

---

## Quick Start

1. **Install the OS** — Flash Raspberry Pi OS Lite (64-bit) to an SD card, enable SSH, and boot the Pi 5
2. **Attach the HiFiBerry HAT** — Mount it on the Pi's GPIO header before powering on
3. **Install dependencies** — Run the setup commands (see [INSTALL.md](INSTALL.md) for the full step-by-step guide)
4. **Build the software** — Compile the audio processing plugin and install the web dashboard
5. **Open the dashboard** — Visit `http://groovedsp.local:5000` on any device on your network

For detailed installation instructions, see **[INSTALL.md](INSTALL.md)**.

---

## The Web Dashboard

Once running, open `http://<raspberry-pi-ip>:5000` or `http://groovedsp.local:5000`.

### Main Controls

- **Restoration On/Off** — Toggle the full processing chain. When off, audio passes through unchanged (useful for A/B comparisons)
- **Restoration Strength** — A slider from 0% to 100%. Start around 50% and adjust to taste. Higher values remove more noise but may soften transients

### Calibration Tools

- **Auto-Calibrate Input Gain** — Play the loudest part of a record and click this. The system measures your cartridge's output and sets safe thresholds so drum hits don't get damaged
- **Learn Surface Noise** — Drop the needle on a silent lead-in groove (before the music starts) and click this. The system listens for 5 seconds, learns your specific noise fingerprint, and uses it to clean the rest of the record more precisely

---

## Troubleshooting

| Problem | Likely Cause | Fix |
|:---|:---|:---|
| No sound at all | JACK audio server not running | Check `systemctl status groovedsp.service` and reboot |
| Audio dropouts / stuttering | Insufficient power | Use the official Raspberry Pi 27W PSU, not a phone charger |
| Dashboard won't load | Firewall or wrong IP | Verify the Pi's IP with `hostname -I`; ensure port 5000 is open |
| Very quiet output | Input gain too low | Run **Auto-Calibrate Input Gain** from the dashboard |
| Harsh, metallic sound | Restoration strength too high | Lower the strength slider to 30-40% |
| Can't find Airwindows plugins | Download location unclear | See [INSTALL.md](INSTALL.md) Step 4 for the download link and exact file names |

---

## Project Overview

| Component | Language | Purpose |
|:---|:---|:---|
| [plugins/svnr/](plugins/svnr/) | Rust | The core noise-reduction audio plugin |
| [backend/](backend/) | Python | Web dashboard and audio engine control |
| [systemd/](systemd/) | — | Auto-start services on boot |
| [run.sh](run.sh) | Bash | Main startup script (waits for hardware, starts everything) |

---

## Further Reading

- **[INSTALL.md](INSTALL.md)** — Complete step-by-step installation guide with all commands
- **[docs/technical-overview.md](docs/technical-overview.md)** — System architecture, glossary, and advanced topics for developers
- **[docs/mathematics.md](docs/mathematics.md)** — Deep dive into the DSP algorithms and equations
- **[CONTRIBUTING.md](CONTRIBUTING.md)** — How to build, test, and contribute code changes
- **[CHANGELOG.md](CHANGELOG.md)** — Version history and feature additions

---

## License

Groove DSP is open-source software. See the repository for license details.
