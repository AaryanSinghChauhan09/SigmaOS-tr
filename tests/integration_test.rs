//! Integration tests for sigmaos-tr — binary-level differential
//! testing against the system GNU tr(1) where available.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn sigmaos_tr() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tr"))
}

/// Run a binary with argv[0] == "tr" by placing a `tr` symlink in a
/// private dir and overriding PATH for the lookup.
fn run_via_shim(binary: &PathBuf, args: &[&str], input: &[u8]) -> (Vec<u8>, Vec<u8>, i32) {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tr-shim-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        binary.file_name().unwrap().to_string_lossy()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let link = dir.join("tr");
    #[cfg(unix)]
    std::os::unix::fs::symlink(binary, &link).unwrap();
    #[cfg(not(unix))]
    std::fs::copy(binary, &link).unwrap();

    let mut child = Command::new("tr")
        .args(args)
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // child may exit early (--help, operand errors) -> EPIPE is fine
    let _ = child.stdin.take().unwrap().write_all(input);
    let out = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (out.stdout, out.stderr, out.status.code().unwrap_or(-1))
}

fn gnu_tr() -> Option<PathBuf> {
    let p = PathBuf::from("/usr/bin/tr");
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

/// Assert sigmaos-tr output == GNU tr output for the given args/input.
fn diff_case(args: &[&str], input: &[u8]) {
    let sig = run_via_shim(&sigmaos_tr(), args, input);
    if let Some(gnu) = gnu_tr() {
        let g = run_via_shim(&gnu, args, input);
        assert_eq!(
            (g.0, g.1, g.2),
            (sig.0, sig.1, sig.2),
            "differential mismatch for args {:?} input {:?}",
            args,
            String::from_utf8_lossy(&input[..input.len().min(60)])
        );
    }
}

#[test]
fn translate_basic() {
    diff_case(&["a-z", "A-Z"], b"hello world\n");
    diff_case(&["aeiou", "AEIOU"], b"queue\n");
    diff_case(&["ab", "ba"], b"abba\n");
    diff_case(&["abc", "x"], b"abcabc\n"); // set2 extends with last char
    diff_case(&["abc", "xyz"], b"abc\n");
}

#[test]
fn delete_basic() {
    diff_case(&["-d", "aeiou"], b"hello world\n");
    diff_case(&["-d", "a-z"], b"abc123\n");
    diff_case(&["-d", ""], b"unchanged\n");
}

#[test]
fn squeeze_basic() {
    diff_case(&["-s", "a-c"], b"aaabbbccc\n");
    diff_case(&["-s", " "], b"a   b    c\n");
    diff_case(&["-s", "ab"], b"aXbXab\n");
}

#[test]
fn delete_squeeze() {
    diff_case(&["-ds", "ab", "x"], b"aabbccdd\n");
    diff_case(&["-sd", "l", " "], b"hello\n");
    diff_case(&["-d", "-s", "ab", "x"], b"aabb\n");
}

#[test]
fn complement() {
    diff_case(&["-c", "a-z", "A-Z"], b"Hello World 123\n");
    diff_case(&["-C", "aeiou", ""], b"queue\n");
    diff_case(&["-cs", "a-z", "x"], b"foo123bar\n");
}

#[test]
fn truncate_set1() {
    diff_case(&["-t", "abc", "defgh"], b"abcdef\n");
    diff_case(&["-t", "a-z", "A-Z"], b"abc\n");
}

#[test]
fn char_classes() {
    diff_case(&["[:upper:]", "[:lower:]"], b"Hello World\n");
    diff_case(&["[:lower:]", "[:upper:]"], b"Hello World\n");
    diff_case(&["[:digit:]", "x"], b"a1b2\n");
    diff_case(&["[:space:]", "_"], b"a b\tc\n");
    diff_case(&["[:alpha:]", "x"], b"ab12\n");
    diff_case(&["[:punct:]", "_"], b"a!b?c\n");
}

#[test]
fn escapes_and_ranges() {
    diff_case(&["\\n", " "], b"a\nb\n");
    diff_case(&["\\t", " "], b"a\tb\n");
    diff_case(&["\\\\", "/"], b"a\\b\n");
    diff_case(&["\\101\\102", "xy"], b"AB\n");
    diff_case(&["a-c", "x"], b"abcabc\n");
    diff_case(&["[a*]", "x"], b"za\n");
    diff_case(&["a[\\n*]z", "xyz"], b"aaaz\n");
    diff_case(&["[=a=]", "x"], b"abc\n");
}

#[test]
fn option_ordering_plus() {
    // '+' optstring: options stop at first non-option operand
    diff_case(&["a", "-d"], b"abc\n");
    diff_case(&["-d", "-", "a"], b"a-a\n");
    diff_case(&["--", "a", "b"], b"abc\n");
}

#[test]
fn operand_errors() {
    diff_case(&[], b"");
    diff_case(&["a"], b"");
    diff_case(&["a", "b", "c"], b"");
    diff_case(&["-d", "a", "b"], b"");
    diff_case(&["-ds", "a"], b"");
    diff_case(&["-ds", "a", "b", "c"], b"");
    diff_case(&["-t", "a"], b"");
}

#[test]
fn spec_errors() {
    diff_case(&["z-a", "x"], b"");
    diff_case(&["[::]", "x"], b"");
    diff_case(&["[==]", "x"], b"");
    diff_case(&["[=ab=]", "x"], b"");
    diff_case(&["[:foo:]", "x"], b"");
    diff_case(&["[:upper:]", "[:digit:]"], b"");
    diff_case(&["a", "[b*99999999999999999999]"], b"");
    diff_case(&["[a*08]", "x"], b"");
    diff_case(&["[a*+3]", "x"], b"");
    diff_case(&["[a* 3]", "x"], b"");
    diff_case(&["[a*-1]", "x"], b"");
    diff_case(&["a", ""], b"");
    diff_case(&["", "x"], b"");
    diff_case(&["-c", "[:upper:]x", "yyyy"], b"");
}

#[test]
fn binary_bytes() {
    let data: Vec<u8> = (0u8..=255).collect();
    diff_case(&["\\200-\\377", "x"], &data);
    diff_case(&["-d", "\\000-\\177"], &data);
    diff_case(&["-c", "a", "b"], &data);
    diff_case(&["-s", "\\377"], &data);
}

#[test]
fn buffer_boundary() {
    // squeeze runs crossing the 8192-byte io buffer boundary
    let mut data = vec![b'a'; 8188];
    data.extend_from_slice(&[b'b'; 40]);
    data.extend_from_slice(&[b'a'; 40]);
    diff_case(&["-s", "ab"], &data);
    diff_case(&["-ds", "ab", "z"], &data);
    let big: Vec<u8> = (0..40000).map(|i| b"aabbcc \n"[i % 8]).collect();
    diff_case(&["-s", "a-c"], &big);
    diff_case(&["a-z", "A-Z"], &big);
}

#[test]
fn long_options() {
    diff_case(&["--delete", "a"], b"banana\n");
    diff_case(&["--squeeze-repeats", "a"], b"aaa\n");
    diff_case(&["--complement", "a-z", "A-Z"], b"Ab1\n");
    diff_case(&["--truncate-set1", "abc", "x"], b"abc\n");
    diff_case(&["--comp", "a-z", "A-Z"], b"ab\n"); // unique prefix
    diff_case(&["--bogus", "a", "b"], b"");
    diff_case(&["--complement=x", "a", "b"], b"");
    diff_case(&["-Q", "a", "b"], b"");
}

#[test]
fn aix_compat_flag() {
    // -A forces C locale: locale quotes become ASCII apostrophes
    diff_case(&["-A", ""], b"");
    diff_case(&["-A", "-d", "a", "b"], b"");
}

#[test]
fn help_and_version() {
    let sig = run_via_shim(&sigmaos_tr(), &["--help"], b"");
    assert!(sig.0.starts_with(b"Usage: tr [OPTION]..."));
    assert!(sig.0.windows(10).any(|w| w == b"ARRAYs are"));
    assert_eq!(sig.2, 0);
    if let Some(gnu) = gnu_tr() {
        let g = run_via_shim(&gnu, &["--help"], b"");
        assert_eq!(g, sig, "--help output differs from GNU");
    }
    let sigv = run_via_shim(&sigmaos_tr(), &["--version"], b"");
    assert!(sigv.0.starts_with(b"tr (GNU coreutils) 9.4"));
    if let Some(gnu) = gnu_tr() {
        let gv = run_via_shim(&gnu, &["--version"], b"");
        assert_eq!(gv, sigv, "--version output differs from GNU");
    }
}

#[test]
fn randomized_differential() {
    // deterministic PRNG (xorshift) — no external deps
    let mut state: u64 = 0x9E3779B97F4A7C15;
    let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let specs = [
        "a-z",
        "A-Z",
        "aeiou",
        "[:upper:]",
        "[:lower:]",
        "[:digit:]",
        "[:space:]",
        "abc",
        "a",
        "[a*]",
        "[a*3]",
        "a[\\n*]z",
        "[=a=]",
        "\\n",
        "\\t",
        "\\101",
        "0-9",
        "[:alpha:]",
        "x-y",
        "-",
        " ",
        "",
    ];
    let optsets: &[&[&str]] = &[
        &[],
        &["-d"],
        &["-s"],
        &["-c"],
        &["-t"],
        &["-ds"],
        &["-cs"],
        &["-dst"],
        &["-A"],
    ];
    let alpha = b"abcxyzABZ019 \t\n-_.,!";
    for case in 0..300u64 {
        let mut args: Vec<String> = Vec::new();
        for o in optsets[(rand() % optsets.len() as u64) as usize] {
            args.push(o.to_string());
        }
        let nops = 1 + (rand() % 3) as usize; // 1..=3 operands
        for _ in 0..nops {
            args.push(specs[(rand() % specs.len() as u64) as usize].to_string());
        }
        let argrefs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        let len = (rand() % 200) as usize;
        let input: Vec<u8> = (0..len)
            .map(|_| alpha[(rand() % alpha.len() as u64) as usize])
            .collect();
        let g = gnu_tr().map(|g| run_via_shim(&g, &argrefs, &input));
        let s = run_via_shim(&sigmaos_tr(), &argrefs, &input);
        if let Some(g) = g {
            assert_eq!(
                (g.0, g.1, g.2),
                (s.0.clone(), s.1.clone(), s.2),
                "fuzz case {} args {:?} input {:?}",
                case,
                argrefs,
                String::from_utf8_lossy(&input[..input.len().min(40)])
            );
        }
        let _ = s;
    }
}
