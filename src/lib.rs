//! tr — translate or delete characters.
#![forbid(unsafe_code)]

/// Expand SET1-style escapes and ranges into a byte set.
/// Supports: \n \t \r \\ \0NNN \xHH? (GNU tr supports \NNN octal, \xHH? actually GNU tr
/// supports \a \b \f \n \r \t \v \\ \NNN octal, and ranges a-z, and classes [:upper:] etc.)
pub fn expand_set(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        // POSIX classes [:name:]
        if b[i] == b'[' && i + 1 < b.len() && b[i + 1] == b':' {
            if let Some(end) = s[i..].find(":]") {
                let name = &s[i + 2..i + end];
                expand_class(name, &mut out);
                i += end + 2;
                continue;
            }
        }
        let lo = parse_char(b, &mut i);
        // range?
        if i < b.len() && b[i] == b'-' && i + 1 < b.len() && b[i + 1] != b']' {
            // check it's a real range not literal '-' at end
            i += 1;
            let hi = parse_char(b, &mut i);
            if lo <= hi {
                for c in lo..=hi {
                    out.push(c);
                }
            } else {
                out.push(lo);
                out.push(b'-');
                out.push(hi);
            }
        } else {
            out.push(lo);
        }
    }
    out
}

fn parse_char(b: &[u8], i: &mut usize) -> u8 {
    if b[*i] != b'\\' || *i + 1 >= b.len() {
        let c = b[*i];
        *i += 1;
        return c;
    }
    *i += 1;
    match b[*i] {
        b'a' => {
            *i += 1;
            7
        }
        b'b' => {
            *i += 1;
            8
        }
        b'f' => {
            *i += 1;
            12
        }
        b'n' => {
            *i += 1;
            b'\n'
        }
        b'r' => {
            *i += 1;
            b'\r'
        }
        b't' => {
            *i += 1;
            b'\t'
        }
        b'v' => {
            *i += 1;
            11
        }
        b'\\' => {
            *i += 1;
            b'\\'
        }
        b'0'..=b'7' => {
            let mut val: u32 = 0;
            let mut n = 0;
            while n < 3 && *i < b.len() && (b'0'..=b'7').contains(&b[*i]) {
                val = val * 8 + (b[*i] - b'0') as u32;
                *i += 1;
                n += 1;
            }
            val as u8
        }
        c => {
            *i += 1;
            c
        }
    }
}

fn expand_class(name: &str, out: &mut Vec<u8>) {
    match name {
        "upper" => out.extend(b'A'..=b'Z'),
        "lower" => out.extend(b'a'..=b'z'),
        "alpha" => {
            out.extend(b'A'..=b'Z');
            out.extend(b'a'..=b'z');
        }
        "digit" => out.extend(b'0'..=b'9'),
        "alnum" => {
            out.extend(b'0'..=b'9');
            out.extend(b'A'..=b'Z');
            out.extend(b'a'..=b'z');
        }
        "space" => out.extend_from_slice(b" \t\n\x0b\x0c\r"),
        "blank" => out.extend_from_slice(b" \t"),
        "cntrl" => out.extend(0..=31u8),
        "print" => out.extend(32..=126u8),
        "graph" => out.extend(33..=126u8),
        "punct" => out.extend((33u8..=126).filter(|c| !c.is_ascii_alphanumeric())),
        "xdigit" => {
            out.extend(b'0'..=b'9');
            out.extend(b'a'..=b'f');
            out.extend(b'A'..=b'F');
        }
        _ => {}
    }
}

/// Build translation map: for each byte value, replacement or None=delete.
/// set2 shorter than set1: last char of set2 repeats (GNU).
pub fn build_map(set1: &[u8], set2: &[u8], complement: bool) -> [Option<u8>; 256] {
    // identity by default; set1 members map to set2 (or delete if set2 empty)
    let mut map = [None; 256];
    for (i, m) in map.iter_mut().enumerate() {
        *m = Some(i as u8);
    }
    // determine membership in set1
    let mut in_set1 = [false; 256];
    for &c in set1 {
        in_set1[c as usize] = true;
    }
    if complement {
        for f in in_set1.iter_mut() {
            *f = !*f;
        }
    }
    // set2 effective: pad with last char
    let mut idx = 0usize;
    for c in 0..256usize {
        if in_set1[c] {
            if set2.is_empty() {
                map[c] = None; // translate mode with empty set2 deletes
            } else {
                let j = idx.min(set2.len() - 1);
                map[c] = Some(set2[j]);
            }
            idx += 1;
        }
    }
    map
}

/// Apply translation/deletion to input bytes.
/// If set2 is empty (delete mode) handled by caller via map=None semantics:
/// we treat map[c]==Some(orig) as keep.
pub fn translate(data: &[u8], map: &[Option<u8>; 256]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for &b in data {
        if let Some(r) = map[b as usize] {
            out.push(r);
        } // None => deleted
    }
    out
}

/// Delete mode map: mark set members for deletion.
pub fn delete_map(set: &[u8], complement: bool) -> [bool; 256] {
    let mut del = [false; 256];
    for &c in set {
        del[c as usize] = true;
    }
    if complement {
        for d in del.iter_mut() {
            *d = !*d;
        }
    }
    del
}

pub fn delete(data: &[u8], del: &[bool; 256]) -> Vec<u8> {
    data.iter().copied().filter(|b| !del[*b as usize]).collect()
}

/// Squeeze repeats of chars in set (after translate/delete).
pub fn squeeze(data: &[u8], set: &[u8]) -> Vec<u8> {
    let mut inset = [false; 256];
    for &c in set {
        inset[c as usize] = true;
    }
    let mut out = Vec::with_capacity(data.len());
    let mut prev: Option<u8> = None;
    for &b in data {
        // squeeze only repeats of the same character that is in the set
        if inset[b as usize] && prev == Some(b) {
            continue;
        }
        out.push(b);
        prev = Some(b);
    }
    out
}
