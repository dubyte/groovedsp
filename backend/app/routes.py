import json
import os
import subprocess
from flask import render_template, request, jsonify
from app import app
from apply_settings import apply_jack_routing, apply_osc_settings
from snapshot import take_snapshot

HOME_DIR = os.path.expanduser("~")
CONFIG_PATH = os.path.join(HOME_DIR, ".config/groovedsp/config.json")
STATUS_PATH = os.path.join(HOME_DIR, ".config/groovedsp/svnr_status.json")

# Dynamically resolve paths relative to this package file
BACKEND_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def ensure_config_dir():
    """Ensure that the dynamic configuration directory exists."""
    config_dir = os.path.dirname(CONFIG_PATH)
    os.makedirs(config_dir, exist_ok=True)


VALID_PROFILES = ["full_restore", "gentle_clean", "click_only", "noise_only"]


def read_config():
    """Read the current configuration from XDG location."""
    ensure_config_dir()
    try:
        if os.path.exists(CONFIG_PATH):
            with open(CONFIG_PATH, "r") as f:
                cfg = json.load(f)
                if not isinstance(cfg, dict):
                    cfg = {}
                if cfg.get("current_mode") not in [
                    "pass-through",
                    "decrackle",
                ]:
                    cfg["current_mode"] = "decrackle"
                if "restoration_level" not in cfg:
                    cfg["restoration_level"] = 50.0
                if cfg.get("restoration_profile") not in VALID_PROFILES:
                    cfg["restoration_profile"] = "full_restore"
                return cfg
    except Exception as e:
        print(f"Error reading config.json: {e}")

    return {
        "current_mode": "decrackle",
        "restoration_level": 50.0,
        "restoration_profile": "full_restore",
        "svnr_learn": 0.0,
        "svnr_click": 0.55,
        "svnr_crackle": 0.45,
        "svnr_gain": 0.0,
        "svnr_adapt": 0.35,
        "pga_gain_db": -12.0,
    }


def write_config(config):
    """Write configuration to XDG directory."""
    ensure_config_dir()
    try:
        tmp_path = CONFIG_PATH + ".tmp"
        with open(tmp_path, "w") as f:
            json.dump(config, f, indent=2)
        os.replace(tmp_path, CONFIG_PATH)
    except Exception as e:
        print(f"Failed to write config: {e}")


def run_apply_settings():
    """Execute apply_settings in-process to apply JACK and OSC parameters instantly."""
    try:
        config = read_config()
        mode = config.get("current_mode", "decrackle")
        apply_jack_routing(mode)
        apply_osc_settings(config)
        return True
    except Exception as e:
        print(f"Failed to apply settings: {e}")
        return False


def get_pipeline_status():
    """Check if the groovedsp systemd service is active."""
    try:
        result = subprocess.run(
            ["systemctl", "is-active", "groovedsp"],
            capture_output=True,
            text=True,
            timeout=5,
        )
        return result.stdout.strip() == "active"
    except Exception:
        return False


import time

_cpu_last_time = 0.0
_cpu_last_active = 0
_cpu_last_total = 0
_cpu_last_usage = 0.0


def get_cpu_usage():
    """Get CPU usage percentage based on /proc/stat active times."""
    global _cpu_last_time, _cpu_last_active, _cpu_last_total, _cpu_last_usage
    now = time.time()
    if now - _cpu_last_time < 1.0:
        return _cpu_last_usage
    try:
        with open("/proc/stat", "r") as f:
            parts = f.readline().split()
            if parts[0] == "cpu":
                # user(1), nice(2), system(3), idle(4), iowait(5), irq(6), softirq(7), steal(8)
                # indices in parts are +1
                active = sum(int(x) for i, x in enumerate(parts[1:9]) if i != 3 and i != 4)
                total = sum(int(x) for x in parts[1:9])
                if _cpu_last_total > 0:
                    d_active = active - _cpu_last_active
                    d_total = total - _cpu_last_total
                    if d_total > 0:
                        _cpu_last_usage = round((d_active / d_total) * 100.0, 1)
                _cpu_last_active = active
                _cpu_last_total = total
                _cpu_last_time = now
    except Exception:
        pass
    return _cpu_last_usage


def get_xrun_count():
    """Read JACK XRUN count."""
    try:
        with open("/tmp/groovedsp_xrun_count", "r") as f:
            return int(f.read().strip())
    except Exception:
        return 0


def get_cpu_temp():
    """Get CPU temperature in Celsius using Raspberry Pi vcgencmd."""
    try:
        result = subprocess.run(["vcgencmd", "measure_temp"], capture_output=True, text=True, timeout=5)
        temp_str = result.stdout.strip()
        if temp_str.startswith("temp="):
            return float(temp_str.split("=")[1].split("'")[0])
    except Exception:
        pass
    return 0.0


def get_uptime():
    """Get system uptime formatted as days, hours, and minutes."""
    try:
        with open("/proc/uptime", "r") as f:
            uptime_seconds = float(f.read().split()[0])
            days = int(uptime_seconds // 86400)
            hours = int((uptime_seconds % 86400) // 3600)
            minutes = int((uptime_seconds % 3600) // 60)
            if days > 0:
                return f"{days}d {hours}h {minutes}m"
            elif hours > 0:
                return f"{hours}h {minutes}m"
            else:
                return f"{minutes}m"
    except Exception:
        return "Unknown"


def get_svnr_live_status():
    """Read live dynamic status info written by the SVNR Rust plugin."""
    try:
        if os.path.exists(STATUS_PATH):
            with open(STATUS_PATH, "r") as f:
                data = json.load(f)
                return {
                    "cii": int(data.get("cii", 0)),
                    "mcra_active": bool(data.get("mcra_active", False)),
                    "is_learning_live": bool(data.get("is_learning", False)),
                }
    except Exception:
        pass
    return {"cii": 0, "mcra_active": False, "is_learning_live": False}


def restart_pipeline():
    """Kill active processes, letting systemd restart the groovedsp pipeline."""
    try:
        subprocess.run(["systemctl", "restart", "groovedsp"], check=False)
        return True
    except Exception as e:
        print(f"Error restarting pipeline: {e}")
        return False


@app.route("/capture_snapshot", methods=["POST"])
def capture_snapshot():
    """Capture 5s of raw + processed audio and return basic metrics.

    Creates a temporary JACK client, connects to system:capture and
    SVNR:Output ports, collects 5 seconds, and returns RMS, peak,
    noise reduction, and crest factor. Does not interfere with the
    running audio pipeline.

    Returns JSON:
        raw_rms, processed_rms, reduction_db, raw_peak, processed_peak,
        crest_raw, crest_processed, samples_captured, timestamp, error
    """
    data = request.get_json(silent=True) or {}
    duration = float(data.get("duration", 5.0))
    duration = max(1.0, min(duration, 30.0))  # clamp 1-30s
    result = take_snapshot(duration=duration)
    return jsonify(result)


@app.route("/")
def index():
    """Render the dashboard UI index page."""
    config = read_config()
    live = get_svnr_live_status()
    status = {
        "running": get_pipeline_status(),
        "cpu_usage": get_cpu_usage(),
        "cpu_temp": get_cpu_temp(),
        "uptime": get_uptime(),
        "current_mode": config.get("current_mode", "decrackle"),
        "restoration_level": config.get("restoration_level", 50.0),
        "restoration_profile": config.get("restoration_profile", "full_restore"),
        "svnr_learn": config.get("svnr_learn", 0.0),
        "svnr_click": config.get("svnr_click", 0.5),
        "svnr_crackle": config.get("svnr_crackle", 0.5),
        "svnr_gain": config.get("svnr_gain", 0.0),
        "svnr_adapt": config.get("svnr_adapt", 0.35),
        "cii": live["cii"],
        "mcra_active": live["mcra_active"],
        "is_learning_live": live["is_learning_live"],
        "xrun_count": get_xrun_count(),
        "pga_gain_db": config.get("pga_gain_db", -12.0),
    }
    return render_template("index.html", status=status)


@app.route("/set_mode", methods=["POST"])
def set_mode():
    """Apply new restoration pipeline processing mode."""
    data = request.get_json()
    new_mode = data.get("mode", "decrackle")

    config = read_config()
    if new_mode in ["pass-through", "decrackle"]:
        config["current_mode"] = new_mode
        write_config(config)

        success = run_apply_settings()
        return jsonify(
            {
                "success": success,
                "mode": new_mode,
                "message": "Mode updated instantly" if success else "Failed to apply settings",
            }
        )

    return jsonify({"success": False, "message": f"Invalid mode: {new_mode}"}), 400


def interpolate_curve(x, points):
    for i in range(len(points) - 1):
        x0, y0 = points[i]
        x1, y1 = points[i + 1]
        if x0 <= x <= x1:
            return y0 + (y1 - y0) * ((x - x0) / (x1 - x0))
    return points[-1][1]


@app.route("/set_restoration_level", methods=["POST"])
def set_restoration_level():
    """Update restoration level intensity slider (0-100%)."""
    data = request.get_json()
    level = data.get("value", 50.0)
    try:
        level_val = float(level)
        if not (0.0 <= level_val <= 100.0):
            raise ValueError()
    except ValueError:
        return jsonify(
            {
                "success": False,
                "message": "Restoration level must be a number between 0 and 100",
            }
        ), 400

    config = read_config()
    config["restoration_level"] = level_val

    # Piecewise perceptual mapping (Level -> [Click, Crackle, Denoise])
    click_curve = [(0, 0.0), (10, 0.15), (25, 0.35), (50, 0.55), (75, 0.75), (90, 0.90), (100, 1.0)]
    crackle_curve = [(0, 0.0), (10, 0.05), (25, 0.20), (50, 0.45), (75, 0.70), (90, 0.85), (100, 1.0)]
    # We use svnr_adapt for Denoise/Strength in advanced settings just to show they map

    config["svnr_click"] = interpolate_curve(level_val, click_curve)
    config["svnr_crackle"] = interpolate_curve(level_val, crackle_curve)

    write_config(config)

    success = run_apply_settings()
    return jsonify(
        {
            "success": success,
            "level": level_val,
            "message": "Restoration level updated instantly" if success else "Failed to apply settings",
        }
    )


def create_param_endpoint(param_name, min_val, max_val):
    def set_param():
        data = request.get_json()
        val = data.get("value", min_val + (max_val - min_val) / 2.0)
        try:
            val = float(val)
            if not (min_val <= val <= max_val):
                raise ValueError()
        except ValueError:
            return jsonify({"success": False, "message": f"{param_name} must be between {min_val} and {max_val}"}), 400

        config = read_config()
        config[param_name] = val
        write_config(config)

        success = run_apply_settings()
        return jsonify({"success": success, "value": val, "message": f"{param_name} updated"})

    return set_param


app.add_url_rule(
    "/set_svnr_click",
    endpoint="set_svnr_click",
    view_func=create_param_endpoint("svnr_click", 0.0, 1.0),
    methods=["POST"],
)
app.add_url_rule(
    "/set_svnr_crackle",
    endpoint="set_svnr_crackle",
    view_func=create_param_endpoint("svnr_crackle", 0.0, 1.0),
    methods=["POST"],
)
app.add_url_rule(
    "/set_svnr_gain",
    endpoint="set_svnr_gain",
    view_func=create_param_endpoint("svnr_gain", -12.0, 12.0),
    methods=["POST"],
)
app.add_url_rule(
    "/set_svnr_adapt",
    endpoint="set_svnr_adapt",
    view_func=create_param_endpoint("svnr_adapt", 0.0, 1.0),
    methods=["POST"],
)


@app.route("/set_profile", methods=["POST"])
def set_profile():
    """Apply a new restoration profile preset."""
    data = request.get_json()
    profile = data.get("profile", "full_restore")

    if profile not in VALID_PROFILES:
        return jsonify(
            {
                "success": False,
                "message": f"Invalid profile: {profile}. Valid: {', '.join(VALID_PROFILES)}",
            }
        ), 400

    config = read_config()
    config["restoration_profile"] = profile
    write_config(config)

    success = run_apply_settings()
    profile_labels = {
        "full_restore": "Full Restore",
        "gentle_clean": "Gentle Clean",
        "click_only": "Clicks Only",
        "noise_only": "Noise Only",
    }
    return jsonify(
        {
            "success": success,
            "profile": profile,
            "message": f"Profile set to {profile_labels[profile]}" if success else "Failed to apply profile",
        }
    )


@app.route("/learn_noise", methods=["POST"])
def learn_noise():
    """Instruct the SVNR plugin to begin noise profiling."""
    config = read_config()
    config["svnr_learn"] = 1.0
    write_config(config)
    success = run_apply_settings()
    return jsonify({"success": success, "message": "Learning triggered successfully"})


@app.route("/calibrate_cartridge", methods=["POST"])
def calibrate_cartridge():
    """Run the auto-gain calibration script."""
    script_path = os.path.join(BACKEND_DIR, "calibrate_cartridge.py")
    try:
        subprocess.run(["python3", script_path], check=True, timeout=10)
        success = run_apply_settings()
        return jsonify(
            {
                "success": success,
                "message": "Cartridge calibrated successfully" if success else "Calibration ran but failed to apply",
            }
        )
    except Exception as e:
        return jsonify({"success": False, "message": f"Calibration failed: {e}"}), 500


@app.route("/reset_defaults", methods=["POST"])
def reset_defaults():
    """Reset configuration to recommendations."""
    DEFAULT_CONFIG = {
        "current_mode": "decrackle",
        "restoration_level": 50.0,
        "restoration_profile": "full_restore",
        "svnr_learn": 0.0,
        "svnr_click": 0.55,
        "svnr_crackle": 0.45,
        "svnr_gain": 0.0,
        "svnr_adapt": 0.35,
        "pga_gain_db": -12.0,
    }
    write_config(DEFAULT_CONFIG)
    success = run_apply_settings()
    return jsonify(
        {
            "success": success,
            "config": DEFAULT_CONFIG,
            "message": "Reset to defaults" if success else "Failed to apply defaults",
        }
    )


@app.route("/restart", methods=["POST"])
def restart():
    """Trigger manual restart of the JACK and plugin pipeline."""
    success = restart_pipeline()
    return jsonify(
        {
            "success": success,
            "message": "Pipeline restarted" if success else "Failed to restart pipeline",
        }
    )


@app.route("/status")
def status():
    """API endpoint to query dynamic system stats."""
    config = read_config()
    live = get_svnr_live_status()
    return jsonify(
        {
            "running": get_pipeline_status(),
            "cpu_usage": get_cpu_usage(),
            "cpu_temp": get_cpu_temp(),
            "uptime": get_uptime(),
            "current_mode": config.get("current_mode", "decrackle"),
            "restoration_level": config.get("restoration_level", 50.0),
            "restoration_profile": config.get("restoration_profile", "full_restore"),
            "svnr_learn": config.get("svnr_learn", 0.0),
            "svnr_click": config.get("svnr_click", 0.5),
            "svnr_crackle": config.get("svnr_crackle", 0.5),
            "svnr_gain": config.get("svnr_gain", 0.0),
            "svnr_adapt": config.get("svnr_adapt", 0.35),
            "cii": live["cii"],
            "mcra_active": live["mcra_active"],
            "is_learning_live": live["is_learning_live"],
            "xrun_count": get_xrun_count(),
            "pga_gain_db": config.get("pga_gain_db", -12.0),
        }
    )
