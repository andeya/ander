//! 外壳测试：真实 Rune 运行时 + 无障碍树，验证渲染结果与导航行为。

use rune::prefs::Prefs;
use rune::{KeyEvent, TextEdit};

use crate::state::{ShareStatus, init_with, screen_from_key};
use crate::theme::ThemeMode;

use super::*;
use rune::rune_json::Value;

/// 深度优先遍历无障碍树。
fn walk<'a>(node: &'a Value, f: &mut impl FnMut(&'a Value)) {
    f(node);
    if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
        for child in children {
            walk(child, f);
        }
    }
}

/// 无障碍树里是否有节点文本包含 `needle`。
fn a11y_says(rt: &rune::Runtime<AppState>, needle: &str) -> bool {
    let json = rt.accessibility_json();
    let mut hit = false;
    walk(&json, &mut |node| {
        if let Some(name) = node.get("name").and_then(|n| n.as_str()) {
            hit |= name.contains(needle);
        }
    });
    hit
}

/// 树里第一个 `key` 相符的节点。
fn node_with_key<'a>(root: &'a Value, key: &str) -> Option<&'a Value> {
    let mut hit = None;
    walk(root, &mut |node| {
        if hit.is_none() && node.get("key").and_then(|k| k.as_str()) == Some(key) {
            hit = Some(node);
        }
    });
    hit
}

/// 在节点的几何中心按下并抬起，跑一帧让状态改完后的视图重建。
fn press_node(rt: &mut rune::Runtime<AppState>, node: &Value) {
    let (x, y, w, h) = rect(node).expect("pressable node carries bounds");
    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    rt.frame(1.0 / 60.0);
}

/// `[x, y, w, h]`；滚动容器之类没有布局盒的节点返回 `None`。
fn rect(node: &Value) -> Option<(f32, f32, f32, f32)> {
    let b = node.get("bounds")?.as_array()?;
    Some((
        b.first()?.as_f64()? as f32,
        b.get(1)?.as_f64()? as f32,
        b.get(2)?.as_f64()? as f32,
        b.get(3)?.as_f64()? as f32,
    ))
}

#[test]
fn command_comma_opens_settings() {
    use rune::{Key, Mods};

    let comma = KeyEvent {
        key: Key::Command(','),
        mods: Mods::default(),
    };
    assert_eq!(shortcut(&comma), Some(Screen::Settings));
    let other = KeyEvent {
        key: Key::Command('k'),
        mods: Mods::default(),
    };
    assert_eq!(shortcut(&other), None);
}

#[test]
fn prefs_roundtrip_restores_screen_theme_and_inputs() {
    let path = std::env::temp_dir().join(format!("ander-prefs-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut state = init_with(Prefs::at(path.clone()));
    state.screen = Screen::Tool("rent");
    state.theme = ThemeMode::Dark;
    state.tools.rent.total = TextEdit::new("4000");
    state.flush();

    let restored = init_with(Prefs::at(path.clone()));
    assert_eq!(restored.screen, Screen::Tool("rent"));
    assert_eq!(restored.theme, ThemeMode::Dark);
    assert_eq!(restored.tools.rent.total.text, "4000");
    assert_eq!(restored.tools.rent.base.text, "2500");

    // 设置页与「跟随系统」同样能往返，未知 id 回退到工作台。
    let mut state = restored;
    state.screen = Screen::Settings;
    state.theme = ThemeMode::System;
    state.flush();
    let restored = init_with(Prefs::at(path.clone()));
    assert_eq!(restored.screen, Screen::Settings);
    assert_eq!(restored.theme, ThemeMode::System);
    assert_eq!(screen_from_key(Some("no-such-tool")), Screen::Home);
}

#[test]
fn desktop_shell_renders_both_screens() {
    use rune::{Env, Runtime};

    let mut rt = Runtime::new(
        init_with(Prefs::memory()),
        view,
        (1120.0, 736.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    assert!(rt.find("nav-home").is_some(), "sidebar home row");
    assert!(rt.find("tool-rent").is_some(), "home tool card");
    assert!(rt.find("nav-settings").is_some(), "sidebar settings row");

    rt.update(|s, _| s.screen = Screen::Tool("rent"));
    rt.frame(0.0);
    assert!(rt.find("rent-base").is_some());
    assert!(rt.find("rent-total").is_some());
    assert!(rt.find("rent-a").is_some());
    assert!(rt.find("rent-b").is_some());

    rt.update(|s, _| s.screen = Screen::Settings);
    rt.frame(0.0);
    assert!(rt.find("settings-theme").is_some(), "appearance control");
    assert!(
        rt.find("nav-settings").is_some(),
        "settings row stays selected"
    );
}

/// 首页卡片内的内容不得超出卡片自身宽度（曾因内层列没有宽度约束而溢出）。
#[test]
fn home_card_content_stays_inside_the_card() {
    use rune::{Env, Runtime};

    for width in [1120.0_f32, 760.0, 390.0] {
        let mut rt = Runtime::new(
            init_with(Prefs::memory()),
            view,
            (width, 736.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        let json = rt.accessibility_json();

        // 卡片是 key 为 tool-rent 的按钮节点；它的后代都必须落在卡片左右边界内。
        let mut card = None;
        walk(&json, &mut |node| {
            if card.is_none() && node.get("key").and_then(|k| k.as_str()) == Some("tool-rent") {
                card = Some(node.clone());
            }
        });
        let card = card.unwrap_or_else(|| panic!("no card node at width {width}"));
        let (left, _, width_of_card, _) = rect(&card).unwrap();
        let right = left + width_of_card;
        let mut checked = 0;
        walk(&card, &mut |node| {
            let Some((x, _, w, _)) = rect(node) else {
                return;
            };
            checked += 1;
            assert!(
                x >= left - 0.5 && x + w <= right + 0.5,
                "child [{x}, {}] escapes card [{left}, {right}] at width {width}",
                x + w
            );
        });
        assert!(checked > 1, "card subtree carries bounds at width {width}");
    }
}

/// 无障碍树里的每个节点都应落在父节点盒子里：溢出、越界裁剪会在这里先暴露。
#[test]
fn accessibility_bounds_nest() {
    use rune::{Env, Runtime};

    let cases: [(&str, fn(&mut AppState)); 5] = [
        ("home", |s| s.screen = Screen::Home),
        ("settings", |s| s.screen = Screen::Settings),
        ("rent", |s| s.screen = Screen::Tool("rent")),
        ("home:no-search-match", |s| {
            s.screen = Screen::Home;
            s.search = TextEdit::new("zzz");
        }),
        ("missing-tool", |s| s.screen = Screen::Tool("missing")),
    ];
    for width in [1120.0_f32, 390.0] {
        for (case, setup) in cases {
            let mut state = init_with(Prefs::memory());
            setup(&mut state);
            let mut rt = Runtime::new(state, view, (width, 736.0), Env::new(false, 1.0));
            rt.frame(0.0);
            let json = rt.accessibility_json();
            let mut checked = 0;
            walk(&json, &mut |node| {
                let Some((px, py, pw, ph)) = rect(node) else {
                    return;
                };
                // 滚动容器里的内容本来就比视口高：只校验横向不越界。
                let scrolls = node.get("role").and_then(|r| r.as_str()) == Some("scroll-view");
                let Some(children) = node.get("children").and_then(|c| c.as_array()) else {
                    return;
                };
                for child in children {
                    let Some((x, y, w, h)) = rect(child) else {
                        continue;
                    };
                    if w <= 0.0 || h <= 0.0 {
                        continue;
                    }
                    checked += 1;
                    let label = child.get("key").and_then(|k| k.as_str()).unwrap_or("?");
                    assert!(
                        x >= px - 0.6
                            && x + w <= px + pw + 0.6
                            && (scrolls || (y >= py - 0.6 && y + h <= py + ph + 0.6)),
                        "{label} [{x},{y},{w},{h}] escapes [{px},{py},{pw},{ph}] on {case} at {width}"
                    );
                }
            });
            assert!(checked > 3, "a11y tree carries boxes on {case}");
        }
    }
}

/// 偏好写不进去时（目录只读、沙箱受限）设置页必须说出来，而不是静默丢改动。
#[test]
fn unwritable_prefs_are_reported_in_settings() {
    use rune::{Env, Runtime};

    let mut state = init_with(Prefs::at("/dev/null/ander/prefs.json"));
    state.screen = Screen::Settings;
    state.flush();
    assert!(!state.prefs_ok(), "写入必然失败");

    let mut rt = Runtime::new(state, view, (1120.0, 736.0), Env::new(false, 1.0));
    rt.frame(0.0);
    assert!(a11y_says(&rt, "偏好没有写入"), "设置页应提示偏好没有写入");

    // 内存偏好正常时不应出现这条提示。
    let mut ok_state = init_with(Prefs::memory());
    ok_state.screen = Screen::Settings;
    let mut rt = Runtime::new(ok_state, view, (1120.0, 736.0), Env::new(false, 1.0));
    rt.frame(0.0);
    assert!(!a11y_says(&rt, "偏好没有写入"), "内存后端不该报警");
}

/// 返回手势：工具页/设置页回工作台，工作台上交还系统。
#[test]
fn back_gesture_returns_home_then_falls_through() {
    use rune::{BackGestureEvent, BackSwipeEdge, Env};

    let app = App::new(spec(|| init_with(Prefs::memory()))).on_back_gesture(back);
    let mut rt = app.headless_runtime((390.0, 844.0), Env::default());
    rt.frame(0.0);

    rt.update(|s, _| s.screen = Screen::Tool("rent"));
    rt.frame(0.0);
    assert!(
        rt.back_gesture(BackGestureEvent::Started {
            touch_y: 220.0,
            edge: BackSwipeEdge::Left,
        }),
        "手势在工具页被应用接管"
    );
    rt.back_gesture(BackGestureEvent::Committed);
    rt.frame(0.0);
    assert_eq!(rt.state.screen, Screen::Home);

    assert!(
        !rt.back_gesture(BackGestureEvent::Committed),
        "工作台上不拦截，交还系统"
    );
}

#[test]
fn rent_invalid_total_shows_placeholder_instead_of_zero() {
    use rune::{Env, Runtime};

    let mut state = init_with(Prefs::memory());
    state.screen = Screen::Tool("rent");
    state.tools.rent.total = TextEdit::new("1000");
    let mut rt = Runtime::new(state, view, (1120.0, 736.0), Env::new(false, 1.0));
    rt.frame(0.0);
    let a11y = rt.accessibility_json().to_string();
    assert!(a11y.contains("—"), "invalid amounts render a placeholder");
    assert!(
        !a11y.contains("¥0.00"),
        "no zero amount is shown as a result"
    );
}

/// 输入框的 × 必须真的清空内容；清空后按钮自身消失（空框旁边不该留死按钮）。
#[test]
fn clear_button_empties_a_field() {
    use rune::{Env, Runtime};

    let mut state = init_with(Prefs::memory());
    state.search = TextEdit::new("rent");
    let mut rt = Runtime::new(state, view, (1120.0, 736.0), Env::new(false, 1.0));
    rt.frame(0.0);

    let tree = rt.accessibility_json();
    let search = node_with_key(&tree, "search").expect("sidebar search");
    let clear = node_with_key(search, "action").expect("clear button while text is present");
    press_node(&mut rt, clear);
    assert_eq!(rt.state.search.text, "", "× 清空搜索框");

    rt.frame(0.0);
    let tree = rt.accessibility_json();
    let search = node_with_key(&tree, "search").expect("sidebar search stays mounted");
    assert!(
        node_with_key(search, "action").is_none(),
        "空输入框不挂清空按钮"
    );

    // 房租的两个输入框各清各的，不能互相串。
    let mut state = init_with(Prefs::memory());
    state.screen = Screen::Tool("rent");
    let mut rt = Runtime::new(state, view, (1120.0, 736.0), Env::new(false, 1.0));
    rt.frame(0.0);
    let tree = rt.accessibility_json();
    let base = node_with_key(&tree, "rent-base").expect("base field");
    let clear = node_with_key(base, "action").expect("base clear button");
    press_node(&mut rt, clear);
    assert_eq!(rt.state.tools.rent.base.text, "");
    assert_eq!(rt.state.tools.rent.total.text, "3000", "只清被点的那一栏");
}

/// A/B 两栏是同一组卡片：底色与边框必须一样，强调只落在金额的墨色上。
#[test]
fn rent_amount_panels_share_one_background() {
    let k = crate::theme::kit(false, false);
    let (a_fill, a_border, a_ink) = crate::plugins::rent::panel_look(&k, true);
    let (b_fill, b_border, b_ink) = crate::plugins::rent::panel_look(&k, false);
    assert_eq!(a_fill, b_fill, "A/B 两栏同一张底");
    assert_eq!(a_border, b_border, "A/B 两栏同一条边框");
    assert_ne!(a_ink, b_ink, "强调色只落在金额上");
}

/// 整页截图的抓取点必须存在：高度是整页，不是一屏。
#[test]
fn the_page_body_is_keyed_for_capture() {
    let state = init_with(Prefs::memory());
    let mut rt = rune::Runtime::new(state, view, (1120.0, 736.0), rune::Env::new(false, 1.0));
    rt.frame(0.0);
    let tree = rt.accessibility_json();
    let body = node_with_key(&tree, "page-body").expect("page-body 是截图目标");
    let (_, _, _, h) = rect(body).expect("页面有布局盒");
    assert!(h > 0.0, "整页高度必须非零");
}

/// 分享的内容只能是截图本身：带文字会让微信从分享面板消失，并让 QQ 只发文字。
#[test]
fn a_shared_screenshot_carries_no_text() {
    let png = std::path::PathBuf::from("/tmp/Ander-工作台-1.png");
    let share = share_payload(png.clone());
    assert!(share.title.is_none(), "标题也会变成文字条目");
    assert!(share.text.is_none(), "摘要是 QQ 抢走截图的原因");
    assert_eq!(share.files, [png]);
}

/// 截图分享失败时把原因留在页面上，而不是静默什么都不发生。
#[test]
fn share_failure_is_reported_on_the_page() {
    use rune::{Env, Runtime};

    let mut state = init_with(Prefs::memory());
    state.share = ShareStatus::Failed("截图失败：页面还没画出来".to_owned());
    let mut rt = Runtime::new(state, view, (1120.0, 736.0), Env::new(false, 1.0));
    rt.frame(0.0);
    assert!(a11y_says(&rt, "截图分享失败"), "失败原因要显示出来");
    assert!(a11y_says(&rt, "页面还没画出来"));
    assert!(rt.find("share-shot").is_some(), "分享按钮每个平台都有");
}

/// 同一张整页 PNG：有分享面板就落盘成文件，没有就变成剪贴板位图。
#[test]
fn a_screenshot_travels_by_the_platform_route() {
    let png = rune::Pixels::from_rgba(1, 1, vec![0, 0, 0, 255])
        .to_png()
        .unwrap();

    match delivery("工作台", png.clone(), false).expect("剪贴板路线") {
        Delivery::Clipboard(offer) => {
            assert_eq!(offer.resolve("image/png").as_deref(), Some(png.as_slice()));
        }
        Delivery::Share(_) => panic!("没有分享面板时不该落盘"),
    }

    let Delivery::Share(path) = delivery("工作台", png.clone(), true).expect("分享路线")
    else {
        panic!("有分享面板时应该交出文件");
    };
    assert_eq!(std::fs::read(&path).unwrap(), png);
    let _ = std::fs::remove_file(path);
}

/// 没有分享面板的平台把整页复制到剪贴板：页面上要说清楚去粘贴，而不是假装分享过。
#[test]
fn a_copied_page_says_where_it_went() {
    use rune::{Env, Runtime};

    let mut state = init_with(Prefs::memory());
    state.share = ShareStatus::Copied;
    let mut rt = Runtime::new(state, view, (1120.0, 736.0), Env::new(false, 1.0));
    rt.frame(0.0);
    assert!(a11y_says(&rt, "整页截图已复制到剪贴板"));
    assert!(a11y_says(&rt, "粘贴"));
}

#[test]
fn mobile_shell_shows_header_back_button() {
    use rune::{Env, Runtime};

    let mut state = init_with(Prefs::memory());
    state.screen = Screen::Tool("rent");
    let mut rt = Runtime::new(state, view, (390.0, 780.0), Env::new(true, 2.0));
    rt.set_safe_area([59.0, 0.0, 34.0, 0.0]);
    rt.frame(0.0);
    assert!(rt.find("nav-back").is_some());
    assert!(rt.find("rent-total").is_some());
}

/// 在无窗口运行时里按下分享，要真的把**整页**渲染成 PNG：窗口故意开得比页面矮，
/// 截图高度必须跟着页面走、而不是卡在窗口高度。
/// 按一次「截图分享」并把这次写出的 PNG 读出来（文件名带时间戳，只认新增的那一个）。
fn press_share_png(rt: &mut rune::Runtime<AppState>) -> Vec<u8> {
    let files = || {
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("Ander-"))
            })
            .collect::<Vec<_>>()
    };
    let before = files();
    let tree = rt.accessibility_json();
    let btn = node_with_key(&tree, "share-shot").expect("share button");
    press_node(rt, btn);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let shot = files()
        .into_iter()
        .find(|p| !before.contains(p))
        .expect("整页截图落盘");
    let bytes = std::fs::read(&shot).unwrap();
    let _ = std::fs::remove_file(&shot);
    bytes
}

/// 截图只由状态决定：软键盘 inset（程序化滚动 + 保留图层）与连按两次都不能改变像素。
#[test]
fn share_image_follows_state_not_keyboard_or_live_scroll() {
    use rune::{Env, Runtime};

    let mut state = init_with(Prefs::memory());
    state.screen = Screen::Tool("rent");
    let mut rt = Runtime::new(state, view, (1120.0, 400.0), Env::new(false, 1.0));
    rt.frame(0.0);
    let quiet = press_share_png(&mut rt);
    rt.set_keyboard_inset(300.0);
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    let with_keyboard = press_share_png(&mut rt);
    assert_eq!(quiet, with_keyboard, "键盘开合不能改变截图内容");
}

#[test]
fn sharing_renders_the_whole_page_not_just_the_viewport() {
    use rune::{Env, Runtime};

    let mut state = init_with(Prefs::memory());
    state.screen = Screen::Tool("rent");
    let mut rt = Runtime::new(state, view, (1120.0, 400.0), Env::new(false, 1.0));
    rt.frame(0.0);
    let tree = rt.accessibility_json();
    let (_, _, body_w, body_h) =
        rect(node_with_key(&tree, "page-body").expect("page-body")).unwrap();
    assert!(body_h > 400.0, "测试前提：页面比窗口高（{body_h}）");
    // 临时目录里有别人（或上一轮测试）留下的同名截图：只认这次新写的那一个。
    let matching = || {
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("Ander-房租分摊-"))
            })
            .collect::<Vec<_>>()
    };
    let before = matching();
    let btn = node_with_key(&tree, "share-shot").expect("share button");
    press_node(&mut rt, btn);
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    let shot = matching()
        .into_iter()
        .find(|p| !before.contains(p))
        .expect("整页截图落盘");
    let bytes = std::fs::read(&shot).unwrap();
    let _ = std::fs::remove_file(&shot);
    let [w, h] = png_size(&bytes);
    assert_eq!(w as f32, body_w, "宽度是页面宽度（不含侧栏）");
    // 布局高度是小数，像素是整数：差 1px 以内都算同一页。
    assert!(
        (h as f32 - body_h).abs() < 1.0,
        "截图高 {h} 应等于整页 {body_h}，而不是窗口的 400"
    );
}

/// PNG 的 IHDR 宽高（字节 16..24，大端）。
fn png_size(png: &[u8]) -> [u32; 2] {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "不是 PNG");
    let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
    [w, h]
}
