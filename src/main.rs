#![windows_subsystem = "windows"]

mod agents;
mod gpu;
mod media;
mod models;
mod notifications;
mod renderer;
mod spring;
mod sqlite_win;
mod window;

use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| a.eq_ignore_ascii_case("--silent"));
    let open_agents = args.iter().any(|a| a.eq_ignore_ascii_case("--agents"));
    let preview = args.iter().any(|a| a.eq_ignore_ascii_case("--preview"));
    let bench_fps = args.iter().any(|a| a.eq_ignore_ascii_case("--bench-fps"));
    let force_vertical = args.iter().any(|a| a.eq_ignore_ascii_case("--vertical"));
    let force_horizontal = args.iter().any(|a| a.eq_ignore_ascii_case("--horizontal"));

    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\SoftIsland_Rust_SingleInstance_v1"));
        if let Ok(h) = mutex {
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(h);
                return;
            }
            let _ = window::run_app(
                silent,
                open_agents,
                preview,
                bench_fps,
                force_vertical,
                force_horizontal,
            );
            let _ = CloseHandle(h);
        } else {
            let _ = window::run_app(
                silent,
                open_agents,
                preview,
                bench_fps,
                force_vertical,
                force_horizontal,
            );
        }
    }
}
