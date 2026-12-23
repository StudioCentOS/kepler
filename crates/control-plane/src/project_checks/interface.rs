//! Style sheets: text that cannot be read, focus that cannot be seen, movement nobody can stop, and
//! boxes wider than a phone.

use super::{careful, wrong, Found};

pub fn reads(path: &str) -> bool {
    path.ends_with(".css") && !path.ends_with(".min.css")
}

struct Rule {
    line: usize,
    /// The rules it stands in, as `@media (…)`.
    around: String,
    selector: String,
    declarations: Vec<(usize, String, String)>,
}

pub fn run(_path: &str, text: &str) -> Vec<Found> {
    let rules = rules(text);
    let mut found = Vec::new();
    // One rule for the whole sheet is the usual way to respect who asked for less movement.
    let calm = rules
        .iter()
        .any(|rule| rule.around.contains("prefers-reduced-motion"));
    let shows_focus = |selector: &str| {
        let base = selector.split(":focus").next().unwrap_or(selector).trim();
        rules.iter().any(|rule| {
            rule.selector.contains(":focus-visible")
                && (rule.selector.trim().starts_with(":focus-visible")
                    || (!base.is_empty() && rule.selector.contains(base)))
        })
    };
    let mut moving = None;
    for rule in &rules {
        let value = |names: &[&str]| {
            rule.declarations
                .iter()
                .rev()
                .find(|(_, name, _)| names.contains(&name.as_str()))
        };
        if let (Some((line, _, front)), Some((_, _, back))) = (
            value(&["color"]),
            value(&["background-color", "background"]),
        ) {
            if let (Some(front), Some(back)) = (color(front), color(back)) {
                let ratio = contrast(front, back);
                // Under three to one not even large letters can be read by everybody.
                if ratio < 3.0 {
                    found.push(wrong(*line, format!("`{}`: the text stands out {ratio:.1} to 1 from what is behind it. It takes 4.5, or 3 for large letters.", rule.selector)));
                } else if ratio < 4.5 {
                    found.push(careful(*line, format!("`{}`: the text stands out {ratio:.1} to 1, enough for large letters only.", rule.selector)));
                }
            }
        }
        for (line, name, value) in &rule.declarations {
            let none = matches!(value.as_str(), "none" | "0");
            if name == "outline" && none && rule.selector.contains(":focus") {
                let instead = rule.declarations.iter().any(|(_, name, value)| {
                    (name == "box-shadow" || name.starts_with("border")) && value != "none"
                });
                if !instead && !shows_focus(&rule.selector) {
                    found.push(wrong(*line, format!("`{}` takes away the outline of what the keyboard is on, and shows nothing instead.", rule.selector)));
                }
            }
            if name.starts_with("animation") && value.contains("infinite") && moving.is_none() {
                moving = Some(*line);
            }
            if matches!(name.as_str(), "width" | "min-width") && !rule.around.contains("min-width")
            {
                let pixels = value.strip_suffix("px").and_then(|n| n.parse::<f64>().ok());
                let limited = rule
                    .declarations
                    .iter()
                    .any(|(_, name, _)| name == "max-width");
                if pixels.is_some_and(|pixels| pixels > 390.0) && !(name == "width" && limited) {
                    found.push(careful(
                        *line,
                        format!(
                            "`{}` is {value} wide on every screen, and a phone has about 390.",
                            rule.selector
                        ),
                    ));
                }
            }
        }
    }
    if let Some(line) = moving.filter(|_| !calm) {
        found.push(careful(line, "It never stops moving, and the sheet has no `prefers-reduced-motion` for who asked for less."));
    }
    found
}

/// The rules of a sheet, nested ones too. Comments become blanks of the same height.
fn rules(text: &str) -> Vec<Rule> {
    let mut clean = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        clean.push_str(&rest[..start]);
        let end = rest[start + 2..]
            .find("*/")
            .map_or(rest.len(), |end| start + 2 + end + 2);
        clean.extend(rest[start..end].chars().filter(|c| *c == '\n'));
        rest = &rest[end..];
    }
    clean.push_str(rest);

    let mut done = Vec::new();
    let mut open: Vec<Rule> = Vec::new();
    let mut piece = String::new();
    let mut line = 1;
    let mut at = 1;
    let mut inside = 0_usize;
    for letter in clean.chars() {
        match letter {
            '{' => {
                let selector = piece.split_whitespace().collect::<Vec<_>>().join(" ");
                let around = open
                    .iter()
                    .map(|rule| rule.selector.as_str())
                    .filter(|selector| selector.starts_with('@'))
                    .collect::<Vec<_>>()
                    .join(" ");
                open.push(Rule {
                    line: at,
                    around,
                    selector,
                    declarations: Vec::new(),
                });
                piece.clear();
            }
            // A `;` in brackets belongs to an address, as in `url(data:image/png;base64,…)`.
            ';' | '}' if inside == 0 => {
                if let (Some(rule), Some((name, value))) = (open.last_mut(), piece.split_once(':'))
                {
                    let value = value.trim().trim_end_matches("!important").trim();
                    rule.declarations
                        .push((at, name.trim().to_lowercase(), value.to_lowercase()));
                }
                piece.clear();
                if letter == '}' {
                    done.extend(open.pop());
                }
            }
            _ => {
                if piece.trim().is_empty() && !letter.is_whitespace() {
                    at = line;
                }
                match letter {
                    '(' => inside += 1,
                    ')' => inside = inside.saturating_sub(1),
                    _ => {}
                }
                piece.push(letter);
            }
        }
        if letter == '\n' {
            line += 1;
        }
    }
    done.sort_by_key(|rule| rule.line);
    done
}

/// A colour written as `#rgb` or `#rrggbb`. A variable or a colour with holes in it says too little.
fn color(value: &str) -> Option<[f64; 3]> {
    let digits = match value {
        "white" => "ffffff",
        "black" => "000000",
        _ => value.strip_prefix('#')?,
    };
    let full: String = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect(),
        6 => digits.to_string(),
        _ => return None,
    };
    let number = u32::from_str_radix(&full, 16).ok()?;
    Some([16, 8, 0].map(|shift| f64::from((number >> shift) & 0xff) / 255.0))
}

/// The contrast of two colours as WCAG 2 measures it, from 1 to 21.
fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
    let light = |color: [f64; 3]| {
        let [r, g, b] = color.map(|part| {
            if part <= 0.04045 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> Vec<(usize, bool)> {
        run("a.css", text)
            .iter()
            .map(|found| (found.line, found.level == super::super::FindingLevel::Wrong))
            .collect()
    }

    #[test]
    fn it_finds_what_somebody_cannot_read_reach_or_stop() {
        let text = "/* a\n note */\n.pale {\n  color: #bbb;\n  background: #fff;\n}\n.soft { color: #808080; background-color: white; }\n.key:focus { outline: none; }\n.wide { min-width: 720px }\n.spin { animation: turn 1s linear infinite; }\n";
        assert_eq!(
            seen(text),
            [(4, true), (7, false), (8, true), (9, false), (10, false)]
        );
    }

    #[test]
    fn a_careful_sheet_is_silent() {
        let text = ".a { color: #111; background: #fff url(data:image/png;base64,AA==); }\n.b { color: var(--x); background: #000; }\n.key:focus { outline: none; }\n.key:focus-visible { outline: 2px solid; }\n.c { width: 900px; max-width: 100%; }\n@media (min-width: 1000px) { .d { width: 800px; } }\n.e { animation: turn 1s infinite; }\n@media (prefers-reduced-motion: reduce) { * { animation: none; } }\n";
        assert_eq!(seen(text), []);
    }

    #[test]
    fn contrast_is_the_one_of_the_standard() {
        let white = color("#fff").expect("white");
        assert!((contrast(color("#000").expect("black"), white) - 21.0).abs() < 0.01);
        assert!((contrast(color("#767676").expect("grey"), white) - 4.54).abs() < 0.01);
    }
}
