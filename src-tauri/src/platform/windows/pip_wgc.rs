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
    CreateWindowExW, DefWindowProcW, DestroyWindow, PostMessageW, RegisterClassW, SetWindowPos,
    ShowWindow, HWND_TOP, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_SHOWNA, WNDCLASSW, WS_CHILD,
    WS_CLIPSIBLINGS, WS_DISABLED,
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
/// so WGC captures the real composited video frame live.
pub fn recommended_engine_for_process(process_name: &str) -> &'static str {
    let lower = process_name.to_lowercase();
    for needle in ["opera", "chrome", "msedge", "edge", "firefox", "brave", "vivaldi", "arc"] {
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
        assert_eq!(recommended_engine_for_process("Code.exe"), "dwm");
        assert_eq!(recommended_engine_for_process("WindowsTerminal.exe"), "dwm");
        assert_eq!(recommended_engine_for_process("notepad.exe"), "dwm");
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
}
