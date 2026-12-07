use super::*;
use std::fs;
use std::path::PathBuf;

fn dir(kind: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pages").join(kind)
}

fn files(kind: &str, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<_> = fs::read_dir(dir(kind))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    v.sort();
    assert!(!v.is_empty(), "no .{ext} fixtures in {kind}");
    v
}

fn codes(r: Result<Page, Vec<Violation>>) -> Vec<&'static str> {
    r.expect_err("expected violations").into_iter().map(|x| x.code).collect()
}

fn valid(name: &str) -> Page {
    check(&fs::read(dir("valid").join(name)).unwrap()).unwrap()
}

#[test]
fn every_valid_fixture_passes_and_round_trips() {
    for p in files("valid", "json") {
        let page = check(&fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{p:?}: {e:?}"));
        let again = check(&serde_json::to_vec(&page).unwrap()).unwrap();
        assert_eq!(page, again, "{p:?}");
    }
}

#[test]
fn every_invalid_fixture_reports_its_expected_code() {
    for p in files("invalid", "json") {
        let want = fs::read_to_string(p.with_extension("expect")).unwrap();
        let got = codes(check(&fs::read(&p).unwrap()));
        assert!(got.contains(&want.trim()), "{p:?}: wanted {want:?}, got {got:?}");
    }
}

/// What the Aether compiler derives from web pages (`fixtures/derived/<case>/expected.json`) must be valid pages: the
/// compiler is tested against the same files on its side, so the two repositories cannot drift apart unnoticed.
#[test]
fn every_derived_fixture_is_a_valid_page_marked_derived() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/derived");
    let mut checked = 0;
    for case in fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir()) {
        let expected = case.join("expected.json");
        if !expected.exists() {
            assert!(case.join("web_only.txt").exists(), "{case:?} has neither an expected page nor a web-only reason");
            continue;
        }
        let page = check(&fs::read(&expected).unwrap()).unwrap_or_else(|e| panic!("{expected:?}: {e:?}"));
        assert!(page.derived, "{expected:?} must say it is derived");
        assert_eq!(page.offline.policy, OfflinePolicy::None, "{expected:?}: derived pages are never offline (NXS-SEC-84)");
        checked += 1;
    }
    assert!(checked >= 2, "found {checked} derived pages");
}

fn nested(depth: usize) -> Page {
    let mut page = valid("contracts_list.json");
    let mut node = Node { widget: Widget::Column, ..page.root.clone() };
    node.children.clear();
    node.columns.clear();
    for _ in 1..depth {
        node = Node { children: vec![node.clone()], ..Node { children: vec![], ..node } };
    }
    page.root = node;
    page.requires_widgets = vec![Widget::Column];
    page.data.clear();
    page.actions.clear();
    page
}

#[test]
fn depth_limit() {
    assert!(validate(&nested(MAX_DEPTH)).is_empty());
    assert!(validate(&nested(MAX_DEPTH + 1)).iter().any(|x| x.code == "too_deep"));
}

#[test]
fn node_limit() {
    let mut page = nested(1);
    page.root.children = (0..MAX_NODES).map(|_| Node { children: vec![], ..page.root.clone() }).collect();
    assert!(validate(&page).iter().any(|x| x.code == "too_many_nodes"));
}

#[test]
fn byte_and_string_limits() {
    assert_eq!(codes(check(&vec![b' '; MAX_PAGE_BYTES + 1])), ["too_large"]);
    let mut v: serde_json::Value =
        serde_json::from_slice(&fs::read(dir("valid").join("contracts_list.json")).unwrap()).unwrap();
    v["title"]["default"] = "x".repeat(MAX_STRING_BYTES + 1).into();
    assert_eq!(codes(check(&serde_json::to_vec(&v).unwrap())), ["string_too_long"]);
}

#[test]
fn garbage_is_malformed_not_a_panic() {
    for bad in [&b""[..], b"null", b"[]", b"{", b"{\"schema\":1}", b"{\"schema\":\"1\"}", &[0xff, 0xfe]] {
        assert!(check(bad).is_err());
    }
}

#[test]
fn compat_lists_missing_widgets_and_devices() {
    let page = valid("expense_form.json");
    let full = ClientCaps::full([DeviceKind::Camera, DeviceKind::ScanCode]);
    assert_eq!(compat(&page, &full), Compat::default());

    let no_camera = ClientCaps::full([DeviceKind::ScanCode]);
    let c = compat(&page, &no_camera);
    assert!(c.can_open(), "a missing device disables the action, not the page");
    assert_eq!(c.missing_devices, [DeviceKind::Camera]);

    let mut old = ClientCaps::full([]);
    old.widgets.remove(&Widget::Form);
    let c = compat(&page, &old);
    assert!(!c.can_open());
    assert_eq!(c.missing_widgets, [Widget::Form]);
}

#[test]
fn responsive_values_resolve_by_size_class() {
    let page = valid("dashboard_responsive.json");
    let cols = page.root.children[0].cols.as_ref().unwrap();
    assert_eq!(cols.resolve(SizeClass::Compact), 1);
    assert_eq!(cols.resolve(SizeClass::Medium), 2);
    assert_eq!(cols.resolve(SizeClass::Expanded), 3);
    let only_medium: Responsive<u32> = serde_json::from_str(r#"{"base":1,"medium":2}"#).unwrap();
    assert_eq!(only_medium.resolve(SizeClass::Expanded), 2);
    assert_eq!(Responsive::One(4).resolve(SizeClass::Compact), 4);
}
