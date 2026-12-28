//! Describe one native Direct2D Gaussian effect to Windows.UI.Composition.
//! The input remains a compositor brush. The app cannot read desktop pixels.
use windows::{
    Foundation::{Collections::IIterable, IPropertyValue, PropertyValue},
    Graphics::Effects::{
        IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl,
    },
    UI::Composition::{CompositionEffectBrush, CompositionEffectSourceParameter, Compositor},
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL, E_POINTER},
        Graphics::Direct2D::{
            CLSID_D2D1GaussianBlur, Common::D2D1_BORDER_MODE_HARD,
            D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED,
        },
        System::WinRT::Graphics::Direct2D::{
            GRAPHICS_EFFECT_PROPERTY_MAPPING, GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT,
            IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
        },
    },
    core::{GUID, HSTRING, Interface, PCWSTR, Result, h, implement, w},
};

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Gaussian {
    source: IGraphicsEffectSource,
}

impl IGraphicsEffectSource_Impl for Gaussian_Impl {}

#[allow(non_snake_case)]
impl IGraphicsEffect_Impl for Gaussian_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(h!("Blur").clone())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

#[allow(non_snake_case)]
impl IGraphicsEffectD2D1Interop_Impl for Gaussian_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1GaussianBlur)
    }
    fn GetNamedPropertyMapping(
        &self,
        name: &PCWSTR,
        index: *mut u32,
        mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING,
    ) -> Result<()> {
        if name.is_null() || index.is_null() || mapping.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: the compositor lends a null-terminated property name and
        // two writable output parameters for the duration of this call.
        unsafe {
            if name.as_wide() != w!("Amount").as_wide() {
                return Err(E_INVALIDARG.into());
            }
            index.write(0);
            mapping.write(GRAPHICS_EFFECT_PROPERTY_MAPPING_DIRECT);
        }
        Ok(())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match index {
            0 => PropertyValue::CreateSingle(0.)?,
            1 => PropertyValue::CreateUInt32(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32)?,
            2 => PropertyValue::CreateUInt32(D2D1_BORDER_MODE_HARD.0 as u32)?,
            _ => return Err(E_INVALIDARG.into()),
        }
        .cast()
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 0 {
            Ok(self.source.clone())
        } else {
            Err(E_INVALIDARG.into())
        }
    }
}

pub(super) fn brush(compositor: &Compositor) -> Result<CompositionEffectBrush> {
    let effect: IGraphicsEffect = Gaussian {
        source: CompositionEffectSourceParameter::Create(h!("Desktop"))?.cast()?,
    }
    .into();
    let properties = IIterable::<HSTRING>::try_from(vec![h!("Blur.Amount").clone()])?;
    let brush = compositor
        .CreateEffectFactoryWithProperties(&effect, &properties)?
        .CreateBrush()?;
    // The bottom visual of this non-redirected HWND samples the desktop.
    // A HostBackdropBrush has a separate system material and can substitute
    // solid black on a non-activating overlay.
    brush.SetSourceParameter(h!("Desktop"), &compositor.CreateBackdropBrush()?)?;
    Ok(brush)
}
