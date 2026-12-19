//! One click is a scope choice. Old jobs lose their receiver before a new scan starts.
use super::*;
use scan::drive::{self, Disk};

pub(super) const FIRST: usize = 1500;
pub(super) const LAST: usize = FIRST + 25;
pub(super) const SWITCH: usize = 1530;
pub(super) const RULES: usize = 1531;
pub(super) const EARLY: usize = 1532;
pub(super) fn label(d: &Disk) -> String {
    let name = d.root.to_string_lossy();
    format!(
        "{} 盘  ·  {}\n可用 {} / {}",
        &name[..1],
        if d.system {
            "系统盘"
        } else {
            "本地磁盘"
        },
        size(d.free),
        size(d.total)
    )
}
pub(super) fn drive_id(d: &Disk) -> usize {
    FIRST + usize::from(drive::root_letter(&d.root).unwrap() - b'A')
}
pub(super) const RULE_TEXT:&str="选择本地磁盘或文件夹后开始扫描。选择类别可查看文件明细。\r\n\r\n扩展应用缓存和旧日志\r\n默认关闭。开启后会额外核对设计工具、开发工具和浏览器的旧缓存或日志。扩展项须手动勾选。\r\n\r\n推荐清理\r\n默认勾选符合条件的过期临时文件、日志和已退出应用的旧网页缓存。\r\n\r\n谨慎清理\r\n请按用途手动勾选。安装临时包、旧安装包、着色器和开发缓存回收后可能需要重新下载或编译。请先确认没有正在进行或待继续的安装。经核对的解压包和副本也可单独选择。\r\n\r\n强制保护\r\n系统维护、回收站、开发环境、对照原件和无法核实的项目不会加入清理。受保护的资料、备份、源码和同步目录会被跳过。\r\n\r\n清理前会再次核对。文件将移入回收站，不会自动清空。";
pub(super) fn preferred(item: &Item) -> bool {
    item.review
        .as_ref()
        .and_then(|r| r.action.as_ref())
        .is_some_and(Action::suggested)
}
pub(super) fn drive_row(row: &Item) -> bool {
    eligible(row)
        || row.review.as_ref().is_none_or(|r| r.other.is_none())
            && (row.path != row.sample
                || matches!(
                    row.advice,
                    "核对版本和保留副本" | "先核对文件用途" | "仅查看，系统维护" | "不自动清空"
                ))
}
impl State {
    pub(super) fn volume_mode(&self) -> bool {
        matches!(self.mode, Mode::Drive | Mode::Example)
    }
    pub(super) fn refresh_drives(&mut self) {
        self.cards = drive::disks();
    }
    pub(super) fn switch_drive(&mut self, id: usize) {
        if self.batch {
            return;
        }
        let Some(d) = self.cards.iter().find(|d| drive_id(d) == id).cloned() else {
            return;
        };
        if !d.valid() {
            self.home(Some("磁盘已变化，请重新选择。"));
            return;
        }
        self.job.take();
        self.folder = Some(d.root);
        self.launch(Mode::Drive);
    }
    pub(super) fn choose_drive(&mut self) {
        if self.batch {
            return;
        }
        self.refresh_drives();
        let items = self
            .cards
            .iter()
            .map(|disk| (drive_id(disk), label(disk).replace('\n', "   "), true))
            .collect();
        if let Some(id) = view::popup(self.hwnd, self.switch, items) {
            self.switch_drive(id);
        } else {
            self.layout(self.hwnd);
        }
    }
    pub(super) fn restore_headers(&self) {
        let names = if self.volume_mode() {
            ["清理项目", "处理建议", "文件大小", "类别"]
        } else {
            ["文件或目录", "说明", "大小", "类型"]
        };
        for (index, text) in names.into_iter().enumerate() {
            list::heading(self.table, index, tr(text), 0, false);
        }
    }
    pub(super) fn drive_summary(&self) -> String {
        let title = if self.mode == Mode::Example {
            "体验样例".into()
        } else {
            self.current_disk
                .as_ref()
                .map(|d| format!("{} 盘", &d.root.to_string_lossy()[..1]))
                .unwrap_or_default()
        };
        let num = self
            .rows
            .iter()
            .filter(|r| preferred(r))
            .map(|r| r.bytes)
            .sum::<u64>();
        let count = self
            .rows
            .iter()
            .filter(|r| eligible(r) && !preferred(r))
            .count();
        if self.recycled + self.failed > 0 {
            return format!(
                "{}  ·  已回收 {} 个文件，跳过 {} 个",
                title, self.recycled, self.failed
            );
        }
        if self.reviewing {
            return format!("{title}  ·  已保护 {} 项", self.rows.len());
        }
        if num > 0 {
            return format!(
                "{title}  ·  建议清理 {}    可选副本 {} 项",
                size(num),
                count
            );
        }
        if count > 0 {
            return format!("{title}  ·  有 {count} 项可选副本，请核对");
        }
        format!("{title}  ·  无建议清理项")
    }
    pub(super) fn snapshot_hint(&self) -> String {
        if self.mode == Mode::Example {
            return "仅检查随包样例。旧日志默认勾选，ZIP 和旧稿需自己确认。".to_owned();
        }
        let Some(d) = self.current_disk.as_ref() else {
            return String::new();
        };
        let free = if let Some(before) = self.before_free {
            if let Some(after) = drive::disk(&d.root).filter(|x| d.same(x)) {
                let delta = if after.free >= before {
                    format!("+{}", size(after.free - before))
                } else {
                    format!("−{}", size(before - after.free))
                };
                format!(
                    "当前可用 {}，本盘变化 {}。移入回收站仍可能占用空间。",
                    size(after.free),
                    delta
                )
            } else {
                "磁盘已变化，请重新扫描。".into()
            }
        } else {
            format!(
                "可用 {} / {}  ·  仅预选建议项，文件大小按逻辑值统计",
                size(d.free),
                size(d.total)
            )
        };
        if self.result_message.is_empty() || self.before_free.is_some() {
            free
        } else {
            format!("{free}  ·  {}", self.result_message)
        }
    }
}

pub(super) fn row_name(row: &Item) -> String {
    let leaf = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    };
    if row.kind == tr("Rust 构建目录") {
        let mut base = row.path.as_path();
        if leaf(base).eq_ignore_ascii_case("target") {
            base = base.parent().unwrap_or(base);
        }
        if leaf(base).starts_with("rust-1.") {
            base = base.parent().unwrap_or(base);
        }
        return format!("Rust  ·  {}", leaf(base));
    }
    if matches!(
        leaf(&row.path).as_str(),
        "node_modules" | ".venv" | "venv" | "__pycache__" | "_cacache" | "http-v2" | ".next"
    ) {
        if let Some(project) = row.path.parent() {
            return format!("{}  ·  {}", row.kind, leaf(project));
        }
    }
    format!("{}  ·  {} 项", row.kind, row.count)
}
