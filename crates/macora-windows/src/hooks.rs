//! Event-driven window focus/lifecycle notifications via `SetWinEventHook`.
//!
//! Uses `WINEVENT_OUTOFCONTEXT` so callbacks execute in MACORA's own process with zero DLL
//! injection into `explorer.exe` or third-party applications.

#[cfg(windows)]
mod imp {
    use std::sync::OnceLock;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
    use windows::Win32::UI::WindowsAndMessaging::{
        EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_SHOW,
        EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    };

    type EventCallback = Box<dyn Fn(u32, isize) + Send + Sync>;

    static HOOK_CALLBACK: OnceLock<EventCallback> = OnceLock::new();

    unsafe extern "system" fn win_event_proc(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd: HWND,
        id_object: i32,
        id_child: i32,
        _event_thread: u32,
        _event_time: u32,
    ) {
        // Filter to top-level window objects only (`OBJID_WINDOW == 0`, `CHILDID_SELF == 0`).
        if id_object != 0 || id_child != 0 {
            return;
        }
        if let Some(cb) = HOOK_CALLBACK.get() {
            cb(event, hwnd.0 as isize);
        }
    }

    /// RAII guard for out-of-context WinEvent hooks. Automatically unhooks on `Drop`.
    pub struct WinEventHookGuard {
        hooks: Vec<HWINEVENTHOOK>,
    }

    impl WinEventHookGuard {
        pub fn install<F>(callback: F) -> Self
        where
            F: Fn(u32, isize) + Send + Sync + 'static,
        {
            let _ = HOOK_CALLBACK.set(Box::new(callback));
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            let mut hooks = Vec::with_capacity(2);

            unsafe {
                let fg = SetWinEventHook(
                    EVENT_SYSTEM_FOREGROUND,
                    EVENT_SYSTEM_FOREGROUND,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    flags,
                );
                if !fg.0.is_null() {
                    hooks.push(fg);
                }

                let lifecycle = SetWinEventHook(
                    EVENT_OBJECT_SHOW,
                    EVENT_OBJECT_NAMECHANGE,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    flags,
                );
                if !lifecycle.0.is_null() {
                    hooks.push(lifecycle);
                }
            }

            Self { hooks }
        }

        pub fn is_active(&self) -> bool {
            !self.hooks.is_empty()
        }
    }

    impl Drop for WinEventHookGuard {
        fn drop(&mut self) {
            unsafe {
                for hook in self.hooks.drain(..) {
                    let _ = UnhookWinEvent(hook);
                }
            }
        }
    }

    pub const WIN_EVENT_FOREGROUND: u32 = EVENT_SYSTEM_FOREGROUND;
    pub const WIN_EVENT_DESTROY: u32 = EVENT_OBJECT_DESTROY;
    pub const WIN_EVENT_SHOW: u32 = EVENT_OBJECT_SHOW;
    pub const WIN_EVENT_HIDE: u32 = EVENT_OBJECT_HIDE;
    pub const WIN_EVENT_NAMECHANGE: u32 = EVENT_OBJECT_NAMECHANGE;
}

#[cfg(windows)]
pub use imp::{
    WIN_EVENT_DESTROY, WIN_EVENT_FOREGROUND, WIN_EVENT_HIDE, WIN_EVENT_NAMECHANGE, WIN_EVENT_SHOW,
    WinEventHookGuard,
};
