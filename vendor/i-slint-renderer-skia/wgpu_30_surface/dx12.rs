// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

use windows::Win32::Foundation::{
    CloseHandle, DXGI_STATUS_OCCLUDED, HANDLE, HWND, S_OK, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATES, ID3D12CommandQueue, ID3D12Resource,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice2, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
    DXGI_SAMPLE_DESC, DXGI_STANDARD_MULTISAMPLE_QUALITY_PATTERN,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_PRESENT, DXGI_SCALING_STRETCH,
    DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter3,
    IDXGIFactory2, IDXGISwapChain3,
};
use windows::Win32::System::Threading::WaitForSingleObjectEx;
use windows_core::Interface as _;

use wgpu_30 as wgpu;

/// # Safety
/// `resource` must be a valid D3D12 resource for the lifetime of the returned Surface.
unsafe fn wrap_dx12_texture(
    width: i32,
    height: i32,
    gr_context: &mut skia_safe::gpu::DirectContext,
    resource: ID3D12Resource,
    resource_state: D3D12_RESOURCE_STATES,
    dxgi_format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    color_type: skia_safe::ColorType,
    color_space: skia_safe::ColorSpace,
) -> Option<skia_safe::Surface> {
    let texture_info = skia_safe::gpu::d3d::TextureResourceInfo {
        resource,
        alloc: None,
        resource_state,
        format: dxgi_format,
        sample_count: 1,
        level_count: 1,
        sample_quality_pattern: DXGI_STANDARD_MULTISAMPLE_QUALITY_PATTERN,
        protected: skia_safe::gpu::Protected::No,
    };
    let backend_render_target =
        skia_safe::gpu::backend_render_targets::make_d3d((width, height), &texture_info);
    skia_safe::gpu::surfaces::wrap_backend_render_target(
        gr_context,
        &backend_render_target,
        skia_safe::gpu::SurfaceOrigin::TopLeft,
        color_type,
        color_space,
        None,
    )
}

/// # Safety
/// The caller must ensure `texture` was created by a DX12-backed wgpu device and remains
/// valid for the lifetime of the returned `skia_safe::Surface`.
///
/// featherplay patch (GPU, change 39): `resource_state` is the state the texture is in, which
/// Skia moves it from: PRESENT for a swapchain image, RENDER_TARGET for a texture wgpu made a
/// colour target (it was PRESENT for both, so Skia's first barrier named the wrong state).
pub unsafe fn make_dx12_surface(
    gr_context: &mut skia_safe::gpu::DirectContext,
    texture: &wgpu::Texture,
    resource_state: D3D12_RESOURCE_STATES,
) -> Option<skia_safe::Surface> {
    // SAFETY: texture is borrowed for the duration of this call; the D3D12 resource is
    // ref-counted (COM) and cloned into Skia's internal BackendRenderTarget via wrap_dx12_texture.
    unsafe {
        let dx12_texture = texture.as_hal::<wgpu::wgc::api::Dx12>()?;
        let resource = windows_core::Interface::from_raw(windows_core::Interface::into_raw(
            dx12_texture.raw_resource().clone(),
        ));
        let size = texture.size();
        let (dxgi_format, color_type) = match texture.format() {
            wgpu::TextureFormat::Rgba8Unorm => {
                (DXGI_FORMAT_R8G8B8A8_UNORM, skia_safe::ColorType::RGBA8888)
            }
            wgpu::TextureFormat::Rgba8UnormSrgb => {
                (DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, skia_safe::ColorType::SRGBA8888)
            }
            wgpu::TextureFormat::Bgra8Unorm => {
                (DXGI_FORMAT_B8G8R8A8_UNORM, skia_safe::ColorType::BGRA8888)
            }
            _ => return None,
        };
        wrap_dx12_texture(
            size.width as i32,
            size.height as i32,
            gr_context,
            resource,
            resource_state,
            dxgi_format,
            color_type,
            super::attachment_color_space(texture),
        )
    }
}

#[cfg_attr(not(feature = "unstable-wgpu-30"), allow(dead_code))]
#[allow(non_snake_case)]
pub unsafe fn import_dx12_texture(
    canvas: &skia_safe::Canvas,
    texture: wgpu::Texture,
) -> Option<skia_safe::Image> {
    unsafe {
        let color_space = super::sampled_texture_color_space(&texture);
        let dx12_texture = texture.as_hal::<wgpu::wgc::api::Dx12>();

        let resource: ID3D12Resource = windows_core::Interface::from_raw(
            windows_core::Interface::into_raw(dx12_texture.unwrap().raw_resource().clone()),
        );

        let dxgi_texture_format = resource.GetDesc().Format;

        let color_type = match dxgi_texture_format {
            DXGI_FORMAT_R8G8B8A8_UNORM => skia_safe::ColorType::RGBA8888,
            DXGI_FORMAT_R8G8B8A8_UNORM_SRGB => skia_safe::ColorType::SRGBA8888,
            DXGI_FORMAT_B8G8R8A8_UNORM => skia_safe::ColorType::BGRA8888,
            _ => return None,
        };

        let texture_info = skia_safe::gpu::d3d::TextureResourceInfo {
            resource,
            alloc: None,
            resource_state: D3D12_RESOURCE_STATE_PRESENT,
            format: dxgi_texture_format,
            sample_count: 1,
            level_count: 1,
            sample_quality_pattern: DXGI_STANDARD_MULTISAMPLE_QUALITY_PATTERN,
            protected: skia_safe::gpu::Protected::No,
        };
        let size = texture.size();

        let backend_texture = skia_safe::gpu::backend_textures::make_d3d(
            (size.width as i32, size.height as i32),
            &texture_info,
            "slint_imported_wgpu_texture",
        );

        Some(
            skia_safe::image::Image::from_texture(
                canvas.recording_context().as_mut().unwrap(),
                &backend_texture,
                skia_safe::gpu::SurfaceOrigin::TopLeft,
                color_type,
                skia_safe::AlphaType::Unpremul,
                color_space,
            )
            .unwrap(),
        )
    }
}

pub unsafe fn make_dx12_context(
    adapter: &wgpu::Adapter,
    _device: &wgpu::Device,
    queue: &wgpu::Queue,
) -> Option<skia_safe::gpu::DirectContext> {
    let backend = unsafe {
        let maybe_dx12_queue = queue.as_hal::<wgpu::wgc::api::Dx12>();
        let dx12_adapter = adapter.as_hal::<wgpu::wgc::api::Dx12>().unwrap();

        maybe_dx12_queue.map(|dx12_queue| {
            let dx12_queue_raw = dx12_queue.as_raw();
            let mut dx12_device_old: Option<windows::Win32::Graphics::Direct3D12::ID3D12Device> =
                None;
            dx12_queue_raw.GetDevice(&mut dx12_device_old as _).unwrap();
            let dx12_device_old = dx12_device_old.unwrap();
            let dx12_device = windows_core::Interface::from_raw(windows_core::Interface::into_raw(
                dx12_device_old,
            ));

            let idxgiadapter_3: windows::Win32::Graphics::Dxgi::IDXGIAdapter3 =
                dx12_adapter.as_raw().clone().into();

            skia_safe::gpu::d3d::BackendContext {
                adapter: windows_core::Interface::from_raw(windows_core::Interface::into_raw(
                    idxgiadapter_3,
                )),
                device: dx12_device,
                queue: windows_core::Interface::from_raw(windows_core::Interface::into_raw(
                    dx12_queue_raw.clone(),
                )),
                memory_allocator: None,
                protected_context: skia_safe::gpu::Protected::No,
            }
        })
    };

    // featherplay patch (GPU): no internal multisampling, so Skia never makes a window-sized
    // MSAA target of its own (frames came out the same, pixel for pixel, without it).
    let mut options = skia_safe::gpu::ContextOptions::new();
    options.internal_multisample_count = 0;
    unsafe { skia_safe::gpu::direct_contexts::make_d3d(&backend.unwrap(), Some(&options)) }
}

/// Number of backbuffers in the DXGI `FLIP_SEQUENTIAL` swapchain.
const SWAPCHAIN_BUFFERS: usize = 2;

/// Outcome of acquiring the next backbuffer from [`Dx12Swapchain`].
pub(super) enum AcquireOutcome {
    Ready { index: usize, age: u8, surface: skia_safe::Surface },
    Timeout,
}

/// Outcome of presenting a backbuffer on [`Dx12Swapchain`].
pub(super) enum PresentOutcome {
    Presented,
    /// featherplay patch (change 63): presented while DWM shows none of the window
    /// (`DXGI_STATUS_OCCLUDED`: a desktop not shown, a locked session). A success code: the
    /// backbuffers still rotate and keep what was drawn, so it counts as presented.
    Occluded,
}

/// featherplay patch (GPU): direct DXGI `FLIP_SEQUENTIAL` swapchain composed onto an HWND via
/// DirectComposition, bypassing wgpu's flip-discard surface so Skia draws directly into the
/// preserved backbuffers (buffer age 2, no `KeptFrame` texture or full-window copy).
pub(super) struct Dx12Swapchain {
    // Dropped first so no backbuffer COM refs remain when the swapchain is released.
    buffers: Vec<ID3D12Resource>,
    swap_chain: Option<IDXGISwapChain3>,
    waitable: HANDLE,
    /// True after `WaitForSingleObjectEx(self.waitable, ...)` has decremented the DXGI frame
    /// latency semaphore and before `Present` increments it again. Keeps a skipped empty frame
    /// (or a failed render callback) from leaking the semaphore token and stalling the next frame.
    waitable_acquired: bool,
    _dcomp_visual: IDCompositionVisual,
    _dcomp_target: IDCompositionTarget,
    _dcomp_device: IDCompositionDevice,
    width: u32,
    height: u32,
    frame_id: u64,
    drawn_at: [Option<u64>; SWAPCHAIN_BUFFERS],
    scale: f32,
}

impl Drop for Dx12Swapchain {
    fn drop(&mut self) {
        self.buffers.clear();
        // featherplay patch (GPU, change 53): explicitly detach DirectComposition from the live
        // HWND and wait for DWM to commit the detachment BEFORE releasing `IDXGISwapChain3`,
        // otherwise DWM keeps referencing the swapchain buffers while the hidden HWND stays alive
        // across the 30 s memory unload.
        unsafe {
            let _ = self._dcomp_visual.SetContent(None::<&windows_core::IUnknown>);
            let _ = self._dcomp_target.SetRoot(None::<&IDCompositionVisual>);
            let _ = self._dcomp_device.Commit();
            let _ = self._dcomp_device.WaitForCommitCompletion();
        }
        self.swap_chain.take();
        if !self.waitable.is_invalid() {
            // SAFETY: `waitable` was returned by `IDXGISwapChain2::GetFrameLatencyWaitableObject`
            // and is owned solely by `self`; closing it once on drop releases the kernel handle.
            unsafe {
                let _ = CloseHandle(self.waitable);
            }
            self.waitable = HANDLE::default();
        }
    }
}

impl Dx12Swapchain {
    pub(super) fn new(
        adapter: &wgpu::Adapter,
        queue: &wgpu::Queue,
        hwnd: HWND,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        // SAFETY: `adapter` and `queue` are live DX12 wgpu objects; `as_hal` borrows their
        // underlying COM interfaces only for the duration of the closure.
        let (factory, dx12_queue): (IDXGIFactory2, ID3D12CommandQueue) = unsafe {
            let dx12_adapter = adapter
                .as_hal::<wgpu::wgc::api::Dx12>()
                .ok_or_else(|| "adapter is not DX12".to_string())?;
            let dx12_queue = queue
                .as_hal::<wgpu::wgc::api::Dx12>()
                .ok_or_else(|| "queue is not DX12".to_string())?;
            let idxgi_adapter: IDXGIAdapter3 = dx12_adapter.as_raw().clone().into();
            let factory: IDXGIFactory2 = idxgi_adapter
                .GetParent()
                .map_err(|err| format!("IDXGIAdapter::GetParent(IDXGIFactory2) failed: {err}"))?;
            let queue_raw: ID3D12CommandQueue = windows_core::Interface::from_raw(
                windows_core::Interface::into_raw(dx12_queue.as_raw().clone()),
            );
            (factory, queue_raw)
        };

        // SAFETY: DirectComposition device creation with a null rendering device is the
        // documented path for composing DXGI swapchains produced by D3D12. `hwnd` is a valid
        // window handle supplied by the caller.
        let (dcomp_device, dcomp_target, dcomp_visual) = unsafe {
            let dcomp_device: IDCompositionDevice =
                DCompositionCreateDevice2(None::<&windows_core::IUnknown>)
                    .map_err(|err| format!("DCompositionCreateDevice2 failed: {err}"))?;
            let dcomp_target = dcomp_device
                .CreateTargetForHwnd(hwnd, false)
                .map_err(|err| format!("IDCompositionDevice::CreateTargetForHwnd failed: {err}"))?;
            let dcomp_visual = dcomp_device
                .CreateVisual()
                .map_err(|err| format!("IDCompositionDevice::CreateVisual failed: {err}"))?;
            dcomp_target
                .SetRoot(&dcomp_visual)
                .map_err(|err| format!("IDCompositionTarget::SetRoot failed: {err}"))?;
            (dcomp_device, dcomp_target, dcomp_visual)
        };

        let w = width.max(1);
        let h = height.max(1);
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w,
            Height: h,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: SWAPCHAIN_BUFFERS as u32,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
        };

        // SAFETY: `factory`, `dx12_queue`, `dcomp_visual`, and `dcomp_device` are valid COM
        // interfaces created above; `desc` is valid for `CreateSwapChainForComposition`.
        let swap_chain: IDXGISwapChain3 = unsafe {
            let swap_chain1 = factory
                .CreateSwapChainForComposition(&dx12_queue, &desc, None)
                .map_err(|err| {
                    format!("IDXGIFactory2::CreateSwapChainForComposition failed: {err}")
                })?;
            dcomp_visual
                .SetContent(&swap_chain1)
                .map_err(|err| format!("IDCompositionVisual::SetContent failed: {err}"))?;
            dcomp_device
                .Commit()
                .map_err(|err| format!("IDCompositionDevice::Commit failed: {err}"))?;
            swap_chain1
                .cast::<IDXGISwapChain3>()
                .map_err(|err| format!("cast to IDXGISwapChain3 failed: {err}"))?
        };

        // SAFETY: `swap_chain` is a live `IDXGISwapChain3` created with
        // `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT`.
        unsafe {
            let _ = swap_chain.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            swap_chain
                .SetMaximumFrameLatency(1)
                .map_err(|err| format!("IDXGISwapChain2::SetMaximumFrameLatency failed: {err}"))?;
        }

        let buffers = Self::fetch_buffers(&swap_chain)?;

        // Acquired last so no earlier `?` can leak the waitable kernel handle.
        // SAFETY: `swap_chain` is a live waitable swapchain; ownership of the returned handle
        // transfers to `Dx12Swapchain` and is closed in `Drop`.
        let waitable = unsafe { swap_chain.GetFrameLatencyWaitableObject() };
        if waitable.is_invalid() {
            return Err("IDXGISwapChain2::GetFrameLatencyWaitableObject returned null".into());
        }

        Ok(Self {
            buffers,
            swap_chain: Some(swap_chain),
            waitable,
            waitable_acquired: false,
            _dcomp_visual: dcomp_visual,
            _dcomp_target: dcomp_target,
            _dcomp_device: dcomp_device,
            width: w,
            height: h,
            frame_id: 0,
            drawn_at: [None; SWAPCHAIN_BUFFERS],
            scale: 0.0,
        })
    }

    fn fetch_buffers(swap_chain: &IDXGISwapChain3) -> Result<Vec<ID3D12Resource>, String> {
        let mut buffers = Vec::with_capacity(SWAPCHAIN_BUFFERS);
        for i in 0..SWAPCHAIN_BUFFERS as u32 {
            // SAFETY: `swap_chain` has `SWAPCHAIN_BUFFERS` backbuffers of type `ID3D12Resource`.
            let resource: ID3D12Resource = unsafe { swap_chain.GetBuffer(i) }
                .map_err(|err| format!("IDXGISwapChain::GetBuffer({i}) failed: {err}"))?;
            buffers.push(resource);
        }
        Ok(buffers)
    }

    pub(super) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(super) fn invalidate_age(&mut self) {
        self.drawn_at = [None; SWAPCHAIN_BUFFERS];
    }

    pub(super) fn has_valid_front(&self) -> bool {
        self.drawn_at.iter().any(Option::is_some)
    }

    pub(super) fn resize(
        &mut self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        let w = width.max(1);
        let h = height.max(1);
        if self.width == w && self.height == h {
            return Ok(());
        }
        gr_context
            .flush_submit_and_sync_cpu()
            .map_err(|err| format!("Skia sync before ResizeBuffers: {err}"))?;
        self.buffers.clear();
        let swap_chain =
            self.swap_chain.as_ref().ok_or_else(|| "DX12 swapchain already dropped".to_string())?;
        // SAFETY: Skia has finished all GPU work referencing previous backbuffers and all local
        // `ID3D12Resource` references were released above.
        unsafe {
            swap_chain
                .ResizeBuffers(
                    SWAPCHAIN_BUFFERS as u32,
                    w,
                    h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
                )
                .map_err(|err| format!("IDXGISwapChain::ResizeBuffers failed: {err}"))?;
        }
        self.buffers = Self::fetch_buffers(swap_chain)?;
        self.width = w;
        self.height = h;
        self.invalidate_age();
        Ok(())
    }

    pub(super) fn acquire(
        &mut self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        scale: f32,
    ) -> Result<AcquireOutcome, String> {
        if self.buffers.len() != SWAPCHAIN_BUFFERS {
            return Err("DX12 swapchain backbuffers are unavailable".into());
        }
        if !self.waitable_acquired {
            // SAFETY: `self.waitable` is a valid frame latency waitable handle owned by `self`.
            let wait = unsafe { WaitForSingleObjectEx(self.waitable, 1000, false) };
            if wait == WAIT_TIMEOUT {
                return Ok(AcquireOutcome::Timeout);
            }
            if wait != WAIT_OBJECT_0 {
                return Err(format!("WaitForSingleObjectEx failed: 0x{:08x}", wait.0));
            }
            self.waitable_acquired = true;
        }

        if self.scale != scale {
            self.invalidate_age();
            self.scale = scale;
        }

        let swap_chain =
            self.swap_chain.as_ref().ok_or_else(|| "DX12 swapchain already dropped".to_string())?;
        // SAFETY: `swap_chain` is a live `IDXGISwapChain3`.
        let index = unsafe { swap_chain.GetCurrentBackBufferIndex() } as usize;
        let resource = self
            .buffers
            .get(index)
            .ok_or_else(|| format!("DX12 backbuffer index {index} out of range"))?
            .clone();
        let age =
            self.drawn_at[index].map_or(0, |prev| (self.frame_id - prev).min(u8::MAX as u64) as u8);

        // SAFETY: `resource` is a live COM-ref-counted `ID3D12Resource` in `PRESENT` state;
        // Skia retains its own COM reference for the lifetime of the returned `Surface`.
        let surface = unsafe {
            wrap_dx12_texture(
                self.width as i32,
                self.height as i32,
                gr_context,
                resource,
                D3D12_RESOURCE_STATE_PRESENT,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                skia_safe::ColorType::BGRA8888,
                crate::attachment_color_space(crate::TextureEncoding::Unorm),
            )
        }
        .ok_or_else(|| "Failed to wrap DX12 swapchain backbuffer in Skia surface".to_string())?;

        Ok(AcquireOutcome::Ready { index, age, surface })
    }

    pub(super) fn present(&mut self, index: usize) -> Result<PresentOutcome, String> {
        let swap_chain =
            self.swap_chain.as_ref().ok_or_else(|| "DX12 swapchain already dropped".to_string())?;
        // SAFETY: caller has transitioned the backbuffer to `D3D12_RESOURCE_STATE_PRESENT` and
        // submitted Skia's command list on the swapchain's command queue.
        let hr = unsafe { swap_chain.Present(1, DXGI_PRESENT(0)) };
        self.waitable_acquired = false;
        if hr == S_OK {
            self.drawn_at[index] = Some(self.frame_id);
            self.frame_id += 1;
            Ok(PresentOutcome::Presented)
        } else if hr == DXGI_STATUS_OCCLUDED {
            // featherplay patch (change 63): the flip happened and the buffers keep what was
            // drawn (`verify_dx12_occluded_frames` draws on them by age), so they keep their
            // ages. Ages dropped to 0 here made every frame after it a whole one.
            self.drawn_at[index] = Some(self.frame_id);
            self.frame_id += 1;
            Ok(PresentOutcome::Occluded)
        } else if hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET {
            self.invalidate_age();
            Err(format!("DXGI device lost during Present: {hr:?}"))
        } else if hr.is_err() {
            self.invalidate_age();
            Err(format!("IDXGISwapChain::Present failed: {hr:?}"))
        } else {
            self.drawn_at[index] = Some(self.frame_id);
            self.frame_id += 1;
            Ok(PresentOutcome::Presented)
        }
    }
}

/// featherplay patch (change 63): the calling thread on a desktop of its own, which is never
/// shown, as the measuring scripts run the app; back on its own desktop when dropped. A window
/// the thread shows there has its presents reported occluded (`DXGI_STATUS_OCCLUDED`).
pub(super) struct OwnDesktop {
    desktop: *mut core::ffi::c_void,
    previous: *mut core::ffi::c_void,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateDesktopW(
        name: *const u16,
        device: *const u16,
        mode: *const core::ffi::c_void,
        flags: u32,
        access: u32,
        attributes: *const core::ffi::c_void,
    ) -> *mut core::ffi::c_void;
    fn GetThreadDesktop(thread: u32) -> *mut core::ffi::c_void;
    fn SetThreadDesktop(desktop: *mut core::ffi::c_void) -> i32;
    fn CloseDesktop(desktop: *mut core::ffi::c_void) -> i32;
    fn ShowWindow(hwnd: *mut core::ffi::c_void, cmd: i32) -> i32;
}

impl OwnDesktop {
    /// `None` when the thread can't move (it already has windows or hooks).
    pub(super) fn enter() -> Option<Self> {
        let name: Vec<u16> = format!("featherplay-occluded-{}", std::process::id())
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: plain Win32 calls with a null-terminated name; the handles are closed or
        // restored in `drop` (or here when the move fails).
        unsafe {
            let previous =
                GetThreadDesktop(windows::Win32::System::Threading::GetCurrentThreadId());
            // The desktop's specific rights (0x01FF), as the measuring scripts ask.
            let desktop = CreateDesktopW(
                name.as_ptr(),
                core::ptr::null(),
                core::ptr::null(),
                0,
                0x01FF,
                core::ptr::null(),
            );
            if desktop.is_null() || previous.is_null() {
                return None;
            }
            if SetThreadDesktop(desktop) == 0 {
                CloseDesktop(desktop);
                return None;
            }
            Some(Self { desktop, previous })
        }
    }
}

impl Drop for OwnDesktop {
    fn drop(&mut self) {
        // SAFETY: the thread's windows on `desktop` are gone (dropped first), so it can move
        // back; `desktop` was made by `enter`.
        unsafe {
            SetThreadDesktop(self.previous);
            CloseDesktop(self.desktop);
        }
    }
}

/// A small popup `HWND`, unshown unless `show` is called.
pub(super) struct HiddenHwnd(pub(super) HWND);

impl HiddenHwnd {
    /// Shows the window without activating it (`SW_SHOWNOACTIVATE`).
    pub(super) fn show(&self) {
        // SAFETY: `self.0` is a live window this thread made.
        unsafe {
            ShowWindow(self.0.0, 4);
        }
    }

    pub(super) fn new(width: i32, height: i32) -> Result<Self, String> {
        use core::ffi::c_void;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn CreateWindowExW(
                ex_style: u32,
                class_name: *const u16,
                window_name: *const u16,
                style: u32,
                x: i32,
                y: i32,
                width: i32,
                height: i32,
                parent: *mut c_void,
                menu: *mut c_void,
                instance: *mut c_void,
                param: *mut c_void,
            ) -> *mut c_void;
        }

        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // WS_POPUP (0x8000_0000), intentionally WITHOUT WS_VISIBLE so nothing is ever shown.
        // SAFETY: valid null-terminated UTF-16 built-in class name `"STATIC"`, never displayed.
        let raw = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                core::ptr::null(),
                0x8000_0000,
                0,
                0,
                width,
                height,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        };
        if raw.is_null() {
            return Err("CreateWindowExW failed for hidden headless HWND".into());
        }
        Ok(Self(HWND(raw)))
    }
}

impl Drop for HiddenHwnd {
    fn drop(&mut self) {
        use core::ffi::c_void;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn DestroyWindow(hwnd: *mut c_void) -> i32;
        }

        if !self.0.0.is_null() {
            // SAFETY: `self.0` was created by `CreateWindowExW` on this thread and has not
            // yet been destroyed.
            unsafe {
                DestroyWindow(self.0.0);
            }
        }
    }
}

fn run_headless_frames(
    sc: &mut Dx12Swapchain,
    gr_context: &mut skia_safe::gpu::DirectContext,
    count: usize,
) -> Result<(Vec<usize>, Vec<u8>, bool), String> {
    let mut indices = Vec::with_capacity(count);
    let mut ages = Vec::with_capacity(count);
    let mut saw_occluded = false;
    for step in 0..count {
        let (index, age, mut surface) = match sc.acquire(gr_context, 1.0)? {
            AcquireOutcome::Ready { index, age, surface } => (index, age, surface),
            AcquireOutcome::Timeout => return Err(format!("frame {step} timed out waiting")),
        };
        indices.push(index);
        ages.push(age);
        surface.canvas().clear(skia_safe::Color::from_argb(
            255,
            (step as u8).wrapping_mul(40),
            128,
            200,
        ));
        gr_context
            .flush_surface_with_access(
                &mut surface,
                skia_safe::surfaces::BackendSurfaceAccess::Present,
                &skia_safe::gpu::FlushInfo::default(),
            )
            .map_err(|err| format!("flush_surface_with_access failed: {err}"))?;
        // Confirm Skia transitioned the wrapped D3D12 backbuffer back to PRESENT state.
        let rt = skia_safe::gpu::surfaces::get_backend_render_target(
            &mut surface,
            skia_safe::surface::BackendHandleAccess::FlushRead,
        )
        .ok_or_else(|| "get_backend_render_target returned None".to_string())?;
        let info = rt
            .d3d_texture_resource_info()
            .ok_or_else(|| "d3d_texture_resource_info returned None".to_string())?;
        if info.resource_state != D3D12_RESOURCE_STATE_PRESENT {
            return Err(format!(
                "expected D3D12_RESOURCE_STATE_PRESENT after flush, got {:?}",
                info.resource_state
            ));
        }
        drop(surface);
        if !gr_context.submit(None) {
            return Err("gr_context.submit failed".into());
        }
        match sc.present(index)? {
            PresentOutcome::Presented => {}
            PresentOutcome::Occluded => {
                // On a desktop not shown DWM reports presents occluded; `Present` still
                // completes cleanly and the buffers keep their ages (change 63).
                saw_occluded = true;
            }
        }
    }
    Ok((indices, ages, saw_occluded))
}

/// Headless verification of [`Dx12Swapchain`] on an unshown Win32 window (never displayed):
/// creates a `FLIP_SEQUENTIAL` swapchain, draws 4 frames checking ages `[0, 0, 2, 2]` and
/// `D3D12_RESOURCE_STATE_PRESENT` transition after flush, resizes, and draws 3 more frames
/// checking ages `[0, 0, 2]`.
pub(super) fn verify_swapchain_headless(
    adapter: &wgpu::Adapter,
    queue: &wgpu::Queue,
    gr_context: &mut skia_safe::gpu::DirectContext,
) -> Result<(), String> {
    let hwnd = HiddenHwnd::new(64, 64)?;
    let mut sc = Dx12Swapchain::new(adapter, queue, hwnd.0, 64, 64)?;

    let (idx1, ages1, _) = run_headless_frames(&mut sc, gr_context, 4)?;
    if idx1 != [0, 1, 0, 1] {
        return Err(format!("expected backbuffer rotation [0, 1, 0, 1], got {idx1:?}"));
    }
    // featherplay patch (change 63): occluded presents keep the ages too.
    if ages1 != [0, 0, 2, 2] {
        return Err(format!("expected ages [0, 0, 2, 2], got {ages1:?}"));
    }

    sc.resize(gr_context, 128, 96)?;
    let (idx2, ages2, _) = run_headless_frames(&mut sc, gr_context, 3)?;
    if idx2 != [0, 1, 0] {
        return Err(format!("expected backbuffer rotation after resize [0, 1, 0], got {idx2:?}"));
    }
    if ages2 != [0, 0, 2] {
        return Err(format!("expected ages after resize [0, 0, 2], got {ages2:?}"));
    }

    // Verify skipping an empty frame (acquire without flush/submit/present) does not leak the
    // DXGI waitable latency semaphore or leave the backbuffer in the wrong D3D12 state, both
    // before a normal present and before a resize.
    for skip in 0..2 {
        match sc.acquire(gr_context, 1.0)? {
            AcquireOutcome::Ready { surface, .. } => drop(surface),
            AcquireOutcome::Timeout => {
                return Err(format!("skipped frame {skip} timed out waiting"));
            }
        }
    }
    let _ = run_headless_frames(&mut sc, gr_context, 2)?;
    match sc.acquire(gr_context, 1.0)? {
        AcquireOutcome::Ready { surface, .. } => drop(surface),
        AcquireOutcome::Timeout => return Err("pre-resize skipped frame timed out waiting".into()),
    }
    sc.resize(gr_context, 96, 64)?;
    let _ = run_headless_frames(&mut sc, gr_context, 2)?;

    // Sync before dropping swapchain & hidden HWND.
    let _ = gr_context.flush_submit_and_sync_cpu();
    drop(sc);
    drop(hwnd);
    Ok(())
}

/// featherplay patch (GPU, change 53): headless verification of dropping [`Dx12Swapchain`]
/// while keeping its `HWND` alive (as happens at the 30 s hidden-window unload), then
/// creating a fresh [`Dx12Swapchain`] on the same persistent `HWND` and rendering again.
pub(super) fn verify_swapchain_drop_on_live_hwnd(
    adapter: &wgpu::Adapter,
    queue: &wgpu::Queue,
    gr_context: &mut skia_safe::gpu::DirectContext,
) -> Result<(), String> {
    let hwnd = HiddenHwnd::new(128, 128)?;

    {
        let mut sc = Dx12Swapchain::new(adapter, queue, hwnd.0, 128, 128)?;
        let _ = run_headless_frames(&mut sc, gr_context, 2)?;
        gr_context.free_gpu_resources();
        let _ = gr_context.flush_submit_and_sync_cpu();
        // `sc` drops here while `hwnd` stays alive: DirectComposition must detach & commit.
    }

    // Re-attaching a fresh DirectComposition swapchain to the same live HWND must succeed
    // cleanly with no DComp target conflict or leaked swapchain.
    {
        let mut sc2 = Dx12Swapchain::new(adapter, queue, hwnd.0, 128, 128)?;
        let (idx, ages, occ) = run_headless_frames(&mut sc2, gr_context, 3)?;
        if idx != [0, 1, 0] {
            return Err(format!("expected rotation [0, 1, 0] on recreated swapchain, got {idx:?}"));
        }
        if !occ && ages != [0, 0, 2] {
            return Err(format!("expected ages [0, 0, 2] on recreated swapchain, got {ages:?}"));
        }
        gr_context.free_gpu_resources();
        let _ = gr_context.flush_submit_and_sync_cpu();
    }

    drop(hwnd);
    Ok(())
}
