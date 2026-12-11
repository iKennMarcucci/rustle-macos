use std::f32::consts::PI;

pub const SAMPLE_RATE: u32 = 44_100;
pub const CLICK_PEAK_DBFS: f32 = -14.0;

const CLICK_LENGTH_S: f32 = 0.040;
const NOISE_LENGTH_S: f32 = 0.002;
const FADE_OUT_S: f32 = 0.003;
const ATTACK_S: f32 = 0.0003;
const BAND_LOW_HZ: f32 = 2_500.0;
const BAND_HIGH_HZ: f32 = 4_000.0;
const TONE_HZ: f32 = 1_700.0;
const TONE_DECAY_S: f32 = 0.008;
const NOISE_WEIGHT: f32 = 2.5;
const TONE_WEIGHT: f32 = 0.6;
const NOISE_SEED: u32 = 0x5EED_C11C;

/// Synthesizes the click as an in-memory WAV file.
///
/// # Returns
/// A 16-bit mono WAV.
pub fn click_wav() -> Vec<u8> {
    encode_wav(&click_samples(), SAMPLE_RATE)
}

/// Synthesizes the click: a band-passed noise burst plus a decaying sine, peak-normalized.
///
/// # Returns
/// Samples in the -1..=1 range at `SAMPLE_RATE`.
pub fn click_samples() -> Vec<f32> {
    let rate = SAMPLE_RATE as f32;
    let length = (CLICK_LENGTH_S * rate) as usize;
    let noise_length = (NOISE_LENGTH_S * rate) as usize;
    let mut noise = NoiseSource::new(NOISE_SEED);
    let mut band = BandPass::new(
        (BAND_LOW_HZ * BAND_HIGH_HZ).sqrt(),
        BAND_LOW_HZ,
        BAND_HIGH_HZ,
        rate,
    );
    let mut samples: Vec<f32> = (0..length)
        .map(|index| {
            let time = index as f32 / rate;
            let burst = if index < noise_length {
                hann(index, noise_length) * noise.next()
            } else {
                0.0
            };
            let tone = (2.0 * PI * TONE_HZ * time).sin() * (-time / TONE_DECAY_S).exp();
            let attack = (time / ATTACK_S).min(1.0);
            attack * (NOISE_WEIGHT * band.process(burst) + TONE_WEIGHT * tone)
        })
        .collect();
    apply_fade_out(&mut samples, (FADE_OUT_S * rate) as usize);
    normalize_peak(&mut samples, db_to_gain(CLICK_PEAK_DBFS));
    samples
}

/// Encodes samples as a 16-bit PCM mono WAV file.
///
/// # Arguments
/// * `samples` - Samples in the -1..=1 range.
/// * `sample_rate` - Samples per second.
///
/// # Returns
/// The complete RIFF/WAVE byte stream.
pub fn encode_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// Converts decibels relative to full scale to a linear gain.
///
/// # Arguments
/// * `db` - The level in dBFS.
///
/// # Returns
/// The linear amplitude.
pub fn db_to_gain(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickFeedback {
    muted: bool,
}

impl Default for ClickFeedback {
    fn default() -> Self {
        Self::new(false)
    }
}

impl ClickFeedback {
    /// Creates the click policy.
    ///
    /// # Arguments
    /// * `muted` - Whether the user muted the click in Rustle.
    ///
    /// # Returns
    /// The policy.
    pub fn new(muted: bool) -> Self {
        Self { muted }
    }

    /// Tells whether the user muted the click.
    ///
    /// # Returns
    /// True when muted.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Mutes or unmutes the click.
    ///
    /// # Arguments
    /// * `muted` - The new state.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Decides whether a click plays now.
    ///
    /// # Arguments
    /// * `system_ui_sounds` - Whether macOS "Play user interface sound effects" is on.
    ///
    /// # Returns
    /// True unless Rustle or macOS muted interface sounds.
    pub fn should_click(&self, system_ui_sounds: bool) -> bool {
        !self.muted && system_ui_sounds
    }
}

struct NoiseSource {
    state: u32,
}

impl NoiseSource {
    /// Creates a deterministic xorshift noise source.
    ///
    /// # Arguments
    /// * `seed` - A non-zero seed.
    ///
    /// # Returns
    /// The noise source.
    fn new(seed: u32) -> Self {
        Self { state: seed.max(1) }
    }

    /// Produces the next white-noise sample.
    ///
    /// # Returns
    /// A value in the -1..=1 range.
    fn next(&mut self) -> f32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        (self.state as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

struct BandPass {
    b0: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl BandPass {
    /// Creates an RBJ band-pass biquad with 0 dB peak gain.
    ///
    /// # Arguments
    /// * `center` - Center frequency in Hz.
    /// * `low` - Lower edge in Hz.
    /// * `high` - Upper edge in Hz.
    /// * `rate` - Sample rate in Hz.
    ///
    /// # Returns
    /// The filter with zeroed state.
    fn new(center: f32, low: f32, high: f32, rate: f32) -> Self {
        let w0 = 2.0 * PI * center / rate;
        let q = center / (high - low);
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b2: -alpha / a0,
            a1: -2.0 * w0.cos() / a0,
            a2: (1.0 - alpha) / a0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    /// Filters one sample.
    ///
    /// # Arguments
    /// * `input` - The input sample.
    ///
    /// # Returns
    /// The filtered sample.
    fn process(&mut self, input: f32) -> f32 {
        let output = self.b0 * input + self.b2 * self.x2 - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = input;
        self.y2 = self.y1;
        self.y1 = output;
        output
    }
}

/// Evaluates a Hann window.
///
/// # Arguments
/// * `index` - Sample index inside the window.
/// * `length` - Window length in samples.
///
/// # Returns
/// The window weight in the 0..=1 range.
fn hann(index: usize, length: usize) -> f32 {
    if length < 2 {
        return 1.0;
    }
    0.5 - 0.5 * (2.0 * PI * index as f32 / (length - 1) as f32).cos()
}

/// Fades the tail of a buffer linearly to silence.
///
/// # Arguments
/// * `samples` - The buffer to modify.
/// * `length` - Number of trailing samples to fade.
fn apply_fade_out(samples: &mut [f32], length: usize) {
    let total = samples.len();
    let start = total.saturating_sub(length);
    for (offset, sample) in samples[start..].iter_mut().enumerate() {
        *sample *= 1.0 - (offset + 1) as f32 / length.max(1) as f32;
    }
}

/// Scales a buffer so its absolute peak equals a target.
///
/// # Arguments
/// * `samples` - The buffer to modify.
/// * `peak` - The target linear peak.
fn normalize_peak(samples: &mut [f32], peak: f32) {
    let current = samples.iter().fold(0.0_f32, |max, s| max.max(s.abs()));
    if current > 0.0 {
        let gain = peak / current;
        samples.iter_mut().for_each(|sample| *sample *= gain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0_f32, |max, s| max.max(s.abs()))
    }

    #[test]
    fn click_shape_matches_the_recipe() {
        let samples = click_samples();
        assert_eq!(samples.len(), 1764);
        let level = 20.0 * peak(&samples).log10();
        assert!((level - CLICK_PEAK_DBFS).abs() < 0.1, "peak {level} dBFS");
        assert_eq!(samples.last().copied(), Some(0.0));
        let tail = &samples[samples.len() - 88..];
        assert!(peak(tail) < 0.01 * db_to_gain(CLICK_PEAK_DBFS));
        assert!(samples[0].abs() < 1e-3);
    }

    #[test]
    fn click_is_deterministic() {
        assert_eq!(click_wav(), click_wav());
        assert_eq!(click_wav().len(), 44 + 2 * click_samples().len());
    }

    #[test]
    fn wav_header_is_valid() {
        let wav = encode_wav(&[0.0, 1.0, -1.0], 44_100);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes([wav[4], wav[5], wav[6], wav[7]]), 42);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 50);
        assert_eq!(i16::from_le_bytes([wav[46], wav[47]]), i16::MAX);
        assert_eq!(i16::from_le_bytes([wav[48], wav[49]]), -i16::MAX);
    }

    #[test]
    fn feedback_follows_mute_and_system_setting() {
        let mut feedback = ClickFeedback::default();
        assert!(feedback.should_click(true));
        assert!(!feedback.should_click(false));
        feedback.set_muted(true);
        assert!(!feedback.should_click(true));
    }
}
