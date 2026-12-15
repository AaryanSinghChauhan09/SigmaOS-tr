//! tr — translate, squeeze, and/or delete characters.
#![forbid(unsafe_code)]

use sigmaos_tr::{run_tr, set_prog, Options};
use std::io::Write;
use std::process::ExitCode;

const HELP: &str = r#"Usage: {prog} [OPTION]... STRING1 [STRING2]
Translate, squeeze, and/or delete characters from standard input,
writing to standard output.  STRING1 and STRING2 specify arrays of
characters ARRAY1 and ARRAY2 that control the action.

  -c, -C, --complement    use the complement of ARRAY1
  -d, --delete            delete characters in ARRAY1, do not translate
  -s, --squeeze-repeats   replace each sequence of a repeated character
                            that is listed in the last specified ARRAY,
                            with a single occurrence of that character
  -t, --truncate-set1     first truncate ARRAY1 to length of ARRAY2
      --help        display this help and exit
      --version     output version information and exit

ARRAYs are specified as strings of characters.  Most represent themselves.
Interpreted sequences are:

  \NNN            character with octal value NNN (1 to 3 octal digits)
  \\              backslash
  \a              audible BEL
  \b              backspace
  \f              form feed
  \n              new line
  \r              return
  \t              horizontal tab
  \v              vertical tab
  CHAR1-CHAR2     all characters from CHAR1 to CHAR2 in ascending order
  [CHAR*]         in ARRAY2, copies of CHAR until length of ARRAY1
  [CHAR*REPEAT]   REPEAT copies of CHAR, REPEAT octal if starting with 0
  [:alnum:]       all letters and digits
  [:alpha:]       all letters
  [:blank:]       all horizontal whitespace
  [:cntrl:]       all control characters
  [:digit:]       all digits
  [:graph:]       all printable characters, not including space
  [:lower:]       all lower case letters
  [:print:]       all printable characters, including space
  [:punct:]       all punctuation characters
  [:space:]       all horizontal or vertical whitespace
  [:upper:]       all upper case letters
  [:xdigit:]      all hexadecimal digits
  [=CHAR=]        all characters which are equivalent to CHAR

Translation occurs if -d is not given and both STRING1 and STRING2 appear.
-t is only significant when translating.  ARRAY2 is extended to length of
ARRAY1 by repeating its last character as necessary.  Excess characters
of ARRAY2 are ignored.  Character classes expand in unspecified order;
while translating, [:lower:] and [:upper:] may be used in pairs to
specify case conversion.  Squeezing occurs after translation or deletion.

GNU coreutils online help: <https://www.gnu.org/software/coreutils/>
Full documentation <https://www.gnu.org/software/coreutils/tr>
or available locally via: info '(coreutils) tr invocation'
"#;

const VERSION: &str = "tr (GNU coreutils) 9.4\n\
Copyright (C) 2023 Free Software Foundation, Inc.\n\
License GPLv3+: GNU GPL version 3 or later <https://gnu.org/licenses/gpl.html>.\n\
This is free software: you are free to change and redistribute it.\n\
There is NO WARRANTY, to the extent permitted by law.\n\
\n\
Written by Jim Meyering.\n";

fn prog() -> Vec<u8> {
    std::env::args_os()
        .next()
        .map(|s| s.as_encoded_bytes().to_vec())
        .unwrap_or_else(|| b"tr".to_vec())
}

fn stderr_write(b: &[u8]) {
    let _ = std::io::stderr().write_all(b);
}

fn try_help() {
    let mut m = b"Try '".to_vec();
    m.extend_from_slice(&prog());
    m.extend_from_slice(b" --help' for more information.\n");
    stderr_write(&m);
}

const LONG_OPTS: &[(&str, u8)] = &[
    ("complement", b'c'),
    ("delete", b'd'),
    ("squeeze-repeats", b's'),
    ("truncate-set1", b't'),
    ("help", 0),
    ("version", 1),
];

fn with_translation_note_string(mut s: String) -> String {
    if !sigmaos_tr::lc_messages_is_en() {
        if let Some(i) = s.find("\nFull documentation") {
            let tail = s.split_off(i + 1);
            s.push_str("Report any translation bugs to <https://translationproject.org/team/>\n");
            s.push_str(&tail);
        }
    }
    s
}

fn print_help() -> ! {
    let p = String::from_utf8_lossy(&prog()).into_owned();
    print!(
        "{}",
        with_translation_note_string(HELP.replace("{prog}", &p))
    );
    let _ = std::io::stdout().flush();
    std::process::exit(0);
}

fn print_version() -> ! {
    print!("{}", VERSION);
    let _ = std::io::stdout().flush();
    std::process::exit(0);
}

/// getopt_long emulation for optstring "+AcCdst": '+' ordering means
/// option processing stops at the first non-option argument.
fn parse_args(args: &[Vec<u8>]) -> (Options, Vec<Vec<u8>>) {
    let mut opts = Options::default();
    let mut operands: Vec<Vec<u8>> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if a.is_empty() || a[0] != b'-' || a.len() == 1 {
            // first non-option: '+' ordering stops option processing
            operands.extend_from_slice(&args[i..]);
            break;
        }
        if a.len() >= 2 && a[1] == b'-' {
            // long option
            let body = &a[2..];
            if body.is_empty() {
                // "--": end of options
                operands.extend_from_slice(&args[i + 1..]);
                return (opts, operands);
            }
            let (name, has_eq) = match body.iter().position(|&b| b == b'=') {
                Some(p) => (&body[..p], true),
                None => (body, false),
            };
            // unique-prefix match
            let matches: Vec<&(&str, u8)> = LONG_OPTS
                .iter()
                .filter(|(n, _)| n.as_bytes().starts_with(name))
                .collect();
            if matches.is_empty() {
                let mut m = prog();
                m.extend_from_slice(b": unrecognized option '");
                m.extend_from_slice(a);
                m.push(b'\'');
                m.push(b'\n');
                stderr_write(&m);
                try_help();
                std::process::exit(1);
            }
            if matches.len() > 1 {
                // cannot happen with these names (all distinct initials),
                // but keep faithful-ish behavior
                let names: Vec<&str> = matches.iter().map(|(n, _)| *n).collect();
                let mut m = prog();
                m.extend_from_slice(b": option '--");
                m.extend_from_slice(name);
                m.extend_from_slice(b"' is ambiguous; possibilities: ");
                for (k, n) in names.iter().enumerate() {
                    if k > 0 {
                        m.extend_from_slice(b", ");
                    }
                    m.extend_from_slice(n.as_bytes());
                }
                m.push(b'\n');
                stderr_write(&m);
                try_help();
                std::process::exit(1);
            }
            let (_, code) = *matches[0];
            if has_eq {
                let mut m = prog();
                m.extend_from_slice(b": option '--");
                m.extend_from_slice(matches[0].0.as_bytes());
                m.extend_from_slice(b"' doesn't allow an argument\n");
                stderr_write(&m);
                try_help();
                std::process::exit(1);
            }
            match code {
                b'c' | b'C' => opts.complement = true,
                b'd' => opts.delete = true,
                b's' => opts.squeeze_repeats = true,
                b't' => opts.truncate_set1 = true,
                0 => print_help(),
                1 => print_version(),
                _ => unreachable!(),
            }
            i += 1;
            continue;
        }
        // short option cluster: +AcCdst — all flag chars, no args
        let cluster = &a[1..];
        for &ch in cluster {
            match ch {
                b'A' => sigmaos_tr::set_aix_compat(),
                b'c' | b'C' => opts.complement = true,
                b'd' => opts.delete = true,
                b's' => opts.squeeze_repeats = true,
                b't' => opts.truncate_set1 = true,
                _ => {
                    let mut m = prog();
                    m.extend_from_slice(b": invalid option -- '");
                    m.push(ch);
                    m.extend_from_slice(b"'\n");
                    stderr_write(&m);
                    try_help();
                    std::process::exit(1);
                }
            }
        }
        i += 1;
    }
    (opts, operands)
}

fn main() -> ExitCode {
    let p = prog();
    set_prog(&p);
    let args: Vec<Vec<u8>> = std::env::args_os()
        .skip(1)
        .map(|s| s.as_encoded_bytes().to_vec())
        .collect();
    let (opts, operands) = parse_args(&args);
    let operand_refs: Vec<&[u8]> = operands.iter().map(|v| v.as_slice()).collect();
    let code = run_tr(&opts, &operand_refs);
    ExitCode::from(code as u8)
}
