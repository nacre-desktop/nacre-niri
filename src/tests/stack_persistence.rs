use std::time::Duration;

use niri_config::Config;
use wayland_client::protocol::wl_surface::WlSurface;

use super::client::ClientId;
use super::Fixture;
use crate::layout::stack_persistence::{
    PersistedStack, PersistedStacks, PersistedWindowRoute, PersistedWorkspace,
    PersistedWorkspaceRef,
};
use crate::layout::workspace::WorkspaceId;
use crate::utils::with_toplevel_role;

fn mapped_window(fixture: &mut Fixture, app_id: &str, title: &str) -> (ClientId, WlSurface) {
    let client = fixture.add_client();
    let surface = {
        let window = fixture.client(client).create_window();
        window.xdg_toplevel.set_app_id(app_id.to_owned());
        window.set_title(title);
        let surface = window.surface.clone();
        window.commit();
        surface
    };
    fixture.roundtrip(client);
    let window = fixture.client(client).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    fixture.double_roundtrip(client);
    (client, surface)
}

fn assignment(
    fixture: &Fixture,
    app_id: &str,
    title: &str,
) -> (Option<String>, Option<WorkspaceId>) {
    let mut result = None;
    fixture
        .state
        .server
        .state
        .niri
        .layout
        .with_windows(|window, output, workspace_id, _| {
            if with_toplevel_role(window.toplevel(), |role| {
                role.app_id.as_deref() == Some(app_id) && role.title.as_deref() == Some(title)
            }) {
                result = Some((output.map(|output| output.name()), workspace_id));
            }
        });
    result.expect("window is mapped")
}

#[test]
fn remembered_hidden_workspace_routes_apply_unless_config_has_explicit_placement() {
    let config = Config::parse_mem(
        r#"
layout {
    stacks {
        on
        stack "work" {}
        stack "explicit" {}
    }
}
workspace "configured" {}
window-rule {
    match app-id="org.example.Explicit"
    open-on-workspace "configured"
}
window-rule {
    match app-id="org.example.Output"
    open-on-output "headless-2"
}
"#,
    )
    .unwrap();
    let mut fixture = Fixture::with_config(config);

    let mut state = PersistedStacks::empty();
    state.stacks.push(PersistedStack {
        name: "hidden".into(),
        configured_origin: None,
        original_output: None,
        workspaces: vec![
            PersistedWorkspace {
                name: None,
                retain_empty: true,
            },
            PersistedWorkspace {
                name: None,
                retain_empty: true,
            },
        ],
        active_workspace: 0,
    });
    state.window_routes = vec![
        PersistedWindowRoute {
            app_id: Some("org.example.Remembered".into()),
            title: Some("Remembered".into()),
            stack: "hidden".into(),
            workspace: PersistedWorkspaceRef::Ordinal(1),
        },
        PersistedWindowRoute {
            app_id: Some("org.example.Explicit".into()),
            title: Some("Explicit".into()),
            stack: "hidden".into(),
            workspace: PersistedWorkspaceRef::Ordinal(0),
        },
        PersistedWindowRoute {
            app_id: Some("org.example.Output".into()),
            title: Some("Output".into()),
            stack: "hidden".into(),
            workspace: PersistedWorkspaceRef::Ordinal(0),
        },
    ];
    {
        let niri = fixture.niri();
        assert!(niri.layout.restore_persisted_stacks(&mut state));
        niri.stack_persistence = Some(state.clone());
    }
    fixture.add_output(1, (1280, 720));
    fixture.add_output(2, (1280, 720));

    let remembered_route = state
        .route_for_window(Some("org.example.Remembered"), Some("Remembered"))
        .unwrap();
    let remembered_workspace = fixture
        .niri()
        .layout
        .persisted_workspace_id(&state, &remembered_route.stack, &remembered_route.workspace)
        .unwrap();
    mapped_window(&mut fixture, "org.example.Remembered", "Remembered");
    let (remembered_output, remembered_target) =
        assignment(&fixture, "org.example.Remembered", "Remembered");
    assert_eq!(remembered_output, None);
    assert_eq!(remembered_target, Some(remembered_workspace));

    // The app is still starting, so its next window goes there too.
    mapped_window(&mut fixture, "org.example.Remembered", "Restored");
    let (_, restored_target) = assignment(&fixture, "org.example.Remembered", "Restored");
    assert_eq!(restored_target, Some(remembered_workspace));

    // Once the app is in use, a new window opens where the user is, whatever its title.
    fixture
        .niri()
        .layout
        .with_windows_mut(|window, _| window.set_age(Duration::from_secs(60)));
    mapped_window(&mut fixture, "org.example.Remembered", "Opened later");
    let (later_output, later_target) =
        assignment(&fixture, "org.example.Remembered", "Opened later");
    assert!(later_output.is_some());
    assert_ne!(later_target, Some(remembered_workspace));

    mapped_window(&mut fixture, "org.example.Explicit", "Explicit");
    let (_, explicit_target) = assignment(&fixture, "org.example.Explicit", "Explicit");
    let configured_workspace = fixture
        .niri()
        .layout
        .find_workspace_by_name("configured")
        .map(|(_, workspace)| workspace.id())
        .expect("configured workspace exists");
    assert_eq!(explicit_target, Some(configured_workspace));

    mapped_window(&mut fixture, "org.example.Output", "Output");
    let (explicit_output, explicit_output_workspace) =
        assignment(&fixture, "org.example.Output", "Output");
    assert_eq!(explicit_output.as_deref(), Some("headless-2"));
    assert_ne!(explicit_output_workspace, Some(remembered_workspace));

    fixture.niri().persist_stack_state(true);
    let persisted = fixture
        .niri()
        .stack_persistence
        .as_ref()
        .expect("in-memory persistence remains active in the fixture");
    assert!(persisted
        .route_for_window(Some("org.example.Remembered"), Some("Remembered"))
        .is_some());
    assert!(persisted
        .route_for_window(Some("org.example.Explicit"), Some("Explicit"))
        .is_some());
    assert!(persisted
        .route_for_window(Some("org.example.Output"), Some("Output"))
        .is_some());
}

#[test]
fn persistence_timer_arms_only_on_change() {
    // Stacks are on by default; a running open animation would move the workspace
    // revision on every refresh.
    let mut config = Config::default();
    config.animations.off = true;
    let mut fixture = Fixture::with_config(config);
    let mut state = PersistedStacks::empty();
    state.stacks.push(PersistedStack {
        name: "kept".into(),
        configured_origin: None,
        original_output: None,
        workspaces: vec![PersistedWorkspace {
            name: None,
            retain_empty: true,
        }],
        active_workspace: 0,
    });
    {
        let niri = fixture.niri();
        assert!(niri.layout.restore_persisted_stacks(&mut state));
        niri.stack_persistence = Some(state);
    }
    fixture.add_output(1, (1280, 720));
    let (client, surface) = mapped_window(&mut fixture, "org.example.Kept", "Kept");

    // Returns whether the one-shot save timer was armed, and disarms it.
    let disarm = |fixture: &mut Fixture| {
        let niri = fixture.niri();
        let token = niri.stack_persist_timer.take();
        if let Some(token) = token {
            niri.event_loop.remove(token);
        }
        token.is_some()
    };
    disarm(&mut fixture);
    fixture.double_roundtrip(client);
    assert!(
        !disarm(&mut fixture),
        "idle refreshes must not arm the save timer"
    );

    // Titles can change without a commit, so no workspace revision moves.
    fixture.client(client).window(&surface).set_title("Renamed");
    fixture.double_roundtrip(client);
    assert!(disarm(&mut fixture), "a title change arms the save timer");
}

#[test]
fn a_second_window_soon_after_the_first_opens_where_the_user_is() {
    let mut fixture = Fixture::with_config(Config::default());
    fixture.niri().stack_persistence = Some(PersistedStacks::empty());
    fixture.add_output(1, (1280, 720));
    fixture.niri().layout.create_stack(Some("desk".into()));

    mapped_window(&mut fixture, "org.example.Terminal", "One");
    let (_, first) = assignment(&fixture, "org.example.Terminal", "One");
    fixture.niri().persist_stack_state(false);
    assert!(
        fixture.niri().stack_settle_timer.is_some(),
        "the window is saved once its app has started"
    );

    // Two seconds later, on the next workspace.
    fixture.niri().layout.switch_workspace_down();
    let here = fixture.niri().layout.active_workspace().unwrap().id();
    mapped_window(&mut fixture, "org.example.Terminal", "Two");
    let (_, second) = assignment(&fixture, "org.example.Terminal", "Two");
    assert_eq!(second, Some(here));
    assert_ne!(second, first);

    // Then both places are remembered.
    fixture
        .niri()
        .layout
        .with_windows_mut(|window, _| window.set_age(Duration::from_secs(11)));
    fixture.niri().persist_stack_state(false);
    let saved = fixture.niri().stack_persistence.as_ref().unwrap();
    let route = |title| saved.route_for_window(Some("org.example.Terminal"), Some(title));
    assert!(route("One").is_some() && route("Two").is_some());
    assert_ne!(
        route("One").unwrap().workspace,
        route("Two").unwrap().workspace
    );
}
