//! Push to talk: the microphone is open only while the talk key is held.
//! Its audio goes to the app's brain over the protocol (PCM16, 24 kHz,
//! mono, `input.audio.end` with `hold`), which transcribes it and sends the
//! text back; the person checks it before anything is planned. Nothing is
//! recorded to disk.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use freefall_client_core::protocol::{BrainEvent, Mode};
use freefall_client_core::session::OwnerProof;
use freefall_client_core::transport::WsTransport;
use freefall_client_core::{Client, ClientConfig};

use crate::events::{Sink, UiEvent, VoiceState};

/// The brain's own cap on one push to talk.
pub const MAX_TALK: Duration = Duration::from_secs(60);
pub const RATE: u32 = 24_000;

/// Mono, 24 kHz, from any device rate and channel count, by linear
/// interpolation. Keeps its phase across chunks.
pub struct Resampler {
    from: u32,
    channels: usize,
    pos: f64,
    last: f32,
}

impl Resampler {
    pub fn new(from: u32, channels: u16) -> Self {
        Resampler {
            from: from.max(1),
            channels: channels.max(1) as usize,
            // The first output is the first input sample (index 0).
            pos: 1.0,
            last: 0.0,
        }
    }

    /// Interleaved f32 samples in, PCM16 little-endian bytes out.
    pub fn push(&mut self, interleaved: &[f32]) -> Vec<u8> {
        let mono: Vec<f32> = interleaved
            .chunks(self.channels)
            .map(|f| f.iter().sum::<f32>() / f.len() as f32)
            .collect();
        let step = self.from as f64 / RATE as f64;
        let mut out = Vec::with_capacity((mono.len() as f64 / step) as usize * 2 + 2);
        // pos is relative to the sample before this chunk (`last`, index -1).
        while self.pos < mono.len() as f64 {
            let i = self.pos.floor() as isize - 1;
            let frac = (self.pos - self.pos.floor()) as f32;
            let a = if i < 0 { self.last } else { mono[i as usize] };
            let b = mono[(i + 1) as usize];
            let s = (a + (b - a) * frac).clamp(-1.0, 1.0);
            out.extend_from_slice(&((s * 32767.0) as i16).to_le_bytes());
            self.pos += step;
        }
        self.pos -= mono.len() as f64;
        if let Some(l) = mono.last() {
            self.last = *l;
        }
        out
    }
}

/// 0..1 loudness of PCM16 bytes, for the level meter.
pub fn level(pcm: &[u8]) -> f32 {
    let n = pcm.len() / 2;
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = pcm
        .chunks_exact(2)
        .map(|b| {
            let s = i16::from_le_bytes([b[0], b[1]]) as f64 / 32768.0;
            s * s
        })
        .sum();
    // RMS on a rough log scale: speech sits around the middle.
    let rms = (sum / n as f64).sqrt();
    ((20.0 * rms.max(1e-5).log10() + 60.0) / 60.0).clamp(0.0, 1.0) as f32
}

/// One push to talk against the brain: audio chunks arrive on `audio` until
/// the sender is dropped (key released), then the transcript comes back.
/// Emits Voice/VoiceLevel/Transcript/VoiceError events.
pub fn transcribe(url: &str, proof: Option<OwnerProof>, audio: Receiver<Vec<u8>>, sink: Arc<dyn Sink>) {
    let result = run(url, proof, audio, &sink);
    match result {
        Ok(text) => sink.emit(UiEvent::Transcript { text }),
        Err(message) => sink.emit(UiEvent::VoiceError { message }),
    }
    sink.emit(UiEvent::Voice {
        state: VoiceState::Idle,
    });
}

fn run(url: &str, proof: Option<OwnerProof>, audio: Receiver<Vec<u8>>, sink: &Arc<dyn Sink>) -> Result<String, String> {
    sink.emit(UiEvent::Voice {
        state: VoiceState::Listening,
    });
    let not_answering = "Winfall's assistant is not answering. Try again in a moment.".to_string();
    let t = WsTransport::connect(url, Duration::from_secs(5)).map_err(|_| not_answering.clone())?;
    // A session that shares nothing: no frame is ever captured or sent.
    let mut cfg = ClientConfig::new(crate::worker::CLIENT_NAME);
    cfg.platform = Some("windows".into());
    cfg.mode = Mode::DryRun;
    cfg.owner = proof;
    let (backends, _) = freefall_client_core::fakes::backends(None);
    let mut c = Client::new(cfg, t, backends);
    c.start(Duration::from_secs(5)).map_err(|_| not_answering.clone())?;
    let start = Instant::now();
    let mut sent = 0usize;
    let mut last_level = Instant::now();
    loop {
        match audio.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) if !chunk.is_empty() => {
                if start.elapsed() > MAX_TALK {
                    continue; // past the cap: the brain would drop it anyway
                }
                if last_level.elapsed() > Duration::from_millis(50) {
                    sink.emit(UiEvent::VoiceLevel { level: level(&chunk) });
                    last_level = Instant::now();
                }
                sent += chunk.len();
                c.send_audio(&chunk).map_err(|_| not_answering.clone())?;
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        // Keep the socket serviced (pings) while the key is held.
        let _ = c.pump(Duration::from_millis(1));
    }
    sink.emit(UiEvent::VoiceLevel { level: 0.0 });
    if sent < (RATE as usize * 2) / 5 {
        return Err("Hold the key while you speak.".into());
    }
    sink.emit(UiEvent::Voice {
        state: VoiceState::Transcribing,
    });
    c.end_audio(true).map_err(|_| not_answering.clone())?;
    let deadline = Instant::now() + Duration::from_secs(45);
    while Instant::now() < deadline {
        match c.pump(Duration::from_millis(200)) {
            Ok(Some(BrainEvent::Transcript(t))) if t.role == "user" => return Ok(t.text),
            Ok(Some(BrainEvent::Error(e))) => {
                return Err(crate::worker::brain_error(&e.code, &e.message)
                    .unwrap_or_else(|| "Speech could not be turned into text.".into()));
            }
            Ok(_) => {}
            Err(_) => return Err(not_answering),
        }
    }
    Err("Speech to text took too long. Try again, or type it.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_48k_stereo_gives_24k_mono_pcm16() {
        let mut r = Resampler::new(48_000, 2);
        // 10 ms of a constant half-scale signal, both channels.
        let input = vec![0.5f32; 480 * 2];
        let out = r.push(&input);
        assert_eq!(out.len(), 240 * 2, "10 ms at 24 kHz, two bytes a sample");
        let samples: Vec<i16> = out.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert!(
            samples[2..].iter().all(|s| (*s - 16383).abs() <= 1),
            "{:?}",
            &samples[..4]
        );
        // Chunk boundaries keep the rate exact.
        let mut total = 0;
        for _ in 0..100 {
            total += r.push(&input[..(441 * 2)]).len() / 2;
        }
        assert!((total as i64 - 22050).abs() <= 1, "{total}");
    }

    #[test]
    fn other_rates_and_clipping() {
        let mut r = Resampler::new(16_000, 1);
        let out = r.push(&[2.0; 160]);
        assert!((239..=241).contains(&(out.len() / 2)), "{}", out.len() / 2);
        let s = i16::from_le_bytes([out[10], out[11]]);
        assert_eq!(s, 32767, "clipped, not wrapped");
    }

    #[test]
    fn the_level_meter_reads_silence_and_speech() {
        assert_eq!(level(&[]), 0.0);
        assert_eq!(level(&[0; 480]), 0.0);
        let loud: Vec<u8> = (0..240)
            .flat_map(|i| (if i % 2 == 0 { 12000i16 } else { -12000 }).to_le_bytes())
            .collect();
        assert!(level(&loud) > 0.8);
    }
}
