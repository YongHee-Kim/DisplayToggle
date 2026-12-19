use std::f32::consts::TAU;
use std::sync::Mutex;

use crate::display::DisplayMode;
use crate::win32::{self, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

const SAMPLE_RATE: u32 = 44_100;

/// Synthesizes a warm, recognizable chime as an in-memory 16-bit mono PCM WAV buffer.
///
/// - **Second Screen**: ascending Do → Sol (C4 → G4)
/// - **PC Screen**: descending Sol → Do (G4 → C4)
/// - **Extend**: rising arpeggio C4 → E4 → G4
/// - **Duplicate**: octave C4 → C5
///
/// Both share the same bell/electric-piano timbre so they sound related yet are
/// immediately distinguishable by ear.
pub fn build_chime_wav(mode: DisplayMode) -> Vec<u8> {
    let notes: &[(f32, f32, f32)] = match mode {
        // (start_sec, duration_sec, freq_hz)
        DisplayMode::SecondScreen => &[
            (0.00, 0.38, 261.63), // C4 (Do)
            (0.11, 0.56, 392.00), // G4 (Sol)
        ],
        // Extend: rising arpeggio Do → Mi → Sol (C4 → E4 → G4)
        DisplayMode::Extend => &[
            (0.00, 0.30, 261.63),
            (0.09, 0.30, 329.63),
            (0.18, 0.56, 392.00),
        ],
        // Duplicate: same note twice an octave apart, Do → Do' (C4 → C5)
        DisplayMode::Duplicate => &[
            (0.00, 0.38, 261.63),
            (0.11, 0.56, 523.25),
        ],
        DisplayMode::PcScreen => &[
            (0.00, 0.38, 392.00), // G4 (Sol)
            (0.11, 0.56, 261.63), // C4 (Do)
        ],
    };
    synth(notes)
}

/// Low, dissonant double buzz (two short Bb2 + E3 tritone hits) used when a switch fails.
pub fn build_failure_wav() -> Vec<u8> {
    synth(&[
        (0.00, 0.20, 116.54),
        (0.00, 0.20, 164.81),
        (0.24, 0.30, 116.54),
        (0.24, 0.30, 164.81),
    ])
}

fn synth(notes: &[(f32, f32, f32)]) -> Vec<u8> {
    let total_sec = notes
        .iter()
        .map(|(start, dur, _)| start + dur)
        .fold(0.0f32, f32::max);
    let total_samples = (total_sec * SAMPLE_RATE as f32).ceil() as usize;
    let mut samples = vec![0.0f32; total_samples];

    for &(start_sec, dur_sec, freq) in notes {
        let start_idx = (start_sec * SAMPLE_RATE as f32) as usize;
        let len = (dur_sec * SAMPLE_RATE as f32) as usize;
        let attack = 0.006 * SAMPLE_RATE as f32;

        for i in 0..len {
            let idx = start_idx + i;
            if idx >= total_samples {
                break;
            }
            let t = i as f32 / SAMPLE_RATE as f32;
            let env_in = if (i as f32) < attack {
                i as f32 / attack
            } else {
                1.0
            };
            // Smooth natural bell decay
            let env_out = (-t / (dur_sec * 0.28)).exp();
            // Gentle fade-out on the last 12 ms to guarantee zero clicks
            let tail_samples = (0.012 * SAMPLE_RATE as f32) as usize;
            let env_tail = if i + tail_samples > len {
                (len - i) as f32 / tail_samples as f32
            } else {
                1.0
            };

            let phase = TAU * freq * t;
            let tone = 1.00 * phase.sin()
                + 0.20 * (phase * 2.0).sin() * (-t * 7.5).exp()
                + 0.06 * (phase * 3.0).sin() * (-t * 13.0).exp();

            samples[idx] += tone * env_in * env_out * env_tail;
        }
    }

    // Normalize softly to ~0.55 peak for a pleasant, non-startling volume
    let peak = samples
        .iter()
        .fold(0.0f32, |acc, &s| acc.max(s.abs()))
        .max(1.0e-5);
    let gain = 0.55 / peak;

    encode_pcm16_wav(&samples, gain, SAMPLE_RATE)
}

fn encode_pcm16_wav(samples: &[f32], gain: f32, sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);

    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");

    // fmt chunk
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // audio format: PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // channels: mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample

    // data chunk
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in samples {
        let clamped = (s * gain).clamp(-1.0, 1.0);
        let pcm = (clamped * i16::MAX as f32) as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
    }

    wav
}

// PlaySound with SND_MEMORY reads the buffer while playing, so it must outlive playback.
static PLAYING: Mutex<Option<Vec<u8>>> = Mutex::new(None);

fn play_async(wav: Vec<u8>) {
    let mut slot = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        // Stop anything currently playing before replacing its buffer.
        win32::PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0);
        win32::PlaySoundW(
            wav.as_ptr() as *const u16,
            std::ptr::null_mut(),
            SND_MEMORY | SND_NODEFAULT | SND_ASYNC,
        );
    }
    *slot = Some(wav);
}

pub fn play_chime_async(mode: DisplayMode) {
    play_async(build_chime_wav(mode));
}

pub fn play_failure_async() {
    play_async(build_failure_wav());
}
