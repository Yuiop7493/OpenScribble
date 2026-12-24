//! The last moment to save, when the computer shuts down.

#[cfg(unix)]
pub use unix::warnings;
#[cfg(windows)]
pub use windows::warnings;

/// Linux ends the programs of a session with a signal. So do `kill`, Ctrl+C and
/// the terminal that started the app, when it closes.
#[cfg(unix)]
mod unix {
    use async_signal::{Signal, Signals};
    use iced::Subscription;
    use iced::futures::{StreamExt, stream};

    use crate::Message;

    /// Tells the app to save and close.
    pub fn warnings() -> Subscription<Message> {
        Subscription::run(|| {
            let signals = Signals::new([Signal::Term, Signal::Int, Signal::Hup]);
            stream::iter(signals)
                .flatten()
                .map(|_| Message::CloseRequested)
        })
    }
}

/// Windows tells the windows of every program, and waits a little for their
/// answers; so does an installer that replaces the program. winit doesn't pass
/// it on, so a hidden window with its own thread listens.
#[cfg(windows)]
mod windows {
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use std::thread;
    use std::time::Duration;

    use iced::Subscription;
    use iced::futures::channel::mpsc::{UnboundedSender, unbounded};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GWLP_WNDPROC, GetMessageW, MSG,
        SetWindowLongPtrW, WM_ENDSESSION, WM_QUERYENDSESSION,
    };
    use windows_sys::w;

    use crate::Message;

    static APP: OnceLock<UnboundedSender<Message>> = OnceLock::new();

    /// Tells the app to save, then to close, when Windows shuts down.
    pub fn warnings() -> Subscription<Message> {
        Subscription::run(|| {
            let (app, warnings) = unbounded();
            if APP.set(app).is_ok() {
                thread::spawn(listen);
            }
            warnings
        })
    }

    fn listen() {
        // SAFETY: the window belongs to this thread, and `answer` is what Windows
        // expects there.
        unsafe {
            let (none, class) = (null_mut(), w!("STATIC"));
            let window =
                CreateWindowExW(0, class, null(), 0, 0, 0, 0, 0, none, none, none, null());
            SetWindowLongPtrW(window, GWLP_WNDPROC, answer as *const () as isize);
            let mut message = MSG::default();
            while GetMessageW(&mut message, none, 0, 0) > 0 {
                DispatchMessageW(&message);
            }
        }
    }

    unsafe extern "system" fn answer(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let tell = |what| APP.get().is_some_and(|app| app.unbounded_send(what).is_ok());
        match message {
            // Another program can still stop the shutdown.
            WM_QUERYENDSESSION => {
                tell(Message::Autosave);
            }
            // After the answer Windows ends the program, or an installer closes all
            // its windows, even the one that wakes winit up. The app closes much
            // sooner than this, unless it can't save.
            WM_ENDSESSION if wparam != 0 && tell(Message::CloseRequested) => {
                thread::sleep(Duration::from_secs(10));
            }
            _ => {}
        }
        // SAFETY: the same arguments that Windows gave.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_shutdown_waits_for_the_app() {
            let (app, mut told) = unbounded();
            APP.set(app).unwrap();
            // SAFETY: Windows accepts a null window here.
            let ask = |message, sure| unsafe { answer(null_mut(), message, sure, 0) };

            ask(WM_QUERYENDSESSION, 0);
            assert!(matches!(told.try_recv(), Ok(Message::Autosave)));
            ask(WM_ENDSESSION, 0);
            assert!(told.try_recv().is_err(), "the shutdown was stopped");

            let asking = thread::spawn(move || ask(WM_ENDSESSION, 1));
            thread::sleep(Duration::from_millis(100));
            assert!(matches!(told.try_recv(), Ok(Message::CloseRequested)));
            assert!(!asking.is_finished());
        }
    }
}
