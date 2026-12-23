//! SQL migrations: what loses rows, and what stops the program that is still running on the old schema.

use std::collections::BTreeSet;

use super::{careful, wrong, Found};

/// SQL files in a folder of migrations. Seeds, reports and fixtures are other people's work.
pub fn reads(path: &str) -> bool {
    let path = path.to_lowercase();
    path.ends_with(".sql")
        && path
            .split('/')
            .any(|part| part.contains("migration") || part == "drizzle")
        && !path.ends_with(".down.sql")
}

pub fn run(_path: &str, text: &str) -> Vec<Found> {
    let all = statements(text);
    let mut new_tables = BTreeSet::new();
    let mut found = Vec::new();
    for (line, words) in &all {
        let line = *line;
        let has = |phrase: &[&str]| words.windows(phrase.len()).any(|window| window == phrase);
        let after = |phrase: &[&str]| -> String {
            let at = words
                .windows(phrase.len())
                .position(|window| window == phrase);
            let rest = at.map_or(&[][..], |at| &words[at + phrase.len()..]);
            let skip = ["IF", "NOT", "EXISTS", "ONLY"];
            rest.iter()
                .find(|word| !skip.contains(&word.as_str()))
                .map(|word| word.to_lowercase())
                .unwrap_or_default()
        };
        match words.first().map(String::as_str) {
            Some("CREATE") if has(&["TABLE"]) => {
                new_tables.insert(after(&["TABLE"]));
            }
            Some("CREATE") if has(&["INDEX"]) && !has(&["CONCURRENTLY"]) => {
                let table = after(&["ON"]);
                if !new_tables.contains(&table) {
                    found.push(careful(line, format!("Nobody can write in {table} while this index is made. CONCURRENTLY leaves it open.")));
                }
            }
            Some("DROP") if has(&["DROP", "TABLE"]) => {
                found.push(wrong(
                    line,
                    format!("The rows of {} are lost.", after(&["TABLE"])),
                ));
            }
            Some("TRUNCATE") => found.push(wrong(line, "Every row of the table is lost.")),
            Some("DELETE") if !has(&["WHERE"]) => {
                found.push(wrong(
                    line,
                    format!(
                        "Every row of {} is deleted: there is no WHERE.",
                        after(&["FROM"])
                    ),
                ));
            }
            Some("UPDATE") if !has(&["WHERE"]) => {
                found.push(careful(
                    line,
                    format!(
                        "Every row of {} changes: there is no WHERE.",
                        after(&["UPDATE"])
                    ),
                ));
            }
            Some("ALTER") if has(&["ALTER", "TABLE"]) => {
                let table = after(&["ALTER", "TABLE"]);
                if !new_tables.contains(&table) {
                    alter(line, &table, words, &mut found);
                }
            }
            _ => {}
        }
    }
    found
}

/// Each part of `ALTER TABLE a, b, c` on its own: a default of one column does nothing for the next.
fn alter(line: usize, table: &str, words: &[String], found: &mut Vec<Found>) {
    let mut depth = 0_i32;
    let mut parts: Vec<Vec<&str>> = vec![Vec::new()];
    for word in words {
        match word.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            "," if depth == 0 => {
                parts.push(Vec::new());
                continue;
            }
            _ => {}
        }
        if let Some(part) = parts.last_mut() {
            part.push(word);
        }
    }
    for part in parts {
        let has = |phrase: &[&str]| part.windows(phrase.len()).any(|window| window == phrase);
        let column = |word: &str| -> String {
            let at = part
                .iter()
                .position(|part| *part == word)
                .map_or(0, |at| at + 1);
            let skip = ["COLUMN", "IF", "NOT", "EXISTS"];
            part[at..]
                .iter()
                .find(|word| !skip.contains(word))
                .map(|word| word.to_lowercase())
                .unwrap_or_default()
        };
        if has(&["ADD"])
            && !has(&["CONSTRAINT"])
            && has(&["NOT", "NULL"])
            && !has(&["DEFAULT"])
            && !has(&["GENERATED"])
        {
            found.push(wrong(line, format!("`{}` has no value for the rows {table} already has: it fails unless the table is empty.", column("ADD"))));
        }
        if has(&["DROP", "COLUMN"]) {
            found.push(wrong(line, format!("What `{}` of {table} holds is lost, and the program still running asks for it.", column("DROP"))));
        }
        if has(&["RENAME"]) {
            found.push(careful(
                line,
                format!("The program still running knows {table} by the old name."),
            ));
        }
        if has(&["ALTER", "COLUMN"]) && has(&["TYPE"]) {
            found.push(careful(line, format!("Changing the type can write all of {table} again, and nobody reads it meanwhile.")));
        }
        if has(&["SET", "NOT", "NULL"]) {
            found.push(careful(
                line,
                format!("It reads all of {table}, and fails if one row has no value."),
            ));
        }
        if has(&["ADD"])
            && (has(&["FOREIGN", "KEY"]) || has(&["CHECK"]))
            && !has(&["NOT", "VALID"])
            && !has(&["COLUMN"])
        {
            found.push(careful(line, format!("It checks every row of {table} at once. NOT VALID, and VALIDATE after, does it without stopping anybody.")));
        }
    }
}

/// The statements as words in capitals, each with its first line. Comments, texts and the bodies of
/// functions are left out: what is written there is not run by the migration.
fn statements(text: &str) -> Vec<(usize, Vec<String>)> {
    let letters: Vec<char> = text.chars().collect();
    let mut all = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut start = 1;
    let mut line = 1;
    let mut i = 0;
    while i < letters.len() {
        let rest = |n: usize| letters.get(i + n).copied().unwrap_or('\0');
        let letter = letters[i];
        let from = i;
        if letter == '-' && rest(1) == '-' {
            while i < letters.len() && letters[i] != '\n' {
                i += 1;
            }
        } else if letter == '/' && rest(1) == '*' {
            i += 2;
            while i < letters.len() && !(letters[i] == '*' && letters.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
        } else if letter == '\'' {
            i += 1;
            while i < letters.len() && letters[i] != '\'' {
                i += 1;
            }
            i += 1;
        } else if let Some(end) = (letter == '$').then(|| dollar_end(&letters, i)).flatten() {
            i = end;
        } else if letter == ';' {
            if !words.is_empty() {
                all.push((start, std::mem::take(&mut words)));
            }
            i += 1;
        } else if letter.is_alphanumeric() || matches!(letter, '_' | '"' | '.' | '`') {
            while i < letters.len()
                && (letters[i].is_alphanumeric() || matches!(letters[i], '_' | '"' | '.' | '`'))
            {
                i += 1;
            }
            if words.is_empty() {
                start = line;
            }
            let word: String = letters[from..i]
                .iter()
                .filter(|c| !matches!(c, '"' | '`'))
                .collect();
            words.push(word.to_uppercase());
        } else {
            if matches!(letter, '(' | ')' | ',') {
                words.push(letter.to_string());
            }
            i += 1;
        }
        let end = i.min(letters.len());
        line += letters[from..end].iter().filter(|c| **c == '\n').count();
    }
    if !words.is_empty() {
        all.push((start, words));
    }
    all
}

/// Where a text between `$$` or `$name$` ends, or nothing when this is a `$1`.
fn dollar_end(letters: &[char], from: usize) -> Option<usize> {
    let close = letters[from + 1..]
        .iter()
        .position(|c| !(c.is_alphanumeric() || *c == '_'))?;
    let tag = &letters[from..from + close + 2];
    if tag.last() != Some(&'$') {
        return None;
    }
    let body = from + tag.len();
    let end = letters[body..].windows(tag.len()).position(|w| w == tag)?;
    Some(body + end + tag.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> Vec<(usize, String)> {
        run("db/migrations/1.sql", text)
            .into_iter()
            .map(|found| (found.line, found.message.chars().take(28).collect()))
            .collect()
    }

    #[test]
    fn it_says_what_is_lost_and_what_stops() {
        let text = "-- drop table nothing;\nALTER TABLE carts\n  ADD COLUMN total int NOT NULL,\n  ADD COLUMN note text DEFAULT '';\nDROP TABLE old;\nCREATE INDEX a ON carts (total);\nDELETE FROM carts;\nALTER TABLE carts DROP COLUMN note;\n";
        assert_eq!(
            seen(text),
            [
                (2, "`total` has no value for the".to_string()),
                (5, "The rows of old are lost.".to_string()),
                (6, "Nobody can write in carts wh".to_string()),
                (7, "Every row of carts is delete".to_string()),
                (8, "What `note` of carts holds i".to_string()),
            ]
        );
    }

    #[test]
    fn a_new_table_a_text_and_a_function_are_silent() {
        let text = "CREATE TABLE IF NOT EXISTS a (id int);\nCREATE INDEX i ON a (id);\nALTER TABLE a ADD COLUMN b int NOT NULL;\nINSERT INTO a VALUES ('DROP TABLE a; it''s fine');\nCREATE FUNCTION f() RETURNS void AS $body$ BEGIN DELETE FROM a; END $body$ LANGUAGE plpgsql;\nUPDATE a SET id = $1 WHERE id = 2;\nCREATE INDEX CONCURRENTLY k ON other (id);\nALTER TABLE other ADD COLUMN c int NOT NULL DEFAULT 0;\n";
        assert_eq!(seen(text), []);
        assert!(
            reads("db/migrations/1.sql")
                && !reads("db/seed.sql")
                && !reads("migrations/1.down.sql")
        );
    }
}
