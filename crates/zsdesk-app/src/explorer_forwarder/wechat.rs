//! Explorer may expose the target once before masking and then report an
//! empty selection while its list is populated. Keep only a witnessed single
//! child of this candidate's current directory, never a guessed file.
use super::{same_path, supported_source, EMPTY_STABLE_MS};
use std::path::{Path, PathBuf};

pub(super) fn message_folder(folder: &Path) -> bool {
    folder.components().any(|part| {
        let name = part.as_os_str();
        name.eq_ignore_ascii_case("xwechat_files") || name.eq_ignore_ascii_case("WeChat Files")
    })
}

#[derive(Default)]
pub(super) struct Selection {
    last: Option<(PathBuf, u64)>,
    pub first_count: Option<usize>,
    pub first_file_at: Option<u64>,
    pub recovered: bool,
}

impl Selection {
    pub fn observe(&mut self, folder: &Path, items: &mut Vec<PathBuf>, now: u64) {
        self.first_count.get_or_insert(items.len());
        if !items.is_empty() {
            self.first_file_at.get_or_insert(now);
        }
        match items.as_slice() {
            [item] if supported_source(folder, items) => self.last = Some((item.clone(), now)),
            [] => {
                let Some((item, at)) = self.last.as_ref() else {
                    return;
                };
                if now.saturating_sub(*at) >= EMPTY_STABLE_MS
                    || !item
                        .parent()
                        .is_some_and(|parent| same_path(parent, folder))
                {
                    self.last = None;
                    return;
                }
                items.push(item.clone());
                self.recovered = true;
            }
            _ => self.last = None,
        }
    }
    pub fn forget(&mut self) {
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_wechat_directory_components_are_recognized() {
        assert!(message_folder(Path::new(
            r"G:\微信\xwechat_files\user\msg\file"
        )));
        assert!(message_folder(Path::new(
            r"D:\WeChat Files\user\FileStorage"
        )));
        assert!(!message_folder(Path::new(r"D:\backup-xwechat_files\file")));
        assert!(!message_folder(Path::new(r"D:\WeChat\file")));
    }

    #[test]
    fn first_selection_survives_hide_but_not_another_folder_or_another_window() {
        let dir = Path::new(r"G:\xwechat_files\user\msg\file");
        let file = dir.join("报告, 甲.pdf");
        let mut observed = Selection::default();
        observed.observe(dir, &mut vec![file.clone()], 859);
        let mut after_hide = Vec::new();
        observed.observe(dir, &mut after_hide, 945);
        assert_eq!(after_hide, [file.clone()]);
        assert!(observed.recovered);
        let mut other = Vec::new();
        Selection::default().observe(dir, &mut other, 960);
        assert!(other.is_empty());
        observed.observe(Path::new(r"G:\other"), &mut other, 1010);
        observed.observe(dir, &mut other, 1050);
        assert!(other.is_empty());
        observed.observe(dir, &mut vec![file], 1100);
        observed.observe(dir, &mut other, 1100 + EMPTY_STABLE_MS);
        assert!(other.is_empty());
    }

    #[test]
    fn newer_selection_wins_and_empty_reads_do_not_renew_the_hold() {
        let dir = Path::new(r"D:\WeChat Files\user");
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        let mut observed = Selection::default();
        observed.observe(dir, &mut Vec::new(), 0);
        observed.observe(dir, &mut vec![a.clone()], 10);
        observed.observe(dir, &mut vec![b.clone()], 20);
        let mut latest = Vec::new();
        observed.observe(dir, &mut latest, 1400);
        assert_eq!(latest, [b.clone()]);
        latest.clear();
        observed.observe(dir, &mut latest, 1820);
        assert!(latest.is_empty());
        observed.observe(dir, &mut vec![a.clone()], 1900);
        observed.observe(dir, &mut vec![a, b], 1910);
        observed.observe(dir, &mut latest, 1930);
        assert!(latest.is_empty());
    }
}
