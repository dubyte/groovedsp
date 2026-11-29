// Offline SVNR reprocessing harness — review-loop §6.
//
// Exercises the REAL LADSPA run path (instantiate/connect_port/run/cleanup) on a WAV,
// block-by-block at 128 samples (matching JACK's frame size), so the measured code path
// IS the shipped audio loop, not a fork. Control ports are set from --level, mirroring
// backend/apply_settings.py exactly. Runs in a throwaway HOME sandbox so the user's real
// ~/.config/groovedsp fingerprint is never touched and every run starts clean.
//
// Sample alignment (input→output delay) is NOT reported here; the scorer derives it
// authoritatively by cross-correlating synth_output against the clean reference, which
// aligns on real content and is more robust than an impulse peak-pick.
//
// This is an `examples/` target behind the `hound` dev-dependency; it is NOT linked into
// the shipped `cdylib`. Build:
//   cargo build --release --example reprocess

use std::collections::HashMap;
use std::os::raw::c_ulong;

const SR: u32 = 48_000;
const BLOCK: usize = 128; // match JACK frame size → reproduces real ring-buffer latency
const NPORTS: usize = 12;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut in_path = String::new();
    let mut out_path = String::new();
    let mut level: f32 = 50.0;
    let mut ovr: HashMap<String, f32> = HashMap::new();
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--in" => {
                in_path = args[i + 1].clone();
                i += 2;
            }
            "--out" => {
                out_path = args[i + 1].clone();
                i += 2;
            }
            "--level" => {
                level = args[i + 1].parse().unwrap_or(50.0);
                i += 2;
            }
            "--strength" | "--floor" | "--click" | "--crackle" | "--gain" | "--adapt"
            | "--learn" | "--bypass" => {
                let k = a.trim_start_matches("--").to_string();
                ovr.insert(k, args[i + 1].parse::<f32>().unwrap_or(0.0));
                i += 2;
            }
            _ => {
                eprintln!("unknown arg: {a}");
                i += 1;
            }
        }
    }
    assert!(
        !in_path.is_empty() && !out_path.is_empty(),
        "usage: reprocess --in a.wav --out b.wav [--level 50] [overrides]"
    );

    // Mirror apply_settings.py restoration_level mapping so the harness reproduces the
    // real slider behaviour; overrides take precedence (for ablation).
    let lvl = level / 100.0;
    let strength = *ovr.get("strength").unwrap_or(&(lvl * 4.0));
    let floor = *ovr
        .get("floor")
        .unwrap_or(&(10.0_f32.powf(-3.0 - 2.0 * lvl)));
    let click = *ovr.get("click").unwrap_or(&lvl);
    let crackle = *ovr.get("crackle").unwrap_or(&lvl);
    let gain = *ovr.get("gain").unwrap_or(&0.0);
    let adapt = *ovr.get("adapt").unwrap_or(&0.35);
    let bypass = *ovr.get("bypass").unwrap_or(&0.0);
    let learn = *ovr.get("learn").unwrap_or(&0.0);

    eprintln!(
        "[reprocess] level={level} -> strength={strength:.3} floor={floor:.5} click={click:.3} crackle={crackle:.3} gain={gain} adapt={adapt} bypass={bypass} learn={learn}"
    );

    sandbox_home();

    let (mut xl, mut xr) = read_wav(&in_path);
    // Trail with zeros so the internal out_buf / OLA fully drains (no music clipped).
    let pad = 2 * 1024;
    for _ in 0..pad {
        xl.push(0.0);
        xr.push(0.0);
    }

    let h = svnr::instantiate_svnr(std::ptr::null(), SR as c_ulong);
    let mut ctl = [0.0f32; NPORTS];
    ctl[4] = bypass;
    ctl[5] = learn;
    ctl[6] = strength;
    ctl[7] = floor;
    ctl[8] = click;
    ctl[9] = crackle;
    ctl[10] = gain;
    ctl[11] = adapt;
    for (p, val) in ctl.iter_mut().enumerate().skip(4) {
        svnr::connect_port_svnr(h, p as c_ulong, val as *mut f32);
    }

    let n = xl.len();
    let mut out_l = vec![0.0f32; n];
    let mut out_r = vec![0.0f32; n];
    let mut blk_in_l = [0.0f32; BLOCK];
    let mut blk_in_r = [0.0f32; BLOCK];
    let mut blk_out_l = [0.0f32; BLOCK];
    let mut blk_out_r = [0.0f32; BLOCK];

    let mut o = 0usize;
    while o < n {
        let cnt = (n - o).min(BLOCK);
        blk_in_l[..cnt].copy_from_slice(&xl[o..o + cnt]);
        blk_in_r[..cnt].copy_from_slice(&xr[o..o + cnt]);
        if cnt < BLOCK {
            for b in cnt..BLOCK {
                blk_in_l[b] = 0.0;
                blk_in_r[b] = 0.0;
            }
        }
        svnr::connect_port_svnr(h, 0, blk_in_l.as_mut_ptr());
        svnr::connect_port_svnr(h, 1, blk_in_r.as_mut_ptr());
        svnr::connect_port_svnr(h, 2, blk_out_l.as_mut_ptr());
        svnr::connect_port_svnr(h, 3, blk_out_r.as_mut_ptr());
        svnr::run_svnr(h, cnt as c_ulong);
        out_l[o..o + cnt].copy_from_slice(&blk_out_l[..cnt]);
        out_r[o..o + cnt].copy_from_slice(&blk_out_r[..cnt]);
        o += cnt;
    }
    svnr::cleanup_svnr(h);

    write_wav(&out_path, &out_l, &out_r);
    eprintln!("[reprocess] wrote {out_path} ({n} frames)");
}

/// Point the plugin's XDG config at a throwaway dir and wipe stale state, so each offline
/// run is independent/reproducible and the user's live fingerprint is never touched.
fn sandbox_home() {
    let home = "/tmp/svnr_reprocess_home";
    let _ = std::fs::create_dir_all(format!("{home}/.config/groovedsp"));
    let _ = std::fs::remove_file(format!("{home}/.config/groovedsp/svnr_fingerprint.bin"));
    let _ = std::fs::remove_file(format!("{home}/.config/groovedsp/svnr_status.json"));
    // Edition 2024: env mutation is `unsafe` (data race with concurrent reads).
    // The harness is single-threaded before any plugin instantiate, so this is sound.
    unsafe {
        std::env::set_var("HOME", home);
        std::env::remove_var("XDG_CONFIG_HOME");
    }
}

fn read_wav(p: &str) -> (Vec<f32>, Vec<f32>) {
    let r = hound::WavReader::open(p).unwrap_or_else(|e| panic!("open {p}: {e}"));
    let spec = r.spec();
    assert_eq!(
        spec.sample_rate, SR,
        "harness is 48kHz-only; got {}",
        spec.sample_rate
    );
    let chans = spec.channels as usize;
    let raw: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => match spec.bits_per_sample {
            16 => r
                .into_samples::<i16>()
                .map(|s| s.map(|v| v as f32 * 2.0 / 65536.0).unwrap_or(0.0))
                .collect(),
            32 => r
                .into_samples::<i32>()
                .map(|s| s.map(|v| v as f32 / 2_147_483_648.0).unwrap_or(0.0))
                .collect(),
            b => panic!("unsupported int bits_per_sample: {b}"),
        },
        hound::SampleFormat::Float => r.into_samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
    };
    if chans == 1 {
        (raw.clone(), raw)
    } else {
        let mut l = Vec::with_capacity(raw.len() / chans);
        let mut rgt = Vec::with_capacity(raw.len() / chans);
        for (i, v) in raw.iter().enumerate() {
            if i % chans == 0 {
                l.push(*v);
            } else if i % chans == 1 {
                rgt.push(*v);
            }
        }
        (l, rgt)
    }
}

fn write_wav(p: &str, l: &[f32], r: &[f32]) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: SR,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(p, spec).expect("create out wav");
    for (sl, sr) in l.iter().zip(r.iter()) {
        let il = (*sl * 32_768.0).clamp(-32_768.0, 32_767.0) as i16;
        let ir = (*sr * 32_768.0).clamp(-32_768.0, 32_767.0) as i16;
        w.write_sample(il).expect("write L");
        w.write_sample(ir).expect("write R");
    }
    w.finalize().expect("finalize wav");
}
