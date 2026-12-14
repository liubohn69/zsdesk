//! Turn a breadcrumb press into a Shell drag only once the pointer leaves
//! the system drag rectangle. The original item, not the hovered one, wins.
use super::*;

pub(super) struct Press {
    start: POINT,
    part: Option<CrumbPart>,
    location: ShellLocation,
    tab: u64,
    epoch: u64,
}

impl Press {
    pub(super) fn icon(&self) -> bool {
        self.part.is_none()
    }

    pub(super) fn matches(&self, state: &WindowState, point: POINT) -> bool {
        self.tab == state.session.active_tab().id
            && self.epoch == state.navigation_epoch
            && state
                .address_drag_target(point)
                .is_some_and(|(part, location)| self.part == part && &self.location == location)
    }

    fn crossed(&self, point: POINT, dpi: u32) -> bool {
        let metric = |index| unsafe { GetSystemMetricsForDpi(index, dpi) }.max(1);
        (point.x - self.start.x).abs() >= metric(SM_CXDRAG)
            || (point.y - self.start.y).abs() >= metric(SM_CYDRAG)
    }
}

impl WindowState {
    fn address_drag_target(&self, point: POINT) -> Option<(Option<CrumbPart>, &ShellLocation)> {
        let address = self.layout.address;
        if self.address_editing || !address.contains(point.x, point.y) {
            return None;
        }
        let part = self.crumb_at(point.x, point.y);
        let target = match part {
            Some(CrumbPart::Crumb(index)) => &self.crumbs.get(index)?.location,
            None if point.x >= address.x + self.s(6)
                && point.x < address.x + self.s(14 + zsdesk_ui::chrome::TAB_ICON_DIP) =>
            {
                self.crumbs_for
                    .as_ref()
                    .unwrap_or_else(|| self.current_location())
            }
            _ => return None,
        };
        (!matches!(target, ShellLocation::Search { .. })).then_some((part, target))
    }

    pub(super) fn arm_address_drag(&mut self, start: POINT) -> bool {
        let Some((part, target)) = self.address_drag_target(start) else {
            return false;
        };
        self.address_press = Some(Press {
            start,
            part,
            location: target.clone(),
            tab: self.session.active_tab().id,
            epoch: self.navigation_epoch,
        });
        true
    }

    pub(super) fn take_address_drag(&mut self, point: POINT) -> Option<ShellLocation> {
        let press = self.address_press.as_ref()?;
        if !press.crossed(point, self.dpi) {
            return None;
        }
        let valid = press.matches(self, press.start) && self.pressed == Some(Hit::Address);
        self.pressed = None;
        self.address_press
            .take()
            .filter(|_| valid)
            .map(|press| press.location)
    }
}

pub(super) fn begin(slot: &Slot, hwnd: HWND, point: POINT) -> bool {
    let target = slot
        .try_borrow_mut()
        .ok()
        .and_then(|mut slot| slot.as_mut()?.take_address_drag(point));
    let Some(target) = target else {
        return false;
    };
    // ReleaseCapture and SHDoDragDrop both re-enter the window procedure.
    // In particular, the tab strip and bookmark bar are our own drop targets.
    let _ = unsafe { ReleaseCapture() };
    if let Err(error) = zsdesk_windows::shell::file_transfer::drag_address(hwnd, &target) {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(state) = slot.as_mut().filter(|s| !s.destroyed) {
                state.show_message(error.to_string());
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jitter_is_a_click_and_either_axis_can_start_the_drag() {
        let press = Press {
            start: POINT { x: 200, y: 50 },
            part: Some(CrumbPart::Crumb(1)),
            location: ShellLocation::ThisPc,
            tab: 1,
            epoch: 2,
        };
        for dpi in [96, 144, 192] {
            assert!(!press.crossed(press.start, dpi));
            assert!(press.crossed(POINT { x: -800, y: 50 }, dpi));
            assert!(press.crossed(POINT { x: 200, y: 1050 }, dpi));
        }
    }
}
