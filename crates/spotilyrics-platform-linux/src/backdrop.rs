//! Optional GNOME companion. Calls run off the presentation thread, only
//! the desired blur radius leaves the process. No screen contents are read.
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use zbus::blocking::{connection::Builder, fdo::DBusProxy};
const SERVICE: &str = "app.spotilyrics.Backdrop";

pub struct GnomeBackdrop {
    queue: mpsc::Sender<Option<u32>>,
    available: Arc<AtomicBool>,
    desired: Option<u32>,
}
impl GnomeBackdrop {
    pub fn connect(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Option<u32>>();
        let available = Arc::new(AtomicBool::new(false));
        let status = available.clone();
        std::thread::spawn(move || {
            let mut connection = None;
            let mut desired = None;
            let mut applied = None;
            loop {
                let mut retry = false;
                if connection.is_none() {
                    connection = Builder::session()
                        .and_then(|b| b.method_timeout(Duration::from_secs(1)).build())
                        .ok();
                }
                let active = connection.as_ref().and_then(|bus| {
                    let proxy = DBusProxy::new(bus).ok()?;
                    if !proxy.name_has_owner(SERVICE.try_into().ok()?).ok()? {
                        return Some(false);
                    }
                    if desired != applied
                        && let Some(radius) = desired
                    {
                        // A newly created surface might not yet have been mapped.
                        let msg = bus
                            .call_method(
                                Some(SERVICE),
                                "/app/spotilyrics/Backdrop",
                                Some(SERVICE),
                                "SetRadius",
                                &(radius,),
                            )
                            .ok()?;
                        retry = !msg.body().deserialize::<bool>().ok()?;
                    }
                    Some(true)
                });
                if active.is_none() {
                    connection = None;
                }
                let supported = active == Some(true);
                if status.swap(supported, Ordering::Relaxed) != supported {
                    wake();
                }
                applied = if supported && !retry { desired } else { None };
                let delay = if retry {
                    Duration::from_millis(150)
                } else {
                    Duration::from_secs(3)
                };
                match rx.recv_timeout(delay) {
                    Ok(value) => {
                        // A new HWND/surface must be initialized even if a
                        // close and reopen coalesce to the same final radius.
                        if value.is_none() {
                            applied = None;
                        }
                        desired = value;
                        for value in rx.try_iter() {
                            if value.is_none() {
                                applied = None;
                            }
                            desired = value;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        // GNOME can disable and re-enable the extension on the
                        // same D-Bus connection between two availability checks.
                        if desired.is_some_and(|radius| radius != 0) {
                            applied = None;
                        }
                    }
                }
            }
        });
        Self {
            queue: tx,
            available,
            desired: None,
        }
    }
    pub fn update(&mut self, value: Option<u32>) -> bool {
        if value != self.desired {
            let _ = self.queue.send(value);
            self.desired = value;
        }
        self.available.load(Ordering::Relaxed)
    }
}
