//! Minimal comment-stripping preprocessor shim for GNU windres on machines
//! without a C compiler (validation defect D11 build tooling).
//!
//! Background: `embed-resource` drives MinGW `windres` to compile
//! `minibook-toolkit.rc` into a linkable COFF object. GNU windres shells out to a
//! C preprocessor — hardcoded default program name `gcc`, invoked as
//! `gcc -E -xc -DRC_INVOKED <input>` with the preprocessed text read back
//! from stdout — even when the rc file contains no preprocessor directives
//! at all (measured empirically on binutils 2.45; there is no skip flag).
//! The development machine deliberately has no gcc/MSVC installation, so the
//! resource step failed until this shim existed.
//!
//! Measured fact that shapes this implementation: comments are a PREPROCESSOR
//! feature of rc files, not a parser feature — GNU windres rejects both
//! `//` and `/* ... */` with a syntax error when they reach its parser
//! (verified empirically). A verbatim passthrough is therefore not enough
//! for a documented rc file, so this shim performs the one preprocessing
//! feature the resource script actually needs: stripping comments while
//! respecting double-quoted string literals. Everything else in
//! `minibook-toolkit.rc` is literal text with numeric constants by design — no
//! `#include`, no macros, no `#ifdef` (see the header comment of the rc
//! file) — so comment stripping IS the correct complete preprocessing
//! result for this input.
//!
//! This is not a C preprocessor and must never be treated as one: it
//! implements exactly the fragment documented above. The file is compiled
//! once per machine by `scripts/setup-windows-build.ps1` into the gitignored
//! `target/tools` tree under the name `gcc.exe`, so windres finds it on PATH
//! ahead of any real compiler — on a machine that later gains a real MinGW
//! gcc the shim is simply deleted and everything keeps working with the real
//! preprocessor.
//!
//! Clean-room: written from the measured invocation contract alone.
//!
//! Build: `rustup run stable-x86_64-pc-windows-gnu rustc -O rcpp-shim.rs -o gcc.exe`

use std::io::Write;

/// Strip `//` line comments and `/* ... */` block comments, preserving the
/// text of double-quoted string literals verbatim. Newlines inside block
/// comments are preserved so windres error line numbers still match the
/// original file. Escaped quotes inside strings are honored even though the
/// rc format rarely uses them.
fn strip_comments(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    let mut in_string = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    while i < input.len() {
        let c = input[i];
        let next = input.get(i + 1).copied();
        if in_line_comment {
            if c == b'\n' {
                in_line_comment = false;
                out.push(c);
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            if c == b'*' && next == Some(b'/') {
                in_block_comment = false;
                i += 2;
                continue;
            }
            if c == b'\n' {
                out.push(c);
            }
            i += 1;
            continue;
        }
        if in_string {
            out.push(c);
            if c == b'\\' && next.is_some() {
                out.push(next.unwrap());
                i += 2;
                continue;
            }
            if c == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c == b'/' && next == Some(b'/') {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if c == b'/' && next == Some(b'*') {
            in_block_comment = true;
            i += 2;
            continue;
        }
        if c == b'"' {
            in_string = true;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The input file is the final argument in the measured invocation. If
    // the last token looks like a flag (defensive: malformed invocation),
    // there is nothing to copy and exiting silently produces an empty
    // preprocessed stream, which windres then reports as its own error —
    // the correct failure propagation for a misuse.
    let input = args.last().filter(|last| !last.starts_with('-'));
    let Some(input) = input else {
        return;
    };
    match std::fs::read(input) {
        Ok(content) => {
            let stripped = strip_comments(&content);
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            let _ = lock.write_all(&stripped);
            let _ = lock.flush();
        }
        Err(err) => {
            eprintln!("rcpp-shim: cannot read {input}: {err}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::strip_comments;

    #[test]
    fn strips_line_comments() {
        assert_eq!(strip_comments(b"a // x\nb"), b"a \nb");
    }

    #[test]
    fn strips_block_comments_preserving_newlines() {
        assert_eq!(strip_comments(b"a /* x\ny */ b"), b"a \n b");
    }

    #[test]
    fn keeps_comment_lookalikes_inside_strings() {
        assert_eq!(
            strip_comments(b"VALUE \"a//b\" // real\n"),
            b"VALUE \"a//b\" \n".as_slice()
        );
    }

    #[test]
    fn handles_unterminated_constructs() {
        assert_eq!(strip_comments(b"abc /*"), b"abc ");
        assert_eq!(strip_comments(b"abc //"), b"abc ");
    }
}
