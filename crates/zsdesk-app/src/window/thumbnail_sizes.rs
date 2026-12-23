//! Keep the Shell thumbnail, checkbox and selection intact. The separate
//! size line is painted from already calculated values, never from file IO.
use super::*;
use std::collections::HashMap;
use windows::Win32::Graphics::Gdi::{
    DrawTextW, GetTextMetricsW, RestoreDC, SaveDC, SelectObject, SetBkMode, DT_CENTER,
    DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, TEXTMETRICW, TRANSPARENT,
};

#[derive(Default)]
pub(super) struct Captions {
    labels: RefCell<HashMap<String, (u64, Rc<[u16]>)>>,
    spacing: Cell<Option<(HWND, i32, i32, i32)>>,
    #[cfg(test)]
    pub painted: Cell<usize>,
}

pub(super) fn size_text(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        if size < 1024. {
            break;
        }
        size /= 1024.;
        unit = next;
    }
    format!("{size:.2} {unit}")
}

impl Captions {
    pub fn has_values(&self) -> bool {
        self.spacing.get().is_some()
            && self
                .labels
                .try_borrow()
                .is_ok_and(|labels| !labels.is_empty())
    }
    pub fn clear(&self) {
        self.labels.replace(HashMap::new());
    }
    pub fn insert(&self, path: &std::path::Path, bytes: u64, generation: u64) {
        self.labels.borrow_mut().insert(
            path.to_string_lossy().to_lowercase(),
            (generation, size_text(bytes).encode_utf16().collect::<Vec<_>>().into()),
        );
    }
    // Keep the last known value during a same-view refresh. Once the worker
    // finishes, drop entries for removed folders and unavailable totals.
    pub fn finish(&self, generation: u64) -> bool {
        let mut labels = self.labels.borrow_mut();
        let before = labels.len();
        labels.retain(|_, (seen, _)| *seen == generation);
        before != labels.len()
    }
    pub fn redraw(&self) {
        if let Some((list, ..)) = self.spacing.get() {
            let _ = unsafe { InvalidateRect(Some(list), None, false) };
        }
    }
    pub fn get(&self, path: &str) -> Option<Rc<[u16]>> {
        if self.spacing.get().is_none() {
            return None;
        }
        self.labels.try_borrow().ok()?.get(path).map(|(_, text)| text.clone())
    }
    pub fn detach(&self) {
        if let Some((list, _, base, applied)) = self.spacing.take() {
            if unsafe { IsWindow(Some(list)) }.as_bool() && spacing(list) == applied {
                unsafe {
                    SendMessageW(list, LVM_SETICONSPACING, None, Some(LPARAM(base as isize)));
                }
            }
            let _ = unsafe { InvalidateRect(Some(list), None, false) };
        }
        self.clear();
    }
    pub fn configure(&self, list: HWND, icon: i32) {
        let current = spacing(list);
        if current <= 0 {
            return;
        }
        let previous = self.spacing.get().filter(|p| p.0 == list);
        if previous.is_some_and(|p| p.1 == icon && p.3 == current) {
            return;
        }
        let base = previous.filter(|p| p.3 == current).map_or(current, |p| p.2);
        let width = base & 0xffff;
        let height = (base >> 16) & 0xffff;
        let dpi = unsafe { GetDpiForWindow(list) }.max(96) as i32;
        let extra = (22 * dpi + 48) / 96;
        let next = (width.max(icon + 8).max(82 * dpi / 96).min(0x7fff))
            | ((height + extra).min(0x7fff) << 16);
        self.spacing.set(Some((list, icon, base, next)));
        unsafe {
            SendMessageW(list, LVM_SETICONSPACING, None, Some(LPARAM(next as isize)));
        }
        let actual = spacing(list);
        self.spacing.set(Some((list, icon, base, actual)));
    }
    pub fn draw(&self, list: HWND, dc: HDC, index: usize, caption: &[u16]) {
        if self.spacing.get().is_none_or(|s| s.0 != list) {
            return;
        }
        if unsafe { GetWindowLongW(list, GWL_STYLE) } as u32 & LVS_TYPEMASK != LVS_ICON {
            return;
        }
        let get = |kind: u32| {
            let mut r = RECT {
                left: kind as i32,
                ..Default::default()
            };
            (unsafe {
                SendMessageW(
                    list,
                    LVM_GETITEMRECT,
                    Some(WPARAM(index)),
                    Some(LPARAM((&mut r as *mut RECT) as isize)),
                )
            }
            .0 != 0)
                .then_some(r)
        };
        let (Some(icon), Some(label)) = (get(LVIR_ICON), get(LVIR_LABEL)) else {
            return;
        };
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return;
        }
        unsafe {
            let font = SendMessageW(list, WM_GETFONT, None, None);
            if font.0 != 0 {
                SelectObject(dc, HFONT(font.0 as *mut _).into());
            }
            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut tm);
            let h = tm.tmHeight.max(12) + 2;
            let top = label.bottom.max(icon.bottom);
            let width = spacing(list) & 0xffff;
            let center = (icon.left + icon.right) / 2;
            let mut rect = RECT {
                left: center - width / 2 + 2,
                top,
                right: center + width / 2 - 2,
                bottom: top + h,
            };
            let foreground = SendMessageW(list, LVM_GETTEXTCOLOR, None, None).0 as u32;
            if foreground != u32::MAX {
                SetTextColor(dc, COLORREF(foreground));
            }
            SetBkMode(dc, TRANSPARENT);
            let mut buf = [0u16; 32];
            let n = caption.len().min(buf.len());
            buf[..n].copy_from_slice(&caption[..n]);
            let _ = DrawTextW(
                dc,
                &mut buf[..n],
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            #[cfg(test)]
            self.painted.set(self.painted.get() + 1);
            let _ = RestoreDC(dc, saved);
        }
    }
}
fn spacing(list: HWND) -> i32 {
    unsafe { SendMessageW(list, LVM_GETITEMSPACING, Some(WPARAM(0)), None) }.0 as i32
}

#[test]
fn thumbnail_refresh_prunes_only_after_replacement() {
    let captions = Captions::default();
    let a = std::path::Path::new("A");
    let b = std::path::Path::new("B");
    captions.insert(a, 10, 1);
    captions.insert(b, 20, 1);
    assert!(!captions.finish(1));
    captions.insert(a, 30, 2);
    assert_eq!(captions.labels.borrow().len(), 2);
    assert!(captions.finish(2));
    assert_eq!(captions.labels.borrow().len(), 1);
    assert_eq!(String::from_utf16_lossy(&captions.labels.borrow()["a"].1), "30 B");
    assert!(captions.finish(3));
    assert!(captions.labels.borrow().is_empty());
}

#[test]
fn thumbnail_sizes_preserve_empty_and_large_units() {
    assert_eq!(size_text(0), "0 B");
    assert_eq!(size_text(1024), "1.00 KB");
    assert_eq!(size_text(4_144_643_440), "3.86 GB");
    assert_eq!(size_text(6 * 1024 * 1024), "6.00 MB");
}
