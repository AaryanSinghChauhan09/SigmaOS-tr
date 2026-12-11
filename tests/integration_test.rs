use pretty_assertions::assert_eq;
use sigmaos_tr::{build_map, delete, delete_map, expand_set, squeeze, translate};

#[test]
fn expand_basic() {
    assert_eq!(expand_set("abc"), vec![b'a', b'b', b'c']);
    assert_eq!(expand_set("a-z"), (b'a'..=b'z').collect::<Vec<_>>());
}

#[test]
fn expand_escapes() {
    assert_eq!(expand_set("\\n"), vec![b'\n']);
    assert_eq!(expand_set("\\t"), vec![b'\t']);
    assert_eq!(expand_set("\\\\"), vec![b'\\']);
}

#[test]
fn expand_octal() {
    assert_eq!(expand_set("\\101"), vec![b'A']);
}

#[test]
fn expand_class() {
    let d = expand_set("[:digit:]");
    assert_eq!(d, (b'0'..=b'9').collect::<Vec<_>>());
}

#[test]
fn translate_basic() {
    let map = build_map(&expand_set("abc"), &expand_set("ABC"), false);
    assert_eq!(translate(b"abcxyz", &map), b"ABCxyz");
}

#[test]
fn delete_basic() {
    let d = delete_map(&expand_set("aeiou"), false);
    assert_eq!(delete(b"hello", &d), b"hll");
}

#[test]
fn squeeze_repeats() {
    let out = squeeze(b"aaabbbcc", &expand_set("ab"));
    assert_eq!(out, b"abcc");
}

#[test]
fn set2_pads_with_last() {
    let map = build_map(&expand_set("abc"), &expand_set("X"), false);
    assert_eq!(translate(b"abc", &map), b"XXX");
}
