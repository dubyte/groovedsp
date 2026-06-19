#!/bin/bash
# Groove DSP — Headless Real-Time Vinyl Declicking & Noise Reduction Pipeline
# Auto-starts on boot, runs continuously, auto-recovers on failure.

set -e

# Dynamically locate the script execution directory
SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" &> /dev/null && pwd)

# === CONFIGURATION ===
CONFIG_DIR="$HOME/.config/groovedsp"
CONFIG_PATH="$CONFIG_DIR/config.json"

if [ -f "$CONFIG_PATH" ]; then
    PLUGIN_FILE=$(python3 -c "import json; print(json.load(open('$CONFIG_PATH')).get('plugin', 'DeCrackle.so'))" 2>/dev/null || echo "DeCrackle.so")
else
    PLUGIN_FILE="DeCrackle.so"
fi
PLUGIN_NAME="${PLUGIN_FILE%.so}"
PLUGIN_PATH="$HOME/.vst/$PLUGIN_FILE"
CARLA_SINGLE="/usr/local/bin/carla-single"
SAMPLE_RATE=48000
BUFFER=128
PERIODS=2
# =====================

cleanup() {
    echo "Cleaning up audio pipeline..."
    kill $PLUGIN_PID $JACK_PID 2>/dev/null || true
    pkill -9 -f "$PLUGIN_FILE" 2>/dev/null || true
    pkill -9 carla-bridge-native 2>/dev/null || true
    pkill -9 carla-single 2>/dev/null || true
    pkill -9 -f run_backend.py 2>/dev/null || true
    wait
    exit 0
}
trap cleanup EXIT INT TERM

while true; do
    echo "Waiting for HiFiBerry audio card..."
    until aplay -l | grep -q "hifiberry\|sndrpihifiberry"; do
        sleep 2
    done
    echo "Card found."

    # Set PGA input gain to -12dB to keep ADC levels in DeCrackle's sweet spot.
    # DeCrackle's click detector becomes dormant above -17.6 dBFS RMS due to
    # its quadratic envelope tracker. The -12dB PGA attenuation ensures
    # the digital signal stays in the active range (~-20 dBFS RMS).
    echo "Setting PGA input gain to -12dB..."
    amixer -c 0 cset name='PGA Gain Left' 0 > /dev/null 2>&1 || true
    amixer -c 0 cset name='PGA Gain Right' 0 > /dev/null 2>&1 || true

    # Verify ALSA ADC input is set to 3.5mm jack (VINL1/VINR1)
    LEFT_INPUT=$(amixer -c 0 get 'ADC Left Input' 2>/dev/null | grep -o 'VINL[0-9]*' | head -1)
    RIGHT_INPUT=$(amixer -c 0 get 'ADC Right Input' 2>/dev/null | grep -o 'VINR[0-9]*' | head -1)
    if [ "$LEFT_INPUT" != "VINL1" ] || [ "$RIGHT_INPUT" != "VINR1" ]; then
        echo "Fixing ALSA ADC input selection to 3.5mm jack (VINL1/VINR1)..."
        amixer -c 0 set 'ADC Left Input' VINL1[SE] > /dev/null 2>&1 || true
        amixer -c 0 set 'ADC Right Input' VINR1[SE] > /dev/null 2>&1 || true
    fi

    echo "Starting JACK..."

    # Start JACK directly on the HiFiBerry card (hw:0) with 2 input and 2 output channels.
    jackd -P70 -dalsa -dhw:0 -r$SAMPLE_RATE -p$BUFFER -n$PERIODS -i 2 -o 2 &
    JACK_PID=$!
    sleep 3

    # Verify JACK started successfully
    if ! pgrep -x "jackd" > /dev/null; then
        echo "JACK failed to start. Retrying in 5 seconds..."
        sleep 5
        continue
    fi

    echo "Starting $PLUGIN_NAME VST2 plugin via run_backend.py..."
    pkill -9 -f "$PLUGIN_FILE" 2>/dev/null || true
    pkill -9 carla-bridge-native 2>/dev/null || true
    pkill -9 carla-single 2>/dev/null || true
    pkill -9 -f run_backend.py 2>/dev/null || true
    
    export VST_PATH="$HOME/.vst"
    python3 -u "$SCRIPT_DIR/backend/run_backend.py" &
    PLUGIN_PID=$!
    sleep 5

    # Wait for plugin ports to be registered (retry up to 30 seconds)
    echo "Waiting for plugin ports..."
    PORTS_READY=0
    for i in {1..30}; do
        if jack_lsp | grep -q -E "${PLUGIN_NAME}.*:input_1"; then
            PORTS_READY=1
            echo "Ports registered."
            break
        fi
        echo "Ports not ready yet, retrying... ($i/30)"
        sleep 1
    done

    if [ $PORTS_READY -eq 0 ]; then
        echo "Plugin failed to register ports. Restarting..."
        kill $PLUGIN_PID $JACK_PID 2>/dev/null || true
        wait
        sleep 2
        continue
    fi

    # Connect JACK audio graph using apply_settings.py
    echo "Applying runtime routing and plugin settings..."
    if [ -f "$SCRIPT_DIR/backend/apply_settings.py" ]; then
        python3 "$SCRIPT_DIR/backend/apply_settings.py" || true
    else
        # Fallback if apply_settings.py is missing
        CLIENT_NAME=$(jack_lsp | grep -m1 -o -E "${PLUGIN_NAME}[A-Za-z0-9_-]*")
        if [ -n "$CLIENT_NAME" ]; then
            jack_connect system:capture_1 "${CLIENT_NAME}:input_1"
            jack_connect system:capture_2 "${CLIENT_NAME}:input_2"
            jack_connect "${CLIENT_NAME}:output_1" system:playback_1
            jack_connect "${CLIENT_NAME}:output_2" system:playback_2
        fi
    fi

    echo "Pipeline active. Ready for vinyl playback."

    # Play startup chime in the background
    if [ -f "$SCRIPT_DIR/backend/play_chime.py" ]; then
        python3 "$SCRIPT_DIR/backend/play_chime.py" &
    fi

    # Monitor: restart if JACK dies, plugin dies, or card disappears
    while true; do
        if ! pgrep -x "jackd" > /dev/null; then
            echo "JACK stopped. Restarting pipeline..."
            break
        fi
        if ! kill -0 $PLUGIN_PID 2>/dev/null; then
            echo "$PLUGIN_NAME plugin stopped. Restarting pipeline..."
            break
        fi
        if ! aplay -l | grep -q "hifiberry\|sndrpihifiberry"; then
            echo "Audio card removed. Waiting..."
            break
        fi
        sleep 3
    done

    # Clean up before retry
    kill $PLUGIN_PID $JACK_PID 2>/dev/null || true
    wait
    sleep 2
    echo "Restarting pipeline..."
done
