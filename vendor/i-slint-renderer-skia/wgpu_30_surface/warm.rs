// featherplay patch (GPU, change 38): the first window's Skia context, made on the
// `featherplay-gpu` thread with the device (`super::prepare`) and drawn with once there.
// Ganesh makes a pipeline the first time a kind of draw reaches it, and on D3D12 each one
// is an HLSL compile through FXC, inside the frame: the window's first frame took 84-110 ms
// to record and the next ones 40-63 (2026-11-27). Drawn here first, those pipelines are
// in the context the window takes over. They depend on the target's format and the
// context's options, so the target is the swapchain's format and the context is made as
// the window's would be (`Backend::make_context`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use skia_safe::gpu::DirectContext;
use wgpu_30 as wgpu;

use super::{Backend, SharedWgpuState};

/// The warmed context, for the surface made on `device` to take.
struct Warmed {
    device: wgpu::Device,
    context: DirectContext,
}

// SAFETY: a Ganesh context isn't tied to the thread that made it (the D3D12 objects under it
// are free-threaded); it must only be used by one thread at a time. The `featherplay-gpu`
// thread has submitted, waited for and let go of everything it drew before the context
// goes in here, and whoever takes it out is its only user from then on.
unsafe impl Send for Warmed {}

static WARMED: Mutex<Option<Warmed>> = Mutex::new(None);

/// How long the warm-up took, in ms; 0 until one is done.
static WARM_MS: AtomicU32 = AtomicU32::new(0);

/// The warm-up target's side, in pixels: the pipelines don't depend on the size.
const SIDE: u32 = 256;

/// [`super::make_prepared`], then the warm-up on the same thread, unless
/// `FEATHERPLAY_GPU_WARM` is `0` (to measure without it).
pub(super) fn make_prepared_warm() -> Result<SharedWgpuState, String> {
    let state = super::make_prepared()?;
    if std::env::var_os("FEATHERPLAY_GPU_WARM").is_some_and(|v| v == "0") {
        return Ok(state);
    }
    let started = std::time::Instant::now();
    if let Some(context) = warm(&state) {
        *WARMED.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Warmed { device: state.device.clone(), context });
        WARM_MS.store(started.elapsed().as_millis().max(1) as u32, Ordering::Relaxed);
    }
    Ok(state)
}

/// The warmed context when it was made on `device`; it's taken once either way.
pub(super) fn take(device: &wgpu::Device) -> Option<DirectContext> {
    let warmed = WARMED.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    (warmed.device == *device).then_some(warmed.context)
}

/// See [`crate::gpu_warm_millis`].
pub(crate) fn millis() -> Option<u32> {
    Some(WARM_MS.load(Ordering::Relaxed)).filter(|&ms| ms > 0)
}

fn warm(state: &SharedWgpuState) -> Option<DirectContext> {
    let backend = Backend::new(&state.adapter, &state.device).ok()?;
    let mut context = backend.make_context(&state.adapter, &state.device, &state.queue)?;
    // The format `init_with_parts` picks on D3D12, whose surfaces list BGRA first.
    let texture = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Skia warm-up target"),
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut surface = backend.make_swapchain_surface(&mut context, &texture)?;
    draw(surface.canvas());
    backend.release_swapchain_surface(&mut context, &mut surface).ok()?;
    // Compiles the pipelines, and waits for the GPU before the texture goes.
    context.flush_submit_and_sync_cpu().ok()?;
    drop(surface);
    drop(texture);
    // The pipelines stay; the scratch textures and layers drawn here go.
    context.purge_unlocked_resources(skia_safe::gpu::PurgeResourceOptions::ScratchResourcesOnly);
    Some(context)
}

/// One of each kind of draw the app's pages make, as `itemrenderer.rs` makes them: fills,
/// rounded rectangles and their borders (and the rings and layers drawn into images of the
/// window's format), circles, icon paths, gradients, rounded clips, images with alpha and
/// scaled, drop shadow masks (A8, blurred), colorized images, text, and the faded rows'
/// atlas draw.
fn draw(canvas: &skia_safe::Canvas) {
    use skia_safe::{
        BlendMode, BlurStyle, Color, Color4f, FilterMode, ImageInfo, MaskFilter, Paint, PaintStyle,
        PathBuilder, RRect, RSXform, Rect, TileMode,
    };
    canvas.clear(Color::from_rgb(18, 18, 18));
    let mut fill = Paint::default();
    fill.set_color(Color::from_argb(255, 40, 40, 40));
    let mut aa = fill.clone();
    aa.set_anti_alias(true);
    let mut border = aa.clone();
    border.set_style(PaintStyle::Stroke);
    border.set_stroke_width(1.5);
    let mut faded = Paint::default();
    faded.set_alpha_f(0.5);

    canvas.draw_rect(Rect::from_xywh(0., 0., 120., 40.), &fill);
    let card = RRect::new_rect_xy(Rect::from_xywh(4.5, 50.5, 100., 60.), 12., 12.);
    canvas.draw_rrect(card, &aa);
    canvas.draw_rrect(card, &border);
    canvas.draw_rrect(RRect::new_rect_xy(Rect::from_xywh(130., 10., 32., 32.), 16., 16.), &aa);
    canvas.draw_circle((200., 26.), 9.5, &aa);

    let mut play = PathBuilder::new();
    play.move_to((10., 120.)).line_to((26., 130.)).line_to((10., 140.)).close();
    canvas.draw_path(&play.detach(), &aa);
    let mut heart = PathBuilder::new();
    heart
        .move_to((50., 140.))
        .cubic_to((30., 125.), (40., 112.), (50., 122.))
        .cubic_to((60., 112.), (70., 125.), (50., 140.))
        .close();
    let heart = heart.detach();
    canvas.draw_path(&heart, &aa);
    let mut line = border.clone();
    line.set_stroke_cap(skia_safe::paint::Cap::Round);
    line.set_stroke_width(2.);
    canvas.draw_path(&heart, &line);

    let stops = [
        Color4f::new(0.1, 0.1, 0.1, 1.),
        Color4f::new(0.4, 0.2, 0.6, 0.8),
        Color4f::new(0., 0., 0., 0.),
    ];
    let gradient = |colors: &[Color4f], pos: &[f32]| -> Option<skia_safe::Shader> {
        let colors = crate::gradient_colors(colors, pos);
        skia_safe::gradient::shaders::linear_gradient(
            ((0., 150.), (0., 250.)),
            &skia_safe::gradient::Gradient::new(
                colors,
                skia_safe::gradient::Interpolation {
                    in_premul: skia_safe::gradient::interpolation::InPremul::Yes,
                    color_space: skia_safe::gradient::interpolation::ColorSpace::SRGB,
                    ..Default::default()
                },
            ),
            None,
        )
    };
    for (colors, pos, x) in
        [(&stops[..2], &[0., 1.][..], 0.), (&stops[..], &[0., 0.4, 1.][..], 60.)]
    {
        let mut paint = Paint::default();
        paint.set_dither(true);
        paint.set_shader(gradient(colors, pos));
        canvas.draw_rect(Rect::from_xywh(x, 150., 50., 100.), &paint);
    }
    let radial = skia_safe::gradient::shaders::radial_gradient(
        ((0., 0.), 1.),
        &skia_safe::gradient::Gradient::new(
            crate::gradient_colors(&stops[..2], &[0., 1.]),
            skia_safe::gradient::Interpolation {
                in_premul: skia_safe::gradient::interpolation::InPremul::Yes,
                color_space: skia_safe::gradient::interpolation::ColorSpace::SRGB,
                ..Default::default()
            },
        ),
        &skia_safe::Matrix::scale((40., 30.)),
    );
    let mut paint = Paint::default();
    paint.set_dither(true);
    paint.set_shader(radial);
    canvas.draw_rect(Rect::from_xywh(120., 150., 50., 50.), &paint);

    // A cover: an RGBA raster image, drawn scaled under a rounded clip, and faded.
    let info =
        crate::image_info((8, 8), skia_safe::ColorType::RGBA8888, skia_safe::AlphaType::Premul);
    let pixels: Vec<u8> = (0..8 * 8 * 4).map(|i| (i * 37 % 251) as u8 | 0x0f).collect();
    if let Some(cover) =
        skia_safe::images::raster_from_data(&info, skia_safe::Data::new_copy(&pixels), 8 * 4)
    {
        canvas.save();
        canvas.clip_rrect(
            RRect::new_rect_xy(Rect::from_xywh(180., 60., 64., 64.), 8., 8.),
            None,
            true,
        );
        canvas.concat(
            &skia_safe::Matrix::rect_2_rect(
                Rect::from_xywh(0., 0., 8., 8.),
                Rect::from_xywh(180., 60., 64., 64.),
                None,
            )
            .unwrap_or_default(),
        );
        canvas.draw_image_with_sampling_options(&cover, (0., 0.), FilterMode::Linear, None);
        canvas.draw_image_with_sampling_options(&cover, (0., 0.), FilterMode::Linear, Some(&faded));
        canvas.restore();
        canvas.draw_image(&cover, (180., 130.), None);
        // The faded rows: sprites of one image, nearest.
        let xform = [RSXform::new(1., 0., (180., 140.)), RSXform::new(1., 0., (180., 141.))];
        let tex = [Rect::from_xywh(0., 0., 8., 1.), Rect::from_xywh(0., 1., 8., 1.)];
        canvas.draw_atlas(
            &cover,
            &xform,
            &tex,
            None,
            BlendMode::SrcOver,
            FilterMode::Nearest,
            None,
            &fill,
        );
        let tiled = cover.to_shader((TileMode::Repeat, TileMode::Repeat), FilterMode::Linear, None);
        let mut paint = Paint::default();
        paint.set_shader(tiled);
        canvas.save();
        canvas.clip_rect(Rect::from_xywh(200., 200., 40., 40.), None, false);
        canvas.draw_paint(&paint);
        canvas.restore();
        // A colorized icon, as `colorize_image` makes it.
        let mut paint = Paint::default();
        paint.set_image_filter(skia_safe::image_filters::blend(
            BlendMode::SrcIn,
            skia_safe::image_filters::image(cover.clone(), None, None, None),
            skia_safe::image_filters::shader(
                crate::color_shader(&i_slint_core::Color::from_rgb_u8(200, 80, 90)),
                None,
            ),
            None,
        ));
        if let Some(mut layer) = canvas.new_surface(&info, None) {
            layer.canvas().clear(Color::TRANSPARENT);
            layer.canvas().draw_paint(&paint);
            canvas.draw_image(layer.image_snapshot(), (220., 130.), None);
        }
    }

    // A layer and a ring, in the window's format, drawn back with alpha.
    let layer_info = ImageInfo::new(
        (48, 48),
        canvas.image_info().color_type(),
        skia_safe::AlphaType::Premul,
        crate::srgb_color_space(),
    );
    if let Some(mut layer) = canvas.new_surface(&layer_info, None) {
        layer.canvas().clear(Color::TRANSPARENT);
        layer
            .canvas()
            .draw_rrect(RRect::new_rect_xy(Rect::from_xywh(1., 1., 46., 46.), 6., 6.), &border);
        let image = layer.image_snapshot();
        canvas.draw_image(&image, (10., 200.), None);
        canvas.draw_image_with_sampling_options(
            &image,
            (60.5, 200.),
            FilterMode::Linear,
            Some(&faded),
        );
    }

    // Drop shadows: a blurred mask (A8), drawn in the shadow's colour, around an opaque card.
    for sigma in [2., 12.] {
        let Some(mut mask) = canvas.new_surface(&ImageInfo::new_a8((64, 64)), None) else { break };
        let mut paint = Paint::default();
        paint.set_color(Color::BLACK);
        paint.set_anti_alias(true);
        paint.set_mask_filter(MaskFilter::blur(BlurStyle::Normal, sigma, None));
        mask.canvas().clear(Color::TRANSPARENT);
        mask.canvas()
            .draw_rrect(RRect::new_rect_xy(Rect::from_xywh(16., 16., 32., 32.), 8., 8.), &paint);
        let mut shadow = Paint::default();
        shadow.set_color(Color::from_argb(120, 0, 0, 0));
        canvas.save();
        canvas.clip_rect(
            Rect::from_xywh(120., 210., 20., 20.),
            skia_safe::ClipOp::Difference,
            false,
        );
        canvas.draw_image(mask.image_snapshot(), (100., 190.), Some(&shadow));
        canvas.restore();
    }

    // Text at the app's sizes, in the glyph atlas.
    if let Some(typeface) =
        skia_safe::FontMgr::new().legacy_make_typeface(None, skia_safe::FontStyle::normal())
    {
        let mut paint = Paint::default();
        paint.set_color(Color::WHITE);
        for (size, y) in [(13., 20.), (16., 40.), (28., 70.)] {
            let mut font = skia_safe::Font::from_typeface(typeface.clone(), size);
            font.set_subpixel(true);
            canvas.draw_str("Warm up 0123", (130., y + 60.), &font, &paint);
            paint.set_alpha_f(0.6);
        }
    }
}

