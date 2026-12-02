//! DXGI Desktop Duplication of the primary output.

use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

use crate::{CaptureError, CaptureOptions, Frame, PixelOrder, Result};

fn no_output(e: windows::core::Error) -> CaptureError {
    CaptureError::NoOutput(e.to_string())
}

fn failed(e: windows::core::Error) -> CaptureError {
    CaptureError::Failed(e.to_string())
}

/// Grabs one frame of output 0 on adapter 0 (the primary monitor on a normal desktop), scaling
/// straight from the mapped staging copy so no full-size buffer is allocated on the CPU.
pub fn capture_primary(opts: &CaptureOptions) -> Result<Frame> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(no_output)?;
        let adapter: IDXGIAdapter1 = factory.EnumAdapters1(0).map_err(no_output)?;
        let output = adapter.EnumOutputs(0).map_err(no_output)?;
        let output1: IDXGIOutput1 = output.cast().map_err(failed)?;

        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(failed)?;
        let device = device.ok_or_else(|| CaptureError::Failed("no D3D11 device".into()))?;
        let context = context.ok_or_else(|| CaptureError::Failed("no D3D11 context".into()))?;
        let dxgi_device: IDXGIDevice = device.cast().map_err(failed)?;

        let dup: IDXGIOutputDuplication =
            output1.DuplicateOutput(&dxgi_device).map_err(no_output)?;

        // The first frame can be empty (no desktop update yet); try a few times.
        let mut resource: Option<IDXGIResource> = None;
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut got = false;
        for _ in 0..5 {
            match dup.AcquireNextFrame(200, &mut info, &mut resource) {
                Ok(()) => {
                    if info.LastPresentTime != 0 || info.AccumulatedFrames > 0 {
                        got = true;
                        break;
                    }
                    dup.ReleaseFrame().map_err(failed)?;
                }
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                Err(e) => return Err(failed(e)),
            }
        }
        if !got {
            return Err(CaptureError::Failed("no desktop frame arrived".into()));
        }
        let result = (|| {
            let tex: ID3D11Texture2D = resource
                .as_ref()
                .ok_or_else(|| CaptureError::Failed("no frame resource".into()))?
                .cast()
                .map_err(failed)?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            desc.MiscFlags = 0;
            let mut staging: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut staging))
                .map_err(failed)?;
            let staging =
                staging.ok_or_else(|| CaptureError::Failed("no staging texture".into()))?;
            context.CopyResource(&staging, &tex);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(failed)?;
            let stride = mapped.RowPitch as usize;
            let len = stride * desc.Height as usize;
            let src = std::slice::from_raw_parts(mapped.pData as *const u8, len);
            let frame = Frame::from_strided(
                src,
                stride,
                desc.Width,
                desc.Height,
                PixelOrder::Bgra,
                opts.target_width,
            );
            context.Unmap(&staging, 0);
            frame
        })();
        let _ = dup.ReleaseFrame();
        result
    }
}
