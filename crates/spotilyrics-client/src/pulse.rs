//! DSP is kept off both the realtime callback and the render thread.
use spotilyrics_anim::bass::BassPulse;
use spotilyrics_platform::{AudioPulseProvider, Result};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread::JoinHandle,
    time::Instant,
};
const STEP: usize = 1024;
type Packet = ([f32; STEP], u32, f64);
struct Run {
    backend: Box<dyn AudioPulseProvider + Send>,
    worker: Option<JoinHandle<()>>,
}
impl Drop for Run {
    fn drop(&mut self) {
        self.backend.stop();
        if let Some(t) = self.worker.take() {
            let _ = t.join();
        }
    }
}
pub struct Pulse {
    run: Option<Run>,
    bass: Arc<Mutex<BassPulse>>,
    clock: Instant,
    last: f32,
}
impl Default for Pulse {
    fn default() -> Self {
        Self {
            run: None,
            bass: Arc::default(),
            clock: Instant::now(),
            last: 1.,
        }
    }
}
impl Pulse {
    pub fn start(&mut self, mut backend: Box<dyn AudioPulseProvider + Send>) -> Result<()> {
        self.stop();
        let (tx, rx) = mpsc::sync_channel::<Packet>(4);
        let clock = self.clock;
        let (mut input, mut count, mut rate) = ([0.; STEP], 0, 0);
        backend.start(Box::new(move |block| {
            if block.sample_rate == 0 {
                return;
            }
            if rate != block.sample_rate {
                rate = block.sample_rate;
                count = 0;
            }
            let mut tail = block.mono;
            while !tail.is_empty() {
                let n = tail.len().min(STEP - count);
                input[count..count + n].copy_from_slice(&tail[..n]);
                count += n;
                tail = &tail[n..];
                if count == STEP {
                    let time = clock.elapsed().as_secs_f64() - tail.len() as f64 / rate as f64;
                    let _ = tx.try_send((input, rate, time));
                    count = 0;
                }
            }
        }))?;
        let state = self.bass.clone();
        let worker = std::thread::spawn(move || {
            let mut window = [0.; 2 * STEP];
            while let Ok((packet, rate, now)) = rx.recv() {
                window.copy_within(STEP.., 0);
                window[STEP..].copy_from_slice(&packet);
                if let Ok(mut bass) = state.lock() {
                    bass.push(&window, rate, now);
                }
            }
        });
        self.run = Some(Run {
            backend,
            worker: Some(worker),
        });
        Ok(())
    }
    pub fn stop(&mut self) {
        self.run = None;
    }
    pub fn scale(&mut self) -> f32 {
        if let Ok(mut bass) = self.bass.try_lock() {
            self.last = bass.image_scale(self.clock.elapsed().as_secs_f64(), 1.) as f32;
        }
        self.last
    }
}
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires the isolated playback sink from tools/bass.sh"]
    fn output_monitor() {
        let mut p = Pulse::default();
        p.start(Box::new(spotilyrics_platform_linux::Monitor::default()))
            .unwrap();
        let start = Instant::now();
        let mut maximum = 1_f32;
        while start.elapsed().as_secs_f32() < 4.0 {
            maximum = maximum.max(p.scale());
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        p.stop();
        p.stop();
        eprintln!("Peak background scale {maximum:.5}");
        assert!(maximum > 1.005);
        std::thread::sleep(std::time::Duration::from_millis(4500));
        assert!(p.scale() < 1.001);
    }
}
