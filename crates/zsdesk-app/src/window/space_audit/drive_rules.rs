use super::*;
// No process arguments, remote enumeration, window titles or profile contents.
pub(super) fn processes() -> Option<HashSet<String>> {
    use std::ffi::c_void;
    #[repr(C)]
    struct Process {
        size: u32,
        usage: u32,
        pid: u32,
        heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        exe: [u16; 260],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> *mut c_void;
        fn Process32FirstW(h: *mut c_void, p: *mut Process) -> i32;
        fn Process32NextW(h: *mut c_void, p: *mut Process) -> i32;
        fn CloseHandle(h: *mut c_void) -> i32;
    }
    unsafe {
        let handle = CreateToolhelp32Snapshot(2, 0);
        if handle.is_null() || handle as isize == -1 {
            return None;
        }
        let mut entry: Process = std::mem::zeroed();
        entry.size = size_of::<Process>() as u32;
        let mut result = HashSet::new();
        let mut more = Process32FirstW(handle, &mut entry);
        while more != 0 {
            let n = entry.exe.iter().position(|&c| c == 0).unwrap_or(260);
            result.insert(String::from_utf16_lossy(&entry.exe[..n]).to_lowercase());
            more = Process32NextW(handle, &mut entry);
        }
        let valid = io::Error::last_os_error().raw_os_error() == Some(18);
        CloseHandle(handle);
        (valid && !result.is_empty()).then_some(result)
    }
}
fn push(
    out: &mut Vec<Rule>,
    scope: &Path,
    base: &Path,
    rel: &str,
    label: &'static str,
    kind: Filter,
    owners: &'static [&'static str],
    depth: usize,
) {
    let root: PathBuf = base.join(rel).components().collect();
    if inside(scope, &root) {
        out.push(Rule {
            extended: false,
            root,
            label,
            kind,
            owners,
            depth,
        });
    }
}
fn browser(
    out: &mut Vec<Rule>,
    scope: &Path,
    base: &Path,
    label: &'static str,
    owners: &'static [&'static str],
) {
    for suffix in [
        "Cache/Cache_Data",
        "Code Cache",
        "GPUCache",
        "DawnGraphiteCache",
        "DawnWebGPUCache",
    ] {
        push(out, scope, base, suffix, label, Filter::Web, owners, 3);
    }
}
// Only expand known profile containers, never arbitrary similarly named directories.
fn children(root: &Path, rules: &Rules) -> Vec<PathBuf> {
    if !allowed(root, rules) || blocked(root, rules) {
        return Vec::new();
    }
    let Ok(it) = fs::read_dir(root) else {
        return Vec::new();
    };
    // Count candidate folders, not arbitrary files in Temp. Thousands of
    // unrelated loose files can precede the installation payloads.
    let temp = dirs::data_local_dir().is_some_and(|p| key(&p.join("Temp")) == key(root));
    it.take(if temp { 65_536 } else { 4096 })
        .flatten()
        .filter(|e| {
            !temp || {
                let n = e.file_name();
                let n = n.to_string_lossy();
                n.len() == 8 && n.bytes().all(|v| v.is_ascii_alphanumeric())
            }
        })
        .filter(|e| e.metadata().is_ok_and(|m| m.is_dir() && regular(&m)))
        .take(1024)
        .map(|e| e.path())
        .collect()
}
pub(super) const INSTALLERS: &[&str] = &[
    "msiexec.",
    "vs_installer",
    "vs_setup",
    "vsixinstaller",
    "setup.",
    "vs_installerservice",
    "vs_community",
    "vs_buildtools",
    "vs_professional",
    "vs_enterprise",
];
pub(super) fn vs_container(folder: &Path, rules: &Rules) -> bool {
    if !fs::symlink_metadata(folder).is_ok_and(|m| {
        regular(&m)
            && m.is_dir()
            && m.modified()
                .ok()
                .and_then(|x| x.elapsed().ok())
                .is_some_and(|v| v.as_secs() >= 86400)
    }) {
        return false;
    }
    if !dirs::data_local_dir().is_some_and(|local| {
        folder
            .parent()
            .is_some_and(|p| key(p) == key(&local.join("Temp")))
    }) || !allowed(folder, rules)
        || blocked(folder, rules)
        || protected_marker(folder)
    {
        return false;
    }
    let n = name(folder);
    if n.len() != 8 || !n.bytes().all(|v| v.is_ascii_alphanumeric()) {
        return false;
    }
    let entries = children(folder, rules);
    let ms = entries
        .iter()
        .filter(|p| vs_payload(folder, &p.join("component.msi")))
        .count();
    if ms < 12 || ms * 5 < entries.len() * 4 {
        return false;
    }
    let mut dirs = vec![folder.to_owned()];
    let mut count = 0usize;
    while let Some(dir) = dirs.pop() {
        let Ok(it) = fs::read_dir(&dir) else {
            return false;
        };
        for e in it {
            count += 1;
            let Ok(e) = e else {
                return false;
            };
            let Ok(m) = e.metadata() else {
                return false;
            };
            if count > 15000
                || !regular(&m)
                || !m
                    .modified()
                    .ok()
                    .and_then(|x| x.elapsed().ok())
                    .is_some_and(|d| d.as_secs() >= 86400)
            {
                return false;
            }
            if m.is_dir() {
                let p = e.path();
                if rules.blocked(&p) || blocked(&p, rules) || held(&p) || protected_marker(&p) {
                    return false;
                }
                dirs.push(p);
            }
        }
    }
    true
}
pub(super) fn definitions(scope: &Path, rules: &Rules, example: bool) -> Vec<Rule> {
    let mut out = Vec::new();
    let npm: &'static [&'static str] = &["npm.", "npx.", "pnpm.", "yarn."];
    let wps: &'static [&'static str] = &[
        "wps.",
        "wpp.",
        "et.",
        "wpscloud",
        "wpscenter",
        "ksolaunch",
        "wpspdf",
        "kso",
    ];
    let wx: &'static [&'static str] = &["wechat", "weixin", "wechatappex"];
    if example {
        push(
            &mut out,
            scope,
            scope,
            "演示缓存/旧日志",
            "示例旧日志",
            Filter::Log,
            &[],
            0,
        );
        return out;
    }
    for (path, title, owners) in [
        (
            "WeSingCache/Log",
            "全民 K 歌旧日志",
            &["wesing", "qmkge", "qqmusic", "kge"][..] as &'static [&'static str],
        ),
        ("codex操作目录/cache/npm/_logs", "npm 旧日志", npm),
        (
            "codex操作目录/cache/npm-downloads/_logs",
            "npm 下载日志",
            npm,
        ),
    ] {
        push(&mut out, scope, scope, path, title, Filter::Log, owners, 0);
    }
    // Always isolate the current user and the selected fixed volume.
    if let Some(local) = dirs::data_local_dir().filter(|x| inside(scope, x)) {
        for (rel, label, kind, owners, depth) in [
            (
                "Temp",
                "过期临时文件",
                Filter::Temporary,
                &[] as &'static [&'static str],
                0,
            ),
            ("CrashDumps", "应用崩溃转储", Filter::Dump, &[], 0),
            (
                "Microsoft/Windows/Explorer",
                "图标与缩略图",
                Filter::Icon,
                &["explorer."],
                0,
            ),
            ("npm-cache/_logs", "npm 旧日志", Filter::Log, npm, 0),
            ("D3DSCache", "DirectX 着色器", Filter::Shaders, &[], 2),
            ("NVIDIA/DXCache", "NVIDIA DX 缓存", Filter::Shaders, &[], 2),
            ("NVIDIA/GLCache", "NVIDIA GL 缓存", Filter::View, &[], 2),
            (
                "LXNative/audio-studio-cache",
                "音频工程缓存",
                Filter::View,
                &[],
                5,
            ),
            ("LXNative/audio-cache", "音频缓存", Filter::View, &[], 5),
            (
                "JianyingPro/User Data/Cache",
                "剪映缓存",
                Filter::View,
                &[],
                3,
            ),
        ] {
            push(&mut out, scope, &local, rel, label, kind, owners, depth);
        }
        for (prefix, label, owners) in [
            (
                "BraveSoftware/Brave-Browser/User Data",
                "Brave 网页缓存",
                &["brave."][..] as &'static [&'static str],
            ),
            ("Vivaldi/User Data", "Vivaldi 网页缓存", &["vivaldi."]),
            (
                "Chromium/User Data",
                "Chromium 网页缓存",
                &["chrome.", "chromium."],
            ),
            (
                "Microsoft/Edge/User Data",
                "Edge 网页缓存",
                &["msedge", "microsoftedge"][..] as &'static [&'static str],
            ),
            (
                "Microsoft/Edge/User",
                "Edge 网页缓存",
                &["msedge", "microsoftedge"],
            ),
            (
                "Google/Chrome/User Data",
                "Chrome 网页缓存",
                &["chrome.", "googlechrome"],
            ),
            (
                "Google/Chrome/User",
                "Chrome 网页缓存",
                &["chrome.", "googlechrome"],
            ),
        ] {
            for profile in children(&local.join(prefix), rules) {
                let id = name(&profile);
                if id == "default"
                    || id.strip_prefix("profile ").is_some_and(|value| {
                        !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit())
                    })
                {
                    browser(&mut out, scope, &profile, label, owners);
                }
            }
        }
        browser(
            &mut out,
            scope,
            &local.join("Steam/htmlcache/Default"),
            "Steam 网页缓存",
            &["steam", "gameoverlayui"],
        );
        for folder in children(&local.join("Temp"), rules) {
            let n = name(&folder);
            if n.len() != 8 || !n.bytes().all(|v| v.is_ascii_alphanumeric()) {
                continue;
            }
            if vs_container(&folder, rules) {
                push(
                    &mut out,
                    scope,
                    &folder,
                    "",
                    "VS 安装临时包",
                    Filter::VsPackage,
                    INSTALLERS,
                    3,
                );
            }
        }
    }
    if let Some(roam) = dirs::data_dir().filter(|p| inside(scope, p)) {
        for (rel, label, kind, owners, depth) in [
            ("Kingsoft/office6/cache", "WPS 缓存", Filter::View, wps, 4),
            ("Kingsoft/office6/log", "WPS 旧日志", Filter::Log, wps, 4),
            (
                "Kingsoft/office6/update",
                "WPS 旧安装包",
                Filter::Setup,
                wps,
                4,
            ),
            (
                "Code/logs",
                "VS Code 旧日志",
                Filter::Log,
                &["code.", "code - insiders", "vscode"],
                4,
            ),
            ("Tencent/xwechat/log", "微信旧日志", Filter::Log, wx, 2),
            ("Tencent/xwechat/update", "微信升级包", Filter::Setup, wx, 3),
            (
                "Tencent/xwechat/crashinfo",
                "微信崩溃转储",
                Filter::Dump,
                wx,
                2,
            ),
            (
                "Tencent/QQ/Log",
                "QQ 旧日志",
                Filter::Log,
                &["qq.", "qqnt", "tim."],
                2,
            ),
            (
                "Tencent/TIM/Logs",
                "TIM 旧日志",
                Filter::Log,
                &["tim.", "qq."],
                2,
            ),
            (
                "SodaMusic/LunaCacheV2",
                "汽水音乐缓存",
                Filter::View,
                &["sodamusic", "luna"],
                3,
            ),
        ] {
            push(&mut out, scope, &roam, rel, label, kind, owners, depth);
        }
        browser(
            &mut out,
            scope,
            &roam.join("Code"),
            "VS Code 网页缓存",
            &["code.", "code - insiders", "vscode"],
        );
        browser(
            &mut out,
            scope,
            &roam.join("bilibili-danmaku"),
            "弹幕应用缓存",
            &["bilibili", "bililive", "danmaku"],
        );
        for (dir, title, owners) in [
            (
                "Code - Insiders",
                "VS Code Insiders 网页缓存",
                &["code - insiders", "vscode"][..] as &'static [&'static str],
            ),
            ("Cursor", "Cursor 网页缓存", &["cursor."]),
            ("discord", "Discord 网页缓存", &["discord."]),
            ("Slack", "Slack 网页缓存", &["slack."]),
            (
                "Microsoft/Teams",
                "Teams 网页缓存",
                &["teams.", "ms-teams."],
            ),
            ("Obsidian", "Obsidian 网页缓存", &["obsidian."]),
        ] {
            browser(&mut out, scope, &roam.join(dir), title, owners);
        }
        for workspace in children(&roam.join("Code/User/workspaceStorage"), rules) {
            if name(&workspace).len() == 32
                && name(&workspace).bytes().all(|b| b.is_ascii_hexdigit())
            {
                browser(
                    &mut out,
                    scope,
                    &workspace.join("ms-vscode.js-debug/.profile/Default"),
                    "VS Code 调试缓存",
                    &["code.", "code - insiders", "vscode"],
                );
            }
        }
        for cad in children(&roam.join("Autodesk"), rules)
            .into_iter()
            .filter(|p| name(p).starts_with("autocad "))
            .take(16)
        {
            for v in children(&cad, rules)
                .into_iter()
                .filter(|p| name(p).starts_with('r'))
                .take(12)
            {
                for lang in children(&v, rules).into_iter().take(12) {
                    for site in children(&lang.join(".WebView2"), rules)
                        .into_iter()
                        .take(32)
                    {
                        if name(&site).bytes().all(|c| c.is_ascii_digit()) {
                            browser(
                                &mut out,
                                scope,
                                &site.join("EBWebView/Default"),
                                "Autodesk 网页缓存",
                                &["acad", "adsk", "autodesk", "adapp", "adcore"],
                            );
                        }
                    }
                }
            }
        }
    }
    if rules.extended_apps && rules.user_caches {
        out.extend(extra_rules(
            scope,
            rules,
            dirs::data_local_dir().as_deref(),
            dirs::data_dir().as_deref(),
        ));
    }
    out
}
fn extra_rules(
    scope: &Path,
    rules: &Rules,
    local: Option<&Path>,
    roam: Option<&Path>,
) -> Vec<Rule> {
    let mut out = Vec::new();
    if let Some(local) = local.filter(|p| inside(scope, p)) {
        for (rel, label, kind, owners, depth) in [
            (
                "NVIDIA Corporation/NVIDIA App/Logs",
                "NVIDIA App 旧日志",
                Filter::Log,
                &["nvidia", "nvcontainer"][..] as &'static [&'static str],
                3,
            ),
            (
                "Autodesk/Autodesk Access/Logs",
                "Autodesk Access 旧日志",
                Filter::Log,
                &["adskaccess", "adskidentity", "autodesk"],
                3,
            ),
            (
                "EpicGamesLauncher/Saved/Logs",
                "Epic Games 旧日志",
                Filter::Log,
                &["epicgameslauncher", "epicwebhelper"],
                1,
            ),
            (
                "AMD/DxCache",
                "AMD 图形缓存",
                Filter::View,
                &["radeonsoftware", "amdsoftware"],
                2,
            ),
        ] {
            push(&mut out, scope, local, rel, label, kind, owners, depth);
        }
        for (prefix, label, owners) in [
            (
                "Google/Chrome Beta/User Data",
                "Chrome Beta 网页缓存",
                &["chrome.", "googlechrome"][..] as &'static [&'static str],
            ),
            (
                "Google/Chrome SxS/User Data",
                "Chrome Canary 网页缓存",
                &["chrome.", "googlechrome"],
            ),
            (
                "Microsoft/Edge Beta/User Data",
                "Edge Beta 网页缓存",
                &["msedge", "microsoftedge"],
            ),
            (
                "Microsoft/Edge Dev/User Data",
                "Edge Dev 网页缓存",
                &["msedge", "microsoftedge"],
            ),
            (
                "Microsoft/Edge SxS/User Data",
                "Edge Canary 网页缓存",
                &["msedge", "microsoftedge"],
            ),
        ] {
            for profile in children(&local.join(prefix), rules) {
                let id = name(&profile);
                if id == "default"
                    || id.strip_prefix("profile ").is_some_and(|value| {
                        !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit())
                    })
                {
                    browser(&mut out, scope, &profile, label, owners);
                }
            }
        }
    }
    if let Some(roam) = roam.filter(|p| inside(scope, p)) {
        for (rel, label, kind, owners, depth) in [
            (
                "Cursor/logs",
                "Cursor 旧日志",
                Filter::Log,
                &["cursor."][..] as &'static [&'static str],
                4,
            ),
            (
                "Code - Insiders/logs",
                "VS Code Insiders 旧日志",
                Filter::Log,
                &["code", "vscode"],
                4,
            ),
            (
                "Windsurf/logs",
                "Windsurf 旧日志",
                Filter::Log,
                &["windsurf."],
                4,
            ),
            (
                "Postman/logs",
                "Postman 旧日志",
                Filter::Log,
                &["postman."],
                2,
            ),
            ("Figma/logs", "Figma 旧日志", Filter::Log, &["figma."], 2),
        ] {
            push(&mut out, scope, roam, rel, label, kind, owners, depth);
        }
        for (dir, title, owners) in [
            (
                "Windsurf",
                "Windsurf 网页缓存",
                &["windsurf."][..] as &'static [&'static str],
            ),
            ("Postman", "Postman 网页缓存", &["postman."]),
            ("Figma", "Figma 网页缓存", &["figma.", "figma_agent"]),
            ("Notion", "Notion 网页缓存", &["notion."]),
            ("Typora", "Typora 网页缓存", &["typora."]),
            (
                "GitHub Desktop",
                "GitHub Desktop 网页缓存",
                &["githubdesktop."],
            ),
            ("DingTalk", "钉钉网页缓存", &["dingtalk.", "dingtalkapp"]),
            (
                "Microsoft/Teams/EBWebView/Default",
                "Teams WebView 网页缓存",
                &["teams.", "ms-teams.", "msedgewebview2"],
            ),
            ("Opera Software/Opera Stable", "Opera 网页缓存", &["opera."]),
            (
                "Opera Software/Opera GX Stable",
                "Opera GX 网页缓存",
                &["opera."],
            ),
        ] {
            browser(&mut out, scope, &roam.join(dir), title, owners);
        }
    }
    for rule in &mut out {
        rule.extended = true;
    }
    out
}
#[test]
fn extra_catalog_is_scoped_to_specific_app_subdirectories() {
    let scope = Path::new(r"E:\fixtures");
    let rules = Rules::default();
    let extra = extra_rules(scope, &rules, None, Some(&scope.join("roam")));
    assert!(extra
        .iter()
        .any(|r| r.label == "Figma 网页缓存" && r.root.ends_with("Cache/Cache_Data")));
    assert!(extra
        .iter()
        .all(|r| r.extended && !r.owners.is_empty() && r.root.starts_with(scope)));
    assert!(!extra
        .iter()
        .any(|r| r.root.ends_with("User") || r.root.ends_with("Local Storage")));
    assert!(extra_rules(scope, &rules, None, Some(Path::new(r"C:\other"))).is_empty());
}
