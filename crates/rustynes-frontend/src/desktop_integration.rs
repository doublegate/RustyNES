//! v3.7.2 — the native window's desktop-shell integration.
//!
//! Two things: the application ID a shell matches to the desktop entry, and
//! the launcher's startup-notification token.
//!
//! # Why a module of its own
//!
//! Both halves exist only on the platforms where winit builds its Wayland and
//! X11 backends. Round 3 of #695 carried that platform predicate at seven
//! sites (each helper, each call site, the token slot and its type), which is
//! seven chances for one copy to drift. Here it is stated twice: once for
//! the real implementation (`imp`) and once, negated, for the inert one.
//! Callers (`App::create_window`, `detached.rs`, `main.rs`) call the same
//! functions unconditionally, and on Windows, macOS, Android, iOS, Redox and
//! the browser they are the identity / a no-op.
//!
//! The predicate is winit 0.30.13's own from its `build.rs`
//! (`free_unix` plus `not(redox)`, the condition for both `x11_platform` and
//! `wayland_platform`): unix, not Apple, not Android, not Emscripten, not
//! Redox. The frontend's `winit` dependency uses winit's default features,
//! which include both `wayland` and `x11`, so both extension traits exist
//! wherever `imp` compiles.
//!
//! # The application ID
//!
//! [`DESKTOP_APP_ID`] is set as the Wayland `xdg_toplevel` `app_id` and the X11
//! `WM_CLASS` on every native window. It must equal the basename of the
//! shipped desktop entry (`assets/RustyNES_Icon_Pack/linux/rustynes.desktop`)
//! and its `StartupWMClass`, which is how `KWin`, Mutter and the rest associate
//! an open window with its launcher: the taskbar icon, the pin target, and the
//! end of the launch feedback `StartupNotify=true` starts. Without it winit
//! sends no `app_id` at all on Wayland. A test in `app.rs` pins the entry and
//! the constant together.
//!
//! # The launch token
//!
//! `StartupNotify=true` makes a launcher (KDE's, GNOME's, `gtk-launch`) mint a
//! single-use token and pass it in `XDG_ACTIVATION_TOKEN` (Wayland) or
//! `DESKTOP_STARTUP_ID` (X11). The app hands it back when it maps its window,
//! which ends the busy cursor and lets the compositor focus the window, and
//! removes it from the environment so a child process (an `ffmpeg` encoder, a
//! script host, the browser an About link opens) cannot replay it.
//!
//! Removal is the delicate part: `std::env::remove_var` is undefined behaviour
//! on Unix while any other thread reads the environment, which libc itself
//! does during DNS resolution. Round 1 removed it from `create_window`, after
//! the `RetroAchievements` HTTP worker could already be resolving a host
//! (`CodeRabbit` on #695). So [`capture_launch_activation_from_env`] is an
//! `unsafe fn` whose contract is "no other thread exists", called as the
//! first statement of `main`; the tokens wait in a process-wide slot until
//! [`with_launch_activation_token`] hands the right one to the main window.

/// The desktop application ID every native window carries; see the module
/// docs.
pub const DESKTOP_APP_ID: &str = "rustynes";

pub use imp::{
    capture_launch_activation_from_env, with_desktop_app_id, with_launch_activation_token,
};

/// The real implementation, on winit's Wayland / X11 platforms.
#[cfg(all(
    unix,
    not(target_vendor = "apple"),
    not(target_os = "android"),
    not(target_os = "emscripten"),
    not(target_os = "redox")
))]
mod imp {
    use super::DESKTOP_APP_ID;
    use winit::event_loop::ActiveEventLoop;
    use winit::window::WindowAttributes;

    /// The variable names winit 0.30.13's `platform::startup_notify` reads
    /// and clears (`WAYLAND_VAR` / `X11_VAR` there).
    const WAYLAND_VAR: &str = "XDG_ACTIVATION_TOKEN";
    const X11_VAR: &str = "DESKTOP_STARTUP_ID";

    /// The captured tokens, one per windowing system: which applies is only
    /// known once the event loop has picked its backend. Taken (not cloned)
    /// by [`with_launch_activation_token`], so only the first window uses it.
    struct LaunchActivation {
        wayland: Option<String>,
        x11: Option<String>,
    }

    static LAUNCH_ACTIVATION: std::sync::Mutex<Option<LaunchActivation>> =
        std::sync::Mutex::new(None);

    /// A token worth handing to winit: present, valid UTF-8 and non-empty.
    /// An empty `XDG_ACTIVATION_TOKEN=` (a launcher bug, or a shell export
    /// left blank) would otherwise reach `xdg_activation_v1.activate` as an
    /// empty token; a non-UTF-8 one cannot be a token the protocol carries.
    /// Either way the variable is still REMOVED, so a child cannot inherit it.
    fn usable_token(var: &str) -> Option<String> {
        usable_token_value(std::env::var(var))
    }

    /// The decision behind [`usable_token`], on the value `std::env::var`
    /// returned, so it is testable without mutating the environment (which a
    /// multi-threaded test binary must not do).
    pub(super) fn usable_token_value(value: Result<String, std::env::VarError>) -> Option<String> {
        value.ok().filter(|t| !t.is_empty())
    }

    /// Read the launcher's startup-notification tokens and clear them from
    /// the environment. See the module docs for why this happens at the top
    /// of `main`.
    ///
    /// It is `pub` only because the binary (`main.rs`, a separate crate from
    /// this library) must call it; nothing else should.
    ///
    /// # Safety
    ///
    /// The caller must ensure that NO other thread exists in the process when
    /// this runs, and that none is spawned before it returns: it removes
    /// environment variables (`std::env::remove_var`), which is undefined
    /// behaviour on Unix if any other thread reads or writes the environment
    /// at the same time, including inside libc (DNS resolution, locale
    /// lookups). The only intended caller is the first statement of `main`.
    #[allow(unsafe_code)] // the declaration; the contract is the caller's
    pub unsafe fn capture_launch_activation_from_env() {
        let present =
            std::env::var_os(WAYLAND_VAR).is_some() || std::env::var_os(X11_VAR).is_some();
        if !present {
            return;
        }
        let captured = LaunchActivation {
            wayland: usable_token(WAYLAND_VAR),
            x11: usable_token(X11_VAR),
        };
        // SAFETY: `remove_var` is unsafe because another thread reading the
        // environment concurrently (directly or inside libc) is undefined
        // behaviour on Unix. This function's own `# Safety` contract requires
        // the caller to call it while no other thread exists, so no
        // concurrent reader can; `main.rs` calls it as its first statement.
        unsafe {
            std::env::remove_var(WAYLAND_VAR);
            std::env::remove_var(X11_VAR);
        }
        if captured.wayland.is_none() && captured.x11.is_none() {
            return;
        }
        if let Ok(mut slot) = LAUNCH_ACTIVATION.lock() {
            *slot = Some(captured);
        }
    }

    /// Tag a window's attributes with [`DESKTOP_APP_ID`].
    ///
    /// Both setters are called. In winit 0.30.13
    /// `WindowAttributesExtWayland::with_name` and
    /// `WindowAttributesExtX11::with_name` happen to write the same field
    /// (`platform_specific.name`), which the Wayland backend sends as the
    /// `app_id` and the X11 backend as `WM_CLASS`; calling each through its own
    /// trait keeps both backends tagged without relying on that. The second
    /// argument is the X11 instance name (a no-op on Wayland).
    #[must_use]
    pub fn with_desktop_app_id(attrs: WindowAttributes) -> WindowAttributes {
        use winit::platform::wayland::WindowAttributesExtWayland;
        use winit::platform::x11::WindowAttributesExtX11;
        let attrs = WindowAttributesExtWayland::with_name(attrs, DESKTOP_APP_ID, DESKTOP_APP_ID);
        WindowAttributesExtX11::with_name(attrs, DESKTOP_APP_ID, DESKTOP_APP_ID)
    }

    /// Hand the captured launcher token to the MAIN window's attributes.
    ///
    /// The token for the backend the event loop actually chose is used (the
    /// display handle says which: Wayland, or Xlib / Xcb for X11). With it,
    /// winit's `WindowAttributesExtStartupNotify::with_activation_token` makes
    /// window creation activate the surface (`xdg_activation_v1.activate` on
    /// Wayland; on X11 the `_NET_STARTUP_INFO` "remove" message for that ID).
    /// The environment is not touched here; the capture already cleared it.
    ///
    /// Only the main window takes the token: a detached tool window is opened
    /// by the user from inside the running app, not by a launcher.
    #[must_use]
    pub fn with_launch_activation_token(
        attrs: WindowAttributes,
        event_loop: &ActiveEventLoop,
    ) -> WindowAttributes {
        use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
        use winit::platform::startup_notify::WindowAttributesExtStartupNotify;
        let Some(captured) = LAUNCH_ACTIVATION
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        else {
            return attrs;
        };
        let token = match event_loop.display_handle().map(|h| h.as_raw()) {
            Ok(RawDisplayHandle::Wayland(_)) => captured.wayland,
            Ok(RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)) => captured.x11,
            _ => None,
        };
        match token {
            Some(raw) => attrs.with_activation_token(winit::window::ActivationToken::from_raw(raw)),
            None => attrs,
        }
    }
}

/// The inert implementation everywhere else (Windows, macOS, Android, iOS,
/// Redox, the browser): no application ID to set, no token to hand back.
#[cfg(not(all(
    unix,
    not(target_vendor = "apple"),
    not(target_os = "android"),
    not(target_os = "emscripten"),
    not(target_os = "redox")
)))]
#[allow(clippy::missing_const_for_fn)] // signatures match `imp` above, not const
mod imp {
    use winit::event_loop::ActiveEventLoop;
    use winit::window::WindowAttributes;

    /// A no-op here: these platforms have no launch token in the environment.
    ///
    /// # Safety
    ///
    /// None needed on these platforms (nothing is read or removed); the
    /// signature is `unsafe` to match the Wayland / X11 implementation, whose
    /// contract (call it while no other thread exists) callers must follow.
    #[allow(unsafe_code)] // the declaration, to match `imp` above
    pub unsafe fn capture_launch_activation_from_env() {}

    /// The identity: no desktop application ID on these platforms.
    #[must_use]
    pub fn with_desktop_app_id(attrs: WindowAttributes) -> WindowAttributes {
        attrs
    }

    /// The identity: no launch token on these platforms.
    #[must_use]
    pub fn with_launch_activation_token(
        attrs: WindowAttributes,
        _event_loop: &ActiveEventLoop,
    ) -> WindowAttributes {
        attrs
    }
}

#[cfg(all(
    test,
    unix,
    not(target_vendor = "apple"),
    not(target_os = "android"),
    not(target_os = "emscripten"),
    not(target_os = "redox")
))]
mod tests {
    use super::imp::usable_token_value;
    use std::env::VarError;

    /// v3.7.2 (Antigravity on #695) — only a present, valid-UTF-8, non-empty
    /// token is handed to winit; an empty `XDG_ACTIVATION_TOKEN=` or a
    /// non-UTF-8 value is dropped (the variable is still removed).
    #[test]
    fn only_a_non_empty_utf8_token_is_used() {
        assert_eq!(
            usable_token_value(Ok("kwin-1234".to_string())),
            Some("kwin-1234".to_string())
        );
        assert_eq!(usable_token_value(Ok(String::new())), None, "empty");
        assert_eq!(usable_token_value(Err(VarError::NotPresent)), None);
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let bad = std::ffi::OsString::from_vec(vec![0x6b, 0xff]);
            assert_eq!(usable_token_value(Err(VarError::NotUnicode(bad))), None);
        }
    }
}
