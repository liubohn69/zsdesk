//! A receipt belongs to one handoff, not to a reusable HWND. The UI can
//! acknowledge an accepted close before destroying its Shell view. A crash,
//! forced destruction, cancelled prompt or failed navigation grants nothing.
use super::Receiver;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use windows::Win32::Foundation::HWND;

static PENDING: Mutex<Vec<Weak<CloseReceipt>>> = Mutex::new(Vec::new());

pub(crate) struct CloseReceipt {
    peer: (usize, u32, u32),
    tag: usize,
    body: Vec<u8>,
    closed: OnceLock<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Disposition {
    Continue,
    Finish,
    Restore,
}

fn key(peer: Receiver) -> (usize, u32, u32) {
    (peer.window.0 as usize, peer.pid, peer.thread)
}

impl CloseReceipt {
    pub(super) fn watch(peer: Receiver, tag: usize, body: &[u8]) -> Arc<Self> {
        let receipt = Arc::new(Self {
            peer: key(peer),
            tag,
            body: body.to_vec(),
            closed: OnceLock::new(),
        });
        let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        pending.retain(|entry| entry.strong_count() != 0);
        pending.push(Arc::downgrade(&receipt));
        receipt
    }

    pub(crate) fn disposition(
        &self,
        registered: bool,
        unchanged: bool,
        confirmed: bool,
    ) -> Disposition {
        match self.closed.get() {
            Some(matched) if unchanged && (confirmed || *matched) => Disposition::Finish,
            Some(_) => Disposition::Restore,
            None if registered => Disposition::Continue,
            None => Disposition::Restore,
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(window: HWND, tag: usize, body: &[u8]) -> Arc<Self> {
        Self::watch(Receiver::at(window).unwrap(), tag, body)
    }
}

pub(crate) fn accepted(window: HWND, matches: impl Fn(usize, &[u8]) -> bool) {
    let Some(peer) = Receiver::at(window) else {
        return;
    };
    // Never hold the registry lock across Shell calls or window messages.
    let receipts: Vec<_> = PENDING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|item| item.peer == key(peer))
        .collect();
    for receipt in receipts {
        let _ = receipt.closed.set(matches(receipt.tag, &receipt.body));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_verified_deliveries_can_finish_after_an_accepted_close() {
        let peer = Receiver {
            window: HWND::default(),
            pid: 12,
            thread: 34,
        };
        let receipt = CloseReceipt::watch(peer, 0, &[]);
        assert_eq!(receipt.disposition(true, true, true), Disposition::Continue);
        assert_eq!(receipt.disposition(false, true, true), Disposition::Restore);
        receipt.closed.set(false).unwrap();
        assert_eq!(
            receipt.disposition(false, true, false),
            Disposition::Restore
        );
        assert_eq!(receipt.disposition(false, true, true), Disposition::Finish);
        assert_eq!(
            receipt.disposition(false, false, true),
            Disposition::Restore
        );
        let next = CloseReceipt::watch(peer, 0, &[]);
        assert_eq!(next.disposition(false, true, false), Disposition::Restore);
        next.closed.set(true).unwrap();
        assert_eq!(next.disposition(true, true, false), Disposition::Finish);
        assert_eq!(next.disposition(false, true, false), Disposition::Finish);
        assert_eq!(next.disposition(false, false, false), Disposition::Restore);
    }
}
