//! Preserve the Shell view's own hit testing and copy/move/link semantics.
use super::menu::{self, ViewMenuTarget};
use std::cell::Cell;
use windows::Win32::{
    Foundation::POINT,
    UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::*},
};
use windows::{
    core::{implement, Interface, Ref, Result},
    Win32::{
        Foundation::{HWND, LPARAM, POINTL},
        System::{
            Com::IDataObject,
            Ole::{
                IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop, DROPEFFECT,
                DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::IShellView,
    },
};

fn accepts_files(data: &IDataObject) -> bool {
    use windows::Win32::System::{
        Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
        DataExchange::RegisterClipboardFormatW,
    };
    if crate::ole::has_hdrop(data) {
        return true;
    }
    // Some messaging applications provide virtual files, not CF_HDROP.
    let cf = unsafe { RegisterClipboardFormatW(windows::core::w!("FileGroupDescriptorW")) };
    cf != 0
        && unsafe {
            data.QueryGetData(&FORMATETC {
                cfFormat: cf as u16,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            })
        }
        .is_ok()
}
fn can_raise(root: HWND, point: POINTL) -> bool {
    unsafe {
        if root.is_invalid()
            || !IsWindowVisible(root).as_bool()
            || IsIconic(root).as_bool()
            || !IsWindowEnabled(root).as_bool()
        {
            return false;
        }
        let hit = WindowFromPoint(POINT {
            x: point.x,
            y: point.y,
        });
        let mut class = [0u16; 48];
        let len = GetClassNameW(root, &mut class).max(0) as usize;
        class[..len]
            .iter()
            .copied()
            .eq("ZSDesk.Native.Explorer".encode_utf16())
            && GetAncestor(hit, GA_ROOT) == root
    }
}
fn raise_under_pointer(view: HWND, point: POINTL, commit: bool) -> bool {
    let root = unsafe { GetAncestor(view, GA_ROOT) };
    if !can_raise(root, point) {
        return false;
    }
    unsafe {
        // Never use TOPMOST; the next unrelated click must behave normally.
        if commit {
            let _ = SetForegroundWindow(root);
        }
        SetWindowPos(
            root,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
        .is_ok()
    }
}
unsafe extern "system" fn list_child(child: HWND, param: LPARAM) -> windows::core::BOOL {
    let mut name = [0u16; 64];
    let n = unsafe { GetClassNameW(child, &mut name) }.max(0) as usize;
    if ["DirectUIHWND", "SysListView32"]
        .iter()
        .any(|s| name[..n].iter().copied().eq(s.encode_utf16()))
    {
        unsafe { *(param.0 as *mut HWND) = child };
        return false.into();
    }
    true.into()
}

pub(super) struct Registration {
    window: HWND,
    _target: IDropTarget,
}
impl Registration {
    /// A frame-less hosted view can expose its native target without registering
    /// its HWND. Never revoke or replace a target already registered by Shell.
    pub(super) fn ensure(view: &IShellView, results: bool) -> Result<Option<Self>> {
        let window = unsafe { view.GetWindow()? };
        let target: IDropTarget = view.cast()?;
        let target: IDropTarget = ResultsTarget {
            window,
            target,
            results,
            incoming: Cell::new(false),
            raised: Cell::new(false),
        }
        .into();
        match unsafe { RegisterDragDrop(window, &target) } {
            Ok(()) => Ok(Some(Self {
                window,
                _target: target,
            })),
            Err(error) if error.code().0 as u32 == 0x80040101 => {
                // The parent already belongs to DefView. Cover only an unregistered
                // list child, with the exact same native drop implementation.
                let mut child = HWND::default();
                let _ = unsafe {
                    EnumChildWindows(
                        Some(window),
                        Some(list_child),
                        LPARAM(&mut child as *mut _ as isize),
                    )
                };
                if child.is_invalid() || unsafe { RegisterDragDrop(child, &target) }.is_err() {
                    return Ok(None);
                }
                Ok(Some(Self {
                    window: child,
                    _target: target,
                }))
            }
            Err(error) => Err(error),
        }
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        let _ = unsafe { RevokeDragDrop(self.window) };
    }
}

fn result_effect(hit: ViewMenuTarget, effect: DROPEFFECT) -> DROPEFFECT {
    if hit == ViewMenuTarget::Selection {
        effect
    } else {
        DROPEFFECT_NONE
    }
}
#[implement(IDropTarget)]
struct ResultsTarget {
    window: HWND,
    target: IDropTarget,
    results: bool,
    incoming: Cell<bool>,
    raised: Cell<bool>,
}
impl ResultsTarget {
    // A virtual file or a folder under the pointer can first become
    // droppable during DragOver. Raise at most once before each drop.
    fn hover(&self, point: POINTL, effect: DROPEFFECT) {
        if self.incoming.get() && !self.raised.get() && effect != DROPEFFECT_NONE {
            self.raised
                .set(raise_under_pointer(self.window, point, false));
        }
    }
    fn hit(&self, point: POINTL) -> ViewMenuTarget {
        let position = LPARAM(((point.x as u16 as u32) | ((point.y as u16 as u32) << 16)) as isize);
        menu::classify_view_menu_point(self.window, self.window, position)
    }
}
#[allow(non_snake_case)]
impl IDropTarget_Impl for ResultsTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.incoming.set(false);
        self.raised.set(false);
        unsafe {
            self.target.DragEnter(data.as_ref(), keys, *point, effect)?;
            if self.results {
                *effect = result_effect(self.hit(*point), *effect);
            }
        }
        let external = {
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
            }
            pid != 0 && pid != std::process::id()
        };
        if external && data.as_ref().is_some_and(accepts_files) {
            self.incoming.set(true);
            self.hover(*point, unsafe { *effect });
        }
        Ok(())
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe {
            self.target.DragOver(keys, *point, effect)?;
            if self.results {
                *effect = result_effect(self.hit(*point), *effect);
            }
        }
        self.hover(*point, unsafe { *effect });
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.incoming.set(false);
        self.raised.set(false);
        unsafe { self.target.DragLeave() }
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // Search has no physical background destination. Only Shell's item
        // target may accept a drop; never just append files to IResultsFolder.
        let external = self.incoming.replace(false);
        if self.results && self.hit(*point) != ViewMenuTarget::Selection {
            unsafe {
                *effect = DROPEFFECT_NONE;
            }
            return unsafe { self.target.DragLeave() };
        }
        let outcome = unsafe { self.target.Drop(data.as_ref(), keys, *point, effect) };
        if external && outcome.is_ok() && unsafe { *effect } != DROPEFFECT_NONE {
            raise_under_pointer(self.window, *point, true);
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn results_preserve_native_folder_effects_but_never_accept_the_virtual_background() {
        use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
        for effect in [
            DROPEFFECT_NONE,
            DROPEFFECT_COPY,
            DROPEFFECT_MOVE,
            DROPEFFECT_LINK,
        ] {
            assert_eq!(result_effect(ViewMenuTarget::Selection, effect), effect);
            for hit in [
                ViewMenuTarget::Background,
                ViewMenuTarget::NativeControl,
                ViewMenuTarget::Unresolved,
            ] {
                assert_eq!(result_effect(hit, effect), DROPEFFECT_NONE);
            }
        }
    }
    #[test]
    fn filesystem_view_exposes_native_target_without_creating_a_window() {
        use windows::Win32::{
            System::Ole::{OleInitialize, OleUninitialize},
            UI::Shell::IShellFolder,
        };
        unsafe { OleInitialize(None) }.unwrap();
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe {
                    OleUninitialize();
                }
            }
        }
        let _apartment = Apartment;
        let folder: IShellFolder = crate::desktop::folder_for_path(&std::env::temp_dir()).unwrap();
        let view: IShellView = unsafe { folder.CreateViewObject(HWND::default()) }.unwrap();
        assert!(view.cast::<IDropTarget>().is_ok());
    }
}

#[cfg(test)]
#[test]
#[ignore = "Two consecutive drop-target raises on a private desktop. Never sends user input or manipulates other apps."]
fn native_repeated_external_drag_keeps_the_target_above_background() -> anyhow::Result<()> {
    use std::{ffi::c_void, ptr};
    use windows::{
        core::{w, PCWSTR},
        Win32::Foundation::HINSTANCE,
    };
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateDesktopW(
            name: *const u16,
            device: *const u16,
            mode: *const c_void,
            flags: u32,
            access: u32,
            attributes: *const c_void,
        ) -> *mut c_void;
        fn SetThreadDesktop(desktop: *mut c_void) -> i32;
        fn CloseDesktop(desktop: *mut c_void) -> i32;
    }
    let n: Vec<u16> = format!("ZSDesk.DropStack.{}", std::process::id())
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let desktop = unsafe {
        CreateDesktopW(
            n.as_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            0x000f00ff,
            ptr::null(),
        )
    };
    anyhow::ensure!(!desktop.is_null(), "private desktop");
    let raw = desktop as usize;
    let check = std::thread::spawn(move || -> anyhow::Result<()> {
        anyhow::ensure!(
            unsafe { SetThreadDesktop(raw as *mut c_void) } != 0,
            "private thread desktop"
        );
        let instance =
            HINSTANCE(unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(None)? }.0);
        unsafe extern "system" fn proc(
            hwnd: HWND,
            msg: u32,
            wp: windows::Win32::Foundation::WPARAM,
            lp: LPARAM,
        ) -> windows::Win32::Foundation::LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        let class = w!("ZSDesk.Native.Explorer");
        unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            });
        }
        struct Owned(HWND);
        impl Drop for Owned {
            fn drop(&mut self) {
                let _ = unsafe { DestroyWindow(self.0) };
            }
        }
        let create = |name: PCWSTR, left| {
            unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    name,
                    w!("Drop fixture"),
                    WS_POPUP | WS_VISIBLE,
                    left,
                    100,
                    400,
                    300,
                    None,
                    None,
                    Some(instance),
                    None,
                )
            }
            .map(Owned)
        };
        let target = create(class, 100)?;
        // STATIC has transparent hit testing, so it cannot model an
        // overlapping application. Use a normal top-level window procedure.
        let other = w!("ZSDesk.Test.Background");
        unsafe {
            anyhow::ensure!(
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    hInstance: instance,
                    lpszClassName: other,
                    ..Default::default()
                }) != 0,
                "register background fixture"
            );
        }
        let background = create(other, 350)?;
        let set = SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE;
        for _ in 0..2 {
            unsafe {
                SetWindowPos(background.0, Some(HWND_TOP), 0, 0, 0, 0, set)?;
            }
            let exposed = POINTL { x: 180, y: 200 };
            let covered = POINTL { x: 380, y: 200 };
            let at_overlap = || unsafe {
                WindowFromPoint(POINT {
                    x: covered.x,
                    y: covered.y,
                })
            };
            anyhow::ensure!(
                at_overlap() == background.0,
                "background must receive overlap"
            );
            anyhow::ensure!(
                !raise_under_pointer(target.0, covered, false) && at_overlap() == background.0,
                "must leave overlapping app in front"
            );
            anyhow::ensure!(
                !can_raise(target.0, covered),
                "must not cover unrelated drag destination"
            );
            anyhow::ensure!(can_raise(target.0, exposed), "exposed target not detected");
            anyhow::ensure!(
                raise_under_pointer(target.0, exposed, false),
                "raise exposed target"
            );
            anyhow::ensure!(
                can_raise(target.0, covered),
                "target not raised on repeated drag"
            );
            anyhow::ensure!(
                unsafe { GetWindowLongW(target.0, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 == 0,
                "persistent topmost flag"
            );
        }
        Ok(())
    })
    .join();
    let closed = unsafe { CloseDesktop(desktop) } != 0;
    anyhow::ensure!(closed, "desktop not closed");
    check.map_err(|_| anyhow::anyhow!("drag test panicked"))?
}
