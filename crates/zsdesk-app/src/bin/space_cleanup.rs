//! Portable entry point. Both the toolbar and this shortcut use the same full scanner.
#![windows_subsystem = "windows"]
fn main() {
    let launch = std::env::current_exe().and_then(|path| {
        let app = path.with_file_name("ZSDesk.exe");
        std::process::Command::new(app)
            .arg("--cleanup")
            .args(std::env::args_os().skip(1).take(1))
            .spawn()
    });
    if launch.is_err() {
        use windows::{
            core::w,
            Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK},
        };
        unsafe {
            let _ = MessageBoxW(
                None,
                w!("请完整解压便携包，将“空间清理.exe”和 ZSDesk.exe 放在同一目录。"),
                w!("ZSDesk"),
                MB_ICONERROR | MB_OK,
            );
        }
    }
}
