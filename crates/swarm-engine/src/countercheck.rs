//! The check of the check: breaks on purpose what a worker wrote and expects its test to notice.
//!
//! A test that nobody calls is green whatever the code does, and a reviewer can miss it. When a task
//! adds or changes a test, every changed line of code is altered at once and the same command runs
//! again: if it is still green, it never looked at the work and the task is refused.
//!
//! A change without a test of its own is altered too, since a test that was already there may cover
//! it. Still green, or nothing to alter: the work is not refused, and is marked as not proven.
//!
//! Only a failed test is a proof. A command that fails without one, because the altered code does not
//! compile or something of the machine is missing, leaves the work not proven.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::worktree::{changed_lines, WorktreeError};

const CODE: [&str; 21] = [
    "py", "js", "mjs", "cjs", "jsx", "ts", "mts", "tsx", "rs", "go", "rb", "java", "kt", "c", "cc",
    "cpp", "h", "hpp", "cs", "php", "swift",
];

/// Operators that change what a line does and still compile, with what takes their place.
const SWAPS: [(&str, &str); 17] = [
    (" === ", " !== "),
    (" !== ", " === "),
    (" == ", " != "),
    (" != ", " == "),
    (" <= ", " > "),
    (" >= ", " < "),
    (" < ", " >= "),
    (" > ", " <= "),
    (" && ", " || "),
    (" || ", " && "),
    (" * ", " + "),
    (" + ", " - "),
    (" - ", " + "),
    (" / ", " * "),
    (" % ", " + "),
    (" and ", " or "),
    (" or ", " and "),
];

/// Lines that name other code or only comment. Breaking them would fail for the wrong reason.
const SKIP: [&str; 15] = [
    "#",
    "//",
    "/*",
    "*",
    "import ",
    "from ",
    "use ",
    "include ",
    "require",
    "package ",
    "using ",
    "namespace ",
    "mod ",
    "\"\"\"",
    "'''",
];

/// What a compiler, an interpreter or a shell says when the tests could not run.
const NOT_RUN: [&str; 19] = [
    "SyntaxError",
    "IndentationError",
    "TabError",
    "ImportError",
    "ModuleNotFoundError",
    "ERR_MODULE_NOT_FOUND",
    "Cannot find module",
    "Failed to resolve import",
    "Transform failed",
    "could not compile",
    "error[E",
    "error TS",
    "[build failed]",
    "[setup failed]",
    "COMPILATION ERROR",
    "command not found",
    ": not found",
    "Permission denied",
    "No space left",
];

/// Whether the output of a failed check shows a test that ran and failed. An output that nobody
/// recognizes is no proof.
pub fn shows_a_failed_test(output: &str) -> bool {
    let output = without_colours(output);
    !NOT_RUN.iter().any(|sign| output.contains(sign))
        && output.lines().map(str::trim).any(|line| {
            line.contains("AssertionError")
                || line.starts_with("test result: FAILED")
                || line.starts_with("--- FAIL:")
                || counts_a_failure(line)
        })
}

/// A summary such as `1 failed, 3 passed`, `Failures: 2` or `# fail 1`.
fn counts_a_failure(line: &str) -> bool {
    // A file can fail before any of its tests runs.
    if line.starts_with("Test Files") || line.starts_with("Test Suites") {
        return false;
    }
    const WORDS: [&str; 6] = ["fail", "failed", "failing", "failure", "failures", "fails"];
    let words: Vec<String> = line
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let counted = |word: &String| word.parse::<u32>().is_ok_and(|count| count > 0);
    words.windows(2).any(|pair| {
        (counted(&pair[0]) && WORDS.contains(&pair[1].as_str()))
            || (WORDS.contains(&pair[0].as_str())
                && counted(&pair[1])
                // `1 passed; 0 failed; 2 ignored`: the number belongs to the next word.
                && !line.contains("passed"))
    })
}

pub(crate) fn without_colours(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether a command can only say that the code can be read: it stays green whatever the code does.
pub fn only_parses(command: &str) -> bool {
    let mut parts = command
        .split(['&', '|', ';', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty() && !part.starts_with("cd "))
        .peekable();
    parts.peek().is_some()
        && parts.all(|part| {
            let mut words = part.split_whitespace();
            let program = words.next().unwrap_or_default();
            let program = program.rsplit('/').next().unwrap_or_default();
            let words: Vec<&str> = words.collect();
            let has = |flags: &[&str]| words.first().is_some_and(|word| flags.contains(word));
            match program {
                "true" | ":" | "echo" => true,
                "node" => has(&["--check", "-c"]),
                "bash" | "sh" => has(&["-n"]),
                "php" => has(&["-l"]),
                "ruby" => has(&["-c"]),
                _ if program.starts_with("python") => words
                    .windows(2)
                    .any(|pair| pair[0] == "-m" && matches!(pair[1], "py_compile" | "compileall")),
                _ => false,
            }
        })
}

/// Files altered for one run of the check. `restore` puts them back.
pub struct Broken {
    files: Vec<(PathBuf, Vec<u8>)>,
    /// The change has a test of its own, so a check that stays green is a fault of the change.
    pub has_test: bool,
}

/// Alters the lines changed since `before`. `None` when there is nothing to alter.
/// A change of tests alone has the tests altered: one that runs must then fail.
pub async fn break_work(
    worktree: &Path,
    before: &str,
    changed: &[String],
) -> Result<Option<Broken>, WorktreeError> {
    let (tests, code): (Vec<&String>, Vec<&String>) = changed
        .iter()
        .filter(|file| is_code(file))
        .partition(|file| is_test(file));
    let has_test = !tests.is_empty();
    for group in [code, tests] {
        let mut broken = Broken {
            files: Vec::new(),
            has_test,
        };
        for file in group {
            let path = worktree.join(file);
            // A link could lead out of the worktree, and a deleted file has nothing to alter.
            if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
                continue;
            }
            let Ok(original) = std::fs::read(&path) else {
                continue;
            };
            let Ok(text) = std::str::from_utf8(&original) else {
                continue;
            };
            let altered = match changed_lines(worktree, before, file).await {
                Ok(lines) => alter(text, &lines),
                Err(error) => {
                    broken.restore()?;
                    return Err(error);
                }
            };
            let Some(altered) = altered else {
                continue;
            };
            broken.files.push((path.clone(), original));
            if let Err(error) = write_at(&path, altered.as_bytes(), 2) {
                broken.restore()?;
                return Err(error.into());
            }
        }
        if !broken.files.is_empty() {
            return Ok(Some(broken));
        }
    }
    Ok(None)
}

impl Broken {
    pub fn restore(&self) -> std::io::Result<()> {
        let mut result = Ok(());
        for (path, original) in &self.files {
            // Every file gets its turn, also after one that failed.
            result = result.and(write_at(path, original, 4));
        }
        result
    }
}

/// Writes with a later time than the last build saw. An interpreter or a compiler that compares time
/// and size would otherwise run what it kept from before.
fn write_at(path: &Path, content: &[u8], ahead: u64) -> std::io::Result<()> {
    std::fs::write(path, content)?;
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(SystemTime::now() + Duration::from_secs(ahead))
}

pub fn is_code(file: &str) -> bool {
    Path::new(file)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| CODE.contains(&extension))
}

fn is_test(file: &str) -> bool {
    let mut parts = file.rsplit('/');
    let name = parts.next().unwrap_or_default();
    let stem = name.split('.').next().unwrap_or_default();
    name.contains(".test.")
        || name.contains(".spec.")
        || stem == "test"
        || stem == "tests"
        || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem.ends_with("Test")
        || parts.any(|part| matches!(part, "test" | "tests" | "__tests__" | "spec"))
}

/// The text with every listed line altered, or `None` when none of them can be.
fn alter(text: &str, lines: &[usize]) -> Option<String> {
    let mut any = false;
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let altered = if lines.contains(&(index + 1)) {
            alter_line(line)
        } else {
            None
        };
        any |= altered.is_some();
        out.push_str(altered.as_deref().unwrap_or(line));
    }
    any.then_some(out)
}

fn alter_line(line: &str) -> Option<String> {
    let start = line.trim_start();
    if SKIP.iter().any(|prefix| start.starts_with(prefix)) {
        return None;
    }
    if let Some((from, to)) = SWAPS.iter().find(|(from, _)| line.contains(from)) {
        return Some(line.replacen(from, to, 1));
    }
    for (from, to) in [
        ("true", "false"),
        ("false", "true"),
        ("True", "False"),
        ("False", "True"),
    ] {
        if let Some(at) = word_at(line, from) {
            return Some(format!("{}{to}{}", &line[..at], &line[at + from.len()..]));
        }
    }
    alter_number(line).or_else(|| alter_text(line))
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn word_at(line: &str, word: &str) -> Option<usize> {
    line.match_indices(word)
        .map(|(at, _)| at)
        .find(|&at| !line[..at].ends_with(is_word) && !line[at + word.len()..].starts_with(is_word))
}

/// The first whole number, one higher.
fn alter_number(line: &str) -> Option<String> {
    let mut at = 0;
    while let Some(found) = line[at..].find(|c: char| c.is_ascii_digit()) {
        let start = at + found;
        let end = line[start..]
            .find(|c: char| !c.is_ascii_digit())
            .map_or(line.len(), |length| start + length);
        let alone = !line[..start].ends_with(|c: char| is_word(c) || c == '.' || c == '#')
            && !line[end..].starts_with(is_word);
        if alone {
            if let Ok(number) = line[start..end].parse::<u32>() {
                let next = u64::from(number) + 1;
                return Some(format!("{}{next}{}", &line[..start], &line[end..]));
            }
        }
        at = end;
    }
    None
}

/// The first quoted text, with one more letter.
fn alter_text(line: &str) -> Option<String> {
    let at = line.find(['"', '\'', '`'])?;
    let quote = line[at..].chars().next()?;
    // One quote alone is an apostrophe or a lifetime, not a text.
    line[at + 1..].find(quote)?;
    Some(format!("{}{quote}x{}", &line[..at], &line[at + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_altered_in_what_it_does() {
        for (line, altered) in [
            ("    return n * 2\n", "    return n + 2\n"),
            ("if (a === b) {", "if (a !== b) {"),
            ("ready = True", "ready = False"),
            ("    assert double(3) == 6", "    assert double(3) != 6"),
            ("limit(10);", "limit(11);"),
            ("return \"ok\"", "return \"xok\""),
        ] {
            assert_eq!(alter_line(line).as_deref(), Some(altered), "{line}");
        }
        for line in [
            "from calc import double",
            "# 2 * 3",
            "def double(n):",
            "utf8(v1)",
            "it's fine",
        ] {
            assert_eq!(alter_line(line), None, "{line}");
        }
    }

    #[test]
    fn only_a_failed_test_is_a_proof() {
        for output in [
            "Traceback (most recent call last):\n    assert double(3) == 6\nAssertionError",
            "test result: FAILED. 3 passed; 1 failed; 0 ignored",
            "\u{1b}[31m1 failed\u{1b}[0m, 3 passed in 0.12s",
            "      Tests  1 failed | 624 passed (625)",
            "--- FAIL: TestDouble (0.00s)",
            "FAILED (failures=1)",
            "# pass 2\n# fail 1",
            "5 examples, 1 failure",
        ] {
            assert!(shows_a_failed_test(output), "{output}");
        }
        for output in [
            "",
            "  File \"calc.py\", line 1\nSyntaxError: invalid syntax",
            "error[E0308]: mismatched types\nerror: could not compile `a` (lib)",
            "src/a.ts(1,2): error TS2322: Type 'number' is not assignable",
            "FAIL a [build failed]",
            " Test Files  1 failed (1)\n      Tests  no tests",
            "sh: 1: vitest: not found",
            "test result: ok. 3 passed; 0 failed; 2 ignored",
            "# pass 3\n# fail 0",
            "ModuleNotFoundError: No module named 'x'\n1 failed",
        ] {
            assert!(!shows_a_failed_test(output), "{output}");
        }
    }

    #[test]
    fn a_command_that_only_reads_the_code_is_told_from_a_check() {
        for command in [
            "python3 -m py_compile calc.py",
            "cd app && node --check src/a.js && echo ok",
            "true",
        ] {
            assert!(only_parses(command), "{command}");
        }
        for command in [
            "",
            "python3 -m py_compile calc.py && python3 test_calc.py",
            "python3 -c 'import calc; assert calc.quarter(8) == 2'",
            "node --test",
            "bash check.sh",
        ] {
            assert!(!only_parses(command), "{command}");
        }
    }

    #[test]
    fn tests_are_told_from_the_code() {
        for file in [
            "test_calc.py",
            "src/a.test.ts",
            "tests/chat.rs",
            "pkg/a_test.go",
        ] {
            assert!(is_test(file), "{file}");
        }
        for file in ["calc.py", "src/contest.ts", "src/latest.rs"] {
            assert!(!is_test(file), "{file}");
        }
    }
}
