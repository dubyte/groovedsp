#!/bin/bash
# Groove DSP — Headless Real-Time Vinyl Declicking & Noise Reduction Pipeline
# Auto-starts on boot, runs continuously, auto-recovers on failure.

set -e

# Dynamically locate the script execution directory
SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" &> /dev/null && pwd)

# === CONFIGURATION ===
CONFIG_DIR="$HOME/.config/groovedsp"
CONFIG_PATH="$CONFIG_DIR/config.json"

PLUGIN_NAME="SVNR"
CARLA_SINGLE="/usr/local/bin/carla-single"
SAMPLE_RATE=48000
BUFFER=128
PERIODS=2
AUDIO_CARD_PATTERN=${AUDIO_CARD_PATTERN:-"hifiberry\|sndrpihifiberry"}
# =====================

cleanup() {
    echo "Cleaning up audio pipeline..."
    kill $PLUGIN_PID $JACK_PID $XRUN_MON_PID 2>/dev/null || true
    pkill -9 -P $XRUN_MON_PID 2>/dev/null || true
    pkill -9 -f "svnr\.so" 2>/dev/null || true
    pkill -9 -f run_backend.py 2>/dev/null || true
    wait
    exit 0
}
trap cleanup EXIT INT TERM

while true; do
    echo "Waiting for audio card matching: $AUDIO_CARD_PATTERN..."
    until aplay -l | grep -q "$AUDIO_CARD_PATTERN"; do
        sleep 2
    done
    echo "Card found."
    CARD_NUM=$(aplay -l | grep -B1 "$AUDIO_CARD_PATTERN" | tail -1 | grep -oP 'card \K[0-9]+' || echo "0")

    # Set PGA input gain to -12dB to prevent ADC clipping.
    # The native SVNR algorithm expects roughly -18 to -12 dBFS RMS.
    # Only run these amixer commands if a HiFiBerry card is targeted.
    if [[ "$AUDIO_CARD_PATTERN" == *"hifiberry"* ]]; then
        CONFIG_PATH="$HOME/.config/groovedsp/config.json"
        PGA_GAIN_VAL=$(python3 -c "import json; print(int(json.load(open('$CONFIG_PATH')).get('pga_gain', 0)))" 2>/dev/null || echo "0")
        echo "Setting PGA input gain to ${PGA_GAIN_VAL}..."
        amixer -c $CARD_NUM cset name='PGA Gain Left' $PGA_GAIN_VAL > /dev/null 2>&1 || true
        amixer -c $CARD_NUM cset name='PGA Gain Right' $PGA_GAIN_VAL > /dev/null 2>&1 || true

        # Set ADC digital capture volume to 0dB (unattenuated pass-through).
        # Scale: min=0=-12dB, step=0.5dB, max=104=+40dB. Value 24 = 0dB.
        echo "Setting ADC Capture Volume to 0dB (value 24)..."
        amixer -c $CARD_NUM cset name='ADC Capture Volume' 24,24 > /dev/null 2>&1 || true

        # Verify ALSA ADC input is set to 3.5mm jack (VINL1/VINR1)
        LEFT_INPUT=$(amixer -c $CARD_NUM get 'ADC Left Input' 2>/dev/null | grep -o 'VINL[0-9]*' | head -1)
        RIGHT_INPUT=$(amixer -c $CARD_NUM get 'ADC Right Input' 2>/dev/null | grep -o 'VINR[0-9]*' | head -1)
        if [ "$LEFT_INPUT" != "VINL1" ] || [ "$RIGHT_INPUT" != "VINR1" ]; then
            echo "Fixing ALSA ADC input selection to 3.5mm jack (VINL1/VINR1)..."
            amixer -c $CARD_NUM set 'ADC Left Input' VINL1[SE] > /dev/null 2>&1 || true
            amixer -c $CARD_NUM set 'ADC Right Input' VINR1[SE] > /dev/null 2>&1 || true
        fi
    fi

    echo "Starting JACK..."

    # Start JACK directly on the dynamically discovered card with 2 input and 2 output channels.
    jackd -P70 -dalsa -dhw:$CARD_NUM -r$SAMPLE_RATE -p$BUFFER -n$PERIODS -i 2 -o 2 2>/tmp/jackd_stderr.log &
    JACK_PID=$!
    ( tail -f /tmp/jackd_stderr.log | while read line; do
        echo "$line" | grep -q "XRUN" && \
          echo $(( $(cat /tmp/groovedsp_xrun_count 2>/dev/null || echo 0) + 1 )) > /tmp/groovedsp_xrun_count
      done ) &
    XRUN_MON_PID=$!
    sleep 3

    # Verify JACK started successfully
    if ! pgrep -x "jackd" > /dev/null; then
        echo "JACK failed to start. Retrying in 5 seconds..."
        sleep 5
        continue
    fi

    echo "Starting $PLUGIN_NAME LADSPA plugin via run_backend.py..."
    pkill -9 -f "svnr\.so" 2>/dev/null || true
    pkill -9 -f run_backend.py 2>/dev/null || true
    

    python3 -u "$SCRIPT_DIR/backend/run_backend.py" &
    PLUGIN_PID=$!
    sleep 5

    # Wait for plugin ports to be registered (retry up to 30 seconds)
    echo "Waiting for plugin ports..."
    PORTS_READY=0
    for i in {1..30}; do
        if jack_lsp | grep -q -i "SVNR:Input"; then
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
            CAP1=$(jack_lsp | grep -m1 -E "system:capture_(1|left|L|.*_1)")
            CAP2=$(jack_lsp | grep -m1 -E "system:capture_(2|right|R|.*_2)")
            PB1=$(jack_lsp | grep -m1 -E "system:playback_(1|left|L|.*_1)")
            PB2=$(jack_lsp | grep -m1 -E "system:playback_(2|right|R|.*_2)")
            [ -n "$CAP1" ] && jack_connect "$CAP1" "${CLIENT_NAME}:input_1" || true
            [ -n "$CAP2" ] && jack_connect "$CAP2" "${CLIENT_NAME}:input_2" || true
            [ -n "$PB1" ] && jack_connect "${CLIENT_NAME}:output_1" "$PB1" || true
            [ -n "$PB2" ] && jack_connect "${CLIENT_NAME}:output_2" "$PB2" || true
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
        if ! aplay -l | grep -q "$AUDIO_CARD_PATTERN"; then
            echo "Audio card removed. Waiting..."
            break
        fi
        sleep 3
    done

    # Clean up before retry
    kill $PLUGIN_PID $JACK_PID $XRUN_MON_PID 2>/dev/null || true
    pkill -9 -P $XRUN_MON_PID 2>/dev/null || true
    wait
    sleep 2
    echo "Restarting pipeline..."
done
