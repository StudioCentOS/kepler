//! Dockerfiles and compose files: what is open to others, and what changes by itself from one build to
//! the next.

use std::collections::BTreeSet;

use serde_yaml::Value;

use super::{careful, line_of, wrong, Found};

fn is_compose(name: &str) -> bool {
    (name.starts_with("compose") || name.starts_with("docker-compose"))
        && (name.ends_with(".yml") || name.ends_with(".yaml"))
}

fn is_dockerfile(name: &str) -> bool {
    name == "dockerfile" || name.starts_with("dockerfile.") || name.ends_with(".dockerfile")
}

fn name_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_lowercase()
}

pub fn reads(path: &str) -> bool {
    let name = name_of(path);
    is_compose(&name) || is_dockerfile(&name)
}

pub fn run(path: &str, text: &str) -> Vec<Found> {
    if is_compose(&name_of(path)) {
        compose(text)
    } else {
        dockerfile(text)
    }
}

/// An image with no version, or with the one that moves.
fn moves(image: &str) -> bool {
    if image.contains('@') || image.contains('$') {
        return false;
    }
    let name = image.rsplit('/').next().unwrap_or(image);
    name.split_once(':').is_none_or(|(_, tag)| tag == "latest")
}

/// A name that says secret, with a value that is written there and not taken from elsewhere.
fn is_secret(name: &str, value: &str) -> bool {
    let name = name.to_uppercase();
    let value = value.trim().trim_matches(['"', '\'']);
    let says = ["PASSWORD", "SECRET", "TOKEN", "API_KEY", "PRIVATE_KEY"];
    says.iter().any(|word| name.contains(word))
        && !name.ends_with("_FILE")
        && value.len() >= 8
        && !value.contains('$')
        && !value.starts_with('/')
}

fn dockerfile(text: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut stages = BTreeSet::new();
    let mut last = (1, String::new());
    let mut user: Option<String> = None;
    for (line, instruction) in instructions(text) {
        let (word, rest) = instruction
            .split_once(char::is_whitespace)
            .unwrap_or((&instruction, ""));
        let rest = rest.trim();
        match word.to_uppercase().as_str() {
            "FROM" => {
                let mut parts = rest
                    .split_whitespace()
                    .filter(|part| !part.starts_with("--"));
                let image = parts.next().unwrap_or("").to_string();
                if image != "scratch" && !stages.contains(&image.to_lowercase()) && moves(&image) {
                    found.push(careful(
                        line,
                        format!("`{image}` has no fixed version: the next build may start from another one."),
                    ));
                }
                if parts
                    .next()
                    .is_some_and(|word| word.eq_ignore_ascii_case("as"))
                {
                    stages.insert(parts.next().unwrap_or("").to_lowercase());
                }
                last = (line, image);
                user = None;
            }
            "USER" => user = Some(rest.to_string()),
            "ENV" | "ARG" => {
                for (name, value) in pairs(rest) {
                    if is_secret(&name, &value) {
                        found.push(wrong(line, format!("`{name}` is written in the image: whoever has the image can read it.")));
                    }
                }
            }
            "RUN" if rest.contains("apt-get update") && !rest.contains("install") => {
                found.push(careful(line, "The package list is read in a step of its own, so it stays old when a later step changes."));
            }
            _ => {}
        }
    }
    let root = user.as_deref().is_none_or(|name| {
        let name = name.split(':').next().unwrap_or(name);
        name == "root" || name == "0"
    });
    // An image that names its own user, as the distroless ones do, says so in its tag.
    if root && !last.1.contains("nonroot") && !last.1.is_empty() {
        found.push(careful(
            last.0,
            "The program runs as root in the container: no USER after the last FROM.",
        ));
    }
    found
}

/// The instructions with their first line. A backslash joins lines, a comment between them counts for
/// nothing.
fn instructions(text: &str) -> Vec<(usize, String)> {
    let mut all: Vec<(usize, String)> = Vec::new();
    let mut open = false;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let goes_on = line.ends_with('\\');
        let line = line.trim_end_matches('\\').trim();
        match all.last_mut().filter(|_| open) {
            Some((_, whole)) => {
                whole.push(' ');
                whole.push_str(line);
            }
            None => all.push((index + 1, line.to_string())),
        }
        open = goes_on;
    }
    all
}

/// `A=1 B=2`, or the old `A 1`.
fn pairs(rest: &str) -> Vec<(String, String)> {
    let first = rest.split_whitespace().next().unwrap_or("");
    if !first.contains('=') {
        let (name, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        return vec![(name.to_string(), value.trim().to_string())];
    }
    rest.split_whitespace()
        .filter_map(|part| part.split_once('='))
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

const STORES: [&str; 7] = [
    "postgres",
    "mysql",
    "mariadb",
    "redis",
    "mongo",
    "elasticsearch",
    "valkey",
];

fn compose(text: &str) -> Vec<Found> {
    let doc: Value = match serde_yaml::from_str(text) {
        Ok(doc) => doc,
        Err(error) => {
            let line = error.location().map_or(1, |at| at.line());
            return vec![wrong(line, format!("It cannot be read: {error}"))];
        }
    };
    let Some(services) = doc.get("services").and_then(Value::as_mapping) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (name, service) in services {
        let Some(name) = name.as_str() else { continue };
        let at = line_of(text, &format!("  {name}:"));
        let image = service.get("image").and_then(Value::as_str).unwrap_or("");
        if !image.is_empty() && service.get("build").is_none() && moves(image) {
            found.push(careful(
                at,
                format!("{name}: `{image}` has no fixed version, so it changes by itself."),
            ));
        }
        if service.get("privileged").and_then(Value::as_bool) == Some(true) {
            found.push(wrong(
                at,
                format!("{name} is privileged: it can do on the machine what root can."),
            ));
        }
        for volume in strings(service.get("volumes")) {
            if volume.contains("docker.sock") {
                found.push(wrong(
                    at,
                    format!("{name} gets the socket of Docker, and with it the whole machine."),
                ));
            }
        }
        if STORES.iter().any(|store| image.contains(store)) {
            for port in strings(service.get("ports")) {
                // Two parts are a port of every address, three start with the address.
                if port.split(':').count() == 2 && !port.starts_with('$') {
                    found.push(wrong(at, format!("{name} is a database open on every address of the machine (`{port}`). `127.0.0.1:{port}` keeps it here.")));
                }
            }
        }
        for (key, value) in environment(service.get("environment")) {
            if is_secret(&key, &value) {
                found.push(careful(
                    at,
                    format!("{name}: the value of `{key}` is written in the file."),
                ));
            }
        }
        for other in depends_on(service.get("depends_on")) {
            if !services.contains_key(other.as_str()) {
                found.push(wrong(
                    at,
                    format!("{name} waits for `{other}`, which is not a service of this file."),
                ));
            }
        }
    }
    found
}

fn strings(value: Option<&Value>) -> Vec<String> {
    let list = value.and_then(Value::as_sequence);
    list.into_iter()
        .flatten()
        .filter_map(|item| {
            let source = item.get("source").and_then(Value::as_str);
            item.as_str().or(source).map(str::to_string)
        })
        .collect()
}

fn environment(value: Option<&Value>) -> Vec<(String, String)> {
    match value {
        Some(Value::Mapping(map)) => map
            .iter()
            .filter_map(|(key, value)| {
                Some((key.as_str()?.to_string(), value.as_str()?.to_string()))
            })
            .collect(),
        list => strings(list)
            .iter()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
    }
}

fn depends_on(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Mapping(map)) => map
            .keys()
            .filter_map(|key| key.as_str().map(str::to_string))
            .collect(),
        list => strings(list),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(path: &str, text: &str) -> Vec<usize> {
        run(path, text).iter().map(|found| found.line).collect()
    }

    #[test]
    fn a_dockerfile_is_read_by_stage() {
        let text = "FROM node AS build\nRUN apt-get update\nRUN apt-get update \\\n  && apt-get install -y git\nFROM build\nENV DB_PASSWORD=correct-horse\nUSER root\n";
        assert_eq!(lines("Dockerfile", text), [1, 2, 6, 5]);
        let good = "ARG V=22\nFROM node:${V} AS build\nFROM gcr.io/distroless/cc-debian12:nonroot\nENV TOKEN_FILE=/run/secrets/token\n";
        assert!(lines("deploy/Dockerfile.api", good).is_empty());
    }

    #[test]
    fn a_compose_file_says_what_is_open() {
        let text = "services:\n  db:\n    image: postgres:17\n    ports: ['5432:5432']\n    environment:\n      POSTGRES_PASSWORD: correct-horse\n  api:\n    image: shop/api\n    privileged: true\n    depends_on: [db, cache]\n    volumes: ['/var/run/docker.sock:/var/run/docker.sock']\n";
        assert_eq!(lines("docker-compose.yml", text), [2, 2, 7, 7, 7, 7]);
        let good = "services:\n  db:\n    image: postgres:17\n    ports: ['127.0.0.1:5432:5432']\n    environment:\n      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD}\n  api:\n    build: .\n    depends_on:\n      db: {condition: service_healthy}\n";
        assert!(lines("compose.yaml", good).is_empty());
        assert_eq!(lines("compose.yaml", "services:\n  a: [\n").len(), 1);
    }
}
