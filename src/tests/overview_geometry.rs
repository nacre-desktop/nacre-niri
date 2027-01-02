//! The `egl_` test prefix follows the EGL sandbox filter in flake.nix.

use std::time::Duration;

use niri_config::animations::{Curve, EasingParams, Kind};
use niri_config::Config;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::Element as _;
use smithay::utils::{Point, Rectangle, Scale, Transform};
use wayland_client::protocol::wl_pointer::ButtonState;

use super::Fixture;
use crate::layout::{StackNameEdit, StacksControl, StacksHit};
use crate::niri::{Niri, OutputRenderElements};
use crate::render_helpers::{render_to_vec as render_pixels, RenderCtx, RenderTarget};

/// The zoom at which three stacks fit side by side on the narrower test output, 1920 wide.
const THREE_STACKS_ZOOM: f64 = (1920. - 2. * 24. - 2. * 24.) / (3. * 1920.);

fn fixture() -> Fixture {
    fixture_with_workspace_shadow(true)
}

fn fixture_with_workspace_shadow(off: bool) -> Fixture {
    fixture_config(true, off, None)
}

fn fixture_with_zoom(zoom: f64) -> Fixture {
    fixture_config(true, true, Some(zoom))
}

fn fixture_config(stacks: bool, off: bool, zoom: Option<f64>) -> Fixture {
    let mut config = Config::parse_mem(
        "output \"headless-1\" { scale 1.5; }\noutput \"headless-2\" { scale 1.0; }",
    )
    .unwrap();
    config.layout.stacks.enabled = stacks;
    config.overview.workspace_shadow.off = off;
    if let Some(zoom) = zoom {
        config.overview.zoom = zoom;
    }
    config.animations.overview_open_close.0.kind = Kind::Easing(EasingParams {
        duration_ms: 1000,
        curve: Curve::Linear,
    });
    let mut fixture = Fixture::with_config(config);
    fixture
        .niri_state()
        .backend
        .headless()
        .add_renderer()
        .unwrap();
    fixture.add_output(1, (2880, 1800));
    fixture.add_output(2, (3440, 1440));
    fixture
}

fn create_window(
    fixture: &mut Fixture,
    client: super::client::ClientId,
    w: u16,
    h: u16,
) -> wayland_client::protocol::wl_surface::WlSurface {
    let surface = {
        let window = fixture.client(client).create_window();
        let surface = window.surface.clone();
        window.commit();
        surface
    };
    fixture.roundtrip(client);
    let window = fixture.client(client).window(&surface);
    let buffer = window.spbm.create_u32_rgba_buffer(
        u32::MAX / 4,
        u32::MAX / 2,
        u32::MAX,
        u32::MAX,
        &window.qh,
        (),
    );
    window.surface.attach(Some(&buffer), 0, 0);
    window.set_size(w, h);
    window.ack_last_and_commit();
    fixture.double_roundtrip(client);
    surface
}

fn output_elements(
    fixture: &mut Fixture,
    output_idx: u8,
) -> (
    Vec<OutputRenderElements<smithay::backend::renderer::gles::GlesRenderer>>,
    f64,
) {
    output_elements_for_target(fixture, output_idx, RenderTarget::Output)
}

fn output_elements_for_target(
    fixture: &mut Fixture,
    output_idx: u8,
    target: RenderTarget,
) -> (
    Vec<OutputRenderElements<smithay::backend::renderer::gles::GlesRenderer>>,
    f64,
) {
    let output = fixture.niri_output(output_idx);
    fixture.niri().update_render_elements(Some(&output));
    let scale = output.current_scale().fractional_scale();
    let state = &mut fixture.state.server.state;
    let niri = &state.niri;
    let elements = state
        .backend
        .with_primary_renderer(|renderer| {
            niri.render_to_vec(
                RenderCtx {
                    renderer,
                    target,
                    xray: None,
                    scale_override: None,
                },
                &output,
                false,
            )
        })
        .expect("headless EGL renderer");
    (elements, scale)
}

fn damage_tracker(fixture: &Fixture, output_idx: u8) -> OutputDamageTracker {
    let output = fixture.niri_output(output_idx);
    OutputDamageTracker::new(
        output.current_mode().unwrap().size,
        output.current_scale().fractional_scale(),
        output.current_transform(),
    )
}

fn cached_preview_bounds(
    elements: &[OutputRenderElements<smithay::backend::renderer::gles::GlesRenderer>],
    scale: f64,
) -> Vec<Rectangle<i32, smithay::utils::Physical>> {
    elements
        .iter()
        .filter_map(|element| match element {
            OutputRenderElements::StackOverview(
                crate::layout::StackOverviewRenderElement::CachedPreview(preview),
            ) => Some(preview.geometry(Scale::from(scale))),
            _ => None,
        })
        .collect()
}

fn damage_covers_preview(
    damage: &[Rectangle<i32, smithay::utils::Physical>],
    rects: &[Rectangle<i32, smithay::utils::Physical>],
) -> bool {
    rects
        .iter()
        .any(|rect| rect.subtract_rects(damage.iter().copied()).is_empty())
}

fn assert_red_preview_pixels(
    fixture: &mut Fixture,
    output_idx: u8,
    elements: &[OutputRenderElements<smithay::backend::renderer::gles::GlesRenderer>],
    previews: &[Rectangle<i32, smithay::utils::Physical>],
) {
    let output = fixture.niri_output(output_idx);
    let size = output.current_mode().unwrap().size;
    let scale = Scale::from(output.current_scale().fractional_scale());
    let pixels = fixture
        .niri_state()
        .backend
        .with_primary_renderer(|renderer| {
            render_pixels(
                renderer,
                size,
                scale,
                Transform::Normal,
                Fourcc::Abgr8888,
                elements.iter().rev(),
            )
            .unwrap()
        })
        .unwrap();
    assert!(
        previews.iter().any(|rect| {
            (rect.loc.y..rect.loc.y + rect.size.h).any(|y| {
                (rect.loc.x..rect.loc.x + rect.size.w).any(|x| {
                    let offset = (y as usize * size.w as usize + x as usize) * 4;
                    let pixel = &pixels[offset..offset + 4];
                    pixel[0] > 240 && pixel[1] < 10 && pixel[2] < 10 && pixel[3] > 240
                })
            })
        }),
        "output {output_idx} did not draw the updated hidden window inside its preview"
    );
}

fn set_time(niri: &mut Niri, time: Duration) {
    let now = niri.clock.now();
    niri.clock.set_unadjusted(now);
    let _ = niri.clock.now();
    niri.clock.set_unadjusted(Duration::ZERO);
    niri.clock.set_rate(1.0);
    let _ = niri.clock.now();
    niri.clock.set_unadjusted(time);
    let _ = niri.clock.now();
    niri.clock.set_rate(0.0);
}

fn assert_unique_ids(
    elements: &[OutputRenderElements<smithay::backend::renderer::gles::GlesRenderer>],
) {
    let mut seen: Vec<smithay::backend::renderer::element::Id> = Vec::new();
    for element in elements {
        let id = element.id();
        assert!(
            !seen.iter().any(|seen_id| seen_id == id),
            "duplicate render element ID in one output frame"
        );
        seen.push(id.clone());
    }
}

fn element_signature(
    elements: &[OutputRenderElements<smithay::backend::renderer::gles::GlesRenderer>],
) -> Vec<(
    smithay::backend::renderer::element::Id,
    smithay::backend::renderer::utils::CommitCounter,
)> {
    elements
        .iter()
        .map(|element| (element.id().clone(), element.current_commit()))
        .collect()
}

fn native_content_ids(
    elements: &[OutputRenderElements<smithay::backend::renderer::gles::GlesRenderer>],
) -> Vec<smithay::backend::renderer::element::Id> {
    elements
        .iter()
        .filter_map(|element| {
            matches!(element, OutputRenderElements::Monitor(_)).then(|| element.id().clone())
        })
        .collect()
}

fn overview_content_ids(
    elements: &[OutputRenderElements<smithay::backend::renderer::gles::GlesRenderer>],
) -> Vec<smithay::backend::renderer::element::Id> {
    elements
        .iter()
        .filter_map(|element| match element {
            OutputRenderElements::Monitor(_) => Some(element.id().clone()),
            OutputRenderElements::StackOverview(
                crate::layout::StackOverviewRenderElement::Workspace(_),
            ) => Some(element.id().clone()),
            _ => None,
        })
        .collect()
}

fn contains(
    outer: Rectangle<i32, smithay::utils::Physical>,
    inner: Rectangle<i32, smithay::utils::Physical>,
) -> bool {
    outer.loc.x <= inner.loc.x
        && outer.loc.y <= inner.loc.y
        && outer.loc.x + outer.size.w >= inner.loc.x + inner.size.w
        && outer.loc.y + outer.size.h >= inner.loc.y + inner.size.h
}

#[test]
fn egl_overview_emits_consistent_workspace_and_window_geometry_on_both_outputs() {
    let mut fixture = fixture();
    let client = fixture.add_client();
    create_window(&mut fixture, client, 800, 600);
    create_window(&mut fixture, client, 800, 600);
    create_window(&mut fixture, client, 800, 600);
    fixture.niri().layout.switch_workspace_down();
    create_window(&mut fixture, client, 900, 700);
    let output2 = fixture.niri_output(2);
    fixture.niri().layout.focus_output(&output2);
    create_window(&mut fixture, client, 1200, 800);
    create_window(&mut fixture, client, 1200, 800);
    create_window(&mut fixture, client, 1200, 800);

    // Add a detached stack so both outputs render side-column previews while their
    // own shown stacks continue through the normal monitor render path.
    let output1 = fixture.niri_output(1);
    fixture.niri().layout.focus_output(&output1);
    let output1_stack = fixture
        .niri()
        .layout
        .stacks()
        .into_iter()
        .find(|stack| stack.output.as_deref() == Some("headless-1"))
        .unwrap()
        .id;
    let hidden_stack = fixture.niri().layout.create_stack(None);
    let hidden_surface = create_window(&mut fixture, client, 700, 500);
    assert_ne!(hidden_stack, output1_stack);
    fixture
        .niri()
        .layout
        .focus_stack(&niri_config::WorkspaceReference::Id(output1_stack));
    fixture.niri().layout.focus_output(&output1);
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);
    let mut shown_content_ids = [Vec::new(), Vec::new()];
    for output_idx in [1, 2] {
        let (elements, _) = output_elements(&mut fixture, output_idx);
        shown_content_ids[usize::from(output_idx - 1)] = native_content_ids(&elements);
        assert!(
            !shown_content_ids[usize::from(output_idx - 1)].is_empty(),
            "output {output_idx} fixture has no native window elements"
        );
    }
    fixture.niri().layout.toggle_stacks_view();
    let mut damage_trackers = [damage_tracker(&fixture, 1), damage_tracker(&fixture, 2)];

    for millis in [0, 250, 500, 750, 1000] {
        set_time(fixture.niri(), Duration::from_millis(millis));
        fixture.niri().advance_animations();
        let expected_zoom = 1. - (1. - THREE_STACKS_ZOOM) * millis as f64 / 1000.;
        assert!((fixture.niri().layout.overview_zoom() - expected_zoom).abs() < 1e-9);
        for output_idx in [1, 2] {
            let (elements, scale) = output_elements(&mut fixture, output_idx);
            assert_eq!(scale, if output_idx == 1 { 1.5 } else { 1.0 });
            let output = fixture.niri_output(output_idx);
            let shown_workspace_count = fixture
                .niri()
                .layout
                .monitor_for_output(&output)
                .unwrap()
                .workspaces_with_render_geo()
                .count();
            let shown_background_ids: Vec<_> = fixture
                .niri()
                .layout
                .monitor_for_output(&output)
                .unwrap()
                .workspaces_with_render_geo()
                .map(|(workspace, _)| workspace.render_background().id().clone())
                .collect();
            assert_unique_ids(&elements);
            assert_eq!(
                elements
                    .iter()
                    .filter(|element| matches!(
                        element,
                        OutputRenderElements::StackOverview(
                            crate::layout::StackOverviewRenderElement::Label(_)
                        )
                    ))
                    .count(),
                if millis == 0 { 8 } else { 10 },
                "each output has seven buttons, its own shown stack and the hidden one on both sides"
            );
            let signature = element_signature(&elements);
            let cached = fixture.niri().layout.stack_overview_cache_counts();
            let tracker_idx = usize::from(output_idx - 1);
            damage_trackers[tracker_idx]
                .damage_output(1, &elements)
                .unwrap();
            let (steady, _) = output_elements(&mut fixture, output_idx);
            assert_eq!(
                signature,
                element_signature(&steady),
                "steady overview frame changed element IDs or commits on output {output_idx}"
            );
            let foreign_shown_ids = &shown_content_ids[usize::from(2 - output_idx)];
            let current_content_ids = overview_content_ids(&elements);
            assert!(
                foreign_shown_ids
                    .iter()
                    .all(|id| !current_content_ids.contains(id)),
                "output {output_idx} includes window elements from the other connected output's shown stack"
            );
            assert_eq!(
                cached,
                fixture
                    .niri()
                    .layout
                    .stack_overview_cache_counts(),
                "steady overview frame prepared or built a hidden preview again on output {output_idx}"
            );
            let (steady_damage, _) = damage_trackers[tracker_idx]
                .damage_output(1, &steady)
                .unwrap();
            assert!(
                steady_damage.is_none_or(|damage| damage.is_empty()),
                "unchanged overview frame produced damage on output {output_idx}: {steady_damage:?}"
            );

            let mut frames = Vec::new();
            let mut contents = Vec::new();
            let mut native_frames = Vec::new();
            let mut native_windows = Vec::new();
            for element in &elements {
                if let OutputRenderElements::StackOverview(preview) = element {
                    match preview {
                        crate::layout::StackOverviewRenderElement::Background(background) => {
                            frames.push(background.geometry(Scale::from(scale)));
                        }
                        crate::layout::StackOverviewRenderElement::Workspace(window) => {
                            contents.push(window.geometry(Scale::from(scale)));
                        }
                        crate::layout::StackOverviewRenderElement::CachedPreview(preview) => {
                            let geometry = preview.geometry(Scale::from(scale));
                            frames.push(geometry);
                            contents.push(geometry);
                        }
                        crate::layout::StackOverviewRenderElement::Label(_)
                        | crate::layout::StackOverviewRenderElement::Shadow(_)
                        | crate::layout::StackOverviewRenderElement::InsertHint(_)
                        | crate::layout::StackOverviewRenderElement::Outline(_) => {}
                    }
                } else {
                    match element {
                        OutputRenderElements::RelocatedColor(background) => {
                            let geometry = background.geometry(Scale::from(scale));
                            if shown_background_ids.contains(background.id()) {
                                native_frames.push(geometry);
                            }
                        }
                        OutputRenderElements::Monitor(window) => {
                            let bounds = Rectangle::from_size(output.current_mode().unwrap().size);
                            if let Some(visible) =
                                window.geometry(Scale::from(scale)).intersection(bounds)
                            {
                                native_windows.push(visible);
                            }
                        }
                        _ => {}
                    }
                }
            }
            if millis > 0 {
                assert!(
                    !frames.is_empty(),
                    "no overview workspace backgrounds on output {output_idx}"
                );
                assert!(
                    !contents.is_empty(),
                    "no overview window previews on output {output_idx}"
                );
            }
            assert_eq!(native_frames.len(), shown_workspace_count);
            assert!(
                !native_windows.is_empty(),
                "no native shown-workspace windows on output {output_idx}"
            );
            for window in native_windows {
                assert!(
                    native_frames.iter().any(|frame| contains(*frame, window)),
                    "output {output_idx} scale {scale} progress {millis}ms: native window {window:?} is outside every shown workspace frame {native_frames:?}"
                );
            }
            for content in contents {
                assert!(
                    frames.iter().any(|frame| contains(*frame, content)),
                    "output {output_idx} scale {scale} progress {millis}ms: preview {content:?} is outside every workspace frame {frames:?}"
                );
            }
        }
    }

    // Commit fresh content to the hidden stack while its preview is cached. The
    // hidden workspace should be prepared and its GLES snapshot rebuilt once per output.
    let mut old_preview_bounds = [Vec::new(), Vec::new()];
    for output_idx in [1, 2] {
        let idx = usize::from(output_idx - 1);
        let (elements, scale) = output_elements(&mut fixture, output_idx);
        old_preview_bounds[idx] = cached_preview_bounds(&elements, scale);
        damage_trackers[idx].damage_output(1, &elements).unwrap();
    }
    let before_commit = fixture.niri().layout.stack_overview_cache_counts();
    let hidden_window = fixture.client(client).window(&hidden_surface);
    let buffer =
        hidden_window
            .spbm
            .create_u32_rgba_buffer(u32::MAX, 0, 0, u32::MAX, &hidden_window.qh, ());
    hidden_window.surface.attach(Some(&buffer), 0, 0);
    hidden_window.commit();
    fixture.double_roundtrip(client);
    for output_idx in [1, 2] {
        let idx = usize::from(output_idx - 1);
        let (elements, _) = output_elements(&mut fixture, output_idx);
        let (damage, _) = damage_trackers[idx].damage_output(1, &elements).unwrap();
        assert!(
            damage.is_some_and(|damage| damage_covers_preview(damage, &old_preview_bounds[idx]))
        );
        assert_red_preview_pixels(
            &mut fixture,
            output_idx,
            &elements,
            &old_preview_bounds[idx],
        );
    }
    let after_commit = fixture.niri().layout.stack_overview_cache_counts();
    assert!(after_commit.0 > before_commit.0);
    assert!(after_commit.1 > before_commit.1);
    let _ = output_elements(&mut fixture, 1);
    let _ = output_elements(&mut fixture, 2);
    assert_eq!(
        after_commit,
        fixture.niri().layout.stack_overview_cache_counts(),
        "hidden preview was prepared or rebuilt again without a source change"
    );

    // Moving the cached stack onto output 1 changes the side-column contents on
    // both outputs. Damage must cover both the old and new preview bounds.
    fixture
        .niri()
        .layout
        .focus_stack(&niri_config::WorkspaceReference::Id(hidden_stack));
    for output_idx in [1, 2] {
        let idx = usize::from(output_idx - 1);
        let (elements, scale) = output_elements(&mut fixture, output_idx);
        let new_bounds = cached_preview_bounds(&elements, scale);
        let (damage, _) = damage_trackers[idx].damage_output(1, &elements).unwrap();
        let damage = damage.expect("stack move should damage the output");
        assert!(damage_covers_preview(&damage, &old_preview_bounds[idx]));
        assert!(!new_bounds.is_empty());
        assert!(damage_covers_preview(&damage, &new_bounds));
    }
}

#[test]
fn egl_stack_swipe_clips_each_full_stack_on_fractional_and_other_output_scales() {
    let mut fixture = fixture();
    let client = fixture.add_client();
    let output1 = fixture.niri_output(1);
    let output2 = fixture.niri_output(2);

    fixture.niri().layout.focus_output(&output1);
    for _ in 0..3 {
        create_window(&mut fixture, client, 800, 1100);
    }
    let source_ids = native_content_ids(&output_elements(&mut fixture, 1).0);
    fixture.niri().layout.focus_output(&output2);
    for _ in 0..3 {
        create_window(&mut fixture, client, 1100, 1300);
    }
    let incoming_ids = native_content_ids(&output_elements(&mut fixture, 2).0);
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);

    // Only hidden stacks can be swiped to, so give output 2 an empty one in front.
    let id = |fixture: &mut Fixture, idx: u8| {
        let name = format!("headless-{idx}");
        let stacks = fixture.niri().layout.stacks();
        let shown = stacks.iter().find(|s| s.output.as_ref() == Some(&name));
        niri_config::WorkspaceReference::Id(shown.unwrap().id)
    };
    let larger = id(&mut fixture, 2);
    let stack = fixture.niri().layout.create_stack(None);
    let stack = niri_config::WorkspaceReference::Id(stack);
    fixture.niri().layout.set_stack_name(&stack, None);
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);

    assert!(fixture.niri().layout.stack_switch_gesture_begin(&output1));
    fixture
        .niri()
        .layout
        .stack_switch_gesture_update(-150., Duration::from_millis(10));

    let (elements, scale) = output_elements(&mut fixture, 1);
    assert_eq!(scale, 1.5);
    assert_unique_ids(&elements);
    let rendered_ids = native_content_ids(&elements);
    assert!(!source_ids.is_empty() && !incoming_ids.is_empty() && !rendered_ids.is_empty());

    let output = fixture.niri_output(1);
    let size = output.current_mode().unwrap().size;
    let pixels = fixture
        .niri_state()
        .backend
        .with_primary_renderer(|renderer| {
            render_pixels(
                renderer,
                size,
                Scale::from(scale),
                Transform::Normal,
                Fourcc::Abgr8888,
                elements.iter().rev(),
            )
            .unwrap()
        })
        .unwrap();
    let has_window_pixels = |x_start: i32, x_end: i32, y_start: i32, y_end: i32| {
        (y_start..y_end).any(|y| {
            (x_start..x_end).any(|x| {
                let offset = (y as usize * size.w as usize + x as usize) * 4;
                pixels[offset..offset + 3]
                    .iter()
                    .any(|channel| *channel > 200)
            })
        })
    };
    assert!(
        has_window_pixels(0, 1440, 0, size.h),
        "outgoing stack windows were hidden by its background"
    );
    assert!(
        has_window_pixels(1440, 2880, 0, size.h),
        "incoming stack window was hidden by its background"
    );
    assert!(
        has_window_pixels(1440, 2880, 1550, 1700),
        "bottom part of a window on the larger incoming source was clipped before scaling"
    );

    // At half progress the two full-size stacks meet at the midpoint of the 2880-pixel output.
    // Each cropped monitor element must stay entirely on its own side, even though each stack has
    // three horizontally overflowing columns and the incoming source uses output 2's geometry.
    let midpoint = 1440;
    for element in &elements {
        if !matches!(element, OutputRenderElements::Monitor(_)) {
            continue;
        }
        let geometry = element.geometry(Scale::from(scale));
        let right = geometry.loc.x + geometry.size.w;
        assert!(
            geometry.loc.x >= 0 && right <= 2880,
            "element escaped the output"
        );
        assert!(
            right <= midpoint || geometry.loc.x >= midpoint,
            "monitor element crossed the stack boundary: {geometry:?}"
        );
    }

    // Reverse the direction. Output 1's smaller workspace now enters output 2, which uses a
    // larger logical viewport at scale 1.0; the final output crop must still keep both stacks
    // apart.
    fixture.niri().layout.stack_switch_gesture_end(true);
    fixture.niri().layout.focus_output(&output2);
    fixture.niri().layout.focus_stack(&larger);
    fixture.niri().layout.focus_output(&output1);
    let stack = fixture.niri().layout.create_stack(None);
    let stack = niri_config::WorkspaceReference::Id(stack);
    fixture.niri().layout.set_stack_name(&stack, None);
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);
    assert!(fixture.niri().layout.stack_switch_gesture_begin(&output2));
    fixture
        .niri()
        .layout
        .stack_switch_gesture_update(-150., Duration::from_millis(10));
    let (reverse_elements, reverse_scale) = output_elements(&mut fixture, 2);
    assert_eq!(reverse_scale, 1.0);
    assert_unique_ids(&reverse_elements);
    let reverse_size = output2.current_mode().unwrap().size;
    let reverse_pixels = fixture
        .niri_state()
        .backend
        .with_primary_renderer(|renderer| {
            render_pixels(
                renderer,
                reverse_size,
                Scale::from(reverse_scale),
                Transform::Normal,
                Fourcc::Abgr8888,
                reverse_elements.iter().rev(),
            )
            .unwrap()
        })
        .unwrap();
    let has_reverse_window_pixels = |x_start: i32, x_end: i32, y_start: i32, y_end: i32| {
        (y_start..y_end).any(|y| {
            (x_start..x_end).any(|x| {
                let offset = (y as usize * reverse_size.w as usize + x as usize) * 4;
                reverse_pixels[offset..offset + 3]
                    .iter()
                    .any(|channel| *channel > 200)
            })
        })
    };
    assert!(has_reverse_window_pixels(1720, 3440, 0, reverse_size.h));
    assert!(has_reverse_window_pixels(3000, 3440, 1300, 1440));
    for element in &reverse_elements {
        if !matches!(element, OutputRenderElements::Monitor(_)) {
            continue;
        }
        let geometry = element.geometry(Scale::from(reverse_scale));
        let right = geometry.loc.x + geometry.size.w;
        assert!(geometry.loc.x >= 0 && right <= 3440);
        assert!(right <= 1720 || geometry.loc.x >= 1720);
    }
}

#[test]
fn egl_overview_shadow_bounds_contain_hidden_workspace_preview_on_both_scales() {
    let mut fixture = fixture_with_workspace_shadow(false);
    let client = fixture.add_client();
    create_window(&mut fixture, client, 800, 600);
    let output2 = fixture.niri_output(2);
    fixture.niri().layout.focus_output(&output2);
    create_window(&mut fixture, client, 1200, 800);
    let output1 = fixture.niri_output(1);
    fixture.niri().layout.focus_output(&output1);
    let shown = fixture
        .niri()
        .layout
        .stacks()
        .into_iter()
        .find(|stack| stack.output.as_deref() == Some("headless-1"))
        .unwrap()
        .id;
    let hidden_stack = fixture.niri().layout.create_stack(None);
    create_window(&mut fixture, client, 700, 500);
    fixture
        .niri()
        .layout
        .focus_stack(&niri_config::WorkspaceReference::Id(shown));
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);
    fixture.niri().layout.toggle_stacks_view();

    for millis in [0, 250, 500, 750, 1000] {
        set_time(fixture.niri(), Duration::from_millis(millis));
        fixture.niri().advance_animations();
        for output_idx in [1, 2] {
            let (elements, scale) = output_elements(&mut fixture, output_idx);
            let mut previews = Vec::new();
            let mut shadows = Vec::new();
            for element in &elements {
                if let OutputRenderElements::StackOverview(preview) = element {
                    match preview {
                        crate::layout::StackOverviewRenderElement::CachedPreview(frame) => {
                            previews.push(frame.geometry(Scale::from(scale)));
                        }
                        crate::layout::StackOverviewRenderElement::Shadow(shadow) => {
                            shadows
                                .push((shadow.id().clone(), shadow.geometry(Scale::from(scale))));
                        }
                        _ => {}
                    }
                }
            }
            if millis > 0 {
                assert!(!previews.is_empty());
                // A shadow can be split into several shader rectangles to exclude the
                // workspace interior. Group those rectangles by their source workspace.
                let state = &mut fixture.state.server.state;
                let niri = &state.niri;
                let shadow_ids: Vec<Vec<_>> = state
                    .backend
                    .with_primary_renderer(|renderer| {
                        niri.layout
                            .stack_workspaces(hidden_stack)
                            .map(|workspace| {
                                let mut ids = Vec::new();
                                workspace.render_shadow(renderer, &mut |element| {
                                    ids.push(element.id().clone())
                                });
                                ids
                            })
                            .collect()
                    })
                    .unwrap();
                // The hidden stack is drawn on both sides of the shown one.
                let output = fixture.niri_output(output_idx);
                let middle = output.current_mode().unwrap().size.w / 2;
                let shadow_bounds: Vec<_> = shadow_ids
                    .iter()
                    .flat_map(|ids| [(ids, true), (ids, false)])
                    .filter_map(|(ids, left)| {
                        shadows
                            .iter()
                            .filter(|(id, _)| ids.contains(id))
                            .filter(|(_, geo)| (geo.loc.x + geo.size.w / 2 < middle) == left)
                            .map(|(_, geometry)| *geometry)
                            .reduce(|a, b| a.merge(b))
                    })
                    .collect();
                assert_eq!(previews.len(), shadow_bounds.len());
                for preview in previews {
                    assert!(shadow_bounds
                        .iter()
                        .any(|shadow| contains(*shadow, preview)));
                }
            }
        }
    }
}

#[test]
fn egl_many_hidden_previews_remain_cached_across_outputs_and_capture_targets() {
    // A 10% zoom keeps six native-size side columns visible for the >64 texture-cache check.
    let mut fixture = fixture_with_zoom(0.1);
    let client = fixture.add_client();
    let output1 = fixture.niri_output(1);
    fixture.niri().layout.focus_output(&output1);
    let shown = fixture.niri().layout.stack_for_output(&output1).unwrap();
    for _ in 0..6 {
        fixture.niri().layout.create_stack(None);
        create_window(&mut fixture, client, 700, 500);
        fixture
            .niri()
            .layout
            .focus_stack(&niri_config::WorkspaceReference::Id(shown));
    }
    fixture.niri_complete_animations();
    fixture.niri().layout.toggle_stacks_view();
    fixture.niri_complete_animations();
    let targets = [
        RenderTarget::Output,
        RenderTarget::Screencast,
        RenderTarget::ScreenCapture,
    ];
    for target in targets {
        for output in [1, 2] {
            let _ = output_elements_for_target(&mut fixture, output, target);
        }
    }
    let warmed = fixture.niri().layout.stack_overview_cache_counts();
    // Six hidden stacks each retain a populated and trailing empty workspace: 72
    // visible snapshots across the two outputs and three capture targets.
    assert!(
        warmed.1 > 64,
        "fixture must exercise more than 64 cached snapshots: {warmed:?}"
    );
    for target in targets {
        for output in [2, 1] {
            let _ = output_elements_for_target(&mut fixture, output, target);
        }
    }
    assert_eq!(warmed, fixture.niri().layout.stack_overview_cache_counts());
}

#[test]
fn egl_stack_columns_preserve_stock_stack_geometry_at_both_output_scales() {
    let mut stock = geometry_fixture(false, false);
    let mut no_side = geometry_fixture(true, false);
    let mut with_side = geometry_fixture(true, true);
    let samples = [250, 500, 750];
    for millis in samples {
        for fixture in [&mut stock, &mut no_side, &mut with_side] {
            set_time(fixture.niri(), Duration::from_millis(millis));
            fixture.niri().advance_animations();
            let expected_zoom = 1. - (millis as f64 / 1000.) * (1. - THREE_STACKS_ZOOM);
            assert!(
                (fixture.niri().layout.overview_zoom() - expected_zoom).abs() < 1e-6,
                "overview animation did not reach {millis} ms"
            );
        }
        for idx in [1, 2] {
            let output = no_side.niri_output(idx);
            let stock_output = stock.niri_output(idx);
            let side_output = with_side.niri_output(idx);
            let (stock_native, stock_side) = stock
                .niri()
                .layout
                .overview_workspace_geometries_for_test(&stock_output);
            let (no_side_native, no_side_previews) = no_side
                .niri()
                .layout
                .overview_workspace_geometries_for_test(&output);
            let (side_native, side_previews) = with_side
                .niri()
                .layout
                .overview_workspace_geometries_for_test(&side_output);
            assert!(stock_side.is_empty());
            assert!(no_side_previews.is_empty());
            assert_eq!(
                no_side_native, stock_native,
                "stock mismatch on output {idx}"
            );
            assert_eq!(
                side_native, stock_native,
                "side columns changed shown stack on output {idx}"
            );

            let scale = output.current_scale().fractional_scale();
            let zoom = no_side.niri().layout.overview_zoom();
            assert!(!side_previews.is_empty());
            for (geometry, source_size, preview_zoom) in &side_previews {
                assert_eq!(*preview_zoom, zoom);
                let expected = source_size
                    .upscale(zoom)
                    .to_physical_precise_ceil(scale)
                    .to_logical(scale);
                assert_eq!(geometry.size, expected);
            }
            let output_height = output.current_mode().unwrap().size.h as f64 / scale;
            assert!(
                side_previews.iter().any(|(geometry, _, _)| {
                    geometry.loc.y < 0. || geometry.loc.y + geometry.size.h > output_height
                }),
                "vertical stack was fit to output height on output {idx}"
            );
        }
    }
}

fn geometry_fixture(stacks: bool, with_side_columns: bool) -> Fixture {
    let mut fixture = if stacks {
        fixture_config(
            true,
            true,
            (!with_side_columns).then_some(THREE_STACKS_ZOOM),
        )
    } else {
        fixture_config(false, true, Some(THREE_STACKS_ZOOM))
    };
    let client = fixture.add_client();
    let output1 = fixture.niri_output(1);
    fixture.niri().layout.focus_output(&output1);
    let shown1 = fixture.niri().layout.stack_for_output(&output1);
    create_window(&mut fixture, client, 800, 600);
    fixture.niri().layout.switch_workspace_down();
    create_window(&mut fixture, client, 800, 600);
    let output2 = fixture.niri_output(2);
    fixture.niri().layout.focus_output(&output2);
    create_window(&mut fixture, client, 1200, 800);
    if with_side_columns {
        let shown1 = shown1.unwrap();
        fixture.niri().layout.focus_output(&output1);
        fixture.niri().layout.create_stack(None);
        create_window(&mut fixture, client, 700, 500);
        fixture
            .niri()
            .layout
            .focus_stack(&niri_config::WorkspaceReference::Id(shown1));
        fixture.niri().layout.focus_output(&output1);
    }
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);
    if with_side_columns {
        fixture.niri().layout.toggle_stacks_view();
    } else {
        fixture.niri().layout.open_overview();
    }
    fixture
}

/// All stacks at once: every stack is drawn on screen, at rest and while they rotate.
/// `NACRE_STACKS_VIEW_DIR` saves the frames as pictures.
#[test]
fn egl_switching_stacks_in_the_overview_keeps_both_zoomed_out() {
    let mut fixture = fixture();
    let client = fixture.add_client();
    let output1 = fixture.niri_output(1);
    fixture.niri().layout.focus_output(&output1);
    create_window(&mut fixture, client, 1200, 1100);
    fixture.niri().layout.create_stack(None);
    create_window(&mut fixture, client, 1200, 1100);
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);
    fixture.niri().layout.open_overview();
    set_time(fixture.niri(), Duration::from_millis(2_000));
    fixture.niri().advance_animations();
    fixture.niri().layout.focus_stack_next();
    set_time(fixture.niri(), Duration::from_millis(2_060));
    fixture.niri().advance_animations();
    assert!(fixture
        .niri()
        .layout
        .stack_switch_render_workspace(&output1)
        .is_some());

    let (elements, scale) = output_elements(&mut fixture, 1);
    let heights: Vec<_> = elements
        .iter()
        .filter(|element| matches!(element, OutputRenderElements::Monitor(_)))
        .map(|element| element.geometry(Scale::from(scale)).size.h)
        .collect();
    assert!(!heights.is_empty());
    assert!(heights.iter().all(|h| *h <= 1800 / 2 + 1), "{heights:?}");
}

#[test]
fn egl_two_stacks_redraw_nothing_at_rest() {
    let mut config = Config::parse_mem(
        "output \"headless-1\" { scale 1.0; }
        layout { border { on; width 2; active-color \"#ec6631\"; }; }",
    )
    .unwrap();
    config.layout.stacks.enabled = true;
    config.hotkey_overlay.skip_at_startup = true;
    let mut fixture = Fixture::with_config(config);
    fixture
        .niri_state()
        .backend
        .headless()
        .add_renderer()
        .unwrap();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    let half = u32::MAX / 2;
    fixture.niri().layout.create_stack(None);
    colored_window(&mut fixture, client, 900, [half, u32::MAX, half]);
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);
    fixture.niri().layout.focus_stack_next();
    colored_window(&mut fixture, client, 700, [u32::MAX, half, half]);
    // The plain overview has the same line, around the shown stack only.
    let outlines = |fixture: &mut Fixture| {
        let (elements, _) = output_elements(fixture, 1);
        elements
            .iter()
            .filter(|element| {
                matches!(
                    element,
                    OutputRenderElements::StackOverview(
                        crate::layout::StackOverviewRenderElement::Outline(_)
                    )
                )
            })
            .count()
    };
    fixture.niri().layout.toggle_overview();
    set_time(fixture.niri(), Duration::from_secs(3));
    fixture.niri().advance_animations();
    let plain = outlines(&mut fixture);
    assert!(plain >= 4 && plain % 4 == 0, "{plain}");
    fixture.niri().layout.toggle_stacks_view();
    set_time(fixture.niri(), Duration::from_secs(5));
    fixture.niri().advance_animations();
    assert!(outlines(&mut fixture) >= 3 * 4);
    // The other stack is drawn twice, which must not make either drawing change every frame.
    output_elements(&mut fixture, 1);
    let (first, scale) = output_elements(&mut fixture, 1);
    let (second, _) = output_elements(&mut fixture, 1);
    assert_eq!(element_signature(&first), element_signature(&second));
    let labels = first.iter().filter(|element| {
        matches!(
            element,
            OutputRenderElements::StackOverview(crate::layout::StackOverviewRenderElement::Label(
                _
            ))
        )
    });
    // One screen has no button to rotate screens.
    assert_eq!(labels.count(), 6 + 3);
    let mut tracker = damage_tracker(&fixture, 1);
    tracker.damage_output(1, &first).unwrap();
    assert!(tracker.damage_output(1, &second).unwrap().0.is_none());
    let size = fixture.niri_output(1).current_mode().unwrap().size;
    let pixels = fixture
        .niri_state()
        .backend
        .with_primary_renderer(|renderer| {
            render_pixels(
                renderer,
                size,
                Scale::from(scale),
                Transform::Normal,
                Fourcc::Abgr8888,
                second.iter().rev(),
            )
            .unwrap()
        })
        .unwrap();
    if let Some(dir) = std::env::var_os("NACRE_STACKS_VIEW_DIR") {
        let file = std::fs::File::create(std::path::Path::new(&dir).join("stacks-two.png"));
        crate::utils::write_png_rgba8(file.unwrap(), size.w as u32, size.h as u32, &pixels)
            .unwrap();
    }
    // Both sides look the same.
    let green = |range: std::ops::Range<usize>| {
        let row = pixels.chunks_exact(4).enumerate();
        row.filter(|(i, p)| range.contains(&(i % size.w as usize)) && p[1] > 250 && p[0] < 140)
            .count()
    };
    let (left, right) = (green(0..640), green(1280..1920));
    assert!(left > 2_000 && left.abs_diff(right) < 500, "{left} {right}");
}

#[test]
fn egl_stacks_view_draws_every_stack() {
    let mut config = Config::parse_mem(
        "output \"headless-1\" { scale 1.0; }
        overview { stack-names { color \"#ff9e7b\"; background \"#141215\"; }; }
        layout { border { on; width 2; active-color \"#ec6631\"; }; }",
    )
    .unwrap();
    config.layout.stacks.enabled = true;
    config.hotkey_overlay.skip_at_startup = true;
    let mut fixture = Fixture::with_config(config);
    fixture
        .niri_state()
        .backend
        .headless()
        .add_renderer()
        .unwrap();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    let half = u32::MAX / 2;
    let colors = [
        [u32::MAX, half, half],
        [half, u32::MAX, half],
        [half, half, u32::MAX],
        [u32::MAX, u32::MAX, half],
        [half, u32::MAX, u32::MAX],
    ];
    for (index, color) in colors.iter().enumerate() {
        if index > 0 {
            let name = ["", "Work", "Nacre", "School", "Music"][index];
            fixture.niri().layout.create_stack(Some(name.into()));
        }
        for width in [900, 700].into_iter().take(1 + index % 2) {
            colored_window(&mut fixture, client, width, *color);
        }
    }
    let first = fixture.niri().layout.stacks()[0].id;
    let second = fixture.niri().layout.stacks()[1].id;
    fixture
        .niri()
        .layout
        .focus_stack(&niri_config::WorkspaceReference::Id(first));
    // Give the first stack a second workspace, shown, so that a name also has to clear a row above.
    fixture.niri().layout.switch_workspace_down();
    colored_window(&mut fixture, client, 800, colors[0]);
    fixture.niri_complete_animations();
    set_time(fixture.niri(), Duration::ZERO);
    fixture.niri().layout.toggle_stacks_view();
    let mut millis = 0;
    for (name, rotate, step) in [
        ("rest", false, 5_000),
        ("hovered", false, 1),
        ("renaming", false, 1),
        ("rotating", true, 120),
    ] {
        if rotate {
            fixture.niri().layout.focus_stack_next();
        }
        if name == "hovered" {
            let output = fixture.niri_output(1);
            let layout = &fixture.niri().layout;
            let on_name = (0..1920 * 1080 / 64)
                .map(|i| Point::from((f64::from(i % 240 * 8), f64::from(i / 240 * 8))));
            let hit = Some(StacksHit::Name(second));
            let found = on_name.filter(|pos| layout.stacks_hit(&output, *pos) == hit);
            let found: Vec<_> = found.collect();
            fixture.niri_state().move_cursor(found[found.len() / 2]);
        }
        if name == "renaming" {
            fixture.niri().layout.start_stack_rename(Some(second));
            for edit in [StackNameEdit::Left, StackNameEdit::Right] {
                fixture.niri().layout.edit_stack_name(edit);
            }
        } else {
            fixture.niri().layout.cancel_stack_rename();
        }
        millis += step;
        set_time(fixture.niri(), Duration::from_millis(millis));
        fixture.niri().advance_animations();
        let (elements, scale) = output_elements(&mut fixture, 1);
        let size = fixture.niri_output(1).current_mode().unwrap().size;
        let pixels = fixture
            .niri_state()
            .backend
            .with_primary_renderer(|renderer| {
                render_pixels(
                    renderer,
                    size,
                    Scale::from(scale),
                    Transform::Normal,
                    Fourcc::Abgr8888,
                    elements.iter().rev(),
                )
                .unwrap()
            })
            .unwrap();
        if let Some(dir) = std::env::var_os("NACRE_STACKS_VIEW_DIR") {
            let path = std::path::Path::new(&dir).join(format!("stacks-{name}.png"));
            let file = std::fs::File::create(path).unwrap();
            crate::utils::write_png_rgba8(file, size.w as u32, size.h as u32, &pixels).unwrap();
        }
        // The configured background, and the one of the name under the pointer.
        let filled = |want: [i32; 3]| {
            let same = |p: &&[u8]| (0..3).all(|i| (i32::from(p[i]) - want[i]).abs() < 2);
            pixels.chunks_exact(4).filter(same).count()
        };
        assert!(filled([0x14, 0x12, 0x15]) > 5_000, "{name}");
        let hovered = filled([0x22, 0x1f, 0x21]);
        if matches!(name, "rest" | "hovered") {
            assert_eq!(hovered > 500, name == "hovered", "{name}: {hovered}");
        }
        for color in colors {
            let want = color.map(|c| if c == half { 127_i32 } else { 255 });
            let drawn = pixels
                .chunks_exact(4)
                .filter(|p| (0..3).all(|i| (i32::from(p[i]) - want[i]).abs() < 6))
                .count();
            assert!(drawn > 2_000, "{name}: {want:?} covers {drawn} pixels");
        }
        if name == "renaming" {
            // A click puts the caret where it lands: the ends and the middle of the name.
            let output = fixture.niri_output(1);
            let layout = &mut fixture.niri().layout;
            let hit = Some(StacksHit::Name(second));
            let (mut left, mut right, mut row) = (f64::MAX, 0_f64, 0_f64);
            for y in (0..1080).step_by(8) {
                for x in 0..1920 {
                    let pos = Point::from((f64::from(x), f64::from(y)));
                    if layout.stacks_hit(&output, pos) == hit {
                        (left, right, row) = (left.min(pos.x), right.max(pos.x), pos.y);
                    }
                }
            }
            assert!(left < right);
            for x in [right, (left + right) / 2., left] {
                assert!(layout.place_stack_name_caret(&output, Point::from((x, row))));
                layout.edit_stack_name(StackNameEdit::Insert('-'));
            }
            assert!(!layout.place_stack_name_caret(&output, Point::from((left - 9., row))));
            assert!(layout.edit_stack_name(StackNameEdit::Commit));
            let typed = layout.stacks()[1].name.clone().unwrap();
            assert!(typed.starts_with("-W") && typed.ends_with("k-"), "{typed}");
            assert_eq!(typed.matches('-').count(), 3);
            assert_eq!(typed.replace('-', ""), "Work");
        }
    }
}

#[test]
fn egl_deleting_a_stack_with_the_pointer_asks_first() {
    let mut config = Config::parse_mem(
        "output \"headless-1\" { scale 1.0; }
        overview { stack-names { color \"#ff9e7b\"; background \"#141215\"; }; }",
    )
    .unwrap();
    config.layout.stacks.enabled = true;
    config.hotkey_overlay.skip_at_startup = true;
    let mut fixture = Fixture::with_config(config);
    fixture
        .niri_state()
        .backend
        .headless()
        .add_renderer()
        .unwrap();
    fixture.add_output(1, (1920, 1080));
    let client = fixture.add_client();
    for name in ["Play", "Work"] {
        fixture.niri().layout.create_stack(Some(name.into()));
        for width in [700, 900] {
            colored_window(&mut fixture, client, width, [u32::MAX / 2; 3]);
        }
    }
    fixture.niri_complete_animations();
    // Handling a press reads the real time.
    let start = crate::utils::get_monotonic_time();
    let mut now = start;
    set_time(fixture.niri(), now);
    fixture.niri().layout.toggle_stacks_view();
    let mut draw = |fixture: &mut Fixture, millis: u64| {
        now += Duration::from_millis(millis);
        set_time(fixture.niri(), now);
        fixture.niri().advance_animations();
        let (elements, scale) = output_elements(fixture, 1);
        let size = fixture.niri_output(1).current_mode().unwrap().size;
        let pixels = fixture
            .niri_state()
            .backend
            .with_primary_renderer(|renderer| {
                render_pixels(
                    renderer,
                    size,
                    Scale::from(scale),
                    Transform::Normal,
                    Fourcc::Abgr8888,
                    elements.iter().rev(),
                )
                .unwrap()
            })
            .unwrap();
        if let Some(dir) = std::env::var_os("NACRE_STACKS_VIEW_DIR") {
            let name = format!("deleting-{}.png", (now - start).as_millis());
            let file = std::fs::File::create(std::path::Path::new(&dir).join(name)).unwrap();
            crate::utils::write_png_rgba8(file, size.w as u32, size.h as u32, &pixels).unwrap();
        }
    };
    // The middle of what is drawn for a button.
    let middle = |fixture: &mut Fixture, control| {
        let output = fixture.niri_output(1);
        let layout = &fixture.niri().layout;
        let hits: Vec<_> = (0..1920 * 1080 / 64)
            .map(|i| Point::from((f64::from(i % 240 * 8), f64::from(i / 240 * 8))))
            .filter(|pos| layout.stacks_hit(&output, *pos) == Some(StacksHit::Control(control)))
            .collect();
        (!hits.is_empty()).then(|| hits[hits.len() / 2])
    };
    let click = |fixture: &mut Fixture, pos: Point<f64, _>| {
        let pointer = fixture.client(client).create_virtual_pointer("headless-1");
        pointer.motion_absolute(1, pos.x as u32, pos.y as u32, 1920, 1080);
        pointer.frame();
        for state in [ButtonState::Pressed, ButtonState::Released] {
            pointer.button(2, 0x110, state);
            pointer.frame();
            fixture.double_roundtrip(client);
        }
    };
    let asked_to_close = |fixture: &mut Fixture| {
        let windows = fixture.client(client).state.windows.iter();
        windows.filter(|window| window.close_requested).count()
    };
    let stacks = |fixture: &mut Fixture| fixture.niri().layout.stacks().len();

    draw(&mut fixture, 5_000);
    let button = middle(&mut fixture, StacksControl::Remove).unwrap();
    for _ in 0..2 {
        // Also the second press of a double click, wherever the new buttons are.
        click(&mut fixture, button);
        draw(&mut fixture, 100);
        assert_eq!(middle(&mut fixture, StacksControl::Delete), None);
    }
    assert_eq!((stacks(&mut fixture), asked_to_close(&mut fixture)), (3, 0));
    let question = fixture.niri().layout.stack_to_delete();
    assert!(question.is_some());

    // A press anywhere else keeps the stack, and is not a press on what is there.
    draw(&mut fixture, 1_000);
    click(&mut fixture, Point::from((960., 400.)));
    assert_eq!(fixture.niri().layout.stack_to_delete(), None);
    assert!(fixture.niri().layout.stacks_view_is_open());
    draw(&mut fixture, 100);
    click(&mut fixture, button);
    draw(&mut fixture, 1_000);
    let keep = middle(&mut fixture, StacksControl::Keep).unwrap();
    click(&mut fixture, keep);
    assert_eq!(fixture.niri().layout.stack_to_delete(), None);
    assert_eq!((stacks(&mut fixture), asked_to_close(&mut fixture)), (3, 0));

    draw(&mut fixture, 100);
    click(&mut fixture, button);
    draw(&mut fixture, 1_000);
    let delete = middle(&mut fixture, StacksControl::Delete).unwrap();
    click(&mut fixture, delete);
    assert_eq!(
        asked_to_close(&mut fixture),
        2,
        "only the windows of this stack"
    );
    assert_eq!(stacks(&mut fixture), 3, "until they are gone");
    let windows = fixture.client(client).state.windows.iter();
    let closing: Vec<_> = windows
        .filter(|window| window.close_requested)
        .map(|window| window.surface.clone())
        .collect();
    for surface in closing {
        let window = fixture.client(client).window(&surface);
        window.attach_null();
        window.commit();
        fixture.double_roundtrip(client);
    }
    assert_eq!(stacks(&mut fixture), 2);
    assert_eq!(fixture.niri().layout.windows().count(), 2);
    draw(&mut fixture, 1_000);
}

fn colored_window(
    fixture: &mut Fixture,
    client: super::client::ClientId,
    width: u16,
    [r, g, b]: [u32; 3],
) {
    let surface = {
        let window = fixture.client(client).create_window();
        let surface = window.surface.clone();
        window.commit();
        surface
    };
    fixture.roundtrip(client);
    let window = fixture.client(client).window(&surface);
    let buffer = window
        .spbm
        .create_u32_rgba_buffer(r, g, b, u32::MAX, &window.qh, ());
    window.surface.attach(Some(&buffer), 0, 0);
    window.set_size(width, 1000);
    window.ack_last_and_commit();
    fixture.double_roundtrip(client);
}
