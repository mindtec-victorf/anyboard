#[path = "../examples/page_stamp.rs"]
mod page_stamp;

#[test]
fn committed_page_is_built_from_page_src() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let committed = std::fs::read_to_string(root.join("skills/devboard/web/pkg/source.sha")).unwrap();
    assert_eq!(committed.trim(), page_stamp::stamp(root), "page/ changed: run `cargo run --example build_page` and commit skills/devboard/web/pkg");
}
