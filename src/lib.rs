//! tr — translate, squeeze, and/or delete characters (GNU tr compatible).
#![forbid(unsafe_code)]

use std::sync::OnceLock;

/// -A (AIX compat) sets LC_COLLATE and LC_CTYPE to "C".  Observable
/// effect for us: quotearg's locale quoting falls back to ASCII
/// apostrophes because the codeset is no longer UTF-8.
static AIX_C_LOCALE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_aix_compat() {
    AIX_C_LOCALE.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_utf8_locale() -> bool {
    if AIX_C_LOCALE.load(std::sync::atomic::Ordering::Relaxed) {
        return false;
    }
    static UTF8: OnceLock<bool> = OnceLock::new();
    *UTF8.get_or_init(|| {
        if let Ok(out) = std::process::Command::new("locale")
            .arg("charmap")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        {
            if out.status.success() {
                let cs = String::from_utf8_lossy(&out.stdout).to_ascii_uppercase();
                let cs = cs.trim();
                if cs.contains("UTF-8") || cs.contains("UTF8") {
                    return true;
                }
                if !cs.is_empty() {
                    return false;
                }
            }
        }
        for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
            if let Ok(v) = std::env::var(var) {
                if v.is_empty() {
                    continue;
                }
                let u = v.to_ascii_uppercase();
                return u.contains("UTF-8") || u.contains("UTF8");
            }
        }
        false
    })
}

fn unibyte_locale() -> bool {
    !is_utf8_locale()
}

// quotearg: faithful port of quotearg_buffer_restyled for the styles
// pathchk needs (shell_escape+colon, shell_escape_always, locale).
// ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum QStyle {
    /// Resolved shell_always_quoting_style (all shell styles resolve
    /// to this inside quotearg_buffer_restyled).
    ShellAlways,
    /// c_quoting_style (single-quote restyle).
    CQuote,
    /// locale_quoting_style.
    Locale,
}

struct QState {
    out: Vec<u8>,
    elide: bool,
    style: QStyle,
    escaping: bool,
    pending_shell_escape_end: bool,
    encountered_single_quote: bool,
    all_compat: bool,
    unibyte: bool,
    qtt_colon: bool,
}

impl QState {
    #[inline]
    fn store(&mut self, c: u8) {
        self.out.push(c);
    }

    /// START_ESC — Err means C `goto force_outer_quoting_style`.
    fn start_esc(&mut self) -> Result<(), ()> {
        if self.elide {
            return Err(());
        }
        self.escaping = true;
        if self.style == QStyle::ShellAlways && !self.pending_shell_escape_end {
            self.store(b'\'');
            self.store(b'$');
            self.store(b'\'');
            self.pending_shell_escape_end = true;
        }
        self.store(b'\\');
        Ok(())
    }

    /// END_ESC — runs before every store_c.
    fn end_esc(&mut self) {
        if self.pending_shell_escape_end && !self.escaping {
            self.store(b'\'');
            self.store(b'\'');
            self.pending_shell_escape_end = false;
        }
    }
}

/// UTF-8 quote marks for locale_quoting_style (gettext_quote fallback).
fn locale_quotes() -> (&'static [u8], &'static [u8]) {
    if is_utf8_locale() {
        ("\u{2018}".as_bytes(), "\u{2019}".as_bytes())
    } else {
        (b"'", b"'")
    }
}

/// scan one char / multibyte sequence: (length, printable)
fn scan_mb(arg: &[u8], i: usize, unibyte: bool) -> (usize, bool) {
    if unibyte {
        let c = arg[i];
        return (1, (0x20..=0x7e).contains(&c));
    }
    let rest = &arg[i..];
    match std::str::from_utf8(rest) {
        Ok(s) => {
            let ch = s.chars().next().unwrap();
            (ch.len_utf8(), is_c32print(ch))
        }
        Err(e) => {
            let v = e.valid_up_to();
            if v > 0 {
                let ch = std::str::from_utf8(&rest[..v])
                    .unwrap()
                    .chars()
                    .next()
                    .unwrap();
                (ch.len_utf8(), is_c32print(ch))
            } else {
                (1, false)
            }
        }
    }
}

/// gnulib c32isprint on glibc/Linux resolves to the system iswprint(3)
/// under the (already set) locale.
fn is_c32print(ch: char) -> bool {
    !ch.is_control()
}

/// Result of one quotearg_buffer_restyled pass: output bytes plus the
/// state variables that persist across C's `goto process_input`
/// re-run (pending_shell_escape_end, encountered_single_quote,
/// all_c_and_shell_quote_compat are declared before the label in
/// coreutils 9.4's quotearg.c and therefore carry over).
#[derive(Default)]
pub struct QResult {
    out: Vec<u8>,
    pending_end: bool,
    all_compat: bool,
    encountered_sq: bool,
}

/// One pass of quotearg_buffer_restyled.
/// `pending0` seeds pending_shell_escape_end (nonzero only on the
/// C-faithful re-run after the single-quote scan pass).
/// Err(()) == C `goto force_outer_quoting_style`.
fn quotearg_pass(
    arg: &[u8],
    elide: bool,
    style: QStyle,
    qtt_colon: bool,
    pending0: bool,
) -> Result<QResult, ()> {
    let n = arg.len();
    let (left_quote, right_quote) = if style == QStyle::Locale {
        locale_quotes()
    } else {
        (&b"'"[..], &b"'"[..])
    };
    // quote_string: c/shell styles use "'" (shell) or "\"" (c);
    // locale uses right_quote.
    let quote_string: &[u8] = match style {
        QStyle::CQuote => b"\"",
        QStyle::Locale => right_quote,
        _ => b"'",
    };
    // is_shell: C `quoting_style == shell_always_quoting_style` after
    // style resolution — true for both ShellAlways and CQuote? No:
    // CQuote is the literal c_quoting_style, not shell_always.
    let is_shell = style == QStyle::ShellAlways;

    let mut q = QState {
        out: Vec::new(),
        elide,
        style,
        escaping: false,
        pending_shell_escape_end: pending0,
        encountered_single_quote: false,
        all_compat: true,
        unibyte: unibyte_locale(),
        qtt_colon,
    };

    // ---- style-resolution switch ----
    match style {
        QStyle::CQuote => {
            if !elide {
                q.store(b'"');
            }
        }
        QStyle::Locale => {
            if !elide {
                for &b in left_quote {
                    q.store(b);
                }
            }
        }
        QStyle::ShellAlways => {
            if !elide {
                q.store(b'\'');
            }
        }
    }

    let mut i = 0usize;
    while i < n {
        q.escaping = false;
        let mut is_right_quote = false;
        // backslash_escapes && style != shell_always && quote_string_len
        // && memeq(arg+i, quote_string)
        if style != QStyle::ShellAlways
            && !quote_string.is_empty()
            && arg[i..].starts_with(quote_string)
        {
            if elide {
                return Err(());
            }
            is_right_quote = true;
        }

        let c = arg[i];
        let mut compat = false;
        let mut esc: Option<u8> = None;
        let mut mb: Option<(usize, bool)> = None;
        let mut pre: Option<&'static [u8]> = None;

        match c {
            0 => {
                q.start_esc()?;
                if style != QStyle::ShellAlways && i + 1 < n && arg[i + 1].is_ascii_digit() {
                    q.store(b'0');
                    q.store(b'0');
                }
                // c = '0' → store_c stores '0' after the escape prefix
                q.end_esc();
                q.store(b'0');
                if !compat {
                    q.all_compat = false;
                }
                i += 1;
                continue;
            }
            b'?' => {
                // trigraph split only for c_quoting_style with
                // QA_SPLIT_TRIGRAPHS — never set for our callers.
                if is_shell && elide {
                    return Err(());
                }
            }
            0x07 => esc = Some(b'a'),
            0x08 => esc = Some(b'b'),
            0x0c => esc = Some(b'f'),
            b'\n' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'n');
            }
            b'\r' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b'r');
            }
            b'\t' => {
                if is_shell && elide {
                    return Err(());
                }
                esc = Some(b't');
            }
            0x0b => esc = Some(b'v'),
            b'\\' => {
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    // goto store_c: raw backslash
                } else {
                    esc = Some(b'\\');
                }
            }
            b'{' | b'}' => {
                if n == 1 {
                    // isolated → falls into #/~ group → i==0 →
                    // space/special group
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b'#' | b'~' => {
                if i == 0 {
                    compat = true;
                    if is_shell && elide {
                        return Err(());
                    }
                }
            }
            b' ' => {
                compat = true;
                if is_shell && elide {
                    return Err(());
                }
            }
            b'!' | b'"' | b'$' | b'&' | b'(' | b')' | b'*' | b';' | b'<' | b'=' | b'>' | b'['
            | b'^' | b'`' | b'|' => {
                if is_shell && elide {
                    return Err(());
                }
            }
            b'\'' => {
                q.encountered_single_quote = true;
                compat = true;
                if is_shell {
                    if elide {
                        return Err(());
                    }
                    pre = Some(b"'\\'");
                    q.pending_shell_escape_end = false;
                }
            }
            b'%'
            | b'+'
            | b','
            | b'-'
            | b'.'
            | b'/'
            | b'0'..=b'9'
            | b'A'..=b'Z'
            | b']'
            | b'_'
            | b'a'..=b'z'
            | b':' => {
                compat = true;
            }
            _ => {
                mb = Some(scan_mb(arg, i, q.unibyte));
            }
        }

        if let Some((m, printable)) = mb {
            compat = printable;
            if 1 < m || (!printable) {
                // multibyte sequence or unprintable unibyte char
                let ilim = i + m;
                let mut j = i;
                let mut cc = arg[j];
                loop {
                    if !printable {
                        q.start_esc()?;
                        q.store(b'0' + (cc >> 6));
                        q.store(b'0' + ((cc >> 3) & 7));
                        cc = b'0' + (cc & 7);
                    } else if is_right_quote {
                        q.store(b'\\');
                        is_right_quote = false;
                    }
                    if ilim <= j + 1 {
                        break;
                    }
                    q.end_esc();
                    q.store(cc);
                    j += 1;
                    cc = arg[j];
                }
                q.end_esc();
                q.store(cc);
                if !compat {
                    q.all_compat = false;
                }
                i = j + 1;
                continue;
            }
        }

        // quote_these_too escape: consulted when
        // ((backslash_escapes && style != shell_always) || elide)
        // && quote_these_too && bit(c).  backslash_escapes and
        // quote_string_len are always true for our styles; only ':'
        // is ever flagged.
        if !is_right_quote && (!is_shell || elide) && q.qtt_colon && c == b':' {
            q.start_esc()?;
            q.end_esc();
            q.store(b':');
            if !compat {
                q.all_compat = false;
            }
            i += 1;
            continue;
        }

        if let Some(p) = pre {
            for &b in p {
                q.store(b);
            }
        }
        if esc.is_some() {
            q.start_esc()?;
        }
        q.end_esc();
        q.store(esc.unwrap_or(c));
        if !compat {
            q.all_compat = false;
        }
        i += 1;
    }

    if q.out.is_empty() && is_shell && elide {
        return Err(());
    }

    // closing quote_string
    if !elide {
        for &b in quote_string {
            q.store(b);
        }
    }
    Ok(QResult {
        out: q.out,
        pending_end: q.pending_shell_escape_end,
        all_compat: q.all_compat,
        encountered_sq: q.encountered_single_quote,
    })
}

/// Non-elide shell_always pass with the C-faithful single-quote
/// handling: a scan pass detects whether every character is compatible
/// with both C and shell quoting; if so the result is restyled to
/// c_quoting_style, otherwise the pass re-runs with
/// pending_shell_escape_end carried over from the scan.
fn quotearg_shell_full(arg: &[u8], qtt_colon: bool) -> Vec<u8> {
    let r = quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, false).unwrap_or_default();
    if !r.encountered_sq {
        return r.out;
    }
    if r.all_compat {
        return quotearg_pass(arg, false, QStyle::CQuote, qtt_colon, false)
            .map(|x| x.out)
            .unwrap_or_default();
    }
    quotearg_pass(arg, false, QStyle::ShellAlways, qtt_colon, r.pending_end)
        .map(|x| x.out)
        .unwrap_or_default()
}

/// quotef(): shell-escape quoting with ':' in quote_these_too.
/// Used for file-name diagnostics (coreutils quotef).
pub fn quotef(name: &[u8]) -> Vec<u8> {
    match quotearg_pass(name, true, QStyle::ShellAlways, true, false) {
        Ok(v) => v.out,
        Err(()) => quotearg_shell_full(name, false),
    }
}

/// quoteaf(): shell_escape_always_quoting_style — always '…' quoted,
/// restyled to "…" when a single quote is the only problem.
pub fn quoteaf(name: &[u8]) -> Vec<u8> {
    quotearg_shell_full(name, false)
}

/// quote(): locale_quoting_style — always quoted, C-style escapes.
pub fn quote_locale(name: &[u8]) -> Vec<u8> {
    quotearg_pass(name, false, QStyle::Locale, false, false)
        .map(|x| x.out)
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// tr engine — faithful port of GNU coreutils tr.c (byte-oriented, N_CHARS=256)
// ---------------------------------------------------------------------------

const N_CHARS: usize = 256;
const BEGIN_STATE: u64 = u64::MAX - 1;
const NEW_ELEMENT: u64 = u64::MAX;
const REPEAT_COUNT_MAXIMUM: u64 = BEGIN_STATE;
const IO_BUF_SIZE: usize = 8192; // BUFSIZ on glibc

const CC_ALNUM: u8 = 0;
const CC_ALPHA: u8 = 1;
const CC_BLANK: u8 = 2;
const CC_CNTRL: u8 = 3;
const CC_DIGIT: u8 = 4;
const CC_GRAPH: u8 = 5;
const CC_LOWER: u8 = 6;
const CC_PRINT: u8 = 7;
const CC_PUNCT: u8 = 8;
const CC_SPACE: u8 = 9;
const CC_UPPER: u8 = 10;
const CC_XDIGIT: u8 = 11;

const UL_LOWER: u8 = 0;
const UL_UPPER: u8 = 1;
const UL_NONE: u8 = 2;

const RE_NORMAL_CHAR: u8 = 0;
const RE_RANGE: u8 = 1;
const RE_CHAR_CLASS: u8 = 2;
const RE_EQUIV_CLASS: u8 = 3;
const RE_REPEATED_CHAR: u8 = 4;

const CHAR_CLASS_NAMES: [&str; 12] = [
    "alnum", "alpha", "blank", "cntrl", "digit", "graph", "lower", "print", "punct", "space",
    "upper", "xdigit",
];

// ASCII ctype (C/UTF-8 locales treat bytes >= 0x80 as non-printing).
fn is_upper_b(b: u8) -> bool {
    b.is_ascii_uppercase()
}
fn is_lower_b(b: u8) -> bool {
    b.is_ascii_lowercase()
}
fn is_alpha_b(b: u8) -> bool {
    b.is_ascii_alphabetic()
}
fn is_digit_b(b: u8) -> bool {
    b.is_ascii_digit()
}
fn is_alnum_b(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}
fn is_blank_b(b: u8) -> bool {
    b == b' ' || b == b'\t'
}
fn is_cntrl_b(b: u8) -> bool {
    b < 0x20 || b == 0x7f
}
fn is_graph_b(b: u8) -> bool {
    (0x21..0x7f).contains(&b)
}
fn is_print_b(b: u8) -> bool {
    (0x20..0x7f).contains(&b)
}
fn is_space_b(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}
fn is_xdigit_b(b: u8) -> bool {
    b.is_ascii_hexdigit()
}
fn is_punct_b(b: u8) -> bool {
    is_graph_b(b) && !is_alnum_b(b)
}

fn is_char_class_member(class: u8, c: u8) -> bool {
    match class {
        CC_ALNUM => is_alnum_b(c),
        CC_ALPHA => is_alpha_b(c),
        CC_BLANK => is_blank_b(c),
        CC_CNTRL => is_cntrl_b(c),
        CC_DIGIT => is_digit_b(c),
        CC_GRAPH => is_graph_b(c),
        CC_LOWER => is_lower_b(c),
        CC_PRINT => is_print_b(c),
        CC_PUNCT => is_punct_b(c),
        CC_SPACE => is_space_b(c),
        CC_UPPER => is_upper_b(c),
        CC_XDIGIT => is_xdigit_b(c),
        _ => unreachable!(),
    }
}

#[derive(Clone, Copy)]
struct ListElement {
    ty: u8,
    normal_char: u8,
    first_char: u8,
    last_char: u8,
    char_class: u8,
    equiv_code: u8,
    repeated_char: u8,
    repeat_count: u64,
}

impl ListElement {
    fn dummy() -> Self {
        ListElement {
            ty: 0,
            normal_char: 0,
            first_char: 0,
            last_char: 0,
            char_class: 0,
            equiv_code: 0,
            repeated_char: 0,
            repeat_count: 0,
        }
    }
}

struct SpecList {
    elems: Vec<ListElement>, // elems[0] is the dummy head
    tail: usize,             // index into elems; usize::MAX = past end
    state: u64,
    length: u64,
    n_indefinite_repeats: usize,
    indefinite_repeat_element: Option<usize>,
    has_equiv_class: bool,
    has_char_class: bool,
    has_restricted_char_class: bool,
}

impl SpecList {
    fn new() -> Self {
        SpecList {
            elems: vec![ListElement::dummy()],
            tail: usize::MAX,
            state: BEGIN_STATE,
            length: 0,
            n_indefinite_repeats: 0,
            indefinite_repeat_element: None,
            has_equiv_class: false,
            has_char_class: false,
            has_restricted_char_class: false,
        }
    }

    fn push(&mut self, e: ListElement) {
        self.elems.push(e);
    }
}

// Diagnostics: GNU tr uses error() -> program_invocation_name (argv[0]
// verbatim) plus quote() (locale_quoting_style, always quoted).
static PROG: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// set_program_name: argv[0] verbatim.
pub fn set_prog(name: &[u8]) {
    let _ = PROG.set(name.to_vec());
}

fn prog() -> &'static [u8] {
    PROG.get().map(|v| v.as_slice()).unwrap_or(b"tr")
}

fn stderr_write(b: &[u8]) {
    let _ = std::io::Write::write_all(&mut std::io::stderr(), b);
}

fn diag(msg: &[u8]) -> ! {
    let mut m = prog().to_vec();
    m.extend_from_slice(b": ");
    m.extend_from_slice(msg);
    m.push(b'\n');
    stderr_write(&m);
    std::process::exit(1);
}

fn errno_text(errno: i32) -> Vec<u8> {
    let s = std::io::Error::from_raw_os_error(errno).to_string();
    match s.rfind(" (os error") {
        Some(i) => s.as_bytes()[..i].to_vec(),
        None => s.into_bytes(),
    }
}

// ---------------------------------------------------------------------------
// unquote — first pass: \c and \NNN escapes -> E_string
// ---------------------------------------------------------------------------

struct EString {
    s: Vec<u8>,
    escaped: Vec<bool>,
}

fn es_match(es: &EString, i: usize, c: u8) -> bool {
    i < es.s.len() && es.s[i] == c && !es.escaped[i]
}

/// `unquote(s)` — never fails (always returns true in C too).
fn unquote(s: &[u8]) -> EString {
    let mut out_s = Vec::with_capacity(s.len());
    let mut escaped = vec![false; s.len()];
    let mut i = 0usize;
    let mut j = 0usize;
    while i < s.len() {
        if s[i] == b'\\' {
            escaped[j] = true;
            match s.get(i + 1) {
                Some(b'\\') => {
                    out_s.push(b'\\');
                    i += 1;
                }
                Some(b'a') => {
                    out_s.push(0x07);
                    i += 1;
                }
                Some(b'b') => {
                    out_s.push(0x08);
                    i += 1;
                }
                Some(b'f') => {
                    out_s.push(0x0c);
                    i += 1;
                }
                Some(b'n') => {
                    out_s.push(b'\n');
                    i += 1;
                }
                Some(b'r') => {
                    out_s.push(b'\r');
                    i += 1;
                }
                Some(b't') => {
                    out_s.push(b'\t');
                    i += 1;
                }
                Some(b'v') => {
                    out_s.push(0x0b);
                    i += 1;
                }
                Some(&d @ b'0'..=b'7') => {
                    let mut c = (d - b'0') as u32;
                    // up to two more octal digits
                    if i + 2 < s.len() {
                        let d2 = s[i + 2];
                        if (b'0'..=b'7').contains(&d2) {
                            c = 8 * c + (d2 - b'0') as u32;
                            i += 1;
                            if i + 2 < s.len() {
                                let d3 = s[i + 2];
                                if (b'0'..=b'7').contains(&d3) {
                                    if 8 * c + (d3 - b'0') as u32 <= 255 {
                                        c = 8 * c + (d3 - b'0') as u32;
                                        i += 1;
                                    } else {
                                        // ambiguous octal escape warning
                                        let mut m = prog().to_vec();
                                        m.extend_from_slice(
                                            b": warning: the ambiguous octal escape \\",
                                        );
                                        m.push(s[i]);
                                        m.push(s[i + 1]);
                                        m.push(s[i + 2]);
                                        m.extend_from_slice(
                                            b" is being\n\tinterpreted as the 2-byte sequence \\0",
                                        );
                                        m.push(s[i]);
                                        m.push(s[i + 1]);
                                        m.extend_from_slice(b", ");
                                        m.push(s[i + 2]);
                                        m.push(b'\n');
                                        stderr_write(&m);
                                    }
                                }
                            }
                        }
                    }
                    out_s.push(c as u8);
                    i += 1;
                }
                None => {
                    // trailing backslash
                    let mut m = prog().to_vec();
                    m.extend_from_slice(
                        b": warning: an unescaped backslash at end of string is not portable\n",
                    );
                    stderr_write(&m);
                    escaped[j] = false;
                    out_s.push(b'\\');
                    // i stays: C does i-- then ++i -> net same, loop ends
                    j += 1;
                    break;
                }
                Some(&c) => {
                    out_s.push(c);
                    i += 1;
                }
            }
            i += 1;
            j += 1;
        } else {
            out_s.push(s[i]);
            i += 1;
            j += 1;
        }
    }
    EString {
        s: out_s,
        escaped: escaped[..j].to_vec(),
    }
}

// ---------------------------------------------------------------------------
// build_spec_list — second pass: constructs
// ---------------------------------------------------------------------------

fn make_printable_char(c: u8) -> Vec<u8> {
    if is_print_b(c) {
        vec![c]
    } else {
        format!("\\{:03o}", c).into_bytes()
    }
}

fn make_printable_str(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for &c in s {
        match c {
            b'\\' => out.extend_from_slice(b"\\\\"),
            0x07 => out.extend_from_slice(b"\\a"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0c => out.extend_from_slice(b"\\f"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x0b => out.extend_from_slice(b"\\v"),
            _ => {
                if is_print_b(c) {
                    out.push(c);
                } else {
                    out.extend_from_slice(format!("\\{:03o}", c).as_bytes());
                }
            }
        }
    }
    out
}

fn append_normal_char(list: &mut SpecList, c: u8) {
    list.push(ListElement {
        ty: RE_NORMAL_CHAR,
        normal_char: c,
        ..ListElement::dummy()
    });
}

/// append_range — returns Err(()) after printing diagnostic if reversed.
fn append_range(list: &mut SpecList, first: u8, last: u8) -> Result<(), ()> {
    if last < first {
        let t1 = make_printable_char(first);
        let t2 = make_printable_char(last);
        let mut m = prog().to_vec();
        m.extend_from_slice(b": range-endpoints of '");
        m.extend_from_slice(&t1);
        m.extend_from_slice(b"-");
        m.extend_from_slice(&t2);
        m.extend_from_slice(b"' are in reverse collating sequence order\n");
        stderr_write(&m);
        return Err(());
    }
    list.push(ListElement {
        ty: RE_RANGE,
        first_char: first,
        last_char: last,
        ..ListElement::dummy()
    });
    Ok(())
}

fn append_char_class(list: &mut SpecList, class_str: &[u8], len: usize) -> bool {
    let name = &class_str[..len];
    let mut found = None;
    for (i, n) in CHAR_CLASS_NAMES.iter().enumerate() {
        if n.as_bytes() == name {
            found = Some(i as u8);
            break;
        }
    }
    match found {
        Some(cc) => {
            list.push(ListElement {
                ty: RE_CHAR_CLASS,
                char_class: cc,
                ..ListElement::dummy()
            });
            true
        }
        None => false,
    }
}

fn append_repeated_char(list: &mut SpecList, the_char: u8, repeat_count: u64) {
    list.push(ListElement {
        ty: RE_REPEATED_CHAR,
        repeated_char: the_char,
        repeat_count,
        ..ListElement::dummy()
    });
}

fn append_equiv_class(list: &mut SpecList, equiv_class_str: &[u8], len: usize) -> bool {
    if len != 1 {
        return false;
    }
    list.push(ListElement {
        ty: RE_EQUIV_CLASS,
        equiv_code: equiv_class_str[0],
        ..ListElement::dummy()
    });
    true
}

/// find_closing_delim(es, start_idx, pre_bracket_char)
fn find_closing_delim(es: &EString, start_idx: usize, pre: u8) -> Option<usize> {
    let mut i = start_idx;
    while i + 1 < es.s.len() {
        if es.s[i] == pre && es.s[i + 1] == b']' && !es.escaped[i] && !es.escaped[i + 1] {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// strtoumax prefix parse for [c*n] repeat counts.  Returns
/// (value, bytes_consumed).  value is u64::MAX on overflow (which
/// always exceeds REPEAT_COUNT_MAXIMUM, matching xstrtoumax's
/// LONGINT_OVERFLOW != LONGINT_OK rejection).
fn strtoumax_prefix(s: &[u8], base: u64) -> (u64, usize) {
    let mut i = 0usize;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut neg = false;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        neg = s[i] == b'-';
        i += 1;
    }
    let digit_start = i;
    let mut v: u64 = 0;
    let mut overflow = false;
    while i < s.len() {
        let dv = match s[i] {
            b'0'..=b'9' => (s[i] - b'0') as u64,
            b'a'..=b'z' => (s[i] - b'a' + 10) as u64,
            b'A'..=b'Z' => (s[i] - b'A' + 10) as u64,
            _ => break,
        };
        if dv >= base {
            break;
        }
        match v.checked_mul(base).and_then(|x| x.checked_add(dv)) {
            Some(nv) => v = nv,
            None => overflow = true,
        }
        i += 1;
    }
    if i == digit_start {
        // no conversion: endptr = nptr -> consumed 0 forces mismatch
        return (0, 0);
    }
    if overflow {
        v = u64::MAX;
    } else if neg && v != 0 {
        v = v.wrapping_neg();
    }
    (v, i)
}

/// find_bracketed_repeat(es, start_idx) -> Ok(Some((char,count,close_idx)))
/// Ok(None) = not a bracketed repeat; Err(()) = invalid repeat count
/// (diagnostic already printed).
fn find_bracketed_repeat(es: &EString, start_idx: usize) -> Result<Option<(u8, u64, usize)>, ()> {
    // start_idx points at the char after '['
    if !es_match(es, start_idx + 1, b'*') {
        return Ok(None);
    }
    let mut i = start_idx + 2;
    while i < es.s.len() && !es.escaped[i] {
        if es.s[i] == b']' {
            let digit_str_len = i - start_idx - 2;
            let char_to_repeat = es.s[start_idx];
            let repeat_count: u64 = if digit_str_len == 0 {
                0
            } else {
                let digit_str = &es.s[start_idx + 2..i];
                // xstrtoumax semantics: skip leading isspace, optional
                // sign, digits in base 8 (leading '0') or 10; the whole
                // string must be consumed and fit in uintmax.
                let base: u64 = if digit_str[0] == b'0' { 8 } else { 10 };
                let (v, consumed) = strtoumax_prefix(digit_str, base);
                if consumed != digit_str.len() || v > REPEAT_COUNT_MAXIMUM {
                    let tmp = make_printable_str(digit_str);
                    let q = quote_locale(&tmp);
                    let mut m = prog().to_vec();
                    m.extend_from_slice(b": invalid repeat count ");
                    m.extend_from_slice(&q);
                    m.extend_from_slice(b" in [c*n] construct\n");
                    stderr_write(&m);
                    return Err(());
                }
                v
            };
            return Ok(Some((char_to_repeat, repeat_count, i)));
        }
        i += 1;
    }
    Ok(None)
}

/// star_digits_closebracket(es, idx)
fn star_digits_closebracket(es: &EString, idx: usize) -> bool {
    if !es_match(es, idx, b'*') {
        return false;
    }
    let mut i = idx + 1;
    while i < es.s.len() {
        let d = es.s[i];
        if !d.is_ascii_digit() || es.escaped[i] {
            return es_match(es, i, b']');
        }
        i += 1;
    }
    false
}

/// build_spec_list — returns Err(()) after printing diagnostic on error.
fn build_spec_list(es: &EString, result: &mut SpecList) -> Result<(), ()> {
    let p = &es.s;
    let mut i = 0usize;
    while i + 2 < es.s.len() {
        if es_match(es, i, b'[') {
            if es_match(es, i + 1, b':') || es_match(es, i + 1, b'=') {
                if let Some(closing_delim_idx) = find_closing_delim(es, i + 2, p[i + 1]) {
                    let opnd_str_len = closing_delim_idx - i - 2; // == close-1-(i+2)+1, close >= i+2
                    let opnd_str = &p[i + 2..i + 2 + opnd_str_len];
                    if opnd_str_len == 0 {
                        if p[i + 1] == b':' {
                            diag(b"missing character class name '[::]'");
                        } else {
                            diag(b"missing equivalence class character '[==]'");
                        }
                    }
                    if p[i + 1] == b':' {
                        if !append_char_class(result, opnd_str, opnd_str_len) {
                            if star_digits_closebracket(es, i + 2) {
                                // goto try_bracketed_repeat
                            } else {
                                let tmp = make_printable_str(opnd_str);
                                let q = quote_locale(&tmp);
                                let mut m = prog().to_vec();
                                m.extend_from_slice(b": invalid character class ");
                                m.extend_from_slice(&q);
                                m.push(b'\n');
                                stderr_write(&m);
                                return Err(());
                            }
                        } else {
                            i = closing_delim_idx + 2;
                            continue;
                        }
                    } else {
                        if !append_equiv_class(result, opnd_str, opnd_str_len) {
                            if star_digits_closebracket(es, i + 2) {
                                // goto try_bracketed_repeat
                            } else {
                                let tmp = make_printable_str(opnd_str);
                                let mut m = prog().to_vec();
                                m.extend_from_slice(b": ");
                                m.extend_from_slice(&tmp);
                                m.extend_from_slice(
                                    b": equivalence class operand must be a single character\n",
                                );
                                stderr_write(&m);
                                return Err(());
                            }
                        } else {
                            i = closing_delim_idx + 2;
                            continue;
                        }
                    }
                }
                // fall through to try_bracketed_repeat when no closing
                // delim found, or class/equiv invalid + star_digits match
            }

            // try_bracketed_repeat
            match find_bracketed_repeat(es, i + 1) {
                Ok(Some((chr, count, close_idx))) => {
                    append_repeated_char(result, chr, count);
                    i = close_idx + 1;
                    continue;
                }
                Ok(None) => {}
                Err(()) => return Err(()),
            }
        }

        // range or normal char
        if es_match(es, i + 1, b'-') {
            append_range(result, p[i], p[i + 2])?;
            i += 3;
        } else {
            append_normal_char(result, p[i]);
            i += 1;
        }
    }
    for &c in &p[i..] {
        append_normal_char(result, c);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// get_next — spec traversal
// ---------------------------------------------------------------------------

fn get_next(s: &mut SpecList, mut class: Option<&mut u8>) -> i32 {
    if let Some(c) = class.as_deref_mut() {
        *c = UL_NONE;
    }
    if s.state == BEGIN_STATE {
        s.tail = 1; // head->next
        s.state = NEW_ELEMENT;
    }
    if s.tail == usize::MAX || s.tail >= s.elems.len() {
        return -1;
    }
    let p = s.elems[s.tail];
    let ret: i32;
    match p.ty {
        RE_NORMAL_CHAR => {
            ret = p.normal_char as i32;
            s.state = NEW_ELEMENT;
            s.tail += 1;
        }
        RE_RANGE => {
            if s.state == NEW_ELEMENT {
                s.state = p.first_char as u64;
            } else {
                s.state += 1;
            }
            ret = s.state as i32;
            if s.state == p.last_char as u64 {
                s.tail += 1;
                s.state = NEW_ELEMENT;
            }
        }
        RE_CHAR_CLASS => {
            if let Some(c) = class.as_deref_mut() {
                match p.char_class {
                    CC_LOWER => *c = UL_LOWER,
                    CC_UPPER => *c = UL_UPPER,
                    _ => {}
                }
            }
            if s.state == NEW_ELEMENT {
                let mut i = 0usize;
                while i < N_CHARS {
                    if is_char_class_member(p.char_class, i as u8) {
                        break;
                    }
                    i += 1;
                }
                s.state = i as u64;
            }
            ret = s.state as i32;
            let mut i = s.state as usize + 1;
            while i < N_CHARS {
                if is_char_class_member(p.char_class, i as u8) {
                    break;
                }
                i += 1;
            }
            if i < N_CHARS {
                s.state = i as u64;
            } else {
                s.tail += 1;
                s.state = NEW_ELEMENT;
            }
        }
        RE_EQUIV_CLASS => {
            ret = p.equiv_code as i32;
            s.state = NEW_ELEMENT;
            s.tail += 1;
        }
        RE_REPEATED_CHAR => {
            if p.repeat_count == 0 {
                s.tail += 1;
                s.state = NEW_ELEMENT;
                return get_next(s, class);
            } else {
                if s.state == NEW_ELEMENT {
                    s.state = 0;
                }
                s.state += 1;
                ret = p.repeated_char as i32;
                if s.state == p.repeat_count {
                    s.tail += 1;
                    s.state = NEW_ELEMENT;
                }
            }
        }
        _ => unreachable!(),
    }
    ret
}

fn card_of_complement(s: &mut SpecList) -> u64 {
    let mut cardinality = N_CHARS as u64;
    let mut in_set = [false; N_CHARS];
    s.state = BEGIN_STATE;
    loop {
        let c = get_next(s, None);
        if c == -1 {
            break;
        }
        let cu = c as usize;
        cardinality -= u64::from(!in_set[cu]);
        in_set[cu] = true;
    }
    cardinality
}

fn skip_construct(s: &mut SpecList) {
    s.tail += 1;
    s.state = NEW_ELEMENT;
}

fn is_upper_i(i: usize) -> bool {
    is_upper_b(i as u8)
}
fn is_lower_i(i: usize) -> bool {
    is_lower_b(i as u8)
}

/// validate_case_classes — port. Returns Err(()) on misaligned classes
/// (diagnostic printed, EXIT_FAILURE).
fn validate_case_classes(s1: &mut SpecList, s2: &mut SpecList, complement: bool) -> Result<(), ()> {
    let mut n_upper = 0u64;
    let mut n_lower = 0u64;
    for i in 0..N_CHARS {
        if is_upper_i(i) {
            n_upper += 1;
        }
        if is_lower_i(i) {
            n_lower += 1;
        }
    }
    if complement || !s2.has_char_class {
        return Ok(());
    }
    let s1_tail = s1.tail;
    let s2_tail = s2.tail;
    let mut s1_new_element = true;
    let mut s2_new_element = true;

    s1.state = BEGIN_STATE;
    s2.state = BEGIN_STATE;
    // C: while (c1 != -1 && c2 != -1) with c1/c2 from the previous
    // iteration — the body (incl. the misalignment check) runs once
    // more after either side is exhausted.
    let mut c1: i32 = 0;
    let mut c2: i32 = 0;
    while c1 != -1 && c2 != -1 {
        let mut class_s1 = UL_NONE;
        let mut class_s2 = UL_NONE;
        c1 = get_next(s1, Some(&mut class_s1));
        c2 = get_next(s2, Some(&mut class_s2));
        if s2_new_element && class_s2 != UL_NONE && !(s1_new_element && class_s1 != UL_NONE) {
            diag(b"misaligned [:upper:] and/or [:lower:] construct");
        }
        if class_s2 != UL_NONE {
            skip_construct(s1);
            skip_construct(s2);
            s1.length = s1.length.wrapping_sub(
                if class_s1 == UL_UPPER {
                    n_upper
                } else {
                    n_lower
                } - 1,
            );
            s2.length = s2.length.wrapping_sub(
                if class_s2 == UL_UPPER {
                    n_upper
                } else {
                    n_lower
                } - 1,
            );
        }
        s1_new_element = s1.state == NEW_ELEMENT;
        s2_new_element = s2.state == NEW_ELEMENT;
    }
    s1.tail = s1_tail;
    s2.tail = s2_tail;
    Ok(())
}

fn get_spec_stats(s: &mut SpecList) -> Result<(), ()> {
    let mut length: u64 = 0;
    s.n_indefinite_repeats = 0;
    s.has_equiv_class = false;
    s.has_restricted_char_class = false;
    s.has_char_class = false;
    s.indefinite_repeat_element = None;
    for idx in 1..s.elems.len() {
        let p = s.elems[idx];
        let mut len: u64 = 0;
        match p.ty {
            RE_NORMAL_CHAR => len = 1,
            RE_RANGE => {
                len = p.last_char as u64 - p.first_char as u64 + 1;
            }
            RE_CHAR_CLASS => {
                s.has_char_class = true;
                for i in 0..N_CHARS {
                    if is_char_class_member(p.char_class, i as u8) {
                        len += 1;
                    }
                }
                match p.char_class {
                    CC_UPPER | CC_LOWER => {}
                    _ => s.has_restricted_char_class = true,
                }
            }
            RE_EQUIV_CLASS => {
                // each char is alone in its equivalence class (C locale
                // assumption, same as GNU's FIXME comment)
                len = 1;
                s.has_equiv_class = true;
            }
            RE_REPEATED_CHAR => {
                if p.repeat_count > 0 {
                    len = p.repeat_count;
                } else {
                    s.indefinite_repeat_element = Some(idx);
                    s.n_indefinite_repeats += 1;
                }
            }
            _ => unreachable!(),
        }
        let new_length = length.saturating_add(len);
        if length > new_length || new_length > REPEAT_COUNT_MAXIMUM {
            diag(b"too many characters in set");
        }
        length = new_length;
    }
    s.length = length;
    Ok(())
}

fn get_s1_spec_stats(s1: &mut SpecList, complement: bool) -> Result<(), ()> {
    get_spec_stats(s1)?;
    if complement {
        s1.length = card_of_complement(s1);
    }
    Ok(())
}

fn get_s2_spec_stats(s2: &mut SpecList, len_s1: u64) {
    get_spec_stats(s2).unwrap();
    if len_s1 >= s2.length && s2.n_indefinite_repeats == 1 {
        if let Some(idx) = s2.indefinite_repeat_element {
            s2.elems[idx].repeat_count = len_s1 - s2.length;
        }
        s2.length = len_s1;
    }
}

fn parse_str(s: &[u8]) -> Result<SpecList, ()> {
    let es = unquote(s);
    let mut spec = SpecList::new();
    build_spec_list(&es, &mut spec)?;
    Ok(spec)
}

/// string2_extend — port.
fn string2_extend(s1: &SpecList, s2: &mut SpecList) -> Result<(), ()> {
    // translating is implied by caller
    debug_assert!(s1.length > s2.length);
    debug_assert!(s2.length > 0);
    // C reads s2->tail, which validate_case_classes restores to the
    // last appended element; elems.last() is that element (index 0 is
    // the dummy head).
    let p = *s2.elems.last().unwrap();
    let char_to_repeat = match p.ty {
        RE_NORMAL_CHAR => p.normal_char,
        RE_RANGE => p.last_char,
        RE_CHAR_CLASS => {
            diag(
                b"when translating with string1 longer than string2,\nthe latter string must not end with a character class",
            );
        }
        RE_REPEATED_CHAR => p.repeated_char,
        RE_EQUIV_CLASS => unreachable!(),
        _ => unreachable!(),
    };
    append_repeated_char(s2, char_to_repeat, s1.length - s2.length);
    s2.length = s1.length;
    Ok(())
}

fn homogeneous_spec_list(s: &mut SpecList) -> bool {
    s.state = BEGIN_STATE;
    let b = get_next(s, None);
    if b == -1 {
        return false;
    }
    loop {
        let c = get_next(s, None);
        if c == -1 {
            break;
        }
        if c != b {
            return false;
        }
    }
    true
}

/// validate(s1, s2, translating, complement, truncate_set1)
/// s2 may be None (non-translating single-operand modes).
fn validate(
    s1: &mut SpecList,
    s2: Option<&mut SpecList>,
    translating: bool,
    complement: bool,
    truncate_set1: bool,
) -> Result<(), ()> {
    get_s1_spec_stats(s1, complement)?;
    if s1.n_indefinite_repeats > 0 {
        diag(b"the [c*] repeat construct may not appear in string1");
    }
    if let Some(s2) = s2 {
        let len_s1 = s1.length;
        get_s2_spec_stats(s2, len_s1);
        if s2.n_indefinite_repeats > 1 {
            diag(b"only one [c*] repeat construct may appear in string2");
        }
        if translating {
            if s2.has_equiv_class {
                diag(b"[=c=] expressions may not appear in string2 when translating");
            }
            if s2.has_restricted_char_class {
                diag(
                    b"when translating, the only character classes that may appear in\nstring2 are 'upper' and 'lower'",
                );
            }
            validate_case_classes(s1, s2, complement)?;
            if s1.length > s2.length && !truncate_set1 {
                if s2.length == 0 {
                    diag(b"when not truncating set1, string2 must be non-empty");
                }
                string2_extend(s1, s2)?;
            }
            if complement
                && s1.has_char_class
                && !(s2.length == s1.length && homogeneous_spec_list(s2))
            {
                diag(
                    b"when translating with complemented character classes,\nstring2 must map all characters in the domain to one",
                );
            }
        } else {
            if s2.n_indefinite_repeats > 0 {
                diag(b"the [c*] construct may appear in string2 only when translating");
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// filters
// ---------------------------------------------------------------------------

fn set_initialize(s: &mut SpecList, complement_this_set: bool, in_set: &mut [bool; N_CHARS]) {
    in_set.fill(false);
    s.state = BEGIN_STATE;
    loop {
        let c = get_next(s, None);
        if c == -1 {
            break;
        }
        in_set[c as usize] = true;
    }
    if complement_this_set {
        for v in in_set.iter_mut() {
            *v = !*v;
        }
    }
}

const NOT_A_CHAR: i32 = i32::MAX;

/// squeeze_filter — operates on a caller-provided buffer.
/// `reader` fills buf and returns bytes read (0 = EOF).
fn squeeze_filter<F: FnMut(&mut [u8]) -> usize>(
    in_squeeze_set: &[bool; N_CHARS],
    mut reader: F,
) -> Result<(), i32> {
    let mut buf = vec![0u8; IO_BUF_SIZE];
    let mut char_to_squeeze: i32 = NOT_A_CHAR;
    let mut i = 0usize;
    let mut nr = 0usize;
    loop {
        if i >= nr {
            nr = reader(&mut buf);
            if nr == 0 {
                break;
            }
            i = 0;
        }
        let begin = i;
        if char_to_squeeze == NOT_A_CHAR {
            // step by 2 search
            while i < nr && !in_squeeze_set[buf[i] as usize] {
                i += 2;
            }
            if i == nr && in_squeeze_set[buf[i - 1] as usize] {
                i -= 1;
            }
            let out_len;
            if i >= nr {
                out_len = nr - begin;
            } else {
                char_to_squeeze = buf[i] as i32;
                let mut ol = i - begin + 1;
                if i > 0 && buf[i - 1] == char_to_squeeze as u8 {
                    ol -= 1;
                }
                out_len = ol;
                i += 1;
            }
            if out_len > 0 {
                write_all_stdout(&buf[begin..begin + out_len])?;
            }
        }
        if char_to_squeeze != NOT_A_CHAR {
            while i < nr && buf[i] == char_to_squeeze as u8 {
                i += 1;
            }
            if i < nr {
                char_to_squeeze = NOT_A_CHAR;
            }
        }
    }
    Ok(())
}

fn write_all_stdout(buf: &[u8]) -> Result<(), i32> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    match out.write_all(buf) {
        Ok(()) => Ok(()),
        Err(e) => {
            let errno = e.raw_os_error().unwrap_or(0);
            let mut m = prog().to_vec();
            m.extend_from_slice(b": write error: ");
            m.extend_from_slice(&errno_text(errno));
            m.push(b'\n');
            stderr_write(&m);
            Err(errno)
        }
    }
}

fn plain_read_into(buf: &mut [u8]) -> Result<usize, i32> {
    use std::io::Read;
    let mut stdin = std::io::stdin().lock();
    match stdin.read(buf) {
        Ok(n) => Ok(n),
        Err(e) => {
            let errno = e.raw_os_error().unwrap_or(0);
            let mut m = prog().to_vec();
            m.extend_from_slice(b": read error: ");
            m.extend_from_slice(&errno_text(errno));
            m.push(b'\n');
            stderr_write(&m);
            Err(errno)
        }
    }
}

/// read_and_delete — filters in-place.
fn read_and_delete(buf: &mut [u8], in_delete_set: &[bool; N_CHARS]) -> Result<usize, i32> {
    loop {
        let nr = plain_read_into(buf)?;
        if nr == 0 {
            return Ok(0);
        }
        let mut i = 0usize;
        while i < nr && !in_delete_set[buf[i] as usize] {
            i += 1;
        }
        let mut n_saved = i;
        i += 1;
        while i < nr {
            if !in_delete_set[buf[i] as usize] {
                buf[n_saved] = buf[i];
                n_saved += 1;
            }
            i += 1;
        }
        if n_saved > 0 {
            return Ok(n_saved);
        }
    }
}

/// read_and_xlate — in-place translate.
fn read_and_xlate(buf: &mut [u8], xlate: &[u8; N_CHARS]) -> Result<usize, i32> {
    let n = plain_read_into(buf)?;
    for b in buf.iter_mut().take(n) {
        *b = xlate[*b as usize];
    }
    Ok(n)
}

// ---------------------------------------------------------------------------
// public entry
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct Options {
    pub complement: bool,
    pub delete: bool,
    pub squeeze_repeats: bool,
    pub truncate_set1: bool,
}

/// Run tr over stdin->stdout. `args` are the non-option operands
/// (0..=2). Prints all diagnostics itself; returns exit code.
pub fn run_tr(opts: &Options, operands: &[&[u8]]) -> i32 {
    let non_option_args = operands.len();
    let translating = non_option_args == 2 && !opts.delete;

    let min_operands = 1 + u8::from(opts.delete == opts.squeeze_repeats) as usize;
    let max_operands = 1 + u8::from(opts.delete <= opts.squeeze_repeats) as usize;

    if non_option_args < min_operands {
        if non_option_args == 0 {
            let mut m = prog().to_vec();
            m.extend_from_slice(b": missing operand\n");
            stderr_write(&m);
        } else {
            // missing operand after 'last-arg'
            let last = operands.last().unwrap();
            let q = quote_locale(last);
            let mut m = prog().to_vec();
            m.extend_from_slice(b": missing operand after ");
            m.extend_from_slice(&q);
            m.push(b'\n');
            stderr_write(&m);
            let hint: &[u8] = if opts.squeeze_repeats {
                b"Two strings must be given when both deleting and squeezing repeats.\n"
            } else {
                b"Two strings must be given when translating.\n"
            };
            stderr_write(hint);
        }
        // usage(EXIT_FAILURE) -> Try help
        let mut m = b"Try '".to_vec();
        m.extend_from_slice(prog());
        m.extend_from_slice(b" --help' for more information.\n");
        stderr_write(&m);
        return 1;
    }
    if max_operands < non_option_args {
        let q = quote_locale(operands[max_operands]);
        let mut m = prog().to_vec();
        m.extend_from_slice(b": extra operand ");
        m.extend_from_slice(&q);
        m.push(b'\n');
        stderr_write(&m);
        if non_option_args == 2 {
            stderr_write(
                b"Only one string may be given when deleting without squeezing repeats.\n",
            );
        }
        let mut m = b"Try '".to_vec();
        m.extend_from_slice(prog());
        m.extend_from_slice(b" --help' for more information.\n");
        stderr_write(&m);
        return 1;
    }

    let mut s1 = match parse_str(operands[0]) {
        Ok(s) => s,
        Err(()) => return 1,
    };
    let mut s2: Option<SpecList> = if non_option_args == 2 {
        match parse_str(operands[1]) {
            Ok(s) => Some(s),
            Err(()) => return 1,
        }
    } else {
        None
    };

    if validate(
        &mut s1,
        s2.as_mut(),
        translating,
        opts.complement,
        opts.truncate_set1,
    )
    .is_err()
    {
        return 1;
    }

    let mut in_delete_set = [false; N_CHARS];
    let mut in_squeeze_set = [false; N_CHARS];
    let mut xlate = [0u8; N_CHARS];

    if opts.squeeze_repeats && non_option_args == 1 {
        set_initialize(&mut s1, opts.complement, &mut in_squeeze_set);
        return match squeeze_filter(&in_squeeze_set, |b| plain_read_into(b).unwrap_or(0)) {
            Ok(()) => close_stdin_status(),
            Err(e) => e,
        };
    }
    if opts.delete && non_option_args == 1 {
        set_initialize(&mut s1, opts.complement, &mut in_delete_set);
        let mut buf = vec![0u8; IO_BUF_SIZE];
        loop {
            match read_and_delete(&mut buf, &in_delete_set) {
                Ok(0) => break,
                Ok(nr) => {
                    if write_all_stdout(&buf[..nr]).is_err() {
                        return 1;
                    }
                }
                Err(e) => return e,
            }
        }
        return close_stdin_status();
    }
    if opts.squeeze_repeats && opts.delete && non_option_args == 2 {
        set_initialize(&mut s1, opts.complement, &mut in_delete_set);
        if let Some(s2m) = s2.as_mut() {
            set_initialize(s2m, false, &mut in_squeeze_set);
        }
        return match squeeze_filter(&in_squeeze_set, |b| {
            read_and_delete(b, &in_delete_set).unwrap_or(0)
        }) {
            Ok(()) => close_stdin_status(),
            Err(e) => e,
        };
    }
    if translating {
        let s2m = s2.as_mut().unwrap();
        if opts.complement {
            // complement path: map non-s1 chars through s2 in order
            set_initialize(&mut s1, false, &mut in_delete_set);
            for (i, x) in xlate.iter_mut().enumerate() {
                *x = i as u8;
            }
            s2m.state = BEGIN_STATE;
            for i in 0..N_CHARS {
                if !in_delete_set[i] {
                    let ch = get_next(s2m, None);
                    if ch == -1 {
                        // happens with e.g. tr -cs A-Za-z0-9 '\012'
                        break;
                    }
                    xlate[i] = ch as u8;
                }
            }
        } else {
            for (i, x) in xlate.iter_mut().enumerate() {
                *x = i as u8;
            }
            s1.state = BEGIN_STATE;
            s2m.state = BEGIN_STATE;
            loop {
                let mut class_s1 = UL_NONE;
                let mut class_s2 = UL_NONE;
                let c1 = get_next(&mut s1, Some(&mut class_s1));
                let c2 = get_next(s2m, Some(&mut class_s2));
                if class_s1 == UL_LOWER && class_s2 == UL_UPPER {
                    for (i, x) in xlate.iter_mut().enumerate() {
                        if is_lower_b(i as u8) {
                            *x = (i as u8).to_ascii_uppercase();
                        }
                    }
                } else if class_s1 == UL_UPPER && class_s2 == UL_LOWER {
                    for (i, x) in xlate.iter_mut().enumerate() {
                        if is_upper_b(i as u8) {
                            *x = (i as u8).to_ascii_lowercase();
                        }
                    }
                } else {
                    if c1 == -1 || c2 == -1 {
                        break;
                    }
                    xlate[c1 as usize] = c2 as u8;
                }
                if class_s2 != UL_NONE {
                    skip_construct(&mut s1);
                    skip_construct(s2m);
                }
            }
        }
        if opts.squeeze_repeats {
            set_initialize(s2m, false, &mut in_squeeze_set);
            return match squeeze_filter(&in_squeeze_set, |b| read_and_xlate(b, &xlate).unwrap_or(0))
            {
                Ok(()) => close_stdin_status(),
                Err(e) => e,
            };
        }
        let mut buf = vec![0u8; IO_BUF_SIZE];
        loop {
            match read_and_xlate(&mut buf, &xlate) {
                Ok(0) => break,
                Ok(n) => {
                    if write_all_stdout(&buf[..n]).is_err() {
                        return 1;
                    }
                }
                Err(e) => return e,
            }
        }
        return close_stdin_status();
    }
    // unreachable: operand-count logic guarantees one of the above
    1
}

fn close_stdin_status() -> i32 {
    // GNU: close(STDIN_FILENO) and report error. Rust stdin close is a
    // no-op for pipes; for regular files/redirects close errors are
    // essentially unobservable. Return success.
    0
}

/// Whether LC_MESSAGES resolves to an English locale. GNU suppresses
/// the --help "Report any translation bugs" line for en_* locales only.
/// Uses `locale` so invalid locale names fall back to "C" exactly like
/// setlocale(LC_ALL, "").
pub fn lc_messages_is_en() -> bool {
    use std::sync::OnceLock;
    static EN: OnceLock<bool> = OnceLock::new();
    *EN.get_or_init(|| {
        let Ok(out) = std::process::Command::new("locale")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let s = String::from_utf8_lossy(&out.stdout);
        s.lines().any(|l| {
            l.strip_prefix("LC_MESSAGES=")
                .map(|v| v.trim().trim_matches('"').starts_with("en_"))
                .unwrap_or(false)
        })
    })
}
