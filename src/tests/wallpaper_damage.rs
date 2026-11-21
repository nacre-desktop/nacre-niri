//! NN0053: a video wallpaper frame repaints only the wallpaper that opaque windows leave visible.

use niri_config::Config;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::Layer;
use smithay::reexports::wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor;
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::{ClientId, LayerConfigureProps};
use super::overview_raster::RasterOutput;
use super::Fixture;

fn map_window(f: &mut Fixture, client: ClientId) -> WlSurface {
    let window = f.client(client).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(client);
    let window = f.client(client).window(&surface);
    // An opaque single-pixel buffer, so the surface has no alpha and is fully opaque.
    let buffer = window.spbm.create_u32_rgba_buffer(
        u32::MAX / 3,
        u32::MAX / 2,
        u32::MAX,
        u32::MAX,
        &window.qh,
        (),
    );
    let (_, configure) = window.configures_received.last().unwrap();
    let (w, h) = configure.size;
    window.surface.attach(Some(&buffer), 0, 0);
    window.set_size(w as u16, h as u16);
    window.ack_last_and_commit();
    f.double_roundtrip(client);
    surface
}

fn show_wallpaper_frame(f: &mut Fixture, client: ClientId, surface: &WlSurface, frame: u32) {
    let layer = f.client(client).layer(surface);
    let red = u32::MAX / 8 * (frame % 8);
    let buffer =
        layer
            .spbm
            .create_u32_rgba_buffer(red, u32::MAX / 4, u32::MAX / 2, u32::MAX, &layer.qh, ());
    let (_, configure) = *layer.configures_received.last().unwrap();
    layer.surface.attach(Some(&buffer), 0, 0);
    layer.surface.damage_buffer(0, 0, 1, 1);
    layer.set_size(configure.size.0 as u16, configure.size.1 as u16);
    if frame == 0 {
        layer.ack_last_and_commit();
    } else {
        layer.commit();
    }
    f.double_roundtrip(client);
}

#[test]
fn egl_wallpaper_frame_repaints_only_visible_wallpaper() {
    // The laptop's shape: eDP-1 2880x1800 at 1.5 and DP-1 3440x1440 at 1, Nacre's window rules.
    let config = Config::parse_mem(
        r##"
        output "headless-1" { scale 1.5; }
        output "headless-2" { scale 1.0; }
        layout {
            gaps 6
            default-column-width { proportion 0.5; }
            border { on; width 1; }
            focus-ring { off; }
            background-color "transparent"
        }
        animations { off; }
        window-rule {
            geometry-corner-radius 10
            clip-to-geometry true
        }
        layer-rule {
            match namespace="^nacre-background$"
            place-within-backdrop true
        }
    "##,
    )
    .unwrap();
    let mut f = Fixture::with_config(config);
    f.niri_state().backend.headless().add_renderer().unwrap();
    f.add_output(1, (2880, 1800));
    f.add_output(2, (3440, 1440));
    let client = f.add_client();

    let mut outputs = Vec::new();
    for index in [1, 2] {
        f.niri_focus_output(index);
        let windows = [map_window(&mut f, client), map_window(&mut f, client)];
        let output = f.client(client).output(&format!("headless-{index}"));
        let layer =
            f.client(client)
                .create_layer(Some(&output), Layer::Background, "nacre-background");
        let wallpaper = layer.surface.clone();
        layer.set_configure_props(LayerConfigureProps {
            anchor: Some(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right),
            ..Default::default()
        });
        layer.commit();
        f.double_roundtrip(client);
        show_wallpaper_frame(&mut f, client, &wallpaper, 0);
        outputs.push((index, windows, wallpaper, RasterOutput::new(&mut f, index)));
    }

    for (index, windows, wallpaper, raster) in &mut outputs {
        let index = *index;
        let size = f.niri_output(index).current_mode().unwrap().size;
        let full = i64::from(size.w) * i64::from(size.h);
        raster.compare(&mut f, index, "first frame");
        for frame in 1..4 {
            show_wallpaper_frame(&mut f, client, wallpaper, frame);
            let damaged = raster.compare(&mut f, index, &format!("wallpaper frame {frame}"));
            // Gaps, rounded corners and borders: under 5%. Redrawing the windows was the whole
            // output.
            assert!(
                damaged * 20 < full,
                "output {index} wallpaper frame {frame} damaged {damaged} of {full} pixels"
            );
        }
        // Closing a window uncovers wallpaper that changed behind it; the frame must stay exact.
        let window = f.client(client).window(&windows[1]);
        window.surface.attach(None, 0, 0);
        window.surface.commit();
        f.double_roundtrip(client);
        for frame in 4..6 {
            show_wallpaper_frame(&mut f, client, wallpaper, frame);
            raster.compare(
                &mut f,
                index,
                &format!("after close, wallpaper frame {frame}"),
            );
        }
    }
}
