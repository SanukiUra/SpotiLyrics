#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    #[cfg(all(windows, not(debug_assertions)))]
    if std::env::args_os().len() > 1 && std::env::var_os("SPOTILYRICS_DIAGNOSTICS").is_none() {
        // Keep the Explorer launch free of a console. CLI commands still
        // write to an invoking terminal, or the redirected file supplied by it.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        // SAFETY: ATTACH_PARENT_PROCESS has no output pointer or handle.
        unsafe {
            AttachConsole(u32::MAX);
        }
    }
    if let Err(error) = spotilyrics_desktop::run() {
        eprintln!("{error}");
        #[cfg(all(windows, not(debug_assertions)))]
        if std::env::args_os().len() == 1 {
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("SpotiLyrics")
                .set_description(&error)
                .show();
        }
        std::process::exit(1);
    }
}
