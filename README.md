# SigmaOS-tr

tr(1)-compatible character translation — faithful port of GNU coreutils tr.c:
byte-oriented translate/squeeze/delete with the full spec language
(`\NNN` octal, `\a\b\f\n\r\t\v`, `CHAR1-CHAR2` ranges, `[:class:]`
character classes, `[=c=]` equivalence classes, `[c*n]`/`[c*]` repeats),
`-c/-C/--complement`, `-d/--delete`, `-s/--squeeze-repeats`,
`-t/--truncate-set1`, and the undocumented `-A` AIX-compat flag.

Verified byte-identical against GNU tr (coreutils 9.4) across ~8,000
differential cases including all error paths, option-ordering edge
cases, binary input, and 8192-byte buffer boundaries.

Part of the SigmaOS multi-repository component ecosystem.

## Build & Test

```sh
cargo build
cargo test
```

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
