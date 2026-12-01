use gpui::Window;

#[derive(Default)]
pub struct Activation {
    #[cfg(target_os = "linux")]
    wayland: std::cell::OnceCell<Option<wayland::Wayland>>,
}

impl Activation {
    pub fn activate(&self, window: &Window, token: Option<String>) {
        #[cfg(windows)]
        {
            let _ = token;
            window.activate_window();
        }

        #[cfg(target_os = "linux")]
        if let Some(token) = token.filter(|token| !token.is_empty() && !token.contains('\0'))
            && let Some(connection) = self.wayland.get_or_init(|| wayland::Wayland::new(window))
        {
            connection.activate(window, token);
        }
    }
}

#[cfg(target_os = "linux")]
mod wayland {
    use gpui::Window;
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    use wayland_backend::client::{Backend, ObjectId};
    use wayland_client::{
        Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_registry, wl_surface},
    };
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    pub struct Wayland {
        connection: Connection,
        activation: XdgActivationV1,
    }

    struct Registry;
    delegate_noop!(Registry: ignore XdgActivationV1);

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Registry {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Wayland {
        pub fn new(window: &Window) -> Option<Self> {
            let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
                return None;
            };
            // GPUI owns the display for the application's lifetime. The foreign
            // backend borrows it and uses a separate queue for the registry.
            let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
            let connection = Connection::from_backend(backend);
            let (globals, queue) = registry_queue_init::<Registry>(&connection).ok()?;
            let activation = globals.bind(&queue.handle(), 1..=1, ());
            globals.destroy();
            Some(Self {
                connection,
                activation: activation.ok()?,
            })
        }

        pub fn activate(&self, window: &Window, token: String) {
            let Ok(handle) = HasWindowHandle::window_handle(window) else {
                return;
            };
            let RawWindowHandle::Wayland(surface) = handle.as_raw() else {
                return;
            };
            // The surface belongs to the borrowed display and is valid until
            // this window update returns.
            let id = unsafe {
                ObjectId::from_ptr(
                    wl_surface::WlSurface::interface(),
                    surface.surface.as_ptr().cast(),
                )
            };
            if let Ok(surface) =
                id.and_then(|id| wl_surface::WlSurface::from_id(&self.connection, id))
            {
                self.activation.activate(token, &surface);
                self.connection.flush().ok();
            }
        }
    }

    impl Drop for Wayland {
        fn drop(&mut self) {
            self.activation.destroy();
            self.connection.flush().ok();
        }
    }
}
