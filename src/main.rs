#![forbid(unsafe_code)]
use sigmaos_tr::{build_map, delete, delete_map, expand_set, squeeze, translate};
use std::env;
use std::io::{self, Read, Write};
use std::process::ExitCode;

fn usage() -> &'static str {
    "Usage: tr [OPTION]... SET1 [SET2]\n\nTranslate, squeeze, and/or delete characters from standard input.\n\n  -c, --complement    use the complement of SET1\n  -d, --delete        delete characters in SET1, do not translate\n  -s, --squeeze-repeats  replace each sequence of repeated chars\n                        from SET1 with one instance\n  -t, --truncate-set1  first truncate SET1 to length of SET2\n      --help        display this help and exit\n      --version     output version information and exit"
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "--version") {
        if args.iter().any(|a| a == "--help") {
            println!("{}", usage());
        } else {
            println!("tr (SigmaOS) 0.1.0\nLicense GPLv3+: GNU GPL version 3 or later.\nThis is free software: you are free to change and redistribute it.\nThere is NO WARRANTY, to the extent permitted by law.\n\nWritten by Jim Meyering.");
        }
        return ExitCode::SUCCESS;
    }
    let mut delete_mode = false;
    let mut squeeze_mode = false;
    let mut complement = false;
    let mut truncate = false;
    let mut pos: Vec<String> = Vec::new();
    for a in &args {
        match a.as_str() {
            "-d" | "--delete" => delete_mode = true,
            "-s" | "--squeeze-repeats" => squeeze_mode = true,
            "-c" | "--complement" => complement = true,
            "-C" => complement = true,
            "-t" | "--truncate-set1" => truncate = true,
            s if s.starts_with('-') && s.len() > 1 => {
                let mut ok = true;
                for c in s[1..].chars() {
                    match c {
                        'd' => delete_mode = true,
                        's' => squeeze_mode = true,
                        'c' | 'C' => complement = true,
                        't' => truncate = true,
                        _ => ok = false,
                    }
                }
                if !ok {
                    eprintln!("tr: invalid option -- '{}'", &s[1..2]);
                    eprintln!("Try 'tr --help' for more information.");
                    return ExitCode::from(1);
                }
            }
            _ => pos.push(a.clone()),
        }
    }
    if pos.is_empty()
        || (!delete_mode && !squeeze_mode && pos.len() < 2)
        || (delete_mode && squeeze_mode && pos.len() < 2)
    {
        eprintln!("tr: missing operand");
        eprintln!("Try 'tr --help' for more information.");
        return ExitCode::from(1);
    }
    let set1 = expand_set(&pos[0]);
    let set2 = if pos.len() > 1 {
        expand_set(&pos[1])
    } else {
        Vec::new()
    };
    let (set1, set2) = if truncate && !set2.is_empty() && set1.len() > set2.len() {
        (set1[..set2.len()].to_vec(), set2)
    } else {
        (set1, set2)
    };
    // read all stdin
    let mut input = Vec::new();
    if let Err(e) = io::stdin().read_to_end(&mut input) {
        eprintln!("tr: {e}");
        return ExitCode::from(1);
    }
    let mut data = input;
    if delete_mode {
        let d = delete_map(&set1, complement);
        data = delete(&data, &d);
        if squeeze_mode {
            // -d -s: squeeze repeats of SET2 chars
            data = squeeze(&data, &set2);
        }
    } else if set2.is_empty() {
        // squeeze-only mode (e.g. `tr -s SET`): no translation
        if squeeze_mode {
            data = squeeze(&data, &set1);
        }
    } else {
        let map = build_map(&set1, &set2, complement);
        data = translate(&data, &map);
        if squeeze_mode {
            // squeeze repeats of chars from SET2 after translation
            data = squeeze(&data, &set2);
        }
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    if let Err(e) = out.write_all(&data) {
        eprintln!("tr: write error: {e}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}
