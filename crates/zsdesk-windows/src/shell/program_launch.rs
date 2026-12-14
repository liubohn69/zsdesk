use std::{os::windows::ffi::OsStrExt, path::Path};

use windows::{
    core::{BSTR, Interface, Owned, Result},
    Win32::{
        Foundation::{HANDLE, LUID},
        Security::{GetTokenInformation, TokenElevation, TokenStatistics, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_STATISTICS},
        System::{
            Com::IDispatch,
            Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
            Variant::VARIANT,
        },
        UI::{
            Shell::{IShellDispatch2, IShellFolderViewDual, SVGIO_BACKGROUND},
            WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, SW_SHOWNORMAL},
        },
    },
};

fn launch_identity(process: HANDLE) -> Result<(LUID, bool)> {
    let mut token = Owned::<HANDLE>::default();
    let mut stats = TOKEN_STATISTICS::default();
    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned = 0;
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut *token)?;
        GetTokenInformation(*token, TokenStatistics, Some((&raw mut stats).cast()),
            size_of::<TOKEN_STATISTICS>() as u32, &mut returned)?;
        GetTokenInformation(*token, TokenElevation, Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32, &mut returned)?;
    }
    Ok((stats.AuthenticationId, elevation.TokenIsElevated != 0))
}

fn desktop_shell() -> Option<IShellDispatch2> {
    // Only delegate within the same logon and elevation context as the caller.
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
    let explorer = unsafe { Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?) };
    if launch_identity(*explorer).ok()? != launch_identity(unsafe { GetCurrentProcess() }).ok()? {
        return None;
    }
    let view = crate::desktop::desktop_shell_view().ok()?;
    let background: IDispatch = unsafe { view.GetItemObject(SVGIO_BACKGROUND) }.ok()?;
    let folder: IShellFolderViewDual = background.cast().ok()?;
    unsafe { folder.Application() }.ok()?.cast().ok()
}

fn shell_path(path: &Path) -> BSTR {
    BSTR::from_wide(&path.as_os_str().encode_wide().collect::<Vec<_>>())
}

/// Only executables receive an explicit working directory. Leaving vDir
/// empty for links lets the Shell honor their own Start in and arguments.
fn program_directory(path: &Path) -> Option<&Path> {
    if !path.is_absolute() || !path.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    path.parent()
}

fn open_local_executable(path: &Path, directory: &Path, verb: Option<&str>) -> Result<()> {
    use windows::{core::PCWSTR, Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW}};
    let file = shell_path(path);
    let working = shell_path(directory);
    let operation = verb.map(BSTR::from);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        lpFile: PCWSTR(file.as_ptr()),
        lpDirectory: PCWSTR(working.as_ptr()),
        lpVerb: operation.as_ref().map_or(PCWSTR::null(), |value| PCWSTR(value.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }
}

/// Opens a program or its original shortcut through the user's desktop Explorer.
/// A caller may use its normal Shell handler only when this returns `None`.
/// Once Explorer receives a request, retrying locally could launch it twice.
pub fn try_open_program(path: &Path, verb: Option<&str>) -> Option<Result<()>> {
    let ext = path.extension()?;
    if !path.is_absolute() || !(ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk"))
        || verb.is_some_and(|value| !value.eq_ignore_ascii_case("open")) || !path.is_file() {
        return None;
    }
    let directory = program_directory(path);
    let Some(shell) = desktop_shell() else {
        // No compatible desktop broker (for example, a different elevation).
        // Preserve the caller's context without changing the process-wide CWD.
        return directory.map(|parent| open_local_executable(path, parent, verb));
    };
    let directory = directory.map_or_else(VARIANT::default, |parent| VARIANT::from(shell_path(parent)));
    let operation = verb.map_or_else(VARIANT::default, |name| VARIANT::from(BSTR::from(name)));
    Some(unsafe {
        shell.ShellExecute(&shell_path(path), &VARIANT::default(), &directory,
            &operation, &VARIANT::from(SW_SHOWNORMAL.0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn executable_uses_its_parent_and_shortcut_uses_its_own_start_in() {
        for (file, directory) in [
            (r"C:\Program Files\中文目录\Tool.EXE", r"C:\Program Files\中文目录"),
            (r"D:\Tool.exe", r"D:\"),
            (r"\\server\share\apps\game.exe", r"\\server\share\apps"),
        ] {
            assert_eq!(program_directory(Path::new(file)), Some(Path::new(directory)));
        }
        for file in [r"C:\Links\Start.LNK", r"C:\Data\file.txt", r".\relative.exe", "noext"] {
            assert_eq!(program_directory(Path::new(file)), None);
        }
    }
}
