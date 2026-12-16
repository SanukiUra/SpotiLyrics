//! Listen only to the default output's Pulse monitor (including pipewire-pulse).
//! Do not fall back to the default recording device, which can be a microphone.
use spotilyrics_platform::{AudioBlock, AudioPulseProvider, Error, Result};
use std::{
    io::Read,
    process::{Child, Command, Stdio},
    thread::JoinHandle,
    time::Instant,
};
#[derive(Default)]
pub struct Monitor {
    child: Option<Child>,
    thread: Option<JoinHandle<()>>,
}
impl AudioPulseProvider for Monitor {
    fn start(&mut self, mut receive: Box<dyn FnMut(AudioBlock<'_>) + Send>) -> Result<()> {
        self.stop();
        let mut child = Command::new("parec")
            .args([
                "--device=@DEFAULT_MONITOR@",
                "--client-name=SpotiLyrics",
                "--stream-name=Output energy",
                "--raw",
                "--format=float32le",
                "--channels=1",
                "--rate=48000",
                "--latency-msec=38",
                "--process-time-msec=12",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Error::Unsupported,
                std::io::ErrorKind::PermissionDenied => Error::PermissionDenied,
                _ => Error::Backend(e.to_string()),
            })?;
        let mut pipe = child.stdout.take().expect("stdout was piped");
        self.child = Some(child);
        self.thread = Some(std::thread::spawn(move || {
            let clock = Instant::now();
            let mut bytes = [0u8; 4096];
            let mut mono = [0f32; 1024];
            while pipe.read_exact(&mut bytes).is_ok() {
                for (v, b) in mono.iter_mut().zip(bytes.chunks_exact(4)) {
                    *v = f32::from_le_bytes(b.try_into().unwrap());
                }
                receive(AudioBlock {
                    mono: &mono,
                    sample_rate: 48000,
                    end_seconds: clock.elapsed().as_secs_f64(),
                });
            }
        }));
        Ok(())
    }
    fn stop(&mut self) {
        if let Some(mut p) = self.child.take() {
            let _ = p.kill();
            let _ = p.wait();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop()
    }
}
