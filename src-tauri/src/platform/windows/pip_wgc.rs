use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::{w, HSTRING, Interface, PCSTR};
use windows::Foundation::Metadata::ApiInformation;
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_DRIVER_TYPE_HARDWARE, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader, D3D11_COMPARISON_NEVER, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_CREATE_FACTORY_FLAGS,
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, LoadCursorW, PostMessageW, RegisterClassW,
    SetWindowPos, ShowWindow, HWND_TOP, IDC_ARROW, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNA, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_DISABLED,
};

use crate::platform::traits::PipCapabilities;

const HLSL_SHADER: &str = r#"
struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.uv = uv;
    o.pos = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    return o;
}

Texture2D tex : register(t0);
SamplerState samp : register(s0);

float4 PSMain(VSOut i) : SV_Target {
    return float4(tex.Sample(samp, i.uv).rgb, 1.0);
}
"#;

/// Recommended capture engine for a given process name.
/// Browsers use hardware-accelerated MPO video planes that appear black in DWM thumbnails,
/// and Windows File Explorer (`explorer.exe`) stops painting `DirectUIHWND` when moved
/// off-screen for DWM hidden mode (rendering a blank white client area). WGC + Mode D
/// keeps them on-screen at alpha=1 and captures the real composited frame live.
pub fn recommended_engine_for_process(process_name: &str) -> &'static str {
    let lower = process_name.to_lowercase();
    for needle in [
        "opera",
        "chrome",
        "msedge",
        "edge",
        "firefox",
        "brave",
        "vivaldi",
        "arc",
        "explorer",
        "notepad",
    ] {
        if lower.contains(needle) {
            return "wgc";
        }
    }
    "dwm"
}

pub fn probe_capabilities() -> PipCapabilities {
    let wgc_supported = GraphicsCaptureSession::IsSupported().unwrap_or(false);
    let class_name = HSTRING::from("Windows.Graphics.Capture.GraphicsCaptureSession");
    let prop_name = HSTRING::from("IsBorderRequired");
    let wgc_borderless_supported =
        ApiInformation::IsPropertyPresent(&class_name, &prop_name).unwrap_or(false);

    let notes = if wgc_borderless_supported {
        "Auto selects WGC for browsers (live composited video via D3D11 shader) and DWM for native/code apps. Win11 borderless WGC is supported.".to_string()
    } else {
        "Auto selects WGC for browsers (live composited video via D3D11 shader; yellow border on Win10) and DWM for native/code apps (zero border).".to_string()
    };

    PipCapabilities {
        platform: "windows".to_string(),
        primary_engine: "auto".to_string(),
        dwm_available: true,
        wgc_supported,
        wgc_borderless_supported,
        notes,
    }
}

unsafe fn compile_shader(entry: &[u8], target: &[u8]) -> Result<ID3DBlob, String> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let src = HLSL_SHADER.as_bytes();
    let res = D3DCompile(
        src.as_ptr() as *const c_void,
        src.len(),
        None,
        None,
        None,
        PCSTR(entry.as_ptr()),
        PCSTR(target.as_ptr()),
        0,
        0,
        &mut code,
        Some(&mut errors),
    );
    if res.is_err() {
        let msg = errors
            .map(|e| {
                let ptr = e.GetBufferPointer() as *const u8;
                let len = e.GetBufferSize();
                String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
            })
            .unwrap_or_else(|| "Unknown HLSL compile error".to_string());
        return Err(msg);
    }
    code.ok_or_else(|| "D3DCompile returned null blob".to_string())
}

unsafe fn create_blit_pipeline(
    device: &ID3D11Device,
) -> Result<(ID3D11VertexShader, ID3D11PixelShader, ID3D11SamplerState), String> {
    let vs_blob = compile_shader(b"VSMain\0", b"vs_4_0\0")?;
    let ps_blob = compile_shader(b"PSMain\0", b"ps_4_0\0")?;

    let vs_slice = std::slice::from_raw_parts(
        vs_blob.GetBufferPointer() as *const u8,
        vs_blob.GetBufferSize(),
    );
    let ps_slice = std::slice::from_raw_parts(
        ps_blob.GetBufferPointer() as *const u8,
        ps_blob.GetBufferSize(),
    );

    let mut vs: Option<ID3D11VertexShader> = None;
    device
        .CreateVertexShader(vs_slice, None, Some(&mut vs))
        .map_err(|e| format!("CreateVertexShader failed: {}", e))?;

    let mut ps: Option<ID3D11PixelShader> = None;
    device
        .CreatePixelShader(ps_slice, None, Some(&mut ps))
        .map_err(|e| format!("CreatePixelShader failed: {}", e))?;

    let samp_desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    let mut sampler: Option<ID3D11SamplerState> = None;
    device
        .CreateSamplerState(&samp_desc, Some(&mut sampler))
        .map_err(|e| format!("CreateSamplerState failed: {}", e))?;

    Ok((vs.unwrap(), ps.unwrap(), sampler.unwrap()))
}

unsafe fn create_backbuffer_rtv(
    device: &ID3D11Device,
    swap_chain: &IDXGISwapChain1,
) -> Option<ID3D11RenderTargetView> {
    let backbuffer: ID3D11Texture2D = swap_chain.GetBuffer(0).ok()?;
    let mut rtv: Option<ID3D11RenderTargetView> = None;
    device
        .CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))
        .ok()?;
    rtv
}

pub struct WgcRenderer {
    // Field declaration order controls Rust drop order: tear down WGC/WinRT first,
    // then RTV/swap-chain/shaders, then D3D11 context, and D3D11 device last.
    session: GraphicsCaptureSession,
    frame_pool: Direct3D11CaptureFramePool,
    _item: GraphicsCaptureItem,
    winrt_device: IDirect3DDevice,
    rtv: Option<ID3D11RenderTargetView>,
    swap_chain: IDXGISwapChain1,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    d3d_context: ID3D11DeviceContext,
    d3d_device: ID3D11Device,
    child_hwnd: HWND,
    frame_event_token: EventRegistrationToken,
    frame_pending: Arc<AtomicBool>,
    src_size: SizeInt32,
    dst_size: (u32, u32),
}

impl WgcRenderer {
    pub fn new(
        parent_hwnd: HWND,
        source_hwnd: HWND,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        frame_msg: u32,
    ) -> Result<Self, String> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err("Windows Graphics Capture is not supported on this system.".to_string());
        }

        let dst_w = width.max(16) as u32;
        let dst_h = height.max(16) as u32;

        unsafe {
            unsafe extern "system" fn surface_wnd_proc(
                hwnd: HWND,
                msg: u32,
                wparam: WPARAM,
                lparam: LPARAM,
            ) -> LRESULT {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            let hinstance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class_name = w!("KoDeskWgcSurface");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(surface_wnd_proc),
                hInstance: hinstance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            // WS_DISABLED ensures clicks/drags/double-clicks pass straight through to the parent PiP HWND.
            // Keep hidden until the first frame is presented so users never see an uninitialized surface.
            let child_hwnd = CreateWindowExW(
                Default::default(),
                class_name,
                w!("KoDesk WGC Surface"),
                WS_CHILD | WS_CLIPSIBLINGS | WS_DISABLED,
                x,
                y,
                dst_w as i32,
                dst_h as i32,
                parent_hwnd,
                None,
                hinstance,
                None,
            )
            .map_err(|e| format!("Failed to create WGC child surface: {}", e))?;

            let mut d3d_device: Option<ID3D11Device> = None;
            let mut d3d_context: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                Some(&mut d3d_context),
            )
            .map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                format!("D3D11CreateDevice failed: {}", e)
            })?;

            let d3d_device = d3d_device.unwrap();
            let d3d_context = d3d_context.unwrap();

            // Required for WGC CreateFreeThreaded to avoid concurrent D3D11 context stalls.
            if let Ok(mt) = d3d_device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }

            let (vs, ps, sampler) = create_blit_pipeline(&d3d_device).map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                e
            })?;

            let dxgi_device: IDXGIDevice = d3d_device.cast().map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                e.to_string()
            })?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                format!("CreateDXGIFactory2 failed: {}", e)
            })?;

            let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: dst_w,
                Height: dst_h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 3,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let swap_chain = factory
                .CreateSwapChainForHwnd(&d3d_device, child_hwnd, &sc_desc, None, None)
                .map_err(|e| {
                    let _ = DestroyWindow(child_hwnd);
                    format!("CreateSwapChainForHwnd failed: {}", e)
                })?;

            let rtv = create_backbuffer_rtv(&d3d_device, &swap_chain);

            let inspectable = CreateDirect3D11DeviceFromDXGIDevice(&dxgi_device).map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                format!("CreateDirect3D11DeviceFromDXGIDevice failed: {}", e)
            })?;
            let winrt_device: IDirect3DDevice = inspectable.cast().map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                e.to_string()
            })?;

            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
                .map_err(|e| {
                    let _ = DestroyWindow(child_hwnd);
                    format!("IGraphicsCaptureItemInterop unavailable: {}", e)
                })?;
            let item: GraphicsCaptureItem = interop.CreateForWindow(source_hwnd).map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                format!("WGC CreateForWindow failed: {}", e)
            })?;

            let src_size = item.Size().map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                e.to_string()
            })?;

            let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                3,
                SizeInt32 {
                    Width: src_size.Width.max(16),
                    Height: src_size.Height.max(16),
                },
            )
            .map_err(|e| {
                let _ = DestroyWindow(child_hwnd);
                format!("CreateFreeThreaded failed: {}", e)
            })?;

            let session = frame_pool.CreateCaptureSession(&item).map_err(|e| {
                let _ = frame_pool.Close();
                let _ = DestroyWindow(child_hwnd);
                format!("CreateCaptureSession failed: {}", e)
            })?;

            // Disable yellow capture border on Win11 21H2+ when supported
            let class_str = HSTRING::from("Windows.Graphics.Capture.GraphicsCaptureSession");
            let prop_str = HSTRING::from("IsBorderRequired");
            if ApiInformation::IsPropertyPresent(&class_str, &prop_str).unwrap_or(false) {
                let _ = session.SetIsBorderRequired(false);
            }

            // Hide mouse cursor inside captured PiP frames (Win10 2004+ / Win11)
            let cursor_prop = HSTRING::from("IsCursorCaptureEnabled");
            if ApiInformation::IsPropertyPresent(&class_str, &cursor_prop).unwrap_or(false) {
                let _ = session.SetIsCursorCaptureEnabled(false);
            }

            let parent_raw = parent_hwnd.0 as isize;
            let frame_pending = Arc::new(AtomicBool::new(false));
            let pending_for_cb = frame_pending.clone();
            let handler = TypedEventHandler::new(
                move |_pool: &Option<Direct3D11CaptureFramePool>, _args: &Option<windows::core::IInspectable>| {
                    // Coalesce burst FrameArrived signals so the Win32 message queue never floods.
                    if pending_for_cb
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                    {
                        let target = HWND(parent_raw as *mut c_void);
                        let _ = PostMessageW(target, frame_msg, WPARAM(0), LPARAM(0));
                    }
                    Ok(())
                },
            );
            let frame_event_token = frame_pool.FrameArrived(&handler).map_err(|e| {
                let _ = session.Close();
                let _ = frame_pool.Close();
                let _ = DestroyWindow(child_hwnd);
                e.to_string()
            })?;

            session.StartCapture().map_err(|e| {
                let _ = frame_pool.RemoveFrameArrived(frame_event_token);
                let _ = session.Close();
                let _ = frame_pool.Close();
                let _ = DestroyWindow(child_hwnd);
                format!("StartCapture failed: {}", e)
            })?;

            Ok(Self {
                child_hwnd,
                d3d_device,
                d3d_context,
                swap_chain,
                rtv,
                vs,
                ps,
                sampler,
                winrt_device,
                frame_pool,
                session,
                _item: item,
                frame_event_token,
                frame_pending,
                src_size,
                dst_size: (dst_w, dst_h),
            })
        }
    }

    pub fn source_size(&self) -> (i32, i32) {
        (self.src_size.Width, self.src_size.Height)
    }

    pub fn child_hwnd(&self) -> HWND {
        self.child_hwnd
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe {
            let _ = ShowWindow(self.child_hwnd, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }

    pub fn resize(&mut self, x: i32, y: i32, width: i32, height: i32) {
        let new_w = width.max(16) as u32;
        let new_h = height.max(16) as u32;
        unsafe {
            let _ = SetWindowPos(
                self.child_hwnd,
                HWND_TOP,
                x,
                y,
                new_w as i32,
                new_h as i32,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        if (new_w, new_h) != self.dst_size {
            self.dst_size = (new_w, new_h);
            // Release RTV before ResizeBuffers
            self.rtv = None;
            unsafe {
                let _ = self.swap_chain.ResizeBuffers(
                    0,
                    new_w,
                    new_h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                );
                self.rtv = create_backbuffer_rtv(&self.d3d_device, &self.swap_chain);
            }
        }
    }

    /// Drain and close all queued frames without presenting (used when hidden/minimized
    /// so the WGC frame pool never fills up and stops firing FrameArrived).
    pub fn drain_without_present(&mut self) {
        self.frame_pending.store(false, Ordering::Release);
        while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
            let _ = frame.Close();
        }
    }

    pub fn present_latest_frame(&mut self) -> Option<Option<(i32, i32)>> {
        self.frame_pending.store(false, Ordering::Release);
        // Drain queued frames so the 3-frame pool never stalls; keep only the newest frame.
        let mut latest = self.frame_pool.TryGetNextFrame().ok()?;
        while let Ok(next) = self.frame_pool.TryGetNextFrame() {
            let _ = latest.Close();
            latest = next;
        }
        let frame = latest;
        let content_size = frame.ContentSize().ok()?;
        let mut resized_src = None;

        if content_size.Width > 0
            && content_size.Height > 0
            && (content_size.Width != self.src_size.Width
                || content_size.Height != self.src_size.Height)
        {
            self.src_size = content_size;
            let _ = self.frame_pool.Recreate(
                &self.winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                3,
                content_size,
            );
            resized_src = Some((content_size.Width, content_size.Height));
        }

        let surface = frame.Surface().ok()?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().ok()?;
        let src_tex: ID3D11Texture2D = unsafe { access.GetInterface().ok()? };

        unsafe {
            self.blit_with_shader(&src_tex);
            // Non-blocking DXGI_PRESENT_DO_NOT_WAIT keeps the Win32 UI loop responsive.
            let _ = self.swap_chain.Present(0, DXGI_PRESENT(0x0000_0008));
        }
        let _ = frame.Close();
        Some(resized_src)
    }

    unsafe fn blit_with_shader(&mut self, src_tex: &ID3D11Texture2D) {
        if self.rtv.is_none() {
            self.rtv = create_backbuffer_rtv(&self.d3d_device, &self.swap_chain);
        }
        let Some(ref rtv) = self.rtv else {
            return;
        };

        let mut srv: Option<ID3D11ShaderResourceView> = None;
        if self
            .d3d_device
            .CreateShaderResourceView(src_tex, None, Some(&mut srv))
            .is_err()
        {
            return;
        }
        let Some(srv) = srv else {
            return;
        };

        let (dst_w, dst_h) = self.dst_size;
        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: dst_w as f32,
            Height: dst_h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        let ctx = &self.d3d_context;
        ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
        ctx.RSSetViewports(Some(&[viewport]));
        ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx.IASetInputLayout(None);
        ctx.VSSetShader(&self.vs, None);
        ctx.PSSetShader(&self.ps, None);
        ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        ctx.PSSetShaderResources(0, Some(&[Some(srv)]));
        ctx.Draw(3, 0);
        // Unbind SRV so WGC can reuse its frame pool texture immediately.
        ctx.PSSetShaderResources(0, Some(&[None]));
    }
}

impl Drop for WgcRenderer {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.RemoveFrameArrived(self.frame_event_token);
        let _ = self.frame_pool.Close();
        self.rtv = None;
        unsafe {
            let _ = DestroyWindow(self.child_hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_wgc_for_browsers_and_dwm_for_native_apps() {
        assert_eq!(recommended_engine_for_process("opera.exe"), "wgc");
        assert_eq!(recommended_engine_for_process("chrome.exe"), "wgc");
        assert_eq!(recommended_engine_for_process("msedge.exe"), "wgc");
        assert_eq!(recommended_engine_for_process("explorer.exe"), "wgc");
        assert_eq!(recommended_engine_for_process("Code.exe"), "dwm");
        assert_eq!(recommended_engine_for_process("WindowsTerminal.exe"), "dwm");
        assert_eq!(recommended_engine_for_process("notepad.exe"), "wgc");
    }

    #[test]
    fn compiles_d3d11_shaders_and_pipeline() {
        unsafe {
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            let hr = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            );
            assert!(hr.is_ok(), "D3D11 hardware device creation failed: {:?}", hr);
            let device = device.unwrap();
            let pipeline = create_blit_pipeline(&device);
            assert!(pipeline.is_ok(), "D3D11 shader pipeline failed: {:?}", pipeline.err());
        }
    }

    unsafe fn read_texture_stats(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
    ) -> Option<(f64, u32, u64)> {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_STAGING,
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        src_tex.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        desc.MiscFlags = 0;

        let mut staging: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&desc, None, Some(&mut staging)).ok()?;
        let staging = staging?;
        context.CopyResource(&staging, src_tex);

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .ok()?;

        let w = desc.Width as usize;
        let h = desc.Height as usize;
        let pitch = mapped.RowPitch as usize;
        let base = mapped.pData as *const u8;

        let mut luma_sum = 0.0f64;
        let mut non_black = 0u32;
        let mut count = 0u32;
        let mut hash = 1469598103934665603u64;

        // Sample a 12×12 interior grid (avoiding window borders/titlebar)
        for gy in 0..12usize {
            let y = (h * (gy + 3)) / 16;
            if y >= h {
                continue;
            }
            for gx in 0..12usize {
                let x = (w * (gx + 2)) / 16;
                if x >= w {
                    continue;
                }
                let px = base.add(y * pitch + x * 4);
                let b = *px as f64;
                let g = *px.add(1) as f64;
                let r = *px.add(2) as f64;
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                luma_sum += luma;
                if r > 15.0 || g > 15.0 || b > 15.0 {
                    non_black += 1;
                }
                // Quantized color bucket hash so minor compression noise doesn't inflate unique frames
                let bucket = (((r as u64 / 32) << 8) | ((g as u64 / 32) << 4) | (b as u64 / 32)) + 1;
                hash = hash.wrapping_mul(1099511628211).wrapping_add(bucket);
                count += 1;
            }
        }
        context.Unmap(&staging, 0);
        if count == 0 {
            return None;
        }
        Some((luma_sum / count as f64, non_black, hash))
    }

    #[test]
    #[ignore = "empirical WGC pixel probe on real msedge.exe"]
    fn wgc_pixel_probe_hiding_strategies() {
        use std::collections::HashSet;
        use std::time::{Duration, Instant};
        use windows::Win32::Foundation::{BOOL, COLORREF, LPARAM, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible,
            SetLayeredWindowAttributes, SetWindowLongW, SetWindowPos, ShowWindowAsync, GWL_EXSTYLE,
            HWND_BOTTOM, HWND_TOP, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SW_MAXIMIZE, SW_SHOWNOACTIVATE, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        };
        use crate::platform::windows::source_lifecycle::{
            compute_offscreen_origin, virtual_screen_bounds, TaskbarController,
        };

        let edge_exe = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
        .expect("msedge.exe not found");

        let profile_dir = std::env::temp_dir().join(format!("kodesk-wgc-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile_dir);
        let _ = std::fs::create_dir_all(&profile_dir);
        let html_path = profile_dir.join("probe.html");
        std::fs::write(
            &html_path,
            r#"<!doctype html><html><body style="margin:0;overflow:hidden"><canvas id="c" width="1280" height="720" style="width:100vw;height:100vh"></canvas><script>
const ctx=document.getElementById('c').getContext('2d');let f=0;
function tick(){ctx.fillStyle=(f%2===0)?'rgb(255,40,40)':'rgb(40,255,40)';ctx.fillRect(0,0,1280,720);ctx.fillStyle='#ffffff';ctx.font='bold 96px sans-serif';ctx.fillText('FRAME '+f,80,200);f++;}
tick();setInterval(tick,120);
</script></body></html>"#,
        )
        .expect("write probe html");
        let url = format!("file:///{}", html_path.display().to_string().replace('\\', "/"));

        let mut child = std::process::Command::new(edge_exe)
            .args([
                "--new-window",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-features=CalculateNativeWinOcclusion",
                "--disable-backgrounding-occluded-windows",
                "--disable-background-timer-throttling",
                "--disable-renderer-backgrounding",
                &format!("--user-data-dir={}", profile_dir.display()),
                &url,
            ])
            .spawn()
            .expect("spawn msedge");
        let root_pid = child.id();

        unsafe {
            struct Search { pid: u32, found: isize }
            unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
                let s = &mut *(lp.0 as *mut Search);
                if !IsWindowVisible(h).as_bool() {
                    return BOOL(1);
                }
                let mut p = 0u32;
                GetWindowThreadProcessId(h, Some(&mut p));
                if p == s.pid {
                    let mut rc = RECT::default();
                    if GetWindowRect(h, &mut rc).is_ok() && (rc.right - rc.left) > 300 && (rc.bottom - rc.top) > 200 {
                        s.found = h.0 as isize;
                        return BOOL(0);
                    }
                }
                BOOL(1)
            }

            let mut edge_raw = 0isize;
            let dl = Instant::now() + Duration::from_secs(10);
            while Instant::now() < dl {
                let mut s = Search { pid: root_pid, found: 0 };
                let _ = EnumWindows(Some(cb), LPARAM(&mut s as *mut Search as isize));
                if s.found != 0 {
                    edge_raw = s.found;
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            assert_ne!(edge_raw, 0, "could not find msedge HWND");
            let edge = HWND(edge_raw as *mut c_void);
            std::thread::sleep(Duration::from_millis(1200)); // let canvas start animating

            let tb = TaskbarController::new().ok();
            let orig_ex = GetWindowLongW(edge, GWL_EXSTYLE);
            let mut orig_rc = RECT::default();
            let _ = GetWindowRect(edge, &mut orig_rc);

            let parent_hinst = GetModuleHandleW(None).unwrap();
            let parent_cls = w!("KoDeskWgcProbeParent");
            unsafe extern "system" fn probe_wnd_proc(
                h: HWND,
                m: u32,
                w: WPARAM,
                l: LPARAM,
            ) -> LRESULT {
                DefWindowProcW(h, m, w, l)
            }
            let wc = WNDCLASSW {
                lpfnWndProc: Some(probe_wnd_proc),
                hInstance: parent_hinst.into(),
                lpszClassName: parent_cls,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let parent = CreateWindowExW(
                Default::default(),
                parent_cls,
                w!("Probe"),
                windows::Win32::UI::WindowsAndMessaging::WS_POPUP,
                0,
                0,
                320,
                200,
                None,
                None,
                parent_hinst,
                None,
            )
            .expect("probe parent");

            let mut renderer = WgcRenderer::new(parent, edge, 0, 0, 320, 200, 0x8001).expect("WgcRenderer::new");

            let sample_mode = |r: &mut WgcRenderer, label: &str| {
                // Drain old frames first
                r.drain_without_present();
                std::thread::sleep(Duration::from_millis(250));
                let mut hashes = HashSet::new();
                let mut frames = 0u32;
                let mut max_luma = 0.0f64;
                let mut max_non_black = 0u32;
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(1200) {
                    if let Ok(frame) = r.frame_pool.TryGetNextFrame() {
                        if let Ok(surface) = frame.Surface() {
                            if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                                if let Ok(tex) = access.GetInterface::<ID3D11Texture2D>() {
                                    if let Some((luma, nb, h)) = read_texture_stats(&r.d3d_device, &r.d3d_context, &tex) {
                                        frames += 1;
                                        if luma > max_luma { max_luma = luma; }
                                        if nb > max_non_black { max_non_black = nb; }
                                        hashes.insert(h);
                                    }
                                }
                            }
                        }
                        let _ = frame.Close();
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                eprintln!(
                    "PROBE | {label:32} | frames={frames:2} | unique_hashes={:2} | max_luma={max_luma:6.1} | max_non_black={max_non_black:3}/144",
                    hashes.len()
                );
            };

            let (vl, vt, vr, vb) = virtual_screen_bounds();

            // Mode A: Normal visible on-screen at HWND_BOTTOM
            let _ = SetWindowPos(edge, HWND_BOTTOM, 100, 100, 960, 600, SWP_NOACTIVATE);
            std::thread::sleep(Duration::from_millis(300));
            sample_mode(&mut renderer, "A: on-screen HWND_BOTTOM");

            // Mode B: 2px right-bezel anchor (current code)
            let (ox, oy) = compute_offscreen_origin(vl, vt, vr - vl, vb - vt);
            let _ = SetWindowPos(edge, HWND_BOTTOM, ox, oy, 960, 600, SWP_NOACTIVATE);
            std::thread::sleep(Duration::from_millis(350));
            sample_mode(&mut renderer, "B: 2px right-bezel (vr-2, 0)");

            // Mode C: Completely off-screen (vr + 128, 0)
            let _ = SetWindowPos(edge, HWND_BOTTOM, vr + 128, 0, 960, 600, SWP_NOACTIVATE);
            std::thread::sleep(Duration::from_millis(350));
            sample_mode(&mut renderer, "C: full off-screen (vr+128, 0)");

            // Mode D: On-screen HWND_BOTTOM + WS_EX_LAYERED (alpha=1) + WS_EX_TRANSPARENT + DeleteTab
            let _ = SetWindowPos(edge, HWND_BOTTOM, 100, 100, 960, 600, SWP_NOACTIVATE);
            let _ = SetWindowLongW(edge, GWL_EXSTYLE, orig_ex | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32);
            let _ = SetLayeredWindowAttributes(edge, COLORREF(0), 1, LWA_ALPHA);
            let _ = SetWindowPos(edge, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
            if let Some(ref t) = tb { let _ = t.delete_tab(edge); }
            std::thread::sleep(Duration::from_millis(350));
            // Sample and assert Mode D delivers real non-black, live-animating frames!
            renderer.drain_without_present();
            std::thread::sleep(Duration::from_millis(250));
            let mut d_hashes = HashSet::new();
            let mut d_frames = 0u32;
            let mut d_max_luma = 0.0f64;
            let mut d_max_nb = 0u32;
            let d_start = Instant::now();
            while d_start.elapsed() < Duration::from_millis(1200) {
                if let Ok(frame) = renderer.frame_pool.TryGetNextFrame() {
                    if let Ok(surface) = frame.Surface() {
                        if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                            if let Ok(tex) = access.GetInterface::<ID3D11Texture2D>() {
                                if let Some((luma, nb, h)) = read_texture_stats(&renderer.d3d_device, &renderer.d3d_context, &tex) {
                                    d_frames += 1;
                                    if luma > d_max_luma { d_max_luma = luma; }
                                    if nb > d_max_nb { d_max_nb = nb; }
                                    d_hashes.insert(h);
                                }
                            }
                        }
                    }
                    let _ = frame.Close();
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            eprintln!(
                "PROBE | D: alpha=1+TRANSP+DeleteTab      | frames={d_frames:2} | unique_hashes={:2} | max_luma={d_max_luma:6.1} | max_non_black={d_max_nb:3}/144",
                d_hashes.len()
            );
            assert!(d_frames >= 5, "Mode D delivered too few WGC frames: {d_frames}");
            assert!(d_max_luma > 20.0, "Mode D WGC frame appears black/dim: max_luma={d_max_luma}");
            assert!(d_max_nb >= 48, "Mode D WGC frame has too few non-black pixels: {d_max_nb}/144");
            assert!(d_hashes.len() >= 2, "Mode D WGC frame appears frozen: unique_hashes={}", d_hashes.len());

            // Mode E: On-screen HWND_BOTTOM + WS_EX_LAYERED (alpha=1) WITHOUT WS_EX_TRANSPARENT
            let _ = SetWindowLongW(edge, GWL_EXSTYLE, orig_ex | WS_EX_LAYERED.0 as i32);
            let _ = SetLayeredWindowAttributes(edge, COLORREF(0), 1, LWA_ALPHA);
            std::thread::sleep(Duration::from_millis(350));
            sample_mode(&mut renderer, "E: alpha=1 only + DeleteTab");

            // Restore Edge cleanly
            let _ = SetLayeredWindowAttributes(edge, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetWindowLongW(edge, GWL_EXSTYLE, orig_ex);
            let _ = SetWindowPos(edge, HWND_TOP, orig_rc.left, orig_rc.top, orig_rc.right - orig_rc.left, orig_rc.bottom - orig_rc.top, SWP_NOACTIVATE | SWP_FRAMECHANGED);
            if let Some(ref t) = tb { let _ = t.add_tab(edge); }
            let _ = ShowWindowAsync(edge, SW_SHOWNOACTIVATE);
            let _ = SW_MAXIMIZE;

            drop(renderer);
            let _ = DestroyWindow(parent);
        }
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&profile_dir);
    }

    #[test]
    #[ignore = "empirical WGC pixel probe on real explorer.exe"]
    fn wgc_pixel_probe_file_explorer_mode_d() {
        use std::collections::HashSet;
        use std::time::{Duration, Instant};
        use windows::core::{w, Interface};
        use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_STAGING,
        };
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindowLongW, GetWindowRect, GetWindowTextW,
            IsWindowVisible, PostMessageW, SetLayeredWindowAttributes, SetWindowLongW, GWL_EXSTYLE,
            HWND_BOTTOM, HWND_TOP, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, WM_CLOSE, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        };

        let temp_dir = std::env::temp_dir().join(format!("kodesk-exp-wgc-{}", std::process::id()));
        let sub_dir = temp_dir.join("KoDeskSampleFolder");
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&sub_dir).expect("create sample folder");

        let _ = std::process::Command::new("explorer.exe")
            .arg(temp_dir.as_os_str())
            .spawn()
            .expect("spawn explorer.exe");

        unsafe {
            struct ExpSearch {
                needle: String,
                found: isize,
            }
            unsafe extern "system" fn enum_exp(hwnd: HWND, lp: LPARAM) -> BOOL {
                let s = &mut *(lp.0 as *mut ExpSearch);
                if !IsWindowVisible(hwnd).as_bool() {
                    return BOOL(1);
                }
                let mut cls = [0u16; 128];
                let cn = GetClassNameW(hwnd, &mut cls) as usize;
                if String::from_utf16_lossy(&cls[..cn]) == "CabinetWClass" {
                    let mut buf = [0u16; 512];
                    let n = GetWindowTextW(hwnd, &mut buf) as usize;
                    let title = String::from_utf16_lossy(&buf[..n]);
                    if title.contains(&s.needle) {
                        s.found = hwnd.0 as isize;
                        return BOOL(0);
                    }
                }
                BOOL(1)
            }

            let needle = temp_dir.file_name().unwrap().to_string_lossy().to_string();
            let mut exp_raw = 0isize;
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                let mut search = ExpSearch { needle: needle.clone(), found: 0 };
                let _ = EnumWindows(Some(enum_exp), LPARAM(&mut search as *mut ExpSearch as isize));
                if search.found != 0 {
                    exp_raw = search.found;
                    break;
                }
                std::thread::sleep(Duration::from_millis(120));
            }
            assert_ne!(exp_raw, 0, "Explorer window did not appear");
            let exp_hwnd = HWND(exp_raw as *mut c_void);
            let orig_ex = GetWindowLongW(exp_hwnd, GWL_EXSTYLE);
            let mut orig_rc = RECT::default();
            let _ = GetWindowRect(exp_hwnd, &mut orig_rc);

            let parent_hinst = GetModuleHandleW(None).unwrap();
            let parent_cls = w!("KoDeskExpProbeParent");
            unsafe extern "system" fn probe_wnd_proc(
                h: HWND,
                m: u32,
                w: WPARAM,
                l: LPARAM,
            ) -> LRESULT {
                DefWindowProcW(h, m, w, l)
            }
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(probe_wnd_proc),
                hInstance: parent_hinst.into(),
                lpszClassName: parent_cls,
                ..Default::default()
            });
            let parent = CreateWindowExW(
                Default::default(),
                parent_cls,
                w!("ExpProbe"),
                windows::Win32::UI::WindowsAndMessaging::WS_POPUP,
                0,
                0,
                320,
                200,
                None,
                None,
                parent_hinst,
                None,
            )
            .expect("exp probe parent");

            let mut renderer =
                WgcRenderer::new(parent, exp_hwnd, 0, 0, 320, 200, 0x8002).expect("WgcRenderer::new");

            let inspect_client = |r: &mut WgcRenderer, label: &str| -> (u32, f64, f64, usize, u32, u32) {
                r.drain_without_present();
                std::thread::sleep(Duration::from_millis(250));
                let mut frames = 0u32;
                let mut min_luma = 255.0f64;
                let mut max_luma = 0.0f64;
                let mut non_black = 0u32;
                let mut non_white = 0u32;
                let mut distinct = HashSet::new();
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(1200) {
                    if let Ok(frame) = r.frame_pool.TryGetNextFrame() {
                        if let Ok(surface) = frame.Surface() {
                            if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                                if let Ok(tex) = access.GetInterface::<ID3D11Texture2D>() {
                                    let mut desc = D3D11_TEXTURE2D_DESC::default();
                                    tex.GetDesc(&mut desc);
                                    desc.Usage = D3D11_USAGE_STAGING;
                                    desc.BindFlags = 0;
                                    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                                    desc.MiscFlags = 0;
                                    let mut staging: Option<ID3D11Texture2D> = None;
                                    if r.d3d_device.CreateTexture2D(&desc, None, Some(&mut staging)).is_ok() {
                                        if let Some(st) = staging {
                                            r.d3d_context.CopyResource(&st, &tex);
                                            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                                            if r.d3d_context.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_ok() {
                                                let w = desc.Width as usize;
                                                let h = desc.Height as usize;
                                                let pitch = mapped.RowPitch as usize;
                                                let base = mapped.pData as *const u8;
                                                let mut f_nb = 0u32;
                                                let mut f_nw = 0u32;
                                                let mut f_dist = HashSet::new();
                                                let mut f_min = 255.0f64;
                                                let mut f_max = 0.0f64;
                                                // Sample client area below titlebar/ribbon: y=30%..90%, x=10%..90%
                                                for gy in 0..16usize {
                                                    let y = (h * (30 + gy * 4)) / 100;
                                                    if y >= h { continue; }
                                                    for gx in 0..16usize {
                                                        let x = (w * (10 + gx * 5)) / 100;
                                                        if x >= w { continue; }
                                                        let px = base.add(y * pitch + x * 4);
                                                        let b = *px as f64;
                                                        let g = *px.add(1) as f64;
                                                        let rr = *px.add(2) as f64;
                                                        let luma = 0.2126 * rr + 0.7152 * g + 0.0722 * b;
                                                        if luma < f_min { f_min = luma; }
                                                        if luma > f_max { f_max = luma; }
                                                        if rr > 15.0 || g > 15.0 || b > 15.0 { f_nb += 1; }
                                                        if rr < 240.0 || g < 240.0 || b < 240.0 { f_nw += 1; }
                                                        f_dist.insert(((rr as u32 / 8) << 16) | ((g as u32 / 8) << 8) | (b as u32 / 8));
                                                    }
                                                }
                                                r.d3d_context.Unmap(&st, 0);
                                                frames += 1;
                                                if f_min < min_luma { min_luma = f_min; }
                                                if f_max > max_luma { max_luma = f_max; }
                                                if f_nb > non_black { non_black = f_nb; }
                                                if f_nw > non_white { non_white = f_nw; }
                                                if f_dist.len() > distinct.len() { distinct = f_dist; }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        let _ = frame.Close();
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                eprintln!(
                    "EXP_PROBE | {label:28} | frames={frames:2} | luma=[{min_luma:5.1}, {max_luma:5.1}] | distinct={:2} | nb={non_black:3}/256 | nw={non_white:3}/256",
                    distinct.len()
                );
                (frames, min_luma, max_luma, distinct.len(), non_black, non_white)
            };

            std::thread::sleep(Duration::from_millis(500));
            inspect_client(&mut renderer, "Baseline on-screen");

            // Mode D: WS_EX_LAYERED | WS_EX_TRANSPARENT, alpha=1, HWND_BOTTOM
            let _ = SetWindowLongW(
                exp_hwnd,
                GWL_EXSTYLE,
                orig_ex | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32,
            );
            let _ = SetLayeredWindowAttributes(exp_hwnd, COLORREF(0), 1, LWA_ALPHA);
            let _ = SetWindowPos(
                exp_hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
            std::thread::sleep(Duration::from_millis(400));
            let (d_frames, d_min, d_max, d_distinct, d_nb, d_nw) =
                inspect_client(&mut renderer, "Mode D alpha=1 HWND_BOTTOM");

            // Restore Explorer cleanly before closing
            let _ = SetLayeredWindowAttributes(exp_hwnd, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetWindowLongW(exp_hwnd, GWL_EXSTYLE, orig_ex);
            let _ = SetWindowPos(
                exp_hwnd,
                HWND_TOP,
                orig_rc.left,
                orig_rc.top,
                orig_rc.right - orig_rc.left,
                orig_rc.bottom - orig_rc.top,
                SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            drop(renderer);
            let _ = DestroyWindow(parent);
            let _ = PostMessageW(exp_hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));

            assert!(d_frames >= 2, "Explorer Mode D delivered too few WGC frames: {d_frames}");
            assert!(d_nb > 0, "Explorer Mode D client area is solid black");
            assert!(d_nw > 0, "Explorer Mode D client area is solid white");
            assert!(
                d_distinct >= 2 || (d_max - d_min) > 10.0,
                "Explorer Mode D client area appears blank: luma=[{d_min},{d_max}] distinct={d_distinct}"
            );
        }
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    #[ignore = "empirical WGC pixel probe on real notepad.exe with typed text in Mode D"]
    fn wgc_pixel_probe_notepad_mode_d() {
        use std::time::{Duration, Instant};
        use windows::core::{w, Interface};
        use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_STAGING,
        };
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumChildWindows, EnumWindows, GetClassNameW, GetWindowLongW, GetWindowRect,
            GetWindowThreadProcessId, IsWindowVisible, PostMessageW, SendMessageW,
            SetLayeredWindowAttributes, SetWindowLongW, GWL_EXSTYLE, HWND_BOTTOM, HWND_TOP,
            LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WM_CLOSE,
            WM_SETTEXT, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        };

        let mut child = std::process::Command::new("notepad.exe")
            .spawn()
            .expect("spawn notepad.exe");
        let pid = child.id();

        unsafe {
            struct NpSearch {
                pid: u32,
                found: isize,
            }
            unsafe extern "system" fn enum_np(hwnd: HWND, lp: LPARAM) -> BOOL {
                let s = &mut *(lp.0 as *mut NpSearch);
                if !IsWindowVisible(hwnd).as_bool() {
                    return BOOL(1);
                }
                let mut p = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut p));
                if p == s.pid {
                    let mut cls = [0u16; 128];
                    let cn = GetClassNameW(hwnd, &mut cls) as usize;
                    if String::from_utf16_lossy(&cls[..cn]) == "Notepad" {
                        s.found = hwnd.0 as isize;
                        return BOOL(0);
                    }
                }
                BOOL(1)
            }
            unsafe extern "system" fn enum_edit(hwnd: HWND, lp: LPARAM) -> BOOL {
                let mut cls = [0u16; 128];
                let cn = GetClassNameW(hwnd, &mut cls) as usize;
                let name = String::from_utf16_lossy(&cls[..cn]);
                if name.eq_ignore_ascii_case("Edit") || name.eq_ignore_ascii_case("RichEditD2DPT") {
                    let out = &mut *(lp.0 as *mut isize);
                    *out = hwnd.0 as isize;
                    return BOOL(0);
                }
                BOOL(1)
            }

            let mut np_raw = 0isize;
            let dl = Instant::now() + Duration::from_secs(6);
            while Instant::now() < dl {
                let mut s = NpSearch { pid, found: 0 };
                let _ = EnumWindows(Some(enum_np), LPARAM(&mut s as *mut NpSearch as isize));
                if s.found != 0 {
                    np_raw = s.found;
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            assert_ne!(np_raw, 0, "Notepad did not appear");
            let np_hwnd = HWND(np_raw as *mut c_void);

            let mut edit_raw = 0isize;
            let _ = EnumChildWindows(np_hwnd, Some(enum_edit), LPARAM(&mut edit_raw as *mut isize as isize));
            assert_ne!(edit_raw, 0, "Notepad Edit control not found");
            let edit_hwnd = HWND(edit_raw as *mut c_void);

            let wide: Vec<u16> = "HELLO KODESK 12345\r\nLINE TWO\r\nLINE THREE\r\nLINE FOUR\0"
                .encode_utf16()
                .collect();
            let _ = SendMessageW(edit_hwnd, WM_SETTEXT, WPARAM(0), LPARAM(wide.as_ptr() as isize));

            let orig_ex = GetWindowLongW(np_hwnd, GWL_EXSTYLE);
            let mut orig_rc = RECT::default();
            let _ = GetWindowRect(np_hwnd, &mut orig_rc);

            let parent_hinst = GetModuleHandleW(None).unwrap();
            let parent_cls = w!("KoDeskNpProbeParent");
            unsafe extern "system" fn probe_wnd_proc(
                h: HWND,
                m: u32,
                w: WPARAM,
                l: LPARAM,
            ) -> LRESULT {
                DefWindowProcW(h, m, w, l)
            }
            let _ = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(probe_wnd_proc),
                hInstance: parent_hinst.into(),
                lpszClassName: parent_cls,
                ..Default::default()
            });
            let parent = CreateWindowExW(
                Default::default(),
                parent_cls,
                w!("NpProbe"),
                windows::Win32::UI::WindowsAndMessaging::WS_POPUP,
                0,
                0,
                320,
                200,
                None,
                None,
                parent_hinst,
                None,
            )
            .expect("np probe parent");

            let renderer =
                WgcRenderer::new(parent, np_hwnd, 0, 0, 320, 200, 0x8004).expect("WgcRenderer::new");

            // Enter Mode D
            let _ = SetWindowLongW(
                np_hwnd,
                GWL_EXSTYLE,
                orig_ex | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32,
            );
            let _ = SetLayeredWindowAttributes(np_hwnd, COLORREF(0), 1, LWA_ALPHA);
            let _ = SetWindowPos(
                np_hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED,
            );
            std::thread::sleep(Duration::from_millis(400));

            let mut frames = 0u32;
            let mut min_luma = 255.0f64;
            let mut non_white = 0u32;
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(1200) {
                if let Ok(frame) = renderer.frame_pool.TryGetNextFrame() {
                    if let Ok(surface) = frame.Surface() {
                        if let Ok(access) = surface.cast::<IDirect3DDxgiInterfaceAccess>() {
                            if let Ok(tex) = access.GetInterface::<ID3D11Texture2D>() {
                                let mut desc = D3D11_TEXTURE2D_DESC::default();
                                tex.GetDesc(&mut desc);
                                desc.Usage = D3D11_USAGE_STAGING;
                                desc.BindFlags = 0;
                                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                                desc.MiscFlags = 0;
                                let mut staging: Option<ID3D11Texture2D> = None;
                                if renderer.d3d_device.CreateTexture2D(&desc, None, Some(&mut staging)).is_ok() {
                                    if let Some(st) = staging {
                                        renderer.d3d_context.CopyResource(&st, &tex);
                                        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                                        if renderer.d3d_context.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_ok() {
                                            let w = desc.Width as usize;
                                            let h = desc.Height as usize;
                                            let pitch = mapped.RowPitch as usize;
                                            let base = mapped.pData as *const u8;
                                            let mut f_min = 255.0f64;
                                            let mut f_nw = 0u32;
                                            // Scan every 2nd pixel in text region y=15%..45%, x=2%..45%
                                            let y0 = (h * 15) / 100;
                                            let y1 = (h * 45) / 100;
                                            let x0 = (w * 2) / 100;
                                            let x1 = (w * 45) / 100;
                                            let mut y = y0;
                                            while y < y1 {
                                                let mut x = x0;
                                                while x < x1 {
                                                    let px = base.add(y * pitch + x * 4);
                                                    let b = *px as f64;
                                                    let g = *px.add(1) as f64;
                                                    let rr = *px.add(2) as f64;
                                                    let luma = 0.2126 * rr + 0.7152 * g + 0.0722 * b;
                                                    if luma < f_min { f_min = luma; }
                                                    if luma < 150.0 { f_nw += 1; }
                                                    x += 2;
                                                }
                                                y += 2;
                                            }
                                            renderer.d3d_context.Unmap(&st, 0);
                                            frames += 1;
                                            if f_min < min_luma { min_luma = f_min; }
                                            if f_nw > non_white { non_white = f_nw; }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    let _ = frame.Close();
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            eprintln!("NP_PROBE | Mode D | frames={frames} | min_luma={min_luma:.1} | dark_text_px={non_white}");

            let _ = SetLayeredWindowAttributes(np_hwnd, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetWindowLongW(np_hwnd, GWL_EXSTYLE, orig_ex);
            let _ = SetWindowPos(
                np_hwnd,
                HWND_TOP,
                orig_rc.left,
                orig_rc.top,
                orig_rc.right - orig_rc.left,
                orig_rc.bottom - orig_rc.top,
                SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            drop(renderer);
            let _ = DestroyWindow(parent);
            let _ = PostMessageW(np_hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));

            assert!(frames >= 2, "Notepad Mode D delivered too few WGC frames: {frames}");
            assert!(min_luma < 150.0 && non_white > 0, "Notepad Mode D client area looks blank white: min_luma={min_luma} dark_text_px={non_white}");
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}
