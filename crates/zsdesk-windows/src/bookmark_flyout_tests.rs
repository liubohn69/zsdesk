use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use zsdesk_core::model::explorer::BookmarkColor;

fn save(surface: &Surface, path: &Path, background: u8) {
    let bytes = surface.pixel_bytes() as u32;
    let mut bmp = Vec::from(*b"BM");
    bmp.extend((bytes + 54).to_le_bytes());
    bmp.extend([0; 4]);
    bmp.extend(54u32.to_le_bytes());
    bmp.extend(40u32.to_le_bytes());
    bmp.extend(surface.width.to_le_bytes());
    bmp.extend((-surface.height).to_le_bytes());
    bmp.extend(1u16.to_le_bytes());
    bmp.extend(32u16.to_le_bytes());
    bmp.extend([0; 4]);
    bmp.extend(bytes.to_le_bytes());
    bmp.extend([0; 16]);
    for p in unsafe { std::slice::from_raw_parts(surface.bits, bytes as usize) }.chunks_exact(4) {
        for &channel in &p[..3] {
            bmp.push(
                (u16::from(channel) + (u16::from(background) * u16::from(255 - p[3]) + 127) / 255)
                    .min(255) as u8,
            );
        }
        bmp.push(255);
    }
    fs::write(path, bmp).unwrap();
}

#[test]
#[ignore = "Hidden bookmark dropdown and offscreen paint only, no mouse input"]
fn native_bookmark_sections_share_a_single_popup() {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            release_thread_resources();
            unsafe {
                OleUninitialize();
            }
        }
    }
    unsafe {
        OleInitialize(None).unwrap();
    }
    let _apt = Apartment;
    let folder =
        PathBuf::from(std::env::var_os("ZSDESK_NATIVE_TEST_OUTPUT").unwrap()).join("dropdown");
    assert!(folder.is_absolute());
    fs::create_dir_all(&folder).unwrap();
    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
    let owner = Window(unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("Bookmarks fixture"),
            WS_POPUP,
            -26000,
            -26000,
            16,
            16,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    });
    let item = |id, label: &str, glyph| FlyoutItem::Command {
        id,
        label: label.into(),
        enabled: true,
        checked: false,
        glyph: Some(glyph),
    };
    let icon = |code| Glyph::Fluent {
        code,
        accent: false,
    };
    let root = vec![
        item(1, "室内模型", Glyph::Bookmark(BookmarkColor::Teal)),
        item(2, "建筑外景", Glyph::Bookmark(BookmarkColor::Orange)),
        item(3, "家具与灯具", Glyph::Bookmark(BookmarkColor::Purple)),
        item(4, "项目目录", icon("\u{E8B7}")),
        FlyoutItem::Separator,
        item(5, "收藏当前文件夹到此分类", icon("\u{E710}")),
        item(6, "管理此分类", icon("\u{E70F}")),
    ];
    let nested = vec![
        item(0, "返回上一级  ·  室内模型", icon("\u{E72B}")),
        FlyoutItem::Separator,
        item(7, "客厅", icon("\u{E8B7}")),
        item(8, "卧室", icon("\u{E8B7}")),
    ];
    let gfx = graphics().unwrap();
    let colors = palette(false);
    let (work, _) = monitor_at(POINT::default());
    let button = Bounds::new(
        work.left + 16,
        work.top + 26,
        work.left + 108,
        work.top + 56,
    );
    let anchor = Anchor::Below(button);
    let mut level = make_level(&gfx, owner.0, &root, Place::Root(anchor), None, true).unwrap();
    let _popup = Window(level.hwnd);
    assert!(!unsafe { IsWindowVisible(level.hwnd) }.as_bool());
    let original = level.hwnd;
    let position = level.body;
    assert_eq!(position.left, button.left);
    assert!(position.top >= button.bottom);
    let start = Instant::now();
    for i in 0..120 {
        let entries = if i % 2 == 0 { &nested } else { &root };
        assert!(replace_bookmark_page(
            &mut level, entries, anchor, owner.0, &gfx
        ));
        assert_eq!(level.hwnd, original);
        assert_eq!(
            (level.body.left, level.body.top),
            (position.left, position.top)
        );
        let y = level.body.top + (level.layout.rows[0].y + level.layout.rows[0].h / 2.) as i32;
        for gap in [1, 13, 40, 90] {
            assert_eq!(
                level.row_at(POINT {
                    x: position.left + gap,
                    y
                }),
                Some(0)
            );
        }
        let shadow = level.metrics.px(geometry::SHADOW_DIP) as i32;
        let surface = Surface::new(
            level.body.width() + 2 * shadow,
            level.body.height() + 2 * shadow,
        )
        .unwrap();
        level.highlight = Some(if i % 2 == 0 { 2 } else { 0 });
        gfx.draw(&surface, |canvas| paint(canvas, &level, &colors))
            .unwrap();
        if i == 118 {
            save(&surface, &folder.join("inside.bmp"), 255);
        }
        if i == 119 {
            save(&surface, &folder.join("menu.bmp"), 255);
            gfx.draw(&surface, |canvas| paint(canvas, &level, &palette(true)))
                .unwrap();
            save(&surface, &folder.join("dark.bmp"), 32);
        }
    }
    println!(
        "120 bookmark page changes on the same hidden HWND with offscreen drawing: {:?}",
        start.elapsed()
    );
    assert!(!unsafe { IsWindowVisible(level.hwnd) }.as_bool());
}
