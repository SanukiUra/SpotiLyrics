//! WASAPI shared-mode loopback. Never opens a capture (microphone) endpoint.
use super::{
    runtime::{Apartment, error},
    samples::Format,
};
use spotilyrics_platform::{AudioBlock, AudioPulseProvider, Error, Result};
use std::{
    ptr, slice,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Media::{
        Audio::{
            AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
            IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
            WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
        },
        KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE},
        Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT},
    },
    System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
};
struct Mix(*mut WAVEFORMATEX);
impl Drop for Mix {
    fn drop(&mut self) {
        // GetMixFormat allocates the descriptor with the COM task allocator.
        unsafe { CoTaskMemFree(Some(self.0.cast())) }
    }
}
impl Mix {
    fn parse(&self) -> Result<Format> {
        // SAFETY: the audio client owns a valid WAVEFORMATEX header until
        // this Mix is dropped. Inspect cbSize before reading the extension.
        let base = unsafe { self.0.read_unaligned() };
        let float = match u32::from(base.wFormatTag) {
            WAVE_FORMAT_PCM => false,
            WAVE_FORMAT_IEEE_FLOAT => true,
            WAVE_FORMAT_EXTENSIBLE if base.cbSize >= 22 => {
                let subtype = unsafe {
                    self.0
                        .cast::<WAVEFORMATEXTENSIBLE>()
                        .read_unaligned()
                        .SubFormat
                };
                if subtype == KSDATAFORMAT_SUBTYPE_PCM {
                    false
                } else if subtype == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                    true
                } else {
                    return Err(Error::Unsupported);
                }
            }
            _ => return Err(Error::Unsupported),
        };
        Format {
            bits: base.wBitsPerSample,
            float,
            channels: base.nChannels,
            rate: base.nSamplesPerSec,
            frame_size: base.nBlockAlign,
        }
        .validate()
    }
}
struct Capture {
    source: IAudioCaptureClient,
    client: IAudioClient,
    format: Format,
    frames: u32,
    mono: Vec<f32>,
}
impl Capture {
    fn open() -> Result<Self> {
        // SAFETY: the worker holds a live MTA and retains all COM objects
        // on that thread. Mix remains allocated throughout Initialize.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(error)?;
            let endpoint = devices
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(error)?;
            let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None).map_err(error)?;
            let descriptor = client.GetMixFormat().map_err(error)?;
            if descriptor.is_null() {
                return Err(Error::Unsupported);
            }
            let mix = Mix(descriptor);
            let format = mix.parse()?;
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    1_000_000,
                    0,
                    mix.0,
                    None,
                )
                .map_err(error)?;
            let source = client.GetService::<IAudioCaptureClient>().map_err(error)?;
            let frames = client.GetBufferSize().map_err(error)?;
            if frames == 0
                || frames > 1_048_576
                || u64::from(frames) * u64::from(format.frame_size) > 64 * 1024 * 1024
            {
                return Err(Error::Unsupported);
            }
            let mono = vec![0.; frames as usize];
            client.Start().map_err(error)?;
            Ok(Self {
                source,
                client,
                format,
                frames,
                mono,
            })
        }
    }
    fn capture(&mut self, clock: Instant, receive: &mut dyn FnMut(AudioBlock<'_>)) -> Result<()> {
        // SAFETY: the packet is borrowed only until ReleaseBuffer on the
        // same worker. Copy/downmix before calling the consumer. A silent
        // packet may have a null data pointer.
        unsafe {
            while self.source.GetNextPacketSize().map_err(error)? > 0 {
                let (mut data, mut n, mut flags) = (ptr::null_mut(), 0, 0);
                self.source
                    .GetBuffer(&mut data, &mut n, &mut flags, None, None)
                    .map_err(error)?;
                if n == 0 {
                    break;
                }
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                if n > self.frames || !silent && data.is_null() {
                    let _ = self.source.ReleaseBuffer(0);
                    return Err(Error::Disconnected);
                }
                let mono = &mut self.mono[..n as usize];
                if silent {
                    mono.fill(0.)
                } else {
                    let bytes = slice::from_raw_parts(
                        data,
                        mono.len() * usize::from(self.format.frame_size),
                    );
                    self.format.mono(bytes, mono);
                }
                self.source.ReleaseBuffer(n).map_err(error)?;
                receive(AudioBlock {
                    mono,
                    sample_rate: self.format.rate,
                    end_seconds: clock.elapsed().as_secs_f64(),
                });
            }
        }
        Ok(())
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}
#[derive(Default)]
pub struct Monitor {
    worker: Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>,
}
impl AudioPulseProvider for Monitor {
    fn start(&mut self, mut receive: Box<dyn FnMut(AudioBlock<'_>) + Send>) -> Result<()> {
        self.stop();
        let (tx, quit) = mpsc::channel();
        let (init, ready) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("WASAPI loopback".into())
            .spawn(move || {
                let _apartment = match Apartment::enter() {
                    Ok(a) => a,
                    Err(e) => {
                        let _ = init.send(Err(e));
                        return;
                    }
                };
                let mut stream = match Capture::open() {
                    Ok(c) => Some(c),
                    Err(e) => {
                        let _ = init.send(Err(e));
                        return;
                    }
                };
                if init.send(Ok(())).is_err() {
                    return;
                }
                let clock = Instant::now();
                loop {
                    let delay = if stream.is_some() { 8 } else { 1000 };
                    if !matches!(
                        quit.recv_timeout(Duration::from_millis(delay)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                    match &mut stream {
                        Some(c) => {
                            if c.capture(clock, &mut receive).is_err() {
                                stream = None
                            }
                        }
                        None => stream = Capture::open().ok(),
                    }
                }
            })
            .map_err(|e| Error::Backend(e.to_string()))?;
        self.worker = Some((tx, worker));
        let result = ready.recv().unwrap_or(Err(Error::Disconnected));
        if result.is_err() {
            self.stop()
        }
        result
    }
    fn stop(&mut self) {
        if let Some((quit, worker)) = self.worker.take() {
            let _ = quit.send(());
            let _ = worker.join();
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop()
    }
}
