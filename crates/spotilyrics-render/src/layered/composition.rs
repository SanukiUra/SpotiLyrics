//! A single desktop target with two independently composited siblings.
//! The system samples behind the HWND. Only the upper visual receives the
//! premultiplied lyric pixels, so changing blur can never tint the text.
use super::gaussian;
use windows::{
    Foundation::{Numerics::Vector2, Size},
    Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat},
    System::{DispatcherQueue, DispatcherQueueController},
    UI::{
        Composition::{
            CompositionEffectBrush, Compositor, Desktop::DesktopWindowTarget, SpriteVisual,
        },
        ViewManagement::UISettings,
    },
    Win32::{
        Foundation::{E_FAIL, HWND, POINT, SIZE},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::{
                D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
                ID3D11DeviceContext, ID3D11Texture2D,
            },
            Dxgi::IDXGISurface,
        },
        System::WinRT::{
            Composition::{
                ICompositionDrawingSurfaceInterop, ICompositorDesktopInterop, ICompositorInterop,
            },
            CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
            DispatcherQueueOptions,
        },
    },
    core::{Interface, Result, h},
};

pub(super) struct Composition {
    target: DesktopWindowTarget,
    text: ICompositionDrawingSurfaceInterop,
    context: ID3D11DeviceContext,
    size: SIZE,
    backdrop: SpriteVisual,
    brush: CompositionEffectBrush,
    settings: UISettings,
    radius: f32,
    _compositor: Compositor,
    _queue: Option<DispatcherQueueController>,
}

impl Composition {
    pub fn new(hwnd: HWND, w: u32, h: u32) -> Result<Self> {
        let size = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        // SAFETY: all UI objects and the HWND belong to winit's event
        // thread. A dispatcher is installed only if the host has none.
        let (queue, device, context) = unsafe {
            let queue = if DispatcherQueue::GetForCurrentThread().is_ok() {
                None
            } else {
                Some(CreateDispatcherQueueController(DispatcherQueueOptions {
                    dwSize: size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_STA,
                })?)
            };
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            (queue, device.ok_or(E_FAIL)?, context.ok_or(E_FAIL)?)
        };
        let compositor = Compositor::new()?;
        let settings = UISettings::new()?;
        let root = compositor.CreateContainerVisual()?;
        let backdrop = compositor.CreateSpriteVisual()?;
        let lyrics = compositor.CreateSpriteVisual()?;
        let fill = Vector2 { X: 1., Y: 1. };
        root.SetRelativeSizeAdjustment(fill)?;
        backdrop.SetRelativeSizeAdjustment(fill)?;
        lyrics.SetRelativeSizeAdjustment(fill)?;
        backdrop.SetIsVisible(false)?;
        let brush = gaussian::brush(&compositor)?;
        backdrop.SetBrush(&brush)?;
        // SAFETY: this device is owned by our thread. The compositor keeps
        // a strong reference while its drawing surface is in use.
        let graphics = unsafe {
            compositor
                .cast::<ICompositorInterop>()?
                .CreateGraphicsDevice(&device)?
        };
        let surface = graphics.CreateDrawingSurface(
            Size {
                Width: w as f32,
                Height: h as f32,
            },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        lyrics.SetBrush(&compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
        let text = surface.cast()?;
        root.Children()?.InsertAtBottom(&backdrop)?;
        root.Children()?.InsertAtTop(&lyrics)?;
        // SAFETY: the renderer holds the native window through target teardown.
        let target = unsafe {
            compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(hwnd, false)?
        };
        target.SetRoot(&root)?;
        Ok(Self {
            target,
            text,
            context,
            size,
            backdrop,
            brush,
            settings,
            radius: 0.,
            _compositor: compositor,
            _queue: queue,
        })
    }

    pub fn blur(&mut self, radius: f32) -> Result<bool> {
        let enabled = self.settings.AdvancedEffectsEnabled().unwrap_or(false);
        let radius = if enabled { radius.clamp(0., 250.) } else { 0. };
        if self.radius != radius {
            if radius > 0. {
                self.brush
                    .Properties()?
                    .InsertScalar(h!("Blur.Amount"), radius)?;
            }
            self.backdrop.SetIsVisible(radius > 0.)?;
            self.radius = radius;
        }
        Ok(enabled)
    }

    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        let size = SIZE {
            cx: w as i32,
            cy: h as i32,
        };
        // SAFETY: no BeginDraw is outstanding between presentations.
        unsafe {
            self.text.Resize(size)?;
        }
        self.size = size;
        Ok(())
    }

    pub fn show(&mut self, source: &[u8], stride: u32) -> Result<()> {
        let (w, h) = (self.size.cx as u32, self.size.cy as u32);
        if stride < w * 4 || source.len() < stride as usize * h as usize {
            return Err(E_FAIL.into());
        }
        // SAFETY: a full-surface draw returns a writable atlas region and
        // its origin. UpdateSubresource copies the validated source before
        // returning. Every successful BeginDraw is paired with EndDraw.
        unsafe {
            let mut offset = POINT::default();
            let dest: IDXGISurface = self.text.BeginDraw(None, &mut offset)?;
            let result = dest.cast::<ID3D11Texture2D>().map(|texture| {
                let x = offset.x as u32;
                let y = offset.y as u32;
                let region = D3D11_BOX {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                    front: 0,
                    back: 1,
                };
                self.context.UpdateSubresource(
                    &texture,
                    0,
                    Some(&region),
                    source.as_ptr().cast(),
                    stride,
                    0,
                );
            });
            self.text.EndDraw()?;
            result
        }
    }
}
impl Drop for Composition {
    fn drop(&mut self) {
        let _ = self.target.Close();
    }
}
