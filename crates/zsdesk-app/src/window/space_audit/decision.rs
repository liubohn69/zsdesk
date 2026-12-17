//! ZSUI ContentDialog with a scrollable transcript, native modal semantics,
//! and a non-destructive default for Enter and Escape.
use super::*;
use crate::utility_panel::{composite, rgb};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use zsui::{
    Dpi, Rect, ZsContentDialogButton as Role, ZsContentDialogSpec as Spec, ZsPlatformStyle,
};
const RESOURCE: usize = 280;
struct Question<'a> {
    owner: &'a State,
    spec: Spec,
}
impl State {
    pub(super) fn decision(&self, title: &str, body: &str, confirm: bool) -> Result<bool> {
        let mut spec = Spec::new(body, if confirm { "取消" } else { "关闭" })
            .title(title)
            .default_button(Role::Close);
        if confirm {
            spec = spec
                .primary_button("移入回收站")
                .destructive_button(Role::Primary);
        }
        let data = Question { owner: self, spec };
        let result = unsafe {
            DialogBoxParamW(
                None,
                PCWSTR(RESOURCE as *const u16),
                Some(self.hwnd),
                Some(dialog_proc),
                LPARAM(&data as *const _ as isize),
            )
        };
        ensure!(result != -1, "无法打开确认窗口，操作已取消");
        Ok(confirm && result == 6)
    }
}
impl Question<'_> {
    fn init(&self, h: HWND) -> Result<()> {
        let p = self.owner.visual.palette.get();
        let dark = p.mode == zsdesk_ui::theme::Mode::Dark;
        zsdesk_windows::theme::set_dark_frame(h, dark);
        zsdesk_windows::theme::round_corners(h, false);
        let control = |id| unsafe { GetDlgItem(Some(h), id) };
        let title = control(281)?;
        let transcript = control(282)?;
        let yes = control(6)?;
        let no = control(7)?;
        set(h, tr("空间清理"));
        set(title, self.spec.dialog_title().unwrap_or(""));
        set(transcript, self.spec.content());
        let dpi = self.owner.dpi;
        let scale = |x| dip(x, dpi);
        let mut client = RECT::default();
        unsafe {
            GetClientRect(h, &mut client)?;
            for (c, f) in [(title, self.owner.heading), (transcript, self.owner.font)] {
                SendMessageW(c, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
            }
            SendMessageW(transcript, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
        }
        let view = Rect {
            x: 0,
            y: 0,
            width: client.right,
            height: client.bottom,
        };
        let plan = zsui::zs_content_dialog_render_plan(
            view,
            &self.spec,
            self.spec.initial_focus(),
            ZsPlatformStyle::current(),
            Dpi::new(dpi as f32),
        );
        let pad = (plan.content_bounds.x - plan.surface.x).clamp(scale(12), scale(26));
        let height = plan
            .buttons
            .first()
            .map_or(scale(34), |b| b.bounds.height)
            .max(scale(32));
        let bottom = client.bottom - pad - height;
        let title_h = plan
            .title_bounds
            .map_or(scale(30), |r| r.height)
            .max(scale(30));
        let top = pad + title_h + scale(12);
        let group = Rc::new(crate::utility_panel::DialogButtons::default());
        group.appearance(p, dpi);
        let primary = self.spec.has_button(Role::Primary);
        visible(yes, primary);
        let width = client.right - pad * 2;
        let bw = (width - scale(10)) / 2;
        zsdesk_windows::theme::theme_control(transcript, dark);
        unsafe {
            MoveWindow(title, pad, pad, width, title_h, true)?;
            MoveWindow(
                transcript,
                pad,
                top,
                width,
                (bottom - top - scale(14)).max(scale(40)),
                true,
            )?;
            for cmd in plan.buttons {
                let action = cmd.button == Role::Primary;
                let button = if action { yes } else { no };
                set(button, &cmd.label);
                MoveWindow(
                    button,
                    if action { pad } else { client.right - pad - bw },
                    bottom,
                    bw,
                    height,
                    true,
                )?;
                if !zsdesk_windows::theme::high_contrast() {
                    group.attach(button, if action { IDOK.0 } else { IDCANCEL.0 })?;
                }
            }
            SendMessageW(h, DM_SETDEFID, Some(WPARAM(7)), None);
            let _ = SetFocus(Some(no));
        }
        Ok(())
    }
}
unsafe extern "system" fn dialog_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        unsafe {
            SetWindowLongPtrW(h, GWLP_USERDATA, lp.0);
        }
    }
    let ptr = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *const Question<'_>;
    if ptr.is_null() {
        return 0;
    }
    let q = unsafe { &*ptr };
    match msg {
        WM_INITDIALOG => {
            if q.init(h).is_err() {
                unsafe {
                    let _ = EndDialog(h, -1);
                }
            }
            0
        }
        WM_COMMAND if wp.0 >> 16 == 0 && matches!(wp.0 & 0xffff, 2 | 6 | 7) => {
            let code = if wp.0 == 6
                && q.spec.has_button(Role::Primary)
                && lp.0 != 0
                && unsafe { GetDlgItem(Some(h), 6) }.is_ok_and(|v| v.0 as isize == lp.0)
            {
                6
            } else {
                7
            };
            unsafe {
                let _ = EndDialog(h, code);
            }
            1
        }
        WM_CLOSE => {
            unsafe {
                let _ = EndDialog(h, 7);
            }
            1
        }
        WM_CTLCOLORDLG | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORBTN
            if !zsdesk_windows::theme::high_contrast() =>
        {
            let dc = HDC(wp.0 as _);
            let p = q.owner.visual.palette.get();
            unsafe {
                SetTextColor(dc, composite(p.text, p.layer));
                SetBkColor(dc, rgb(p.layer));
                SetDCBrushColor(dc, rgb(p.layer));
                GetStockObject(DC_BRUSH).0 as isize
            }
        }
        WM_NCDESTROY => {
            unsafe {
                SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            }
            0
        }
        _ => 0,
    }
}
