use std::io::Write;
use std::process::{Command, Stdio};

/// Spawn the tr binary with the given args and stdin, returning
/// (stdout, stderr, exit_code).
fn run_tr(args: &[&str], input: &[u8]) -> (Vec<u8>, Vec<u8>, i32) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tr"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn tr");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input)
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait tr");
    (out.stdout, out.stderr, out.status.code().unwrap_or(-1))
}

#[test]
fn translate_basic() {
    // Arrange
    let input = b"hello world";
    // Act
    let (out, err, code) = run_tr(&["a-z", "A-Z"], input);
    // Assert
    assert_eq!(out, b"HELLO WORLD");
    assert!(err.is_empty());
    assert_eq!(code, 0);
}

#[test]
fn translate_set2_pads_with_last() {
    // Arrange / Act
    let (out, _, code) = run_tr(&["abc", "X"], b"abc");
    // Assert — ARRAY2 repeats its last char to ARRAY1's length
    assert_eq!(out, b"XXX");
    assert_eq!(code, 0);
}

#[test]
fn translate_excess_set2_ignored() {
    // Arrange / Act
    let (out, _, _) = run_tr(&["ab", "XYZW"], b"ab");
    // Assert
    assert_eq!(out, b"XY");
}

#[test]
fn delete_basic() {
    // Arrange / Act
    let (out, _, code) = run_tr(&["-d", "aeiou"], b"hello world");
    // Assert
    assert_eq!(out, b"hll wrld");
    assert_eq!(code, 0);
}

#[test]
fn complement_delete() {
    // Arrange / Act — keep only digits
    let (out, _, _) = run_tr(&["-d", "-c", "0-9"], b"abc123def");
    // Assert
    assert_eq!(out, b"123");
}

#[test]
fn squeeze_repeats() {
    // Arrange / Act
    let (out, _, code) = run_tr(&["-s", "a"], b"aaabaaa");
    // Assert
    assert_eq!(out, b"aba");
    assert_eq!(code, 0);
}

#[test]
fn squeeze_with_translate() {
    // Arrange / Act — translate then squeeze the translated char
    let (out, _, _) = run_tr(&["-s", "a-z", "a-z"], b"aaabbb");
    // Assert
    assert_eq!(out, b"ab");
}

#[test]
fn truncate_set1() {
    // Arrange / Act — -t truncates ARRAY1 to ARRAY2's length
    let (out, _, _) = run_tr(&["-t", "abc", "XY"], b"abc");
    // Assert — only 'ab' maps to 'XY'
    assert_eq!(out, b"XYc");
}

#[test]
fn escapes_and_classes() {
    // Arrange / Act — \n escape and [:digit:] class
    let (out, _, _) = run_tr(&["[:digit:]", "\\n"], b"a1b22c");
    // Assert — each digit -> newline (set2 pads with last char)
    assert_eq!(out, b"a\nb\n\nc");
}

#[test]
fn range_and_octal() {
    // Arrange / Act — \101 is 'A'
    let (out, _, _) = run_tr(&["\\101", "a"], b"AbA");
    // Assert
    assert_eq!(out, b"aba");
}

#[test]
fn missing_operand_fails() {
    // Arrange / Act
    let (out, err, code) = run_tr(&["abc"], b"");
    // Assert
    assert!(out.is_empty());
    assert!(!err.is_empty());
    assert_eq!(code, 1);
}

#[test]
fn extra_operand_fails() {
    // Arrange / Act — three operands
    let (out, err, code) = run_tr(&["a", "b", "c"], b"");
    // Assert
    assert!(out.is_empty());
    assert!(!err.is_empty());
    assert_eq!(code, 1);
}

#[test]
fn delete_without_squeeze_rejects_two_strings() {
    // Arrange / Act — -d with two operands and no -s is an error
    let (_out, err, code) = run_tr(&["-d", "a", "b"], b"");
    // Assert
    assert!(!err.is_empty());
    assert_eq!(code, 1);
}

#[test]
fn empty_input_empty_output() {
    // Arrange / Act
    let (out, _, code) = run_tr(&["a-z", "A-Z"], b"");
    // Assert
    assert!(out.is_empty());
    assert_eq!(code, 0);
}
