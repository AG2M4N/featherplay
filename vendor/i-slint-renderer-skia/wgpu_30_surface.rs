// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

#[cfg(feature = "unstable-wgpu-30")]
use i_slint_core::api::GraphicsAPI;
use i_slint_core::api::{PhysicalSize as PhysicalWindowSize, Window};
use i_slint_core::graphics::RequestedGraphicsAPI;
use i_slint_core::partial_renderer::DirtyRegion;
use i_slint_core::platform::PlatformError;
use i_slint_core::renderer::DrawOutcome;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use wgpu_30 as wgpu;

use crate::SkiaSharedContext;

#[cfg(target_family = "windows")]
mod dx12;
#[cfg(target_vendor = "apple")]
mod metal;
#[cfg(skia_wgpu_vulkan)]
mod vulkan;
// featherplay patch (GPU, change 38): the first window's Skia context, warmed on the thread.
mod warm;
pub(crate) use warm::millis as warm_millis;

/// See [`crate::attachment_color_space`].
pub(crate) fn attachment_color_space(texture: &wgpu::Texture) -> skia_safe::ColorSpace {
    crate::attachment_color_space(crate::TextureEncoding::from_format_is_srgb(
        texture.format().is_srgb(),
    ))
}

/// See [`crate::sampled_texture_color_space`].
#[cfg_attr(not(feature = "unstable-wgpu-30"), allow(dead_code))]
pub(crate) fn sampled_texture_color_space(texture: &wgpu::Texture) -> skia_safe::ColorSpace {
    crate::sampled_texture_color_space(crate::TextureEncoding::from_format_is_srgb(
        texture.format().is_srgb(),
    ))
}

/// Skia rendering surface backed by WGPU. Supports both on-screen rendering (with a
/// window surface) and offscreen rendering into caller-provided textures.
pub struct WGPUSurface {
    pub(crate) gr_context: Rc<RefCell<skia_safe::gpu::DirectContext>>,
    wgpu: Rc<SharedWgpuState>,
    surface_config: RefCell<Option<wgpu::SurfaceConfiguration>>,
    surface: Option<wgpu::Surface<'static>>,
    textures_to_transition_for_sampling: RefCell<Vec<wgpu::Texture>>,
    pub(crate) backend: Backend,
    alpha_modes: Vec<wgpu::CompositeAlphaMode>,
    /// featherplay patch (GPU, change 39): frames are drawn into `kept` and copied out (the
    /// swapchain takes copies), so a frame draws only what changed since the one before.
    keeps: bool,
    /// featherplay patch (GPU, change 39): the window-sized frame of our own; `None` until the
    /// first frame, and after `release_buffer`, during a live resize, and (change 45) once the
    /// window has drawn nothing for [`KEEP_IDLE`].
    kept: Rc<RefCell<Option<KeptFrame>>>,
    /// featherplay patch (GPU, change 45): lets go of `kept` once no frame drew into it for
    /// [`KEEP_IDLE`] (`idle_soon`), and when one last did, on Slint's clock.
    idle: Rc<i_slint_core::timers::Timer>,
    drawn: Rc<Cell<i_slint_core::animations::Instant>>,
    /// featherplay patch (GPU, change 39): how many frames in a row changed most of the window
    /// by themselves (`frame_damage`); from [`WHOLE_RUN`] on, frames go straight to the image.
    whole_frames: Cell<u8>,
    /// featherplay patch (GPU, change 41): when the frames last let go of the textures Skia
    /// kept for reuse and hasn't used for a while (`clean_up`).
    cleaned: Cell<Option<std::time::Instant>>,
    /// featherplay patch (GPU, change 39): the texture a surface with no window draws into as
    /// a window does into its swapchain image ([`WGPUSurface::new_screen`]).
    screen: RefCell<Option<wgpu::Texture>>,
}

/// featherplay patch (GPU, change 39): the frame [`WGPUSurface`] draws into and copies to the
/// swapchain image. The swapchain's images can't be drawn partially (flip-discard: what they
/// held is gone); this one holds the last frame (buffer age 1), so Skia draws only the damage.
struct KeptFrame {
    texture: wgpu::Texture,
    /// It holds the last frame, drawn at `scale`.
    fresh: bool,
    scale: f32,
}

/// featherplay patch (GPU, change 39): a frame that changed at least this share of the window
/// by itself counts as whole (a full-window animation). A wheel scroll moves the page (at most
/// the window less the sidebar and the bars, 65-85 %) and stays on the kept frame: its draw is
/// the page alone, where a whole frame draws the sidebar and the bars too.
const WHOLE_SHARE: f32 = 0.9;
/// featherplay patch (GPU, change 39): after this many whole frames in a row, the next frames
/// are drawn straight into the swapchain image, as before change 39, which saves copying the
/// kept frame (a window's worth of reads and writes on the GPU); the first frame after them
/// repaints the kept frame whole. Two, so a page change's one whole frame costs no second one.
const WHOLE_RUN: u8 = 2;

/// featherplay patch (GPU, change 41): a texture Skia keeps for reuse (a layer's or an opacity
/// group's target, one of a size the window no longer has) goes once it's been unused this
/// long, in ms. Skia would otherwise keep them up to its budget (256 MB), in the graphics
/// card's memory. Flutter's rasterizer lets go of them after 15 s too.
static UNUSED_FOR_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(15_000);
/// featherplay patch (GPU, change 41): how often a frame looks for them, at most.
const CLEAN_UP_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// featherplay patch (GPU, change 45): how long a window that draws nothing keeps its kept
/// frame. The first frame after draws the window whole, into a new one, as every GPU frame did
/// before change 39; one at rest (paused, nothing moving) doesn't hold a window's texture.
const KEEP_IDLE: std::time::Duration = std::time::Duration::from_secs(2);

/// featherplay patch (GPU, change 45): the kept frames let go of for being idle.
#[doc(hidden)]
pub static GPU_KEPT_IDLE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 45): `kept` goes once [`KEEP_IDLE`] passes with no frame
/// drawn into it (`drawn`), or the wait goes on; freed at once: Skia and wgpu let go of a
/// texture a frame used only at a later submission, and an idle window submits nothing.
fn idle_soon(
    timer: &Rc<i_slint_core::timers::Timer>,
    wait: std::time::Duration,
    drawn: Rc<Cell<i_slint_core::animations::Instant>>,
    kept: std::rc::Weak<RefCell<Option<KeptFrame>>>,
    gr_context: std::rc::Weak<RefCell<skia_safe::gpu::DirectContext>>,
    wgpu: std::rc::Weak<SharedWgpuState>,
) {
    let weak_timer = Rc::downgrade(timer);
    timer.start(i_slint_core::timers::TimerMode::SingleShot, wait, move || {
        let (Some(timer), Some(held)) = (weak_timer.upgrade(), kept.upgrade()) else {
            return;
        };
        let idle = i_slint_core::animations::current_tick().duration_since(drawn.get());
        if idle < KEEP_IDLE {
            let (drawn, kept, gr_context, wgpu) =
                (drawn.clone(), kept.clone(), gr_context.clone(), wgpu.clone());
            idle_soon(&timer, KEEP_IDLE - idle, drawn, kept, gr_context, wgpu);
            return;
        }
        if held.borrow_mut().take().is_none() {
            return;
        }
        if let Some(gr_context) = gr_context.upgrade()
            && let Ok(mut gr_context) = gr_context.try_borrow_mut()
        {
            let _ = gr_context.flush_submit_and_sync_cpu();
        }
        if let Some(wgpu) = wgpu.upgrade() {
            let _ = wgpu.device.poll(wgpu::PollType::wait_indefinitely());
        }
        GPU_KEPT_IDLE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
}

/// featherplay patch (GPU, change 44): how many times Skia's GPU memory was compacted after a
/// clean-up let go of a window's worth of spare textures (`clean_up`).
#[doc(hidden)]
pub static GPU_COMPACTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 41): the bytes of the textures the GPU surfaces' frames have
/// let go of so far (`clean_up`).
pub static GPU_SCRATCH_FREED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 41): how long Skia's spare textures stay unused before the
/// frames let go of them (15 s); for featherplay's tests.
#[doc(hidden)]
pub fn keep_spare_textures_for(unused: std::time::Duration) {
    UNUSED_FOR_MS.store(unused.as_millis() as u64, std::sync::atomic::Ordering::Relaxed);
}

/// featherplay patch (GPU, change 39): the physical pixels the GPU surfaces' frames have drawn
/// so far (a kept frame's damage, a straight frame's window), as
/// `software_surface::PRESENTED_PIXELS` counts the software surfaces' presents.
pub static GPU_DRAWN_PIXELS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// featherplay patch (GPU, change 39): the user is sizing the window by its frame (change 15).
fn live_resize() -> bool {
    #[cfg(skia_backend_software)]
    return crate::software_surface::LIVE_RESIZE.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(skia_backend_software))]
    false
}

/// The alpha mode to composite the surface with: a translucent one when the window is
/// transparent, and `Opaque` when it isn't. Metal (CAMetalLayer) only offers `PostMultiplied`,
/// so it has to be a fallback. `None` when the surface advertises nothing suitable.
fn composite_alpha_mode(
    transparent: bool,
    advertised: &[wgpu::CompositeAlphaMode],
) -> Option<wgpu::CompositeAlphaMode> {
    use wgpu::CompositeAlphaMode::{Opaque, PostMultiplied, PreMultiplied};
    let wanted: &[wgpu::CompositeAlphaMode] =
        if transparent { &[PreMultiplied, PostMultiplied] } else { &[Opaque] };
    wanted.iter().copied().find(|mode| advertised.contains(mode))
}

impl WGPUSurface {
    pub fn new_with_surface(
        surface_target: impl Into<i_slint_core::graphics::wgpu_30::SurfaceTarget>,
        size: PhysicalWindowSize,
        requested_graphics_api: Option<RequestedGraphicsAPI>,
    ) -> Result<Self, PlatformError> {
        let (instance, adapter, device, queue, surface) =
            i_slint_core::graphics::wgpu_30::init_instance_adapter_device_queue_surface(
                surface_target,
                requested_graphics_api,
                i_slint_core::graphics::wgpu_30::default_backends_to_avoid(),
            )?;
        Self::init_with_parts(
            Rc::new(SharedWgpuState { instance, adapter, device, queue }),
            surface,
            size,
            false,
        )
    }

    fn init_with_parts(
        wgpu: Rc<SharedWgpuState>,
        surface: wgpu::Surface<'static>,
        size: PhysicalWindowSize,
        transparent: bool,
    ) -> Result<Self, PlatformError> {
        let SharedWgpuState { adapter, device, queue, .. } = &*wgpu;
        #[cfg(target_vendor = "apple")]
        metal::set_layer_contents_gravity(&surface);

        // On iOS a window has no size until UIKit attaches it to a scene,
        // and wgpu rejects a zero-sized configure.
        // Start at 1x1; `resize_event` applies the real size.
        let mut surface_config = surface
            .get_default_config(adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| PlatformError::from("WGPU surface is not compatible with adapter"))?;

        let swapchain_capabilities = surface.get_capabilities(adapter);
        let swapchain_format = swapchain_capabilities
            .formats
            .iter()
            .find(|f| {
                matches!(f, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm)
            })
            .copied()
            .unwrap_or_else(|| swapchain_capabilities.formats[0]);
        surface_config.format = swapchain_format;
        // With only `RENDER_ATTACHMENT`, wgpu makes the CAMetalLayer `framebufferOnly`,
        // which breaks Skia reading back the backdrop for backdrop-blur.
        surface_config.usage |= swapchain_capabilities.usages & wgpu::TextureUsages::COPY_SRC;
        // featherplay patch (GPU, change 39): the kept frame is copied into the image.
        let keeps = swapchain_capabilities.usages.contains(wgpu::TextureUsages::COPY_DST);
        if keeps {
            surface_config.usage |= wgpu::TextureUsages::COPY_DST;
        }
        if let Some(mode) = composite_alpha_mode(transparent, &swapchain_capabilities.alpha_modes) {
            surface_config.alpha_mode = mode;
        }

        // Prefer FIFO modes over the Mailbox that `get_default_config` picks on some backends
        // (it takes the first advertised mode, and DX12 lists Mailbox first), for frame pacing
        // and better energy efficiency. `AutoVsync` falls back to FifoRelaxed and then Fifo, so
        // it is supported everywhere.
        surface_config.present_mode = wgpu::PresentMode::AutoVsync;
        // featherplay patch (GPU): one frame queued, not two. On D3D12 wgpu makes one buffer
        // more than the latency (3 buffers at `get_default_config`'s 2), each a window-sized
        // BGRA image, and a frame reaches the screen a refresh sooner.
        surface_config.desired_maximum_frame_latency = 1;

        let error_scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        surface.configure(device, &surface_config);
        if let Some(e) = spin_on::spin_on(error_scope.pop()) {
            return Err(PlatformError::from(format!("Error configuring WGPU surface: {e}")));
        }

        let backend = Backend::new(adapter, device)?;

        let gr_context = warm::take(device)
            .or_else(|| backend.make_context(adapter, device, queue))
            .ok_or_else(|| PlatformError::from("Failed to create Skia context from WGPU"))?;

        Ok(Self {
            gr_context: Rc::new(gr_context.into()),
            wgpu,
            surface_config: Some(surface_config).into(),
            surface: Some(surface),
            textures_to_transition_for_sampling: RefCell::new(Vec::new()),
            backend,
            alpha_modes: swapchain_capabilities.alpha_modes,
            keeps,
            kept: Default::default(),
            idle: Default::default(),
            drawn: Default::default(),
            whole_frames: Cell::new(0),
            cleaned: Cell::new(None),
            screen: RefCell::new(None),
        })
    }

    pub(crate) fn new_offscreen(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        backend: Backend,
        gr_context: skia_safe::gpu::DirectContext,
    ) -> Self {
        Self {
            gr_context: Rc::new(RefCell::new(gr_context)),
            wgpu: Rc::new(SharedWgpuState { instance, adapter, device, queue }),
            surface_config: None.into(),
            surface: None,
            textures_to_transition_for_sampling: RefCell::new(Vec::new()),
            backend,
            alpha_modes: vec![],
            keeps: false,
            kept: Default::default(),
            idle: Default::default(),
            drawn: Default::default(),
            whole_frames: Cell::new(0),
            cleaned: Cell::new(None),
            screen: RefCell::new(None),
        }
    }

    /// featherplay patch (GPU, change 39): a surface with no window that draws its frames as a
    /// window's surface does, kept frame and all, into a texture of its own standing in for the
    /// swapchain image (BGRA, `size`), on a device made as the window's is (or the one the
    /// shared context's windows use). [`crate::SkiaRenderer::read_screen`] reads it back. For
    /// featherplay's offscreen checks of the GPU's frames.
    #[doc(hidden)]
    pub fn new_screen(
        shared_context: &SkiaSharedContext,
        size: PhysicalWindowSize,
    ) -> Result<Self, PlatformError> {
        let shared = shared_context.0.wgpu_30_state.borrow().upgrade();
        let wgpu = match shared {
            Some(wgpu) => wgpu,
            // featherplay patch (GPU, change 46): as a window's surface, the stack `prepare`
            // made (and its warmed context), else one made now.
            None => {
                let made = take_prepared().unwrap_or_else(make_prepared);
                let wgpu = Rc::new(made.map_err(PlatformError::from)?);
                *shared_context.0.wgpu_30_state.borrow_mut() = Rc::downgrade(&wgpu);
                wgpu
            }
        };
        let backend = Backend::new(&wgpu.adapter, &wgpu.device)?;
        let gr_context = warm::take(&wgpu.device)
            .or_else(|| backend.make_context(&wgpu.adapter, &wgpu.device, &wgpu.queue))
            .ok_or_else(|| PlatformError::from("Failed to create Skia context from WGPU"))?;
        let surface = Self {
            gr_context: Rc::new(RefCell::new(gr_context)),
            wgpu,
            surface_config: None.into(),
            surface: None,
            textures_to_transition_for_sampling: RefCell::new(Vec::new()),
            backend,
            alpha_modes: vec![],
            keeps: true,
            kept: Default::default(),
            idle: Default::default(),
            drawn: Default::default(),
            whole_frames: Cell::new(0),
            cleaned: Cell::new(None),
            screen: RefCell::new(None),
        };
        surface.screen.replace(Some(surface.frame_texture("featherplay screen", size, None)));
        Ok(surface)
    }

    /// featherplay patch (GPU, change 39): a texture to draw frames into, `size` and of `like`'s
    /// format (BGRA without one), cleared through wgpu: wgpu then counts it as written (before
    /// a copy it would clear it otherwise, under what Skia drew behind its back) and leaves it
    /// a colour target, as [`Backend::make_surface`] wraps it.
    fn frame_texture(
        &self,
        label: &'static str,
        size: PhysicalWindowSize,
        like: Option<&wgpu::Texture>,
    ) -> wgpu::Texture {
        let texture = self.wgpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.width.max(1),
                height: size.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: like.map_or(wgpu::TextureFormat::Bgra8Unorm, |t| t.format()),
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.clear(&texture);
        texture
    }

    /// Clears `texture` through wgpu, which then counts it as written (see `draw_frame`).
    fn clear(&self, texture: &wgpu::Texture) {
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Slint frame init"),
            });
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Slint frame init"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.wgpu.queue.submit(Some(encoder.finish()));
    }

    /// featherplay patch (GPU, change 45): see [`idle_soon`].
    fn idle_soon(&self, wait: std::time::Duration) {
        idle_soon(
            &self.idle,
            wait,
            self.drawn.clone(),
            Rc::downgrade(&self.kept),
            Rc::downgrade(&self.gr_context),
            Rc::downgrade(&self.wgpu),
        );
    }

    /// featherplay patch (GPU, change 39): the kept frame to draw this frame into, for `target`,
    /// with its buffer age; `None` to draw `target` whole: a surface that can't keep one, a
    /// live resize (the size changes every frame; the kept frame goes until the drag ends), or
    /// a run of whole frames (the kept frame is then stale).
    fn kept_for(&self, target: &wgpu::Texture, scale: f32) -> Option<(wgpu::Texture, u8)> {
        let mut kept = self.kept.borrow_mut();
        if !self.keeps || live_resize() {
            *kept = None;
            return None;
        }
        if self.whole_frames.get() >= WHOLE_RUN {
            if let Some(kept) = kept.as_mut() {
                kept.fresh = false;
            }
            return None;
        }
        let size = target.size();
        if kept.as_ref().is_some_and(|k| k.texture.size() != size || k.texture.format() != target.format()) {
            *kept = None;
        }
        let kept = kept.get_or_insert_with(|| KeptFrame {
            texture: self.frame_texture(
                "featherplay kept frame",
                PhysicalWindowSize::new(size.width, size.height),
                Some(target),
            ),
            fresh: false,
            scale,
        });
        let age = u8::from(kept.fresh && kept.scale == scale);
        // Fresh again only once this frame is drawn and copied out.
        kept.fresh = false;
        kept.scale = scale;
        Some((kept.texture.clone(), age))
    }

    /// featherplay patch (GPU, change 39): draws a frame for `target`, the swapchain image
    /// (`swapchain`) or the screen: into the kept frame, only what changed, then copied into
    /// `target`; or, without one, straight into `target`, whole. Either way `target` gets a
    /// whole frame and, a swapchain image, is handed back ready to present.
    fn draw_frame(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        target: &wgpu::Texture,
        swapchain: bool,
        scale: f32,
        callback: &dyn Fn(
            &skia_safe::Canvas,
            Option<&mut skia_safe::gpu::DirectContext>,
            u8,
        ) -> Result<Option<DirtyRegion>, PlatformError>,
    ) -> Result<(), PlatformError> {
        let kept = self.kept_for(target, scale);
        let (drawn_into, age) = match &kept {
            Some((texture, age)) => (texture, *age),
            None => {
                // Skia renders through the raw backend queue, invisible to wgpu's usage
                // tracking, so `Queue::present` would treat the frame as never written
                // and clear it. Clear it through wgpu instead before Skia draws; the
                // in-order queue keeps Skia's later-committed work on top.
                self.clear(target);
                (target, 0)
            }
        };
        let straight = kept.is_none() && swapchain;
        let mut skia_surface = if straight {
            self.backend.make_swapchain_surface(gr_context, target)
        } else {
            self.backend.make_surface(gr_context, drawn_into)
        }
        .ok_or_else(|| PlatformError::from("Failed to create Skia surface from WGPU"))?;

        let region = callback(skia_surface.canvas(), Some(gr_context), age)?;

        if straight {
            self.backend.release_swapchain_surface(gr_context, &mut skia_surface)?;
        } else {
            self.backend.release_surface(gr_context, &mut skia_surface)?;
        }

        self.flush_and_submit(gr_context)?;

        // Skia drew via the raw queue behind wgpu's back, and `Queue::present` skips its own
        // transition when the tracker already says PRESENT, so nothing would order the
        // presentation after Skia's work: the clear submission above signals its semaphore
        // before Skia even starts. Referencing the frame texture in a submission of our own
        // makes present wait for it. With a kept frame, its copy into `target` is that
        // submission, and the kept frame goes back to a colour target, as Skia wraps it.
        let mut encoder =
            self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Skia present ordering encoder"),
            });
        if let Some((texture, _)) = &kept {
            encoder.copy_texture_to_texture(
                texture.as_image_copy(),
                target.as_image_copy(),
                target.size(),
            );
            encoder.transition_resources(
                std::iter::empty(),
                std::iter::once(wgpu::TextureTransition {
                    texture,
                    selector: None,
                    state: wgpu::TextureUses::COLOR_TARGET,
                }),
            );
        }
        if swapchain {
            encoder.transition_resources(
                std::iter::empty(),
                std::iter::once(wgpu::TextureTransition {
                    texture: target,
                    selector: None,
                    state: wgpu::TextureUses::PRESENT,
                }),
            );
        }
        self.wgpu.queue.submit(Some(encoder.finish()));

        if kept.is_some()
            && let Some(kept) = self.kept.borrow_mut().as_mut()
        {
            kept.fresh = true;
            self.drawn.set(i_slint_core::animations::current_tick());
            if !self.idle.running() {
                self.idle_soon(KEEP_IDLE);
            }
        }
        let size = target.size();
        let whole = u64::from(size.width) * u64::from(size.height);
        let drawn = region.map_or(whole, |region| {
            ((crate::covered_area(&region) * scale * scale) as u64).min(whole)
        });
        GPU_DRAWN_PIXELS.fetch_add(drawn, std::sync::atomic::Ordering::Relaxed);
        self.clean_up(gr_context, whole * 4);
        Ok(())
    }

    /// featherplay patch (GPU, change 43): the bytes of the resources Skia's cache holds.
    pub(crate) fn gpu_cache_bytes(&self) -> usize {
        self.gr_context.borrow().resource_cache_usage().resource_bytes
    }

    /// featherplay patch (GPU, change 41): lets go of the scratch textures (Skia's spares, for
    /// reuse: none a cover or a cached layer still holds) unused for `UNUSED_FOR_MS`, at most
    /// once every [`CLEAN_UP_EVERY`].
    fn clean_up(&self, gr_context: &mut skia_safe::gpu::DirectContext, window_bytes: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        let unused = std::time::Duration::from_millis(UNUSED_FOR_MS.load(Relaxed));
        let now = std::time::Instant::now();
        if self.cleaned.get().is_some_and(|at| now.duration_since(at) < CLEAN_UP_EVERY.min(unused))
        {
            return;
        }
        self.cleaned.set(Some(now));
        let before = gr_context.resource_cache_usage().resource_bytes;
        gr_context.perform_deferred_cleanup(
            unused,
            skia_safe::gpu::PurgeResourceOptions::ScratchResourcesOnly,
        );
        let freed = before.saturating_sub(gr_context.resource_cache_usage().resource_bytes);
        GPU_SCRATCH_FREED.fetch_add(freed as u64, Relaxed);
        // featherplay patch (GPU, change 44): the textures let go of leave Skia's heaps with
        // holes the D3D12 driver keeps committed, pinned by what still lives there (covers,
        // the glyph atlas): after a run of resizes, 130 MB more than Skia counts, until the
        // device goes. Once a window's worth went, everything Skia holds unused goes too, and
        // its heaps with it; the next frames make again what they need (glyphs, uploads).
        // Skia lets go of what the frames still in flight used once it sees them done, at a
        // submission: synced here, as nothing may be drawn for a while.
        if freed as u64 >= window_bytes {
            gr_context.free_gpu_resources();
            let _ = gr_context.flush_submit_and_sync_cpu();
            GPU_COMPACTIONS.fetch_add(1, Relaxed);
        }
    }

    /// featherplay patch (GPU, change 39): what the screen of a surface made by
    /// [`Self::new_screen`] shows, as RGBA (premultiplied, as drawn); `None` for any other.
    pub(crate) fn read_screen(
        &self,
    ) -> Option<i_slint_core::graphics::SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>>
    {
        let screen = self.screen.borrow().clone()?;
        let size = screen.size();
        let width = size.width as usize * 4;
        let row = (size.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("featherplay screen read"),
            size: u64::from(row) * u64::from(size.height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder =
            self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("featherplay screen read"),
            });
        encoder.copy_texture_to_buffer(
            screen.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            size,
        );
        self.wgpu.queue.submit(Some(encoder.finish()));
        buffer.map_async(wgpu::MapMode::Read, .., |_| {});
        self.wgpu.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let bytes = buffer.get_mapped_range(..).ok()?;
        let mut out = i_slint_core::graphics::SharedPixelBuffer::new(size.width, size.height);
        for (to, from) in out.make_mut_bytes().chunks_exact_mut(width).zip(bytes.chunks(row as usize)) {
            for (to, from) in to.chunks_exact_mut(4).zip(from[..width].chunks_exact(4)) {
                to.copy_from_slice(&[from[2], from[1], from[0], from[3]]);
            }
        }
        Some(out)
    }

    /// Moves `texture` to a color target through wgpu, before Skia draws into it as one.
    /// The application may have left it in another layout, such as by sampling it.
    /// Going through wgpu keeps wgpu's record of the layout true, see `release_vulkan_surface`.
    pub(crate) fn transition_to_color_target(
        &self,
        texture: &wgpu::Texture,
    ) -> Result<(), PlatformError> {
        let needed = match self.backend {
            #[cfg(target_vendor = "apple")]
            Backend::Metal => wgpu::TextureUsages::RENDER_ATTACHMENT,
            #[cfg(target_family = "windows")]
            Backend::Dx12 => wgpu::TextureUsages::RENDER_ATTACHMENT,
            // Skia's Vulkan backend only wraps images it can copy from and into.
            #[cfg(skia_wgpu_vulkan)]
            Backend::Vulkan { .. } => {
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST
            }
        };
        let missing = needed - texture.usage();
        if !missing.is_empty() {
            return Err(format!("The texture to render into lacks {missing:?} usage").into());
        }
        let mut encoder =
            self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Skia render target transition encoder"),
            });
        encoder.transition_resources(
            std::iter::empty(),
            std::iter::once(wgpu::TextureTransition {
                texture,
                selector: None,
                state: wgpu::TextureUses::COLOR_TARGET,
            }),
        );
        self.wgpu.queue.submit(Some(encoder.finish()));
        Ok(())
    }

    /// Transitions any imported wgpu textures to sampling state and flushes
    /// the Skia graphics context. Must be called after rendering to ensure
    /// Skia's GPU work is submitted.
    pub(crate) fn flush_and_submit(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
    ) -> Result<(), PlatformError> {
        let textures_to_transition = self.textures_to_transition_for_sampling.take();
        if !textures_to_transition.is_empty() {
            let mut encoder =
                self.wgpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Skia texture transition encoder"),
                });
            encoder.transition_resources(
                std::iter::empty(),
                textures_to_transition.iter().map(|texture| wgpu::TextureTransition {
                    texture,
                    selector: None,
                    state: wgpu::TextureUses::RESOURCE,
                }),
            );
            self.wgpu.queue.submit(Some(encoder.finish()));
        }

        if gr_context.submit(None) {
            Ok(())
        } else {
            Err("Skia renderer: submitting the rendering to the GPU failed".into())
        }
    }
}

/// The wgpu stack a surface renders with.
///
/// [`SkiaSharedContext`] caches the one the first window created, so that later windows it can
/// serve reuse it instead of creating their own.
/// That cache holds a weak reference and every surface a strong one, so the resources go away
/// with the last surface using them.
/// Were they to outlive the surfaces, they'd be destroyed whenever the last renderer happens to
/// be dropped, and tearing a wgpu device down from a thread-local destructor aborts the process
/// on macOS, where the Metal backend needs an autorelease pool that is gone by then.
/// A window that is still shown owns its surface, so that case remains.
pub(crate) struct SharedWgpuState {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// featherplay patch (GPU): the wgpu stack [`prepare`] is making on a thread of its own, for
/// the first window surface to take ([`WGPUSurface::new`]).
static PREPARED: std::sync::Mutex<
    Option<std::thread::JoinHandle<Result<SharedWgpuState, String>>>,
> = std::sync::Mutex::new(None);

/// featherplay patch (GPU): starts making the instance, adapter, device and queue a window
/// with no graphics API asked for would make (`init_instance_adapter_device_queue_surface`),
/// on a thread, so that the window's first surface finds them made. The adapter is picked
/// without the window's surface; the surface checks it can present to the window.
pub(crate) fn prepare() {
    let mut slot = PREPARED.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = std::thread::Builder::new()
            .name("featherplay-gpu".into())
            .spawn(warm::make_prepared_warm)
            .ok();
    }
}

/// featherplay patch (GPU): what [`prepare`] made, waited for; `None` without one.
fn take_prepared() -> Option<Result<SharedWgpuState, String>> {
    let handle = PREPARED.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    Some(handle.join().unwrap_or_else(|_| Err("preparing the GPU panicked".into())))
}

/// featherplay patch (GPU): as `init_instance_adapter_device_queue_surface` does for no
/// requested graphics API, less the surface, with a smaller view heap, no optional features,
/// FXC as wgpu's shader compiler and no indirect-call validation.
/// `FEATHERPLAY_GPU_FAIL` set fails it as a machine with no adapter would, to test the
/// software fallback.
fn make_prepared() -> Result<SharedWgpuState, String> {
    use i_slint_core::graphics::wgpu_30 as slint_wgpu;
    if std::env::var_os("FEATHERPLAY_GPU_FAIL").is_some() {
        return Err("Failed to find an appropriate adapter: FEATHERPLAY_GPU_FAIL is set".into());
    }
    let backends = slint_wgpu::mask_backends(
        wgpu::Backends::from_env().unwrap_or_default(),
        slint_wgpu::default_backends_to_avoid(),
    );
    // Skia compiles its shaders with FXC itself, and wgpu needs no DXC for its own few, so
    // `Auto` would only load whatever `dxcompiler.dll` it finds on the PATH.
    let mut backend_options = slint_wgpu::default_backend_options();
    backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
    // Without VALIDATION_INDIRECT_CALL: with it the device compiles compute pipelines to check
    // indirect draws (17-20 ms of making it), and nothing here draws indirectly through wgpu.
    let flags =
        wgpu::InstanceFlags::from_build_config() - wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends,
        flags: flags.with_env(),
        backend_options,
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: None,
    });
    let adapter = spin_on::spin_on(wgpu::util::initialize_adapter_from_env_or_default(
        &instance, None,
    ))
    .map_err(|e| format!("Failed to find an appropriate adapter: {e}"))?;
    // wgpu makes its shader-visible view heap this size: a million by default, which is half
    // of making the device (25 of 50 ms on D3D12) and 32 MB. Skia draws through D3D12 with
    // heaps of its own; wgpu only clears and transitions the frame, with no bind group.
    let mut required_limits = adapter.limits();
    required_limits.max_non_sampler_bindings = required_limits.max_non_sampler_bindings.min(65_536);
    let (device, queue) = spin_on::spin_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: None,
        // Skia needs no wgpu feature, and asking for all of them turned on
        // MAPPABLE_PRIMARY_BUFFERS (and wgpu's warning about it on a discrete card).
        required_features: wgpu::Features::empty(),
        required_limits,
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        // featherplay patch (GPU, change 44): wgpu's own textures are the window's (the kept
        // frame, made again for each size), each in a block of its own, so one let go of is
        // given back at once; in a shared block up to 64 MB stayed reserved after resizes.
        memory_hints: wgpu::MemoryHints::Manual {
            suballocated_device_memory_block_size: (4 << 20)..(8 << 20),
        },
        trace: wgpu::Trace::default(),
    }))
    .map_err(|e| format!("Failed to create device: {e}"))?;
    Ok(SharedWgpuState { instance, adapter, device, queue })
}

/// Whether `device` offers everything `settings` asks of it.
///
/// The instance and adapter parts of the settings are covered by
/// [`adapter_matches_graphics_api_request`].
#[cfg(feature = "unstable-wgpu-30")]
fn device_satisfies_settings(
    device: &wgpu::Device,
    settings: &i_slint_core::graphics::wgpu_30::api::WGPUSettings,
) -> bool {
    device.features().contains(settings.device_required_features)
        && settings.device_required_limits.check_limits(&device.limits())
}

fn adapter_matches_graphics_api_request(
    adapter: &wgpu::Adapter,
    requested_graphics_api: Option<&RequestedGraphicsAPI>,
) -> bool {
    let backend = adapter.get_info().backend;

    #[cfg_attr(slint_nightly_test, allow(non_exhaustive_omitted_patterns))]
    match requested_graphics_api {
        None => true,
        Some(RequestedGraphicsAPI::Metal) => backend == wgpu::Backend::Metal,
        Some(RequestedGraphicsAPI::Vulkan) => backend == wgpu::Backend::Vulkan,
        Some(RequestedGraphicsAPI::Direct3D) => backend == wgpu::Backend::Dx12,
        #[cfg(feature = "unstable-wgpu-30")]
        Some(RequestedGraphicsAPI::WGPU30(
            i_slint_core::graphics::wgpu_30::api::WGPUConfiguration::Automatic(settings),
        )) => {
            let backend_bit = match backend {
                wgpu::Backend::Vulkan => wgpu::Backends::VULKAN,
                wgpu::Backend::Metal => wgpu::Backends::METAL,
                wgpu::Backend::Dx12 => wgpu::Backends::DX12,
                wgpu::Backend::Gl => wgpu::Backends::GL,
                wgpu::Backend::BrowserWebGpu => wgpu::Backends::BROWSER_WEBGPU,
                _ => return false,
            };
            settings.backends.contains(backend_bit)
        }
        Some(_) => false,
    }
}

impl crate::Surface for WGPUSurface {
    fn new(
        shared_context: &SkiaSharedContext,
        window_handle: Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
        display_handle: Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
        size: PhysicalWindowSize,
        requested_graphics_api: Option<RequestedGraphicsAPI>,
        transparent: bool,
    ) -> Result<Self, PlatformError> {
        let make_target = || -> Box<dyn wgpu::DisplayAndWindowHandle + 'static> {
            Box::new(WindowAndDisplayHandle(window_handle.clone(), display_handle.clone()))
        };

        #[cfg(feature = "unstable-wgpu-30")]
        let manual_configuration = matches!(
            &requested_graphics_api,
            Some(RequestedGraphicsAPI::WGPU30(
                i_slint_core::graphics::wgpu_30::api::WGPUConfiguration::Manual { .. }
            ))
        );
        #[cfg(not(feature = "unstable-wgpu-30"))]
        let manual_configuration = false;

        #[cfg(feature = "unstable-wgpu-30")]
        #[cfg_attr(slint_nightly_test, allow(non_exhaustive_omitted_patterns))]
        let requested_settings = match &requested_graphics_api {
            Some(RequestedGraphicsAPI::WGPU30(
                i_slint_core::graphics::wgpu_30::api::WGPUConfiguration::Automatic(settings),
            )) => Some(settings.clone()),
            _ => None,
        };

        // try to reuse old / shared graphics primitives from previous windows with matching
        // settings
        if !manual_configuration {
            let shared_state = shared_context.0.wgpu_30_state.borrow().upgrade();
            if let Some(shared) = shared_state {
                #[cfg(feature = "unstable-wgpu-30")]
                let settings_compatible = requested_settings
                    .as_ref()
                    .is_none_or(|settings| device_satisfies_settings(&shared.device, settings));
                #[cfg(not(feature = "unstable-wgpu-30"))]
                let settings_compatible = true;
                if settings_compatible
                    && adapter_matches_graphics_api_request(
                        &shared.adapter,
                        requested_graphics_api.as_ref(),
                    )
                    && let Ok(surface) = shared.instance.create_surface(make_target())
                    && shared.adapter.is_surface_supported(&surface)
                {
                    match Self::init_with_parts(shared, surface, size, transparent) {
                        Ok(surface) => return Ok(surface),
                        Err(err) => {
                            // The shared device may be lost. Drop it and start over.
                            i_slint_core::debug_log!(
                                "Failed to reuse the shared WGPU device: {err} . Re-initializing"
                            );
                            shared_context.0.wgpu_30_state.take();
                        }
                    }
                }
            }
        }

        // featherplay patch (GPU): for a window that asks for no graphics API, the stack
        // `prepare` made, or one made now the same way (a window shown again after its
        // surface was let go of). Its failure is the window's, which falls back to software;
        // an adapter that can't present to this window leaves it to the usual path below.
        if requested_graphics_api.is_none() {
            let wgpu = take_prepared().unwrap_or_else(make_prepared);
            let wgpu = Rc::new(wgpu.map_err(PlatformError::from)?);
            let surface = wgpu
                .instance
                .create_surface(make_target())
                .map_err(|e| format!("Error creating wgpu window surface: {e}"))?;
            if wgpu.adapter.is_surface_supported(&surface) {
                let new_surface = Self::init_with_parts(wgpu.clone(), surface, size, transparent)?;
                *shared_context.0.wgpu_30_state.borrow_mut() = Rc::downgrade(&wgpu);
                return Ok(new_surface);
            }
        }

        let (instance, adapter, device, queue, surface) =
            i_slint_core::graphics::wgpu_30::init_instance_adapter_device_queue_surface(
                make_target(),
                requested_graphics_api,
                i_slint_core::graphics::wgpu_30::default_backends_to_avoid(),
            )?;
        let wgpu = Rc::new(SharedWgpuState { instance, adapter, device, queue });
        let new_surface = Self::init_with_parts(wgpu.clone(), surface, size, transparent)?;
        if !manual_configuration {
            *shared_context.0.wgpu_30_state.borrow_mut() = Rc::downgrade(&wgpu);
        }
        Ok(new_surface)
    }

    fn name(&self) -> &'static str {
        if self.surface.is_some() { "wgpu" } else { "wgpu-texture" }
    }

    // featherplay patch (GPU): for the app's Settings (`on_drawing`).
    fn adapter_name(&self) -> String {
        self.wgpu.adapter.get_info().name
    }

    fn resize_event(&self, size: PhysicalWindowSize) -> Result<(), PlatformError> {
        // featherplay patch (GPU, change 39): a screen takes the new size as a swapchain does.
        let screen_size = self.screen.borrow().as_ref().map(|screen| screen.size());
        if let Some(had) = screen_size
            && (had.width, had.height) != (size.width.max(1), size.height.max(1))
        {
            self.screen.replace(Some(self.frame_texture("featherplay screen", size, None)));
        }
        let mut surface_config_opt = self.surface_config.borrow_mut();
        let (Some(surface_config), Some(surface)) = (surface_config_opt.as_mut(), &self.surface)
        else {
            return Ok(());
        };

        // Skip reconfigure if size hasn't changed — DRM/KMS surfaces don't
        // support being reconfigured.
        if surface_config.width == size.width && surface_config.height == size.height {
            return Ok(());
        }

        {
            let gr_context = &mut self.gr_context.borrow_mut();
            // This is brute force, but for the lack of access to the fences this seems to work: Avoid any pending work so that
            // IDXGISwapChain::ResizeBuffers doesn't complain that the surface is still in use.
            gr_context
                .flush_submit_and_sync_cpu()
                .map_err(|err| format!("Skia renderer: {err}"))?;
        }

        surface_config.width = size.width;
        surface_config.height = size.height;

        surface.configure(&self.wgpu.device, surface_config);
        Ok(())
    }

    fn render(
        &self,
        window: &Window,
        _size: PhysicalWindowSize,
        callback: &dyn Fn(
            &skia_safe::Canvas,
            Option<&mut skia_safe::gpu::DirectContext>,
            u8,
        ) -> Result<Option<DirtyRegion>, PlatformError>,
        pre_present_callback: &RefCell<Option<Box<dyn FnMut()>>>,
    ) -> Result<DrawOutcome, PlatformError> {
        // featherplay patch (GPU, change 39): a screen draws as a window does, less the present.
        let screen = self.screen.borrow().clone();
        if let Some(screen) = screen {
            let gr_context = &mut self.gr_context.borrow_mut();
            self.draw_frame(gr_context, &screen, false, window.scale_factor(), callback)?;
            return Ok(DrawOutcome::Success);
        }
        let (Some(surface), Some(surface_config)) = (&self.surface, &*self.surface_config.borrow())
        else {
            return Err("WGPUSurface::render() called on offscreen surface".into());
        };

        let gr_context = &mut self.gr_context.borrow_mut();

        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => t,
            wgpu::CurrentSurfaceTexture::Occluded => return Ok(DrawOutcome::Occluded),
            wgpu::CurrentSurfaceTexture::Timeout => return Ok(DrawOutcome::Timeout),
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("WGPU surface validation error in get_current_texture".into());
            }
            stale @ (wgpu::CurrentSurfaceTexture::Outdated
            | wgpu::CurrentSurfaceTexture::Suboptimal(_)
            | wgpu::CurrentSurfaceTexture::Lost) => {
                // `Suboptimal` carries a live `SurfaceTexture`; matched with `_` it is not bound,
                // so the value returned by `get_current_texture()` keeps it alive across the
                // `surface.configure()` below — which wgpu forbids ("`SurfaceOutput` must be
                // dropped before a new `Surface` is made"), panicking on the first frame on
                // Wayland. Drop it first. (`Outdated`/`Lost` carry nothing → no-op.)
                drop(stale);
                surface.configure(&self.wgpu.device, surface_config);
                // featherplay patch (GPU, change 39): after a lost or outdated surface the kept
                // frame is repainted whole, in case the device went with it.
                if let Some(kept) = self.kept.borrow_mut().as_mut() {
                    kept.fresh = false;
                }
                match surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(t) => t,
                    _ => return Ok(DrawOutcome::Occluded),
                }
            }
        };

        // featherplay patch (GPU, change 39): the frame is drawn into the kept frame and
        // copied into the image, or straight into the image (`draw_frame`).
        self.draw_frame(gr_context, &frame.texture, true, window.scale_factor(), callback)?;

        if let Some(pre_present_callback) = pre_present_callback.borrow_mut().as_mut() {
            pre_present_callback();
        }

        self.wgpu.queue.present(frame);

        Ok(DrawOutcome::Success)
    }

    fn bits_per_pixel(&self) -> Result<u8, PlatformError> {
        if let Some(surface_config) = &*self.surface_config.borrow() {
            Ok(match surface_config.format {
                wgpu_30::TextureFormat::Rgba8Unorm
                | wgpu_30::TextureFormat::Rgba8UnormSrgb
                | wgpu_30::TextureFormat::Bgra8Unorm
                | wgpu_30::TextureFormat::Bgra8UnormSrgb => 32,
                fmt => return Err(format!("Unsupported surface format {:#?}", fmt).into()),
            })
        } else {
            // All supported render-target formats (Rgba8Unorm, Bgra8Unorm, and sRGB variants) are 32bpp.
            Ok(32)
        }
    }

    // featherplay patch (GPU, change 39): a surface that keeps its frame draws only the damage.
    fn use_partial_rendering(&self) -> bool {
        self.keeps
    }

    // featherplay patch (GPU, change 39): the kept frame goes with a window that shows nothing.
    // featherplay patch (GPU, change 42): and so does everything Skia holds that nothing uses
    // (the layers Slint has just let go of, uploads it can make again, the glyph atlas; a
    // cover's texture stays), freed now: Skia and wgpu let go of what a frame used only at a
    // later submission, and a window that shows nothing submits nothing.
    fn release_buffer(&self) {
        self.kept.take();
        self.idle.stop();
        let gr_context = &mut self.gr_context.borrow_mut();
        gr_context.free_gpu_resources();
        let _ = gr_context.flush_submit_and_sync_cpu();
        let _ = self.wgpu.device.poll(wgpu::PollType::wait_indefinitely());
    }

    // featherplay patch (GPU, change 39): counts the frames in a row that changed most of the
    // window by themselves.
    fn frame_damage(&self, covered: f32) {
        let whole = self.whole_frames.get();
        self.whole_frames.set(if covered >= WHOLE_SHARE { whole.saturating_add(1) } else { 0 });
    }

    #[cfg(feature = "unstable-wgpu-30")]
    fn with_graphics_api(&self, callback: &mut dyn FnMut(GraphicsAPI<'_>)) {
        let api = i_slint_core::graphics::create_graphics_api_wgpu_30(
            self.wgpu.instance.clone(),
            self.wgpu.device.clone(),
            self.wgpu.queue.clone(),
        );
        callback(api)
    }

    #[cfg(any(feature = "unstable-wgpu-29", feature = "unstable-wgpu-30"))]
    fn import_wgpu_texture(
        &self,
        canvas: &skia_safe::Canvas,
        any_wgpu_texture: &i_slint_core::graphics::WGPUTexture,
    ) -> Option<skia_safe::Image> {
        let texture: wgpu_30::Texture = match any_wgpu_texture {
            #[cfg(feature = "unstable-wgpu-30")]
            i_slint_core::graphics::WGPUTexture::WGPU30Texture(texture) => texture.clone(),
            // The enum's variants follow i-slint-core's `unstable-wgpu-*` features, which
            // another crate can enable without this one's — so a texture of a wgpu version
            // this surface wasn't built for can exist even when no arm above names it.
            #[allow(unreachable_patterns)]
            _ => return None,
        };

        // Skia won't submit commands right away, so remember the texture and transition before
        // submitting.
        self.textures_to_transition_for_sampling.borrow_mut().push(texture.clone());

        self.backend.import_texture(canvas, texture)
    }

    fn presentation_may_use_transparency(&self) -> bool {
        use wgpu::CompositeAlphaMode::{PostMultiplied, PreMultiplied};
        self.surface_config.try_borrow().ok().is_some_and(|config| {
            config
                .as_ref()
                .is_some_and(|config| matches!(config.alpha_mode, PreMultiplied | PostMultiplied))
        })
    }

    fn render_snapshot(
        &self,
        size: PhysicalWindowSize,
        render_callback: &mut dyn FnMut(
            &skia_safe::Canvas,
            &mut skia_safe::gpu::DirectContext,
        ) -> Result<(), PlatformError>,
    ) -> Option<
        Result<
            i_slint_core::graphics::SharedPixelBuffer<i_slint_core::graphics::Rgba8Pixel>,
            PlatformError,
        >,
    > {
        // A rendering notifier taking a snapshot runs while `render()` holds the context.
        let gr_context = &mut *self.gr_context.try_borrow_mut().ok()?;
        Some(crate::render_snapshot_on_gpu(gr_context, size, &mut |canvas, gr_context| {
            render_callback(canvas, gr_context)?;
            self.flush_and_submit(gr_context)
        }))
    }

    fn set_transparent(&self, transparent: bool) -> Result<(), PlatformError> {
        // DXGI's `ResizeBuffers`, which wgpu uses to reconfigure a swap chain, can't change
        // its alpha mode.
        if self.wgpu.adapter.get_info().backend == wgpu::Backend::Dx12 {
            return Ok(());
        }
        let Some(mode) = composite_alpha_mode(transparent, &self.alpha_modes) else {
            return Ok(());
        };

        let mut surface_config_opt = self.surface_config.borrow_mut();
        let (Some(surface_config), Some(surface)) = (surface_config_opt.as_mut(), &self.surface)
        else {
            return Ok(());
        };
        if surface_config.alpha_mode != mode {
            surface_config.alpha_mode = mode;
            surface.configure(&self.wgpu.device, surface_config);
        }
        Ok(())
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn free_gpu_resources(&self) {
        self.gr_context.borrow_mut().free_gpu_resources();
    }
}

struct WindowAndDisplayHandle(
    Arc<dyn raw_window_handle::HasWindowHandle + Send + Sync>,
    Arc<dyn raw_window_handle::HasDisplayHandle + Send + Sync>,
);

impl raw_window_handle::HasWindowHandle for WindowAndDisplayHandle {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        self.0.window_handle()
    }
}

impl raw_window_handle::HasDisplayHandle for WindowAndDisplayHandle {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        self.1.display_handle()
    }
}

pub(crate) enum Backend {
    #[cfg(target_vendor = "apple")]
    Metal,
    #[cfg(target_family = "windows")]
    Dx12,
    #[cfg(skia_wgpu_vulkan)]
    Vulkan {
        /// The family Skia has to hand the swapchain image back to, see
        /// [`Backend::release_swapchain_surface`].
        queue_family_index: u32,
    },
}

impl Backend {
    pub(crate) fn new(
        adapter: &wgpu::Adapter,
        _device: &wgpu::Device,
    ) -> Result<Self, PlatformError> {
        match adapter.get_info().backend {
            wgpu_30::Backend::Noop => {
                Err(PlatformError::from("Cannot use WGPU Noop backend with Skia"))
            }
            #[cfg(skia_wgpu_vulkan)]
            wgpu_30::Backend::Vulkan => Ok(Self::Vulkan {
                // SAFETY: `_device` is a Vulkan device, as the adapter's backend just said.
                queue_family_index: unsafe { vulkan::queue_family_index(_device) }.ok_or_else(
                    || {
                        PlatformError::from(
                            "Cannot query the queue family of the WGPU Vulkan device",
                        )
                    },
                )?,
            }),
            #[cfg(target_vendor = "apple")]
            wgpu_30::Backend::Metal => Ok(Self::Metal),
            #[cfg(target_family = "windows")]
            wgpu_30::Backend::Dx12 => Ok(Self::Dx12),
            other => Err(PlatformError::from(format!(
                "Unsupported WGPU backend for use with Skia: {}",
                other
            ))),
        }
    }

    pub(crate) fn make_context(
        &self,
        _adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Option<skia_safe::gpu::DirectContext> {
        match self {
            #[cfg(target_vendor = "apple")]
            Self::Metal => metal::make_metal_context(device, queue),
            #[cfg(target_family = "windows")]
            Self::Dx12 => unsafe { dx12::make_dx12_context(&_adapter, &device, &queue) },
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { .. } => unsafe { vulkan::make_vulkan_context(device, queue) },
        }
    }

    /// Wraps `texture` for Skia to draw into, as the color target
    /// [`WGPUSurface::transition_to_color_target`] made it.
    /// Pair every call with [`Self::release_surface`].
    pub(crate) fn make_surface(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        texture: &wgpu::Texture,
    ) -> Option<skia_safe::Surface> {
        match self {
            #[cfg(target_vendor = "apple")]
            Self::Metal => unsafe { metal::make_metal_surface(gr_context, texture) },
            // featherplay patch (GPU, change 39): wgpu made it a colour target.
            #[cfg(target_family = "windows")]
            Self::Dx12 => unsafe {
                dx12::make_dx12_surface(
                    gr_context,
                    texture,
                    windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATE_RENDER_TARGET,
                )
            },
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { .. } => unsafe {
                vulkan::make_vulkan_surface(
                    gr_context,
                    texture,
                    skia_safe::gpu::vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                )
            },
        }
    }

    /// Like [`Self::make_surface`], but for the swapchain image handed out by
    /// [`wgpu::Surface::get_current_texture`].
    ///
    /// wgpu returns surface textures to their `PRESENT` state at the end of every submission,
    /// so that is the layout Skia finds the image in, not the color-attachment one a plain
    /// render target is left in. Pair every call with [`Self::release_swapchain_surface`].
    pub(crate) fn make_swapchain_surface(
        &self,
        gr_context: &mut skia_safe::gpu::DirectContext,
        texture: &wgpu::Texture,
    ) -> Option<skia_safe::Surface> {
        match self {
            #[cfg(target_vendor = "apple")]
            Self::Metal => unsafe { metal::make_metal_surface(gr_context, texture) },
            #[cfg(target_family = "windows")]
            Self::Dx12 => unsafe {
                dx12::make_dx12_surface(
                    gr_context,
                    texture,
                    windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_STATE_PRESENT,
                )
            },
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { .. } => unsafe {
                vulkan::make_vulkan_surface(
                    gr_context,
                    texture,
                    skia_safe::gpu::vk::ImageLayout::PRESENT_SRC_KHR,
                )
            },
        }
    }

    /// Hands a surface made by [`Self::make_swapchain_surface`] back in the state
    /// [`wgpu::Queue::present`] expects to find it in.
    pub(crate) fn release_swapchain_surface(
        &self,
        _gr_context: &mut skia_safe::gpu::DirectContext,
        _skia_surface: &mut skia_safe::Surface,
    ) -> Result<(), PlatformError> {
        match self {
            // Metal and D3D12 have no image layout for Skia to hand back.
            #[cfg(target_vendor = "apple")]
            Self::Metal => Ok(()),
            #[cfg(target_family = "windows")]
            Self::Dx12 => Ok(()),
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { queue_family_index } => vulkan::release_vulkan_surface(
                _gr_context,
                _skia_surface,
                skia_safe::gpu::vk::ImageLayout::PRESENT_SRC_KHR,
                *queue_family_index,
            ),
        }
    }

    /// Hands a surface made by [`Self::make_surface`] back as the color target wgpu records it
    /// as, whatever layouts Skia moved it through while drawing.
    pub(crate) fn release_surface(
        &self,
        _gr_context: &mut skia_safe::gpu::DirectContext,
        _skia_surface: &mut skia_safe::Surface,
    ) -> Result<(), PlatformError> {
        match self {
            // Metal and D3D12 have no image layout for Skia to hand back.
            #[cfg(target_vendor = "apple")]
            Self::Metal => Ok(()),
            #[cfg(target_family = "windows")]
            Self::Dx12 => Ok(()),
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { queue_family_index } => vulkan::release_vulkan_surface(
                _gr_context,
                _skia_surface,
                skia_safe::gpu::vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
                *queue_family_index,
            ),
        }
    }

    #[cfg_attr(not(feature = "unstable-wgpu-30"), allow(dead_code))]
    pub(crate) fn import_texture(
        &self,
        canvas: &skia_safe::Canvas,
        texture: wgpu::Texture,
    ) -> Option<skia_safe::Image> {
        match self {
            #[cfg(target_vendor = "apple")]
            Self::Metal => unsafe { metal::import_metal_texture(canvas, texture) },
            #[cfg(target_family = "windows")]
            Self::Dx12 => unsafe { dx12::import_dx12_texture(canvas, texture) },
            #[cfg(skia_wgpu_vulkan)]
            Self::Vulkan { .. } => unsafe { vulkan::import_vulkan_texture(canvas, texture) },
        }
    }
}
