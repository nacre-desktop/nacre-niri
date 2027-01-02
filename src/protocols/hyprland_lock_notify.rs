use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use super::raw::hyprland_lock_notify::v1::server::hyprland_lock_notification_v1::HyprlandLockNotificationV1;
use super::raw::hyprland_lock_notify::v1::server::hyprland_lock_notifier_v1::{
    self, HyprlandLockNotifierV1,
};
use super::EmptyData;

const VERSION: u32 = 1;

pub struct HyprlandLockNotifyState {
    notifications: Vec<HyprlandLockNotificationV1>,
}

pub struct HyprlandLockNotifyGlobalData {
    filter: Box<dyn for<'c> Fn(&'c Client) -> bool + Send + Sync>,
}

pub trait HyprlandLockNotifyHandler {
    fn lock_notify_state(&mut self) -> &mut HyprlandLockNotifyState;
    fn lock_notify_is_locked(&self) -> bool;
}

impl HyprlandLockNotifyState {
    pub fn new<D, F>(display: &DisplayHandle, filter: F) -> Self
    where
        D: GlobalDispatch<HyprlandLockNotifierV1, HyprlandLockNotifyGlobalData>,
        D: Dispatch<HyprlandLockNotifierV1, EmptyData>,
        D: Dispatch<HyprlandLockNotificationV1, EmptyData>,
        D: HyprlandLockNotifyHandler + 'static,
        F: for<'c> Fn(&'c Client) -> bool + Send + Sync + 'static,
    {
        display.create_global::<D, HyprlandLockNotifierV1, _>(
            VERSION,
            HyprlandLockNotifyGlobalData {
                filter: Box::new(filter),
            },
        );
        Self {
            notifications: Vec::new(),
        }
    }

    pub fn notify(&mut self, locked: bool) {
        self.notifications
            .retain(|notification| notification.is_alive());
        for notification in &self.notifications {
            if locked {
                notification.locked();
            } else {
                notification.unlocked();
            }
        }
    }
}

impl<D> GlobalDispatch2<HyprlandLockNotifierV1, D> for HyprlandLockNotifyGlobalData
where
    D: Dispatch<HyprlandLockNotifierV1, EmptyData>,
    D: Dispatch<HyprlandLockNotificationV1, EmptyData>,
    D: HyprlandLockNotifyHandler + 'static,
{
    fn bind(
        &self,
        _state: &mut D,
        _handle: &DisplayHandle,
        _client: &Client,
        notifier: New<HyprlandLockNotifierV1>,
        data_init: &mut DataInit<'_, D>,
    ) {
        data_init.init(notifier, EmptyData);
    }

    fn can_view(&self, client: &Client) -> bool {
        (self.filter)(client)
    }
}

impl<D> Dispatch2<HyprlandLockNotifierV1, D> for EmptyData
where
    D: Dispatch<HyprlandLockNotificationV1, EmptyData>,
    D: HyprlandLockNotifyHandler + 'static,
{
    fn request(
        &self,
        state: &mut D,
        _client: &Client,
        _resource: &HyprlandLockNotifierV1,
        request: hyprland_lock_notifier_v1::Request,
        _handle: &DisplayHandle,
        data_init: &mut DataInit<'_, D>,
    ) {
        match request {
            hyprland_lock_notifier_v1::Request::Destroy => (),
            hyprland_lock_notifier_v1::Request::GetLockNotification { id } => {
                let notification = data_init.init(id, EmptyData);
                if state.lock_notify_is_locked() {
                    notification.locked();
                }
                state.lock_notify_state().notifications.push(notification);
            }
        }
    }
}

impl<D> Dispatch2<HyprlandLockNotificationV1, D> for EmptyData
where
    D: HyprlandLockNotifyHandler + 'static,
{
    fn request(
        &self,
        _state: &mut D,
        _client: &Client,
        _resource: &HyprlandLockNotificationV1,
        _request: super::raw::hyprland_lock_notify::v1::server::hyprland_lock_notification_v1::Request,
        _handle: &DisplayHandle,
        _data_init: &mut DataInit<'_, D>,
    ) {
    }

    fn destroyed(&self, state: &mut D, _client: ClientId, resource: &HyprlandLockNotificationV1) {
        state
            .lock_notify_state()
            .notifications
            .retain(|item| item != resource);
    }
}
