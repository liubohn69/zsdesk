use super::*;
use std::{io::Write, sync::atomic::AtomicUsize, time::Duration};
use zip::{write::SimpleFileOptions, ZipWriter};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let p = env::temp_dir().join(format!(
            "zsdesk-review-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn file(&self, p: &str, b: &[u8]) -> PathBuf {
        let p = self.0.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b).unwrap();
        p
    }
    fn zip(&self, n: &str, entries: &[(&str, &[u8])]) {
        let mut writer = ZipWriter::new(fs::File::create(self.0.join(n)).unwrap());
        for (name, data) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    fn scan(&self, mode: Mode) -> Vec<Item> {
        let mut rows = vec![];
        super::super::scan(
            &self.0.join("profile.json"),
            Some(&self.0),
            mode,
            &AtomicBool::new(false),
            |e| {
                if let Event::Hit(x) = e {
                    rows.push(x)
                }
                true
            },
        )
        .unwrap();
        rows
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.0.parent() == Some(env::temp_dir().as_path())
            && plain_dir(&self.0)
            && name(&self.0).starts_with(&format!("zsdesk-review-{}-", std::process::id()))
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
fn actionable(row: &Item) -> bool {
    row.review.as_ref().unwrap().action.is_some()
}
#[test]
fn zip_uses_content_and_never_combines_extraction_roots() {
    let f = Fixture::new();
    for base in ["一致", "已修改", "缺少", "分散", "已签字"] {
        f.zip(
            &format!("{base}.zip"),
            &[("原图.txt", b"ABC"), ("子目录/b.csv", b"456")],
        );
        f.file(
            &format!("{base}/原图.txt"),
            if base == "已修改" { b"ABD" } else { b"ABC" },
        );
        if !matches!(base, "缺少" | "分散") {
            f.file(&format!("{base}/子目录/b.csv"), b"456");
        }
    }
    f.file("子目录/b.csv", b"456");
    f.file("一致/原图（调整版）.txt", b"other");
    let rows = f.scan(Mode::Zip);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows.iter().filter(|r| actionable(r)).count(), 1);
    let z = |n: &str| rows.iter().find(|x| x.path.ends_with(n)).unwrap();
    assert!(actionable(z("一致.zip")));
    assert_eq!(z("一致.zip").kind, tr("原件及其他版本"));
    assert_eq!(z("已修改.zip").kind, tr("解压后有修改"));
    assert!(!actionable(z("分散.zip")));
    assert!(!actionable(z("缺少.zip")));
    assert!(!actionable(z("已签字.zip")));
}
#[test]
fn wrapper_folder_flat_sibling_and_nonextracting_scan() {
    let f = Fixture::new();
    f.zip("pack.zip", &[("root/文件.txt", b"content")]);
    f.file("pack/文件.txt", b"content");
    f.zip("flat.zip", &[("peer.txt", b"other")]);
    f.file("peer.txt", b"other");
    f.zip("only.zip", &[("absent.txt", b"nothing")]);
    let rows = f.scan(Mode::Zip);
    assert_eq!(rows.iter().filter(|x| actionable(x)).count(), 2);
    assert!(!f.0.join("only").exists() && !f.0.join("absent.txt").exists());
}
#[test]
fn unusual_or_incomplete_zip_is_kept() {
    let f = Fixture::new();
    f.zip("bad.zip", &[("../outside.txt", b"?")]);
    f.zip("case.zip", &[("a.txt", b"x"), ("A.txt", b"x")]);
    f.file("a.txt", b"x");
    f.file("broken.zip", b"not an archive");
    f.zip("empty.zip", &[("e", b"")]);
    f.file("e", b"");
    let rows = f.scan(Mode::Zip);
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|r| !actionable(r)));
}
#[test]
fn zip_changed_between_scan_and_confirmation_never_reaches_recycle() {
    let f = Fixture::new();
    f.zip("包.zip", &[("正文.txt", b"ABC")]);
    f.file("包/正文.txt", b"ABC");
    let rows = f.scan(Mode::Zip);
    let a = rows[0].review.as_ref().unwrap().action.as_ref().unwrap();
    let profile = f.0.join("profile.json");
    let stop = AtomicBool::new(false);
    validate_and_recycle(&profile, a, &stop, |p| {
        assert!(p.ends_with("包.zip"));
        Ok(())
    })
    .unwrap();
    f.file("包/正文.txt", b"ABD");
    assert!(validate_and_recycle(&profile, a, &stop, |_| panic!()).is_err());
    assert_eq!(fs::read(f.0.join("包/正文.txt")).unwrap(), b"ABD");
}
#[test]
fn versions_preserve_newest_three_base_and_unique_drafts() {
    let f = Fixture::new();
    for (n, d) in [
        ("草图.txt", "base"),
        ("草图（修正版）.txt", "shared"),
        ("草图（第2版）.txt", "unique"),
        ("草图-优化版.txt", "shared"),
        ("草图（最终版）.txt", "signed"),
        ("草图（xx版）.txt", "new"),
    ] {
        let p = f.file(n, d.as_bytes());
        let i = match d {
            "base" => 8,
            "unique" => 6,
            "signed" => 2,
            "new" => 1,
            _ if n.contains("修正") => 7,
            _ => 3,
        };
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(i * 100))
            .unwrap();
    }
    f.file("草图（注释）.txt", b"unrelated");
    f.file("草图（修改版）.pdf", b"shared");
    f.file("其他/草图-v1.txt", b"shared");
    let rows = f.scan(Mode::Versions);
    assert_eq!(rows.len(), 6, "{rows:#?}");
    let candidates: Vec<_> = rows.iter().filter(|r| actionable(r)).collect();
    assert_eq!(candidates.len(), 1);
    assert!(candidates[0].path.ends_with("草图（修正版）.txt"));
    let a = candidates[0]
        .review
        .as_ref()
        .unwrap()
        .action
        .as_ref()
        .unwrap();
    validate_and_recycle(
        &f.0.join("profile.json"),
        a,
        &AtomicBool::new(false),
        |_| Ok(()),
    )
    .unwrap();
    f.file("草图-优化版.txt", b"edited");
    assert!(validate_and_recycle(
        &f.0.join("profile.json"),
        a,
        &AtomicBool::new(false),
        |_| panic!()
    )
    .is_err());
}
#[test]
fn version_order_numeric_and_review_only_directories() {
    let f = Fixture::new();
    for i in [1, 2, 3, 10] {
        f.file(&format!("清单-v{i}.docx"), b"equal");
    }
    f.file("演示（修订版）/内容.txt", b"a");
    f.file("演示（精修版）/内容.txt", b"b");
    let rows = f.scan(Mode::Versions);
    assert_eq!(rows.len(), 6);
    assert_eq!(rows.iter().filter(|x| actionable(x)).count(), 1);
    assert!(rows
        .iter()
        .find(|x| actionable(x))
        .unwrap()
        .path
        .ends_with("清单-v1.docx"));
    assert!(rows
        .iter()
        .filter(|x| x.path.is_dir())
        .all(|x| !actionable(x)));
}
#[test]
fn user_labels_and_read_only_roots_override_recycle() {
    let f = Fixture::new();
    f.file("草稿（复审用）.docx", b"a");
    f.file("草稿.docx", b"a");
    f.zip("demo.zip", &[("demo.txt", b"safe")]);
    f.file("demo.txt", b"safe");
    assert!(f.scan(Mode::Versions).is_empty());
    f.file(
        "cleanup-rules.json",
        &serde_json::to_vec(
            &serde_json::json!({"protect":[f.0],"keep_versions":1,"version_labels":["复审用"]}),
        )
        .unwrap(),
    );
    assert_eq!(f.scan(Mode::Versions).len(), 2);
    assert!(!actionable(&f.scan(Mode::Zip)[0]));
}
#[test]
fn cancel_does_not_emit_results() {
    let f = Fixture::new();
    f.zip("a.zip", &[("a.txt", b"x")]);
    f.file("a.txt", b"x");
    for mode in [Mode::Versions, Mode::Zip] {
        run(
            &f.0,
            mode,
            &Rules::default(),
            &AtomicBool::new(true),
            &mut |_| panic!(),
        )
        .unwrap();
    }
}

#[test]
fn shell_paths_use_native_separators_and_preserve_unicode() {
    let mixed = Path::new(r"E:\体验样例\演示缓存/旧日志\一份测试.log");
    let expected = r"E:\体验样例\演示缓存\旧日志\一份测试.log"
        .encode_utf16()
        .chain(Some(0))
        .collect::<Vec<_>>();
    assert_eq!(shell_name(mixed), expected);
    assert_eq!(
        shell_name(Path::new(r"C:\cache\foo.log")),
        "C:\\cache\\foo.log\0".encode_utf16().collect::<Vec<_>>()
    );
}
