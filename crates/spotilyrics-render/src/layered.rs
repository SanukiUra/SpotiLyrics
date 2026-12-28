//! Win32 HWND swapchains can discard alpha. Send the same premultiplied
//! lyric pixels to Windows Composition or a transparent layered bitmap.
//! Only the app's own small texture is transferred from the shared GPU.
mod composition;
mod gaussian;
use crate::draw;
use std::{
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};
use wgpu as g;
use windows::Win32::{
    Foundation::{COLORREF, HWND, POINT, SIZE},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush,
        HBITMAP, HDC, HGDIOBJ, SelectObject,
    },
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, SetWindowLongPtrW, ULW_ALPHA, UpdateLayeredWindow,
        WS_EX_LAYERED,
    },
};

const FORMAT: g::TextureFormat = g::TextureFormat::Bgra8Unorm;

fn ensure_layered(hwnd: HWND) -> Result<(), String> {
    // SAFETY: the calling code holds a WindowHandle on the GUI thread.
    // winit may replace the style during a pointer pass-through change.
    // Keep every flag it set and restore just the required layered bit.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let layered = WS_EX_LAYERED.0 as isize;
        if style & layered == 0 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | layered);
            if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & layered == 0 {
                return Err("WS_EX_LAYERED is unavailable".into());
            }
        }
    }
    Ok(())
}

struct Bitmap {
    dc: HDC,
    image: HBITMAP,
    previous: HGDIOBJ,
    bits: NonNull<u8>,
    size: SIZE,
}

impl Bitmap {
    fn new(w: u32, h: u32) -> Result<Self, String> {
        let size = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                // A top-down 32-bit DIB has exactly width*4 bytes per row.
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = std::ptr::null_mut();
        // SAFETY: BITMAPINFO is initialized, the dimensions were checked
        // against GPU limits and Windows allocates storage for the image.
        unsafe {
            let image = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut data, None, 0)
                .map_err(|e| format!("CreateDIBSection: {e}"))?;
            let Some(bits) = NonNull::new(data.cast::<u8>()) else {
                let _ = DeleteObject(image);
                return Err("No layered window bitmap".into());
            };
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                let _ = DeleteObject(image);
                return Err("CreateCompatibleDC failed".into());
            }
            let previous = SelectObject(dc, image);
            if previous.is_invalid() {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(image);
                return Err("SelectObject failed".into());
            }
            Ok(Self {
                dc,
                image,
                previous,
                bits,
                size,
            })
        }
    }

    fn show(&mut self, hwnd: HWND, source: &[u8], stride: usize) -> Result<(), String> {
        let row = self.size.cx as usize * 4;
        let rows = self.size.cy as usize;
        if stride < row || source.len() < stride * rows {
            return Err("Incomplete layered window frame".into());
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: the owning window is retained by Layered on the GUI
        // thread. The selected DIB stays alive and is never resized in
        // place. Flush pending GDI reads before writing to its storage.
        unsafe {
            let _ = GdiFlush();
            let dest = std::slice::from_raw_parts_mut(self.bits.as_ptr(), row * rows);
            for (out, input) in dest.chunks_exact_mut(row).zip(source.chunks_exact(stride)) {
                out.copy_from_slice(&input[..row]);
            }
            ensure_layered(hwnd)?;
            UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&self.size),
                self.dc,
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow: {e}"))
        }
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: restore the original bitmap before disposing ours. The DC
        // and DIB were created together and are owned by this instance.
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.image);
            let _ = DeleteDC(self.dc);
        }
    }
}

struct Pending {
    slot: usize,
    submission: g::SubmissionIndex,
}

// The caller releases any superseded transfer after the GPU fence.
fn for_presentation<T>(pending: &mut Option<T>, next: T, continuous: bool) -> Option<T> {
    if continuous {
        pending.replace(next)
    } else {
        Some(next)
    }
}

struct Frames {
    view: g::TextureView,
    texture: g::Texture,
    buffers: [g::Buffer; 2],
    ready: [Arc<AtomicU8>; 2],
    pending: Option<Pending>,
    stride: u32,
}

impl Frames {
    fn new(device: &g::Device, w: u32, h: u32) -> Result<Self, String> {
        let stride = (w * 4).next_multiple_of(g::COPY_BYTES_PER_ROW_ALIGNMENT);
        let size = u64::from(stride) * u64::from(h);
        if size > device.limits().max_buffer_size {
            return Err("Layered window exceeds the GPU transfer limit".to_owned());
        }
        let texture = draw::texture(
            device,
            "Desktop lyrics BGRA",
            w,
            h,
            FORMAT,
            g::TextureUsages::RENDER_ATTACHMENT | g::TextureUsages::COPY_SRC,
        );
        let view = texture.create_view(&Default::default());
        let buffers = std::array::from_fn(|_| {
            device.create_buffer(&g::BufferDescriptor {
                label: Some("Desktop lyrics transfer"),
                size,
                usage: g::BufferUsages::COPY_DST | g::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        Ok(Self {
            view,
            texture,
            buffers,
            ready: Default::default(),
            pending: None,
            stride,
        })
    }
}

enum Presenter {
    Composite(composition::Composition),
    Bitmap(Bitmap),
}
pub(super) struct Layered {
    presenter: Presenter,
    frames: Frames,
    window: Box<dyn g::WindowHandle>,
}

impl Layered {
    pub fn new(
        target: g::SurfaceTarget<'static>,
        device: &g::Device,
        w: u32,
        h: u32,
    ) -> Result<Self, String> {
        let g::SurfaceTarget::Window(window) = target else {
            return Err("Desktop lyrics require a Win32 window".into());
        };
        let handle = window.window_handle().map_err(|e| e.to_string())?;
        let g::rwh::RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return Err("Missing HWND for desktop lyrics".into());
        };
        let hwnd = HWND(raw.hwnd.get() as *mut _);
        let frames = Frames::new(device, w, h)?;
        let presenter = match composition::Composition::new(hwnd, w, h) {
            Ok(view) => Presenter::Composite(view),
            Err(error) => {
                eprintln!("Windows Composition unavailable, using transparent lyrics: {error}");
                ensure_layered(hwnd)?;
                Presenter::Bitmap(Bitmap::new(w, h)?)
            }
        };
        Ok(Self {
            frames,
            presenter,
            window,
        })
    }
    pub fn blur(&mut self, pixels: f32) -> bool {
        match &mut self.presenter {
            Presenter::Composite(view) => view.blur(pixels).unwrap_or_else(|error| {
                eprintln!("Backdrop: {error}");
                let _ = view.blur(0.);
                false
            }),
            Presenter::Bitmap(_) => false,
        }
    }
    pub fn config(&self) -> g::SurfaceConfiguration {
        g::SurfaceConfiguration {
            usage: g::TextureUsages::RENDER_ATTACHMENT | g::TextureUsages::COPY_SRC,
            format: FORMAT,
            width: self.frames.texture.width(),
            height: self.frames.texture.height(),
            present_mode: g::PresentMode::Fifo,
            desired_maximum_frame_latency: 1,
            alpha_mode: g::CompositeAlphaMode::PreMultiplied,
            view_formats: vec![],
        }
    }
    pub fn resize(&mut self, device: &g::Device, w: u32, h: u32) -> Result<(), String> {
        self.frames = Frames::new(device, w, h)?;
        match &mut self.presenter {
            Presenter::Composite(view) => view.resize(w, h).map_err(|e| e.to_string())?,
            Presenter::Bitmap(bitmap) => *bitmap = Bitmap::new(w, h)?,
        }
        Ok(())
    }
    pub fn view(&self) -> g::TextureView {
        self.frames.view.clone()
    }
    pub fn present(
        &mut self,
        device: &g::Device,
        queue: &g::Queue,
        mut encoder: g::CommandEncoder,
        continuous: bool,
        pre_present: impl FnOnce(),
    ) -> Result<bool, String> {
        let handle = self.window.window_handle().map_err(|e| e.to_string())?;
        let g::rwh::RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return Err("Missing HWND for desktop lyrics".into());
        };
        let hwnd = HWND(raw.hwnd.get() as *mut _);
        let f = &mut self.frames;
        let slot = f.pending.as_ref().map_or(0, |p| 1 - p.slot);
        encoder.copy_texture_to_buffer(
            f.texture.as_image_copy(),
            g::TexelCopyBufferInfo {
                buffer: &f.buffers[slot],
                layout: g::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(f.stride),
                    rows_per_image: None,
                },
            },
            f.texture.size(),
        );
        let submission = queue.submit([encoder.finish()]);
        let ready = f.ready[slot].clone();
        ready.store(0, Ordering::Relaxed);
        f.buffers[slot].map_async(g::MapMode::Read, .., move |r| {
            ready.store(if r.is_ok() { 1 } else { 2 }, Ordering::Release);
        });
        let next = Pending { slot, submission };
        // While playing, overlap the preceding transfer with this frame.
        // While paused a settings edit may be the last frame for minutes.
        // Display it now, even if another frame was in flight when paused.
        let Some(current) = for_presentation(&mut f.pending, next, continuous) else {
            return Ok(false);
        };
        device
            .poll(g::PollType::WaitForSubmissionIndex(current.submission))
            .map_err(|e| e.to_string())?;
        if !continuous && let Some(old) = f.pending.take() {
            f.buffers[old.slot].unmap();
        }
        if f.ready[current.slot].load(Ordering::Acquire) != 1 {
            return Err("Desktop lyrics GPU readback failed".into());
        }
        let buffer = &f.buffers[current.slot];
        pre_present();
        let result = {
            let bytes = buffer.get_mapped_range(..);
            match &mut self.presenter {
                Presenter::Composite(view) => {
                    view.show(&bytes, f.stride).map_err(|e| e.to_string())
                }
                Presenter::Bitmap(bitmap) => bitmap.show(hwnd, &bytes, f.stride as usize),
            }
        };
        buffer.unmap();
        result.map(|()| true)
    }
}

#[cfg(test)]
mod tests {
    use super::for_presentation;

    #[test]
    fn overlay_alpha_edits_while_paused_present_the_latest_frame() {
        let mut pending = None;
        assert_eq!(for_presentation(&mut pending, "play", true), None);
        assert_eq!(for_presentation(&mut pending, "next", true), Some("play"));
        assert_eq!(
            for_presentation(&mut pending, "pause", false),
            Some("pause")
        );
        assert_eq!(pending.take(), Some("next"));
        assert_eq!(
            for_presentation(&mut pending, "recolor", false),
            Some("recolor")
        );
        assert!(pending.is_none());
        assert_eq!(for_presentation(&mut pending, "resume", true), None);
    }
}
