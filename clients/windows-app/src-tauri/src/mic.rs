//! The microphone for push to talk (cpal, WASAPI on Windows). It is open
//! only between `start` and dropping the returned `Capture` (the talk key
//! is held), and never longer than `voice::MAX_TALK`. Audio goes, as 24 kHz
//! PCM16, to the channel and nowhere else.

use std::sync::mpsc::Sender;

/// Microphone names, the Windows default first.
pub fn list() -> Vec<String> {
    #[cfg(windows)]
    {
        win::list()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// An open microphone. Dropping it closes the microphone.
pub struct Capture {
    #[cfg(windows)]
    _stop: std::sync::mpsc::Sender<()>,
}

/// Open the microphone (`name`, or the default) and send PCM16 chunks.
pub fn start(name: Option<&str>, out: Sender<Vec<u8>>) -> Result<Capture, String> {
    #[cfg(windows)]
    {
        win::start(name, out)
    }
    #[cfg(not(windows))]
    {
        let _ = (name, out);
        Err("Push to talk works on Windows only.".into())
    }
}

#[cfg(windows)]
mod win {
    use std::sync::mpsc::{Sender, channel};
    use std::time::Instant;

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    use crate::voice::{MAX_TALK, Resampler};

    fn device_name(d: &cpal::Device) -> Option<String> {
        d.description().ok().map(|desc| desc.name().to_string())
    }

    pub fn list() -> Vec<String> {
        let host = cpal::default_host();
        let default = host.default_input_device().and_then(|d| device_name(&d));
        let mut names: Vec<String> = host
            .input_devices()
            .map(|ds| ds.filter_map(|d| device_name(&d)).collect())
            .unwrap_or_default();
        names.sort();
        names.dedup();
        if let Some(d) = default
            && let Some(i) = names.iter().position(|n| *n == d)
        {
            let d = names.remove(i);
            names.insert(0, d);
        }
        names
    }

    pub fn start(name: Option<&str>, out: Sender<Vec<u8>>) -> Result<super::Capture, String> {
        let (stop_tx, stop_rx) = channel::<()>();
        let (ready_tx, ready_rx) = channel::<Result<(), String>>();
        let name = name.map(str::to_string);
        // cpal streams are not Send: the stream lives on its own thread and
        // is dropped (the microphone closes) when the Capture is dropped.
        std::thread::Builder::new()
            .name("winfall-mic".into())
            .spawn(move || {
                let host = cpal::default_host();
                let device = match &name {
                    Some(n) => host
                        .input_devices()
                        .ok()
                        .and_then(|mut ds| ds.find(|d| device_name(d).as_deref() == Some(n.as_str())))
                        .or_else(|| host.default_input_device()),
                    None => host.default_input_device(),
                };
                let Some(device) = device else {
                    let _ = ready_tx.send(Err("No microphone was found. Plug one in, then try again.".into()));
                    return;
                };
                let config = match device.default_input_config() {
                    Ok(c) => c,
                    Err(_) => {
                        let _ = ready_tx.send(Err(
                            "The microphone could not be opened. Check that Windows allows apps to use it (Settings, Privacy, Microphone).".into(),
                        ));
                        return;
                    }
                };
                let rate = config.sample_rate();
                let channels = config.channels();
                let mut resampler = Resampler::new(rate, channels);
                let tx = out.clone();
                let err = |_e: cpal::Error| {};
                let stream = match config.sample_format() {
                    cpal::SampleFormat::F32 => device.build_input_stream(
                        config.into(),
                        move |data: &[f32], _: &cpal::InputCallbackInfo| {
                            let _ = tx.send(resampler.push(data));
                        },
                        err,
                        None,
                    ),
                    cpal::SampleFormat::I16 => device.build_input_stream(
                        config.into(),
                        move |data: &[i16], _: &cpal::InputCallbackInfo| {
                            let f: Vec<f32> = data.iter().map(|s| *s as f32 / 32768.0).collect();
                            let _ = tx.send(resampler.push(&f));
                        },
                        err,
                        None,
                    ),
                    _ => {
                        let _ = ready_tx.send(Err("This microphone's sound format is not supported.".into()));
                        return;
                    }
                };
                let stream = match stream.and_then(|s| s.play().map(|_| s)) {
                    Ok(s) => s,
                    Err(_) => {
                        let _ = ready_tx.send(Err(
                            "The microphone could not be opened. Check that Windows allows apps to use it (Settings, Privacy, Microphone).".into(),
                        ));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(()));
                let started = Instant::now();
                // Until the Capture is dropped (Err: sender gone) or the cap.
                let _ = stop_rx.recv_timeout(MAX_TALK.saturating_sub(started.elapsed()));
                drop(stream);
                drop(out);
            })
            .map_err(|_| "The microphone could not be opened.".to_string())?;
        ready_rx
            .recv()
            .map_err(|_| "The microphone could not be opened.".to_string())??;
        Ok(super::Capture { _stop: stop_tx })
    }
}
