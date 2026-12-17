//! Opening a native output tap may wait for a privacy prompt. Keep rendering
//! while it is pending, and discard a late grant after the user cancels it.
use spotilyrics_client::pulse::Pulse;
use spotilyrics_platform::{AudioPulseProvider, Error, Result};
use std::sync::mpsc;
#[derive(Default)]
pub struct Output {
    pulse: Pulse,
    pending: Option<mpsc::Receiver<Result<Pulse>>>,
    active: bool,
}
impl Output {
    pub fn start(
        &mut self,
        backend: Box<dyn AudioPulseProvider + Send>,
        wake: spotilyrics_client::Wake,
    ) {
        if self.pending.is_some() || self.active {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        // Dropping the receiver also drops a successful Run that was in
        // flight. Its Drop implementation shuts down the tap and DSP.
        std::thread::spawn(move || {
            let mut pulse = Pulse::default();
            let result = pulse.start(backend).map(|()| pulse);
            if tx.send(result).is_ok() {
                wake();
            }
        });
    }
    pub fn poll(&mut self) -> Result<()> {
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::TryRecvError::Disconnected) => Err(Error::Disconnected),
                Ok(value) => value,
            };
            self.pending = None;
            self.pulse = result?;
            self.active = true;
        }
        Ok(())
    }
    pub fn stop(&mut self) {
        self.pending = None;
        self.active = false;
        self.pulse.stop();
    }
    pub fn scale(&mut self) -> f32 {
        self.pulse.scale()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    struct DelayedTap {
        grant: mpsc::Receiver<()>,
        stopped: mpsc::Sender<()>,
    }
    impl AudioPulseProvider for DelayedTap {
        fn start(
            &mut self,
            _: Box<dyn FnMut(spotilyrics_platform::AudioBlock<'_>) + Send>,
        ) -> Result<()> {
            self.grant
                .recv_timeout(Duration::from_secs(3))
                .map_err(|_| Error::PermissionDenied)
        }
        fn stop(&mut self) {
            let _ = self.stopped.send(());
        }
    }
    #[test]
    fn cancelled_prompt_cannot_enable_output_capture() {
        let (grant, rx) = mpsc::channel();
        let (tx, stopped) = mpsc::channel();
        let mut monitor = Output::default();
        monitor.start(
            Box::new(DelayedTap {
                grant: rx,
                stopped: tx,
            }),
            std::sync::Arc::new(|| {}),
        );
        monitor.poll().unwrap();
        assert!(monitor.pending.is_some() && !monitor.active);
        monitor.stop();
        grant.send(()).unwrap();
        stopped.recv_timeout(Duration::from_secs(3)).unwrap();
        monitor.poll().unwrap();
        assert!(!monitor.active && monitor.pending.is_none());
        assert_eq!(monitor.scale(), 1.);
    }
}
