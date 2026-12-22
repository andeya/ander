//! 无头工具参数判定：漏判会让工具运行读写真实用户设置。

use super::{TOOLING_FLAGS, tooling_args};

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn tooling_flags_switch_the_run_to_memory_prefs() {
    assert!(tooling_args(&args(&["--html"])));
    assert!(tooling_args(&args(&["--theme=dark"])));
    assert!(tooling_args(&args(&["--scene", "home", "--settle", "2"])));
    assert!(tooling_args(&args(&[
        "--inspect-socket",
        "tcp://127.0.0.1:9229"
    ])));
    assert!(tooling_args(&args(&["--list-scenes"])));
}

#[test]
fn ordinary_arguments_keep_real_preferences() {
    assert!(!tooling_args(&[]));
    assert!(!tooling_args(&args(&["--scene", "home"])));
    assert!(!tooling_args(&args(&["--inspect"])));
    assert!(!tooling_args(&args(&["--themeish"])));
}

#[test]
fn flag_list_has_no_duplicates_and_every_guess_is_flagged() {
    let mut sorted = TOOLING_FLAGS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        TOOLING_FLAGS.len(),
        "duplicate flag in TOOLING_FLAGS"
    );
    for flag in TOOLING_FLAGS {
        assert!(flag.starts_with("--"), "{flag}");
        assert!(tooling_args(&args(&[flag])), "{flag} must be recognized");
    }
}
