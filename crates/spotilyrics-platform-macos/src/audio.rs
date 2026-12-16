//! Public Core Audio process tap, macOS 14.2+. A private aggregate device
//! exposes the stereo output without muting it or opening any input device.
use block2::RcBlock;
use objc2::{AnyThread, rc::autoreleasepool, runtime::AnyObject};
use objc2_core_audio::*;
use objc2_core_audio_types::{
    AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, kAudioFormatFlagIsBigEndian,
    kAudioFormatFlagIsFloat, kAudioFormatFlagIsNonInterleaved, kAudioFormatLinearPCM,
};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSUUID, ns_string};
use spotilyrics_platform::{AudioBlock, AudioPulseProvider, Error, Result};
use std::{
    mem::{MaybeUninit, size_of},
    ptr::{self, NonNull},
    slice,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const CHUNK: usize = 1024;
struct Packet {
    mono: [f32; CHUNK],
    frames: usize,
    rate: u32,
}
fn check(status: i32) -> Result<()> {
    match status {
        0 => Ok(()),
        // OSStatus 'perm' and kAudioHardwareIllegalOperationError.
        s if s == 0x7065726d || s == kAudioHardwareIllegalOperationError => {
            Err(Error::PermissionDenied)
        }
        other => Err(Error::Backend(format!("Core Audio OSStatus {other}"))),
    }
}
fn property<T: Copy>(device: AudioObjectID, selector: u32) -> Result<T> {
    let mut address = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut size = size_of::<T>() as u32;
    let mut value = MaybeUninit::<T>::uninit();
    // SAFETY: callers request only the scalar ID, alive flag or the tap's
    // ASBD. The exact reported length is checked before exposing the value.
    unsafe {
        check(AudioObjectGetPropertyData(
            device,
            NonNull::from(&mut address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        ))?;
        if size as usize != size_of::<T>() {
            return Err(Error::Unsupported);
        }
        Ok(value.assume_init())
    }
}
fn output() -> Result<AudioObjectID> {
    let id = property(
        kAudioObjectSystemObject as u32,
        kAudioHardwarePropertyDefaultOutputDevice,
    )?;
    if id == 0 {
        Err(Error::Disconnected)
    } else {
        Ok(id)
    }
}
fn format(desc: AudioStreamBasicDescription) -> Result<u32> {
    let planar = desc.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0;
    if desc.mFormatID != kAudioFormatLinearPCM
        || desc.mFormatFlags & kAudioFormatFlagIsFloat == 0
        || desc.mFormatFlags & kAudioFormatFlagIsBigEndian != 0
        || desc.mBitsPerChannel != 32
        || !(1..=2).contains(&desc.mChannelsPerFrame)
        || desc.mBytesPerFrame != 4 * if planar { 1 } else { desc.mChannelsPerFrame }
        || !(8000.0..=384000.0).contains(&desc.mSampleRate)
    {
        return Err(Error::Unsupported);
    }
    Ok(desc.mSampleRate.round() as u32)
}
fn packets(list: NonNull<AudioBufferList>, rate: u32, tx: &mpsc::SyncSender<Packet>) {
    // SAFETY: called synchronously within the validated tap's IOBlock.
    // mBuffers is a Core Audio flexible array sized by mNumberBuffers.
    // Neither the buffers nor their channel slices escape this callback.
    let mut planes: [(&[f32], usize); 2] = [(&[], 0); 2];
    let mut channels = 0;
    let mut frames = usize::MAX;
    let count = unsafe { list.as_ref().mNumberBuffers } as usize;
    if !(1..=2).contains(&count) {
        return;
    }
    let buffers = unsafe {
        slice::from_raw_parts(
            ptr::addr_of!((*list.as_ptr()).mBuffers).cast::<objc2_core_audio_types::AudioBuffer>(),
            count,
        )
    };
    for (plane, b) in planes.iter_mut().zip(buffers) {
        let n = b.mNumberChannels as usize;
        if n == 0
            || n + channels > 2
            || b.mData.is_null()
            || !b.mData.cast::<f32>().is_aligned()
            || b.mDataByteSize == 0
        {
            return;
        }
        let values = b.mDataByteSize as usize / size_of::<f32>();
        frames = frames.min(values / n);
        *plane = (
            unsafe { slice::from_raw_parts(b.mData.cast::<f32>(), values) },
            n,
        );
        channels += n;
    }
    for start in (0..frames).step_by(CHUNK) {
        let mut p = Packet {
            mono: [0.; CHUNK],
            frames: (frames - start).min(CHUNK),
            rate,
        };
        for (samples, n) in &planes[..count] {
            for (i, v) in p.mono[..p.frames].iter_mut().enumerate() {
                let offset = (start + i) * n;
                for sample in &samples[offset..offset + n] {
                    if sample.is_finite() {
                        *v += sample.clamp(-1., 1.) / channels as f32;
                    }
                }
            }
        }
        if tx.try_send(p).is_err() {
            return;
        }
    }
}
struct Capture {
    tap: AudioObjectID,
    device: AudioObjectID,
    source: AudioObjectID,
    procedure: AudioDeviceIOProcID,
}
impl Capture {
    fn open(tx: mpsc::SyncSender<Packet>) -> Result<Self> {
        if !objc2::available!(macos = 14.2) {
            return Err(Error::Unsupported);
        }
        let mut capture = Self {
            tap: 0,
            device: 0,
            source: output()?,
            procedure: None,
        };
        // SAFETY: all Objective-C arguments live through device creation.
        // Core Audio copies the heap block, which owns its channel and rate.
        // The partial device graph is torn down by Drop on any OSStatus error.
        unsafe {
            let tap = CATapDescription::initStereoGlobalTapButExcludeProcesses(
                CATapDescription::alloc(),
                &NSArray::new(),
            );
            tap.setName(ns_string!("SpotiLyrics output"));
            tap.setPrivate(true);
            tap.setMuteBehavior(CATapMuteBehavior::Unmuted);
            check(AudioHardwareCreateProcessTap(Some(&tap), &mut capture.tap))?;
            let rate = format(property(capture.tap, kAudioTapPropertyFormat)?)?;
            let yes = NSNumber::numberWithBool(true);
            let uid = tap.UUID().UUIDString();
            let device_name = ns_string!("SpotiLyrics audio");
            let device_uid = NSString::from_str(&format!(
                "app.spotilyrics.audio.{}",
                NSUUID::UUID().UUIDString()
            ));
            let settings = NSDictionary::<NSString, AnyObject>::from_slices(
                &[ns_string!("uid"), ns_string!("drift")],
                &[uid.as_ref(), yes.as_ref()],
            );
            let taps = NSArray::from_slice(&[&*settings]);
            let props = NSDictionary::<NSString, AnyObject>::from_slices(
                &[
                    ns_string!("name"),
                    ns_string!("uid"),
                    ns_string!("private"),
                    ns_string!("tapautostart"),
                    ns_string!("taps"),
                ],
                &[
                    device_name.as_ref(),
                    device_uid.as_ref(),
                    yes.as_ref(),
                    yes.as_ref(),
                    taps.as_ref(),
                ],
            );
            let dict: &CFDictionary<NSString, AnyObject> = (*props).as_ref();
            check(AudioHardwareCreateAggregateDevice(
                &*ptr::from_ref(dict).cast::<CFDictionary>(),
                NonNull::from(&mut capture.device),
            ))?;
            let callback = RcBlock::new(
                move |_: NonNull<AudioTimeStamp>,
                      input: NonNull<AudioBufferList>,
                      _: NonNull<AudioTimeStamp>,
                      _: NonNull<AudioBufferList>,
                      _: NonNull<AudioTimeStamp>| { packets(input, rate, &tx) },
            );
            check(AudioDeviceCreateIOProcIDWithBlock(
                NonNull::from(&mut capture.procedure),
                capture.device,
                None,
                RcBlock::as_ptr(&callback),
            ))?;
            check(AudioDeviceStart(capture.device, capture.procedure))?;
        }
        Ok(capture)
    }
    fn live(&self) -> bool {
        output() == Ok(self.source)
            && property::<u32>(self.device, kAudioDevicePropertyDeviceIsAlive) == Ok(1)
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: stop callbacks while the tap and aggregate device are live.
        unsafe {
            if self.procedure.is_some() {
                AudioDeviceStop(self.device, self.procedure);
                AudioDeviceDestroyIOProcID(self.device, self.procedure);
            }
            if self.device != 0 {
                AudioHardwareDestroyAggregateDevice(self.device);
            }
            if self.tap != 0 {
                AudioHardwareDestroyProcessTap(self.tap);
            }
        }
    }
}
#[derive(Default)]
pub struct Monitor {
    worker: Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>,
}
impl AudioPulseProvider for Monitor {
    fn start(&mut self, mut receive: Box<dyn FnMut(AudioBlock<'_>) + Send>) -> Result<()> {
        self.stop();
        let (exit, stop) = mpsc::channel();
        let (notify, ready) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("Core Audio tap".into())
            .spawn(move || {
                let clock = Instant::now();
                let (tx, rx) = mpsc::sync_channel(6);
                let open = || autoreleasepool(|_| Capture::open(tx.clone()));
                let mut capture = match open() {
                    Ok(tap) => Some(tap),
                    Err(e) => {
                        let _ = notify.send(Err(e));
                        return;
                    }
                };
                if notify.send(Ok(())).is_err() {
                    return;
                }
                let mut last = Instant::now();
                while matches!(stop.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    if let Ok(p) = rx.recv_timeout(Duration::from_millis(20)) {
                        receive(AudioBlock {
                            mono: &p.mono[..p.frames],
                            sample_rate: p.rate,
                            end_seconds: clock.elapsed().as_secs_f64(),
                        });
                    }
                    if last.elapsed() >= Duration::from_secs(1) {
                        last = Instant::now();
                        if capture.as_ref().is_none_or(|c| !c.live()) {
                            drop(capture.take());
                            capture = open().ok();
                        }
                    }
                }
            })
            .map_err(|e| Error::Backend(e.to_string()))?;
        self.worker = Some((exit, thread));
        let result = ready.recv().unwrap_or(Err(Error::Disconnected));
        if result.is_err() {
            self.stop();
        }
        result
    }
    fn stop(&mut self) {
        if let Some((exit, worker)) = self.worker.take() {
            let _ = exit.send(());
            let _ = worker.join();
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop()
    }
}
