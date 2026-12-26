#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
#[path = "capture.rs"]
mod capture;
#[cfg(target_os = "linux")]
#[path = "editor.rs"]
mod editor;
#[cfg(target_os = "linux")]
#[path = "graphics.rs"]
mod graphics;
#[cfg(target_os = "linux")]
#[path = "icons.rs"]
mod icons;
#[cfg(target_os = "linux")]
#[path = "linux_main.rs"]
mod linux_main;
#[cfg(target_os = "linux")]
#[path = "native.rs"]
mod native;
#[cfg(target_os = "linux")]
#[path = "output.rs"]
mod output;
#[cfg(target_os = "linux")]
#[path = "panel.rs"]
mod panel;
#[cfg(target_os = "linux")]
#[path = "platform.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "preferences.rs"]
mod preferences;
#[cfg(target_os = "linux")]
#[path = "scroll.rs"]
mod scroll;
#[cfg(target_os = "linux")]
#[path = "settings.rs"]
mod settings;
#[cfg(target_os = "linux")]
#[path = "shortcuts.rs"]
mod shortcuts;
#[cfg(target_os = "linux")]
#[path = "tray.rs"]
mod tray;
#[cfg(target_os = "linux")]
#[path = "window.rs"]
mod window;
#[cfg(target_os = "linux")]
#[path = "x11.rs"]
mod x11;

#[cfg(target_os = "linux")]
fn main() {
    linux_main::start();
}

#[cfg(not(target_os = "linux"))]
#[path = "platform.rs"]
mod platform;

#[cfg(not(target_os = "linux"))]
fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let command = arguments
        .next()
        .unwrap_or_else(|| if cfg!(windows) { "capture" } else { "diagnose" }.into());
    let command = command.to_string_lossy();
    if matches!(command.as_ref(), "--version" | "-V") {
        println!("NuxShot {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let services = match platform::host::PlatformServices::current() {
        Ok(services) => services,
        Err(error) => {
            eprintln!("NuxShot: {error}");
            std::process::exit(1);
        }
    };
    if command == "diagnose" {
        println!(
            "{{\"capture\":\"{}\",\"clipboard\":\"{}\",\"shortcuts\":\"{}\",\"tray\":\"{}\"}}",
            services.capture.id(),
            services.clipboard.id(),
            services.shortcuts.id(),
            services.tray.id()
        );
        return;
    }
    #[cfg(windows)]
    {
        let destination = arguments.next().map(std::path::PathBuf::from);
        if arguments.next().is_some() {
            eprintln!("Usage: nuxshot [capture|full|window] [output.png]");
            std::process::exit(2);
        }
        if let Err(error) = platform::windows::run(&services, &command, destination.as_deref()) {
            eprintln!("NuxShot: {error}");
            if command == "capture" && destination.is_none() {
                platform::windows::show_error(&error);
            }
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    eprintln!("NuxShot native host is ready; command '{command}' needs the platform UI shell");
}
