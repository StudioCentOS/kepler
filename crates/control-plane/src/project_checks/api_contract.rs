//! An OpenAPI document: what a client written from it would trip on.

use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

use super::{careful, line_of, wrong, Found};

const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

pub fn reads(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    (name.contains("openapi") || name.contains("swagger"))
        && [".json", ".yaml", ".yml"]
            .iter()
            .any(|end| name.ends_with(end))
}

pub fn run(path: &str, text: &str) -> Vec<Found> {
    let parsed: Result<Value, String> = if path.ends_with(".json") {
        serde_json::from_str(text).map_err(|error| error.to_string())
    } else {
        serde_yaml::from_str(text).map_err(|error| error.to_string())
    };
    let doc = match parsed {
        Ok(doc) => doc,
        Err(reason) => return vec![wrong(1, format!("It cannot be read: {reason}"))],
    };
    // A file with the word in its name may be the settings of a generator.
    if doc.get("openapi").is_none() && doc.get("swagger").is_none() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut names: HashMap<&str, String> = HashMap::new();
    let paths = doc.get("paths").and_then(Value::as_object);
    for (route, item) in paths.into_iter().flatten() {
        let at = line_of_key(text, route);
        let item = resolve(&doc, item);
        let shared = parameters(&doc, item);
        for method in METHODS {
            let Some(operation) = item.get(method) else {
                continue;
            };
            let label = format!("{} {route}", method.to_uppercase());
            if let Some(id) = operation.get("operationId").and_then(Value::as_str) {
                if let Some(other) = names.insert(id, label.clone()) {
                    found.push(wrong(
                        at,
                        format!("{label} and {other} have the same operationId, `{id}`."),
                    ));
                }
            }
            let mut declared = shared.clone();
            declared.extend(parameters(&doc, operation));
            let written = in_braces(route);
            for name in written.difference(&declared) {
                found.push(wrong(
                    at,
                    format!("{label} does not declare `{name}`, which is in its path."),
                ));
            }
            for name in declared.difference(&written) {
                found.push(wrong(
                    at,
                    format!("{label} declares `{name}` in the path, where it is not."),
                ));
            }
            let answers = operation.get("responses").and_then(Value::as_object);
            let good = answers.is_some_and(|answers| {
                answers
                    .keys()
                    .any(|code| code.starts_with(['2', '3']) || code == "default" || code == "101")
            });
            if !good {
                found.push(careful(
                    at,
                    format!("{label} does not say what it answers when it works."),
                ));
            }
        }
    }
    let mut links = BTreeSet::new();
    collect_links(&doc, &mut links);
    for link in links {
        if let Some(inside) = link.strip_prefix('#') {
            if doc
                .pointer(&inside.replace("%7B", "{").replace("%7D", "}"))
                .is_none()
            {
                found.push(wrong(
                    line_of(text, link),
                    format!("`{link}` leads nowhere."),
                ));
            }
        }
    }
    found
}

/// The line where a key is written, with or without quotes. `/carts` is not the line of `/carts/{id}`.
fn line_of_key(text: &str, key: &str) -> usize {
    text.lines()
        .position(|line| {
            let line = line.trim_start().trim_start_matches(['"', '\'']);
            let after = line.strip_prefix(key);
            after.is_some_and(|rest| rest.trim_start_matches(['"', '\'']).starts_with(':'))
        })
        .map_or(1, |index| index + 1)
}

fn resolve<'a>(doc: &'a Value, value: &'a Value) -> &'a Value {
    value
        .get("$ref")
        .and_then(Value::as_str)
        .and_then(|link| link.strip_prefix('#'))
        .and_then(|inside| doc.pointer(inside))
        .unwrap_or(value)
}

/// The names of the parameters that stand in the path.
fn parameters(doc: &Value, holder: &Value) -> BTreeSet<String> {
    let list = holder.get("parameters").and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .map(|parameter| resolve(doc, parameter))
        .filter(|parameter| parameter.get("in").and_then(Value::as_str) == Some("path"))
        .filter_map(|parameter| parameter.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

fn in_braces(route: &str) -> BTreeSet<String> {
    route
        .split('{')
        .skip(1)
        .filter_map(|rest| rest.split_once('}'))
        .map(|(name, _)| name.to_string())
        .collect()
}

fn collect_links<'a>(value: &'a Value, links: &mut BTreeSet<&'a str>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                match inner {
                    Value::String(link) if key == "$ref" => {
                        links.insert(link);
                    }
                    _ => collect_links(inner, links),
                }
            }
        }
        Value::Array(list) => list.iter().for_each(|inner| collect_links(inner, links)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(path: &str, text: &str) -> Vec<(usize, String)> {
        run(path, text)
            .into_iter()
            .map(|found| (found.line, found.message))
            .collect()
    }

    #[test]
    fn it_finds_what_a_client_would_trip_on() {
        let text = "openapi: 3.1.0\npaths:\n  /carts/{id}:\n    get:\n      operationId: cart\n      responses:\n        '200':\n          $ref: '#/components/responses/Cart'\n  /carts:\n    post:\n      operationId: cart\n      responses:\n        '400': {description: no}\n";
        assert_eq!(
            messages("docs/openapi.yaml", text),
            [
                (
                    9,
                    "POST /carts does not say what it answers when it works.".to_string()
                ),
                (
                    3,
                    "GET /carts/{id} and POST /carts have the same operationId, `cart`."
                        .to_string()
                ),
                (
                    3,
                    "GET /carts/{id} does not declare `id`, which is in its path.".to_string()
                ),
                (
                    8,
                    "`#/components/responses/Cart` leads nowhere.".to_string()
                ),
            ]
        );
    }

    #[test]
    fn a_good_document_and_the_settings_of_a_generator_are_silent() {
        let good = r##"{"openapi":"3.1.0","paths":{"/a/{id}":{"parameters":[{"$ref":"#/components/parameters/Id"}],"get":{"operationId":"a","responses":{"204":{"description":"ok"}}}}},"components":{"parameters":{"Id":{"name":"id","in":"path","required":true}}}}"##;
        assert!(messages("openapi.json", good).is_empty());
        assert!(messages("openapi.config.json", r#"{"input":"x"}"#).is_empty());
        assert!(reads("api/swagger.yml") && !reads("src/openapi.rs"));
    }
}
