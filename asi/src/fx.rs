//! Procedural analog FM radio tune-in effect (zero external audio files, lock-free on the audio thread).
//! When the player tunes onto Freedom, mixes a crisp ~12 ms dial click followed by a soft band-limited
//! radio static swoosh (~220 ms total) with a smooth raised-cosine fade-out.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const SR: f32 = 48_000.0;
const TOTAL_FRAMES: u32 = 10_560; // 220 ms at 48 kHz
const CLICK_FRAMES: u32 = 576;    // 12 ms dial transient
const COOLDOWN_FRAMES: u32 = 72_000; // 1.5 s minimum gap between triggers

static ENABLED: AtomicBool = AtomicBool::new(true);
static GAIN: AtomicU32 = AtomicU32::new(0x3e00_f76b); // ~-18 dB linear (0.12589)
/// Position inside the current effect playback (TOTAL_FRAMES = idle).
static POS: AtomicU32 = AtomicU32::new(TOTAL_FRAMES);
/// Frames elapsed since the last trigger (clamped at COOLDOWN_FRAMES).
static SINCE: AtomicU32 = AtomicU32::new(COOLDOWN_FRAMES);
/// Lightweight xorshift32 state + 1-pole band-limiting filter states.
static RNG: AtomicU32 = AtomicU32::new(0x6d2b_79f5);
static LP: AtomicU32 = AtomicU32::new(0);
static HP: AtomicU32 = AtomicU32::new(0);

pub fn configure(enabled: bool, db: f32) {
    ENABLED.store(enabled, Ordering::Relaxed);
    let g = 10f32.powf(db.clamp(-40.0, -3.0) / 20.0);
    GAIN.store(g.to_bits(), Ordering::Relaxed);
}

/// Request a tune-in static burst (called when tuning onto Freedom).
pub fn trigger() {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if SINCE.load(Ordering::Relaxed) < COOLDOWN_FRAMES {
        return;
    }
    SINCE.store(0, Ordering::Relaxed);
    POS.store(0, Ordering::Release);
}

/// Mix any active tune-in FX into a planar `[L; frames], [R; frames], [M; frames]` block.
pub fn mix(blk: &mut [f32], frames: usize) {
    let since = SINCE.load(Ordering::Relaxed);
    if since < COOLDOWN_FRAMES {
        SINCE.store(since.saturating_add(frames as u32).min(COOLDOWN_FRAMES), Ordering::Relaxed);
    }
    let mut pos = POS.load(Ordering::Acquire);
    if pos >= TOTAL_FRAMES || !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let gain = f32::from_bits(GAIN.load(Ordering::Relaxed));
    let mut rng = RNG.load(Ordering::Relaxed);
    let mut lp = f32::from_bits(LP.load(Ordering::Relaxed));
    let mut hp = f32::from_bits(HP.load(Ordering::Relaxed));

    for k in 0..frames {
        if pos >= TOTAL_FRAMES {
            break;
        }
        // Fast deterministic xorshift32 white noise in [-1, 1]
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        let noise = ((rng as i32) as f32) / (i32::MAX as f32);

        // Simple band-pass (roughly 400 Hz - 4.5 kHz) for warm FM radio hiss
        lp += 0.35 * (noise - lp);
        hp += 0.04 * (lp - hp);
        let hiss = (lp - hp) * 1.45;

        // Smooth attack (first 10 ms) and raised-cosine fade-out across the burst
        let t = pos as f32 / TOTAL_FRAMES as f32;
        let attack = (pos as f32 / 480.0).min(1.0);
        let decay = 0.5 * (1.0 + (std::f32::consts::PI * t).cos());
        let mut s = hiss * attack * decay;

        // Short analog dial click at the start
        if pos < CLICK_FRAMES {
            let ct = pos as f32 / CLICK_FRAMES as f32;
            let click_env = (1.0 - ct) * (1.0 - ct);
            let click = (2.0 * std::f32::consts::PI * 1650.0 * (pos as f32 / SR)).sin();
            s += click * click_env * 0.75;
        }

        let fx_l = s * gain;
        let fx_r = s * gain * 0.96; // subtle stereo width
        blk[k] = (blk[k] + fx_l).clamp(-1.0, 1.0);
        blk[frames + k] = (blk[frames + k] + fx_r).clamp(-1.0, 1.0);
        blk[2 * frames + k] = (blk[2 * frames + k] + 0.5 * (fx_l + fx_r)).clamp(-1.0, 1.0);
        pos += 1;
    }

    RNG.store(rng, Ordering::Relaxed);
    LP.store(lp.to_bits(), Ordering::Relaxed);
    HP.store(hp.to_bits(), Ordering::Relaxed);
    POS.store(pos, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trigger_generates_bounded_signal_then_silences() {
        configure(true, -12.0);
        SINCE.store(COOLDOWN_FRAMES, Ordering::Relaxed);
        trigger();
        let mut blk = vec![0.0f32; 256 * 3];
        mix(&mut blk, 256);
        let peak = blk.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        assert!(peak > 0.01, "expected audible FX peak, got {peak}");
        assert!(peak <= 1.0, "FX exceeded full scale: {peak}");

        // Drain the rest of the effect
        for _ in 0..50 {
            blk.fill(0.0);
            mix(&mut blk, 256);
        }
        blk.fill(0.0);
        mix(&mut blk, 256);
        assert!(blk.iter().all(|&x| x == 0.0), "FX should be silent after finishing");
    }
}
