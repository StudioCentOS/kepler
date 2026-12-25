//! `kepler` against a running control plane: the same API, the same session rules and the same
//! redaction as `kepler-mcp`, from a shell. An agent that can run a command can use Kepler, and
//! every check can be scripted without a browser or a screen.
//!
//! Output is JSON on stdout unless a command says otherwise. Logs and errors go to stderr, and a
//! failed call exits with 1. A credential is never printed.

use std::io::{Read, Write};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use kepler_mcp::catalog::Tool;
use kepler_mcp::client::{check_base_url, Call, DEFAULT_URL};
use kepler_mcp::{Client, Config, Server};
use serde_json::{json, Map, Value};

pub const USAGE: &str = "\
Against a running control plane (after `kepler login`, or with KEPLER_API_URL and KEPLER_API_TOKEN set):
\tkepler whoami
\tkepler projects [--json]
\tkepler team <project>
\tkepler brain <project>
\tkepler ask <project> <message...> [--model <id>] [--json]    the Orchestrator answers; a plan is shown, never started
\tkepler do <project> <message...> [--model <id>]     hands the work to the chat of the project, where Claude Code does it; it goes on by itself
\tkepler tools [filter]                          one tool per operation of the contract
\tkepler call <tool> [<json>|-]                  run a tool with JSON arguments
\tkepler get|post|put|patch|delete <path> [<json>|-]    any /api/v1 path
\tkepler login [--url <address>] [--email <address>]    once: asks for what is missing, keeps the session
\tkepler logout                                  forgets the saved session

<project> is a name or an id. Put the token in the environment from a secret store; never on a command line.
";

/// Which `kepler` words belong here and not to the local agent commands.
pub fn is_remote(word: &str) -> bool {
    matches!(
        word,
        "whoami"
            | "projects"
            | "team"
            | "brain"
            | "ask"
            | "do"
            | "tools"
            | "call"
            | "get"
            | "post"
            | "put"
            | "patch"
            | "delete"
            | "login"
            | "logout"
    )
}

pub async fn run(args: &[String]) -> Result<()> {
    let Some((command, rest)) = args.split_first() else {
        print!("{USAGE}");
        return Ok(());
    };
    if command == "login" {
        return login(rest).await;
    }
    if command == "logout" {
        return logout();
    }
    apply_profile();
    let config =
        Config::from_env().map_err(|e| anyhow!("{e:#}\nrun `kepler login` once to sign in"))?;
    let server = Server::new(Client::new(config.clone())?)?;
    match command.as_str() {
        "whoami" => print_value(&request(&server, "GET", "/api/v1/auth/me", None).await?),
        "projects" => {
            let projects = request(&server, "GET", "/api/v1/projects", None).await?;
            if rest.iter().any(|a| a == "--json") {
                return print_value(&projects);
            }
            for project in list(&projects) {
                println!(
                    "{}\t{}\t{}",
                    text(project, "name"),
                    text(project, "id"),
                    text(project, "status")
                );
            }
            Ok(())
        }
        "team" | "brain" => {
            let project = project_id(&server, rest.first().map(String::as_str)).await?;
            let leaf = if command == "team" {
                "team"
            } else {
                "brain-notes"
            };
            print_value(
                &request(
                    &server,
                    "GET",
                    &format!("/api/v1/projects/{project}/{leaf}"),
                    None,
                )
                .await?,
            )
        }
        "ask" => ask(&server, Client::new(config)?, rest).await,
        "do" => hand_over(&server, Client::new(config)?, rest).await,
        "tools" => {
            let filter = rest.first().map(|f| f.to_lowercase());
            for tool in server.tools() {
                if filter
                    .as_ref()
                    .is_none_or(|f| tool.name.to_lowercase().contains(f))
                {
                    println!("{}\t{}", tool.name, first_line(&tool.description));
                }
            }
            Ok(())
        }
        "call" => {
            let name = rest
                .first()
                .ok_or_else(|| anyhow!("call needs a tool name; see `kepler tools`"))?;
            let tool = find_tool(&server, name)?;
            let args = match json_argument(rest.get(1))? {
                Some(Value::Object(map)) => map,
                Some(_) => bail!("the arguments must be a JSON object"),
                None => Map::new(),
            };
            print_result(server.call(tool, &args).await)
        }
        "get" | "post" | "put" | "patch" | "delete" => {
            let path = rest
                .first()
                .ok_or_else(|| anyhow!("{command} needs a path such as /api/v1/projects"))?;
            let body = json_argument(rest.get(1))?;
            print_value(&request(&server, &command.to_uppercase(), path, body).await?)
        }
        other => bail!("unknown command {other}"),
    }
}

/// One `kepler_request`, returned as the parsed JSON the API answered.
async fn request(server: &Server, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
    let tool = find_tool(server, "kepler_request")?;
    let mut args = Map::new();
    args.insert("method".into(), json!(method));
    args.insert("path".into(), json!(path));
    if let Some(body) = body {
        args.insert("body".into(), body);
    }
    let answer = result_text(server.call(tool, &args).await)?;
    Ok(serde_json::from_str(&answer).unwrap_or(Value::String(answer)))
}

fn find_tool<'a>(server: &'a Server, name: &str) -> Result<&'a Tool> {
    let wanted = name.strip_prefix("kepler_").unwrap_or(name);
    server
        .tools()
        .iter()
        .find(|tool| tool.name.strip_prefix("kepler_").unwrap_or(&tool.name) == wanted)
        .ok_or_else(|| anyhow!("no tool called {name}; see `kepler tools`"))
}

/// The text of an MCP tool result, or an error carrying it when the call failed.
fn result_text(result: Value) -> Result<String> {
    let text = result
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        bail!("{text}");
    }
    Ok(text)
}

fn print_result(result: Value) -> Result<()> {
    let text = result_text(result)?;
    match serde_json::from_str::<Value>(&text) {
        Ok(value) => print_value(&value),
        Err(_) => {
            println!("{text}");
            Ok(())
        }
    }
}

fn print_value(value: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

/// `-` reads the JSON from stdin, so a long body never sits on a command line.
fn json_argument(raw: Option<&String>) -> Result<Option<Value>> {
    let Some(raw) = raw else { return Ok(None) };
    let text = if raw == "-" {
        let mut buffer = String::new();
        std::io::stdin().read_to_string(&mut buffer)?;
        buffer
    } else {
        raw.clone()
    };
    serde_json::from_str(&text)
        .map(Some)
        .context("the arguments are not valid JSON")
}

fn list(value: &Value) -> Vec<&Value> {
    value
        .as_array()
        .or_else(|| {
            ["items", "agents", "projects"]
                .iter()
                .find_map(|key| value.get(*key).and_then(Value::as_array))
        })
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

/// A project given by id, or by name when no id matches.
pub fn pick_project<'a>(projects: &[&'a Value], wanted: &str) -> Result<&'a Value> {
    if let Some(found) = projects.iter().find(|p| text(p, "id") == wanted) {
        return Ok(found);
    }
    let matches: Vec<_> = projects
        .iter()
        .filter(|p| text(p, "name").eq_ignore_ascii_case(wanted))
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("no project called {wanted}; `kepler projects` lists them"),
        _ => bail!("more than one project is called {wanted}; use its id"),
    }
}

async fn project_id(server: &Server, wanted: Option<&str>) -> Result<String> {
    let wanted = wanted.ok_or_else(|| anyhow!("name a project (a name or an id)"))?;
    let projects = request(server, "GET", "/api/v1/projects", None).await?;
    let all = list(&projects);
    Ok(text(pick_project(&all, wanted)?, "id").to_string())
}

/// The events of an SSE body: `(kind, data)` in order.
pub fn parse_sse(body: &str) -> Vec<(String, Value)> {
    body.replace("\r\n", "\n")
        .split("\n\n")
        .filter_map(|block| {
            let mut kind = String::from("message");
            let mut data = Vec::new();
            for line in block.lines() {
                if let Some(rest) = line.strip_prefix("event:") {
                    kind = rest.trim().to_string();
                } else if let Some(rest) = line.strip_prefix("data:") {
                    data.push(rest.strip_prefix(' ').unwrap_or(rest));
                }
            }
            (!data.is_empty()).then(|| {
                let joined = data.join("\n");
                (
                    kind,
                    serde_json::from_str(&joined).unwrap_or(Value::String(joined)),
                )
            })
        })
        .collect()
}

async fn ask(server: &Server, client: Client, args: &[String]) -> Result<()> {
    let as_json = args.iter().any(|a| a == "--json");
    let model = args
        .iter()
        .position(|a| a == "--model")
        .and_then(|at| args.get(at + 1));
    let mut skip = false;
    let words: Vec<&String> = args
        .iter()
        .filter(|a| {
            if std::mem::take(&mut skip) {
                return false;
            }
            skip = *a == "--model";
            *a != "--json" && *a != "--model"
        })
        .collect();
    let (project, message) = match words.split_first() {
        Some((project, message)) if !message.is_empty() => (project.as_str(), message),
        _ => bail!("usage: kepler ask <project> <message...>"),
    };
    let project = project_id(server, Some(project)).await?;
    let agents = request(server, "GET", "/api/v1/agents", None).await?;
    let orchestrator = list(&agents)
        .into_iter()
        .find(|a| text(a, "name").eq_ignore_ascii_case("Orchestrator"))
        .map(|a| text(a, "id").to_string())
        .ok_or_else(|| anyhow!("this organization has no agent called Orchestrator"))?;
    let mut body = json!({"content": message.iter().map(|w| w.as_str()).collect::<Vec<_>>().join(" "), "project_id": project});
    if let Some(model) = model {
        body["model"] = json!(model);
    }
    let reply = client
        .call(&Call {
            method: reqwest::Method::POST,
            segments: ["api", "v1", "agents", orchestrator.as_str(), "messages"]
                .map(String::from)
                .to_vec(),
            query: Vec::new(),
            body: Some(&body),
            stream_for: Some(client.config().timeout.max(Duration::from_secs(180))),
            last_event_id: None,
        })
        .await?;
    if !reply.ok {
        bail!(
            "HTTP {}: {}",
            reply.status,
            kepler_mcp::client::clip(&reply.body, 600)
        );
    }
    let events = parse_sse(&reply.body);
    if as_json {
        return print_value(&Value::Array(
            events
                .iter()
                .map(|(kind, data)| json!({"event": kind, "data": data}))
                .collect(),
        ));
    }
    let mut answer = String::new();
    for (kind, data) in &events {
        match kind.as_str() {
            "token" => answer.push_str(text(data, "text")),
            "error" => bail!("the Orchestrator failed: {}", text(data, "message")),
            _ => {}
        }
    }
    println!("{}", answer.trim());
    for (kind, data) in events
        .iter()
        .filter(|(kind, _)| kind == "plan" || kind == "dispatch")
    {
        println!("\n[{kind}] {data}");
    }
    if !events.iter().any(|(kind, _)| kind == "done") {
        eprintln!("kepler: the stream ended without a done event; the answer may be cut");
    }
    Ok(())
}

/// How long to wait for the chat to say that the work began.
const BEGINS: Duration = Duration::from_secs(8);

/// What the page sends when the owner writes in a project with Claude Code chosen.
fn work_for_the_chat(project: &str, message: &str, model: Option<&str>) -> Value {
    json!({
        "prompt": message,
        "projectId": project,
        "cliId": "claude-code",
        "modelId": model.unwrap_or("claude:sonnet"),
        "direct": true,
    })
}

/// The conversation that a stream opened, or why there is none.
fn conversation_of(events: &[(String, Value)]) -> Result<String> {
    if let Some((_, data)) = events.iter().find(|(kind, _)| kind == "error") {
        bail!("Kepler did not take it: {}", text(data, "error"));
    }
    events
        .iter()
        .find(|(kind, _)| kind == "turn_start")
        .map(|(_, data)| text(data, "sessionId").to_string())
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow!("Kepler did not say that the work began: look in its chat"))
}

/// Unlike `ask`, this gives the work to the conversation the owner sees, and does not wait for its end.
async fn hand_over(server: &Server, client: Client, args: &[String]) -> Result<()> {
    let (mut model, mut words, mut rest) = (None, Vec::new(), args.iter());
    while let Some(word) = rest.next() {
        match word.as_str() {
            "--model" => model = rest.next().map(String::as_str),
            word => words.push(word),
        }
    }
    let (project, message) = match words.split_first() {
        Some((project, message)) if !message.is_empty() => (*project, message.join(" ")),
        _ => bail!("usage: kepler do <project> <message...>"),
    };
    let project = project_id(server, Some(project)).await?;
    let body = work_for_the_chat(&project, &message, model);
    let reply = client
        .call(&Call {
            method: reqwest::Method::POST,
            segments: ["api", "v1", "brain", "stream"].map(String::from).to_vec(),
            query: Vec::new(),
            body: Some(&body),
            stream_for: Some(BEGINS),
            last_event_id: None,
        })
        .await?;
    if !reply.ok {
        bail!(
            "HTTP {}: {}",
            reply.status,
            kepler_mcp::client::clip(&reply.body, 600)
        );
    }
    let conversation = conversation_of(&parse_sse(&reply.body))?;
    println!("Started in Kepler, conversation {conversation}. It goes on by itself.");
    show_in_app(&conversation);
    Ok(())
}

/// Brings the desktop app to the conversation, where there is a screen and the app. The work has begun
/// either way, so a window that does not open is not an error.
fn show_in_app(conversation: &str) {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    if set("WAYLAND_DISPLAY").is_none() && set("DISPLAY").is_none() {
        return;
    }
    // The voice runs with a short PATH: the usual place of the launcher is tried first.
    let local = set("HOME").map(|h| std::path::Path::new(&h).join(".local/bin/kepler-desktop"));
    let program = local
        .filter(|path| path.is_file())
        .unwrap_or_else(|| "kepler-desktop".into());
    let mut command = app_on(&program, conversation);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let _ = command.spawn();
}

/// The launcher asked for one conversation; its output must not hold the pipe of who called us.
fn app_on(program: &std::path::Path, conversation: &str) -> std::process::Command {
    use std::process::Stdio;
    let mut command = std::process::Command::new(program);
    command
        .arg(format!("#chat={conversation}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Where `kepler login` keeps the address and the session, like `gh` does: one file, owner only.
fn profile_path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".config")))?;
    Some(base.join("kepler").join("cli.json"))
}

fn read_profile() -> Option<(String, String)> {
    let value: Value =
        serde_json::from_str(&std::fs::read_to_string(profile_path()?).ok()?).ok()?;
    Some((
        text(&value, "url").to_string(),
        text(&value, "token").to_string(),
    ))
}

fn write_profile(url: &str, token: &str) -> Result<std::path::PathBuf> {
    use std::os::unix::fs::OpenOptionsExt;
    let path = profile_path().ok_or_else(|| anyhow!("no home folder to keep the session in"))?;
    std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
    let temp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&temp);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)?;
    file.write_all(json!({"url": url, "token": token}).to_string().as_bytes())?;
    std::fs::rename(&temp, &path)?;
    Ok(path)
}

/// Fills the environment from the saved session, unless the caller already chose a credential.
fn apply_profile() {
    let chosen = [
        "KEPLER_API_TOKEN",
        "KEPLER_EMAIL",
        "KEPLER_DESKTOP_CREDENTIAL",
    ]
    .iter()
    .any(|name| std::env::var(name).is_ok_and(|v| !v.trim().is_empty()));
    if chosen {
        return;
    }
    if let Some((url, token)) = read_profile().filter(|(_, token)| !token.is_empty()) {
        std::env::set_var("KEPLER_API_TOKEN", token);
        if std::env::var("KEPLER_API_URL").map_or(true, |v| v.trim().is_empty()) {
            std::env::set_var("KEPLER_API_URL", url);
        }
    }
}

/// A line from the terminal, with the typing hidden when it is a password.
fn ask_line(prompt: &str, hidden: bool) -> Result<String> {
    use std::io::IsTerminal;
    let tty = std::io::stdin().is_terminal();
    if tty {
        eprint!("{prompt}");
        std::io::stderr().flush()?;
    }
    let hide = tty
        && hidden
        && std::process::Command::new("stty")
            .arg("-echo")
            .status()
            .is_ok_and(|s| s.success());
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    if hide {
        let _ = std::process::Command::new("stty").arg("echo").status();
        eprintln!();
    }
    read?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

/// `kepler login [--url U] [--email E]`: asks for what is missing, signs in, and keeps the address and
/// the session for every later command. With `--token-file P` it writes only the token to a new file.
/// (A service token would not do: those are for runners.)
async fn login(args: &[String]) -> Result<()> {
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|at| args.get(at + 1))
            .cloned()
    };
    let saved = read_profile();
    let url = match flag("--url")
        .or_else(|| {
            std::env::var("KEPLER_API_URL")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .or_else(|| {
            saved
                .as_ref()
                .map(|(url, _)| url.clone())
                .filter(|u| !u.is_empty())
        }) {
        Some(url) => url,
        None => ask_line(&format!("Kepler address [{DEFAULT_URL}]: "), false).map(|v| {
            if v.trim().is_empty() {
                DEFAULT_URL.to_string()
            } else {
                v.trim().to_string()
            }
        })?,
    };
    let base = check_base_url(&url)?;
    let email = match flag("--email").or_else(|| std::env::var("KEPLER_EMAIL").ok()) {
        Some(email) => email,
        None => ask_line("Email: ", false)?,
    };
    let password = ask_line("Password: ", true)?;
    if password.is_empty() || email.trim().is_empty() {
        bail!("an email and a password are needed");
    }

    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()?;
    let url = |path: &str| base.join(path).map_err(|e| anyhow!("{e}"));
    let signed_in = http
        .post(url("api/v1/auth/login")?)
        .json(&json!({"email": email.trim(), "password": password}))
        .send()
        .await?;
    if !signed_in.status().is_success() {
        bail!(
            "sign-in refused: HTTP {} (wrong email or password?)",
            signed_in.status().as_u16()
        );
    }
    let session = signed_in.json::<Value>().await?;
    let token = session
        .get("token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("sign-in answered without a token"))?;
    if let Some(path) = flag("--token-file") {
        write_new_private(&path, token)?;
        eprintln!("kepler: session token written to {path} (mode 600). Move it into a secret store, then delete the file.");
    } else {
        let path = write_profile(base.as_str().trim_end_matches('/'), token)?;
        eprintln!(
            "kepler: signed in. The session is kept in {} (mode 600); `kepler logout` removes it.",
            path.display()
        );
    }
    Ok(())
}

fn logout() -> Result<()> {
    if let Some(path) = profile_path().filter(|p| p.exists()) {
        std::fs::remove_file(&path)?;
        eprintln!("kepler: the saved session is removed.");
    } else {
        eprintln!("kepler: no saved session.");
    }
    Ok(())
}

fn write_new_private(path: &str, content: &str) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("cannot create {path}: it must not exist yet"))?;
    file.write_all(content.as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_app_is_asked_for_the_conversation_that_began() {
        let command = super::app_on(std::path::Path::new("kepler-desktop"), "stream-1a2b");
        assert_eq!(command.get_program(), "kepler-desktop");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["#chat=stream-1a2b"]
        );
    }

    use super::*;

    #[test]
    fn a_project_is_found_by_id_or_by_name() {
        let a = json!({"id": "1", "name": "OpenVidia"});
        let b = json!({"id": "2", "name": "Kepler"});
        let all = [&a, &b];
        assert_eq!(text(pick_project(&all, "2").unwrap(), "name"), "Kepler");
        assert_eq!(text(pick_project(&all, "openvidia").unwrap(), "id"), "1");
        assert!(pick_project(&all, "nope")
            .unwrap_err()
            .to_string()
            .contains("no project"));
    }

    #[test]
    fn handed_work_goes_to_the_chat_and_a_refusal_is_not_a_start() {
        let body = work_for_the_chat("p", "fix it", None);
        assert_eq!(
            (&body["direct"], &body["modelId"]),
            (&json!(true), &json!("claude:sonnet"))
        );
        let started = parse_sse("event: turn_start\ndata: {\"sessionId\":\"c1\"}\n\nevent: toke");
        assert_eq!(conversation_of(&started).unwrap(), "c1");
        let refused = parse_sse("event: turn_start\ndata: {\"sessionId\":\"c1\"}\n\nevent: error\ndata: {\"error\":\"no folder\"}\n\n");
        assert!(conversation_of(&refused)
            .unwrap_err()
            .to_string()
            .contains("no folder"));
        assert!(conversation_of(&[]).is_err());
    }

    #[test]
    fn a_list_may_be_bare_or_wrapped_in_a_key() {
        assert_eq!(list(&json!([1, 2])).len(), 2);
        assert_eq!(list(&json!({"agents": [1, 2, 3]})).len(), 3);
        assert_eq!(list(&json!({"items": [1]})).len(), 1);
        assert!(list(&json!({"other": [1]})).is_empty());
    }

    #[test]
    fn two_projects_with_one_name_ask_for_an_id() {
        let a = json!({"id": "1", "name": "Same"});
        let b = json!({"id": "2", "name": "same"});
        assert!(pick_project(&[&a, &b], "Same")
            .unwrap_err()
            .to_string()
            .contains("more than one"));
    }

    #[test]
    fn a_stream_is_read_event_by_event() {
        let body = "event: token\ndata: {\"text\":\"Hi \"}\n\nevent: token\ndata: {\"text\":\"there\"}\n\n: keep-alive\n\nevent: done\ndata: {\"turn_id\":\"t\"}\n\n";
        let events = parse_sse(body);
        let kinds: Vec<_> = events.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(kinds, ["token", "token", "done"]);
        assert_eq!(events[1].1["text"], "there");
    }

    #[test]
    fn a_failed_tool_result_becomes_an_error() {
        let failed = json!({"content": [{"type": "text", "text": "HTTP 403"}], "isError": true});
        assert_eq!(result_text(failed).unwrap_err().to_string(), "HTTP 403");
        let fine = json!({"content": [{"type": "text", "text": "{}"}]});
        assert_eq!(result_text(fine).unwrap(), "{}");
    }

    #[test]
    fn only_the_remote_words_are_routed_here() {
        assert!(is_remote("ask") && is_remote("do") && is_remote("get") && is_remote("login"));
        assert!(!is_remote("agents"));
    }

    #[test]
    fn a_saved_session_is_private_and_fills_the_environment() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("kepler-cli-profile-{}", std::process::id()));
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        for name in [
            "KEPLER_API_TOKEN",
            "KEPLER_EMAIL",
            "KEPLER_DESKTOP_CREDENTIAL",
            "KEPLER_API_URL",
        ] {
            std::env::remove_var(name);
        }
        assert!(read_profile().is_none());
        let path = write_profile("https://kepler.example.test", "tok-1").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        write_profile("https://kepler.example.test", "tok-2").unwrap();
        assert_eq!(read_profile().unwrap().1, "tok-2");
        apply_profile();
        assert_eq!(std::env::var("KEPLER_API_TOKEN").unwrap(), "tok-2");
        assert_eq!(
            std::env::var("KEPLER_API_URL").unwrap(),
            "https://kepler.example.test"
        );
        std::env::set_var("KEPLER_API_TOKEN", "chosen");
        apply_profile();
        assert_eq!(std::env::var("KEPLER_API_TOKEN").unwrap(), "chosen");
        std::env::remove_var("KEPLER_API_TOKEN");
        std::env::remove_var("KEPLER_API_URL");
        logout().unwrap();
        assert!(read_profile().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_token_file_is_new_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("kepler-cli-test-{}", std::process::id()));
        let path_text = path.to_str().unwrap();
        write_new_private(path_text, "secret").unwrap();
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(write_new_private(path_text, "again").is_err());
        std::fs::remove_file(&path).unwrap();
    }
}
