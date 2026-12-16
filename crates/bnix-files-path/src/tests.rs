extern crate std;

use self::std::string::{String, ToString};
use super::*;

#[test]
fn normalizes_absolute_paths_using_slash_only_and_preserves_utf8() {
    for (input, expected) in [
        ("/", "/"),
        ("///./", "/"),
        ("/one//two/../three/.", "/one/three"),
        ("/one/..", "/"),
        ("/.sample/.../x", "/.sample/.../x"),
        ("/\u{0416}/a\\b/\u{1f680}", "/\u{0416}/a\\b/\u{1f680}"),
        ("/a/e\u{0301}", "/a/e\u{0301}"),
    ] {
        let path = AbsolutePath::normalize(input.as_bytes()).unwrap();
        assert_eq!(path.as_str(), expected);
        assert_eq!(
            AbsolutePath::normalize(path.as_str().as_bytes())
                .unwrap()
                .as_str(),
            expected
        );
    }
}

#[test]
fn rejects_above_root_relative_paths_and_invalid_bytes() {
    for input in ["/..", "/a/../..", "/./../x", "///../"] {
        assert_eq!(
            AbsolutePath::normalize(input.as_bytes()).err(),
            Some(Error::AboveRoot)
        );
    }
    for input in ["", ".", "..", "one/two", "C:\\test"] {
        assert_eq!(
            AbsolutePath::normalize(input.as_bytes()).err(),
            Some(Error::NotAbsolute)
        );
    }
    assert_eq!(
        AbsolutePath::normalize(b"/in\0valid/../good").err(),
        Some(Error::Nul)
    );
    assert_eq!(
        AbsolutePath::normalize(b"/\xff/../good").err(),
        Some(Error::InvalidUtf8)
    );
}

#[test]
fn measures_component_limit_in_bytes_even_for_popped_components() {
    let component = "/".to_string() + &"\u{00e9}".repeat(127);
    let exact = component.clone() + "a";
    assert_eq!(
        AbsolutePath::normalize(exact.as_bytes()).unwrap().as_str(),
        exact
    );
    let over = component + "\u{00e9}/../good";
    assert_eq!(
        AbsolutePath::normalize(over.as_bytes()).err(),
        Some(Error::ComponentLength)
    );
}

#[test]
fn accepts_exact_total_limit_and_rejects_overlong_original_even_if_it_shrinks() {
    let mut maximum = String::new();
    for _ in 0..(MAX_PATH_BYTES / 256) {
        maximum.push('/');
        maximum.push_str(&"x".repeat(MAX_COMPONENT_BYTES));
    }
    assert_eq!(maximum.len(), MAX_PATH_BYTES);
    assert_eq!(
        AbsolutePath::normalize(maximum.as_bytes())
            .unwrap()
            .as_str(),
        maximum
    );
    maximum.push_str("/..");
    assert_eq!(
        AbsolutePath::normalize(maximum.as_bytes()).err(),
        Some(Error::PathLength)
    );
    let separators = "/".repeat(MAX_PATH_BYTES);
    assert_eq!(
        AbsolutePath::normalize(separators.as_bytes())
            .unwrap()
            .as_str(),
        "/"
    );
}
