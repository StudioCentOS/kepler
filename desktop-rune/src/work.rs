//! The agents of Kepler, told as the page of today tells them (`agentStatus.ts` and `agentsNow.ts`): one that waits
//! for the person, one that works, one that has just finished. The terminals that herdr keeps are left out: Kepler is
//! going to stand without it.

use crate::agents::Attention;
use crate::service::{Card, Project, Run, Terminal, Work};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DONE_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const DONE_SHOWN: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub state: Attention,
    pub title: String,
    pub place: String,
}

/// What a card says of the agent on it.
fn of_card(card: &Card) -> Option<(Attention, String)> {
    let filled = |value: &Option<String>| value.as_deref().is_some_and(|v| !v.is_empty());
    let taken = filled(&card.control_plane_task_id)
        || filled(&card.assignee_agent_id)
        || filled(&card.worker_name)
        || !card.linked_run_ids.is_empty();
    // A person moved this card, or a roadmap brought it in: no agent is on it. It still needs the person when it asks,
    // and what waits for the check of an agent does not ask.
    let asks = card.status == "blocked" && card.blocked_by.as_deref() != Some("worker");
    if !taken && !asks {
        return None;
    }
    match card.status.as_str() {
        "in_progress" => Some((Attention::Working, card.title.clone())),
        "in_review" => Some((Attention::NeedsYou, format!("Review: {}", card.title))),
        "blocked" => Some((Attention::NeedsYou, format!("Blocked: {}", card.title))),
        "done" => Some((Attention::Done, card.title.clone())),
        _ => None,
    }
}

fn of_run(run: &Run) -> Option<(Attention, String)> {
    match run.status.as_str() {
        "running" => Some((Attention::Working, run.summary.clone())),
        "awaiting_approval" => Some((Attention::NeedsYou, format!("Approval: {}", run.summary))),
        _ => None,
    }
}

/// Every agent worth a line, the newest first. Work of no project is not listed.
pub fn rows(work: &Work, now: SystemTime) -> Vec<Row> {
    let named = |id: Option<&str>| work.projects.iter().find(|p| Some(p.id.as_str()) == id);
    let line = |key: String, (state, title): (Attention, String), who: &str, project: &Project| {
        let title = title.trim();
        Row {
            key,
            state,
            title: if title.is_empty() { who } else { title }.to_string(),
            place: format!("{who}, {}", project.name),
        }
    };
    let cards = work.tasks.iter().filter_map(|card| {
        let (found, project) = (of_card(card)?, named(Some(&card.project_id))?);
        // "auto" says how the worker was chosen, not who it is.
        let worker = card.worker_name.as_deref();
        let who = work
            .verticals
            .iter()
            .find(|v| Some(&v.id) == card.vertical_id.as_ref())
            .map(|v| v.name.as_str())
            .or(worker.filter(|w| !w.is_empty() && *w != "auto"))
            .unwrap_or(&card.key);
        Some((
            card.updated_at.as_str(),
            line(card.id.clone(), found, who, project),
        ))
    });
    let runs = work.runs.iter().filter_map(|run| {
        let (found, project) = (of_run(run)?, named(run.project_id.as_deref())?);
        // A run that a card already shows is one agent, not two.
        if work
            .tasks
            .iter()
            .any(|t| t.linked_run_ids.contains(&run.id))
        {
            return None;
        }
        let who = work.agents.iter().find(|a| a.id == run.agent_id);
        let who = who.map_or("Orchestrator", |a| a.name.as_str());
        let at = run.events.last().map_or(&run.started_at, |e| &e.timestamp);
        Some((
            at.as_str(),
            line(format!("run:{}", run.id), found, who, project),
        ))
    });
    let mut all: Vec<(&str, Row)> = cards.chain(runs).collect();
    all.sort_by(|a, b| b.0.cmp(a.0));
    let since = written(now - DONE_FOR);
    let mut done = 0;
    all.retain(|(at, row)| {
        if row.state != Attention::Done {
            return true;
        }
        done += 1;
        done <= DONE_SHOWN && *at > since.as_str()
    });
    all.into_iter().map(|(_, row)| row).collect()
}

/// A moment as the service writes it, to the second: two of them compare as words.
fn written(when: SystemTime) -> String {
    let seconds = when
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (days, rest) = (seconds / 86400, seconds % 86400);
    // The days of a year that starts in March: the leap day comes last.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
}

/// The machine a terminal is on; empty for this one.
fn machine(terminal: &Terminal) -> &str {
    terminal.id.rsplit_once('/').map_or("", |(name, _)| name)
}

/// The project that lives where this terminal is: the same machine, and its folder or one inside it.
fn project_of<'a>(terminal: &Terminal, projects: &'a [Project]) -> Option<&'a Project> {
    let at = terminal.folder.as_deref().filter(|f| !f.is_empty())?;
    let home = |p: &'a Project| p.home_folder.as_deref().unwrap_or("").trim_end_matches('/');
    projects
        .iter()
        .filter(|p| p.home_machine.as_deref().unwrap_or("") == machine(terminal))
        .filter(|p| {
            let inside = at.strip_prefix(home(p));
            !home(p).is_empty() && inside.is_some_and(|r| r.is_empty() || r.starts_with('/'))
        })
        // The nearest folder wins, when one project lives inside another.
        .max_by_key(|p| home(p).len())
}

/// Its name, or the place it is in, and then where that is.
pub fn names(terminal: &Terminal, projects: &[Project]) -> (String, String) {
    let folder = terminal.folder.as_deref().unwrap_or("");
    let folder = folder
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or("");
    let place = terminal.place.as_deref().unwrap_or("");
    let place = place.split(" / ").next().unwrap_or("");
    let title = [terminal.name.as_deref().unwrap_or(""), place, folder]
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or(&terminal.id);
    let folder = if folder == title { "" } else { folder };
    let project = project_of(terminal, projects).map_or(folder, |p| p.name.as_str());
    let place: Vec<&str> = [project, machine(terminal)]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    let place = if place.is_empty() {
        terminal.id.clone()
    } else {
        place.join(" · ")
    };
    (title.to_string(), place)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn work(tasks: Value, runs: Value) -> Work {
        serde_json::from_value(json!({
            "projects": [{ "id": "p", "name": "Shop", "status": "active" }],
            "tasks": tasks, "runs": runs,
            "agents": [{ "id": "a", "name": "Tester" }],
            "verticals": [{ "id": "v", "name": "Web" }],
        }))
        .unwrap()
    }

    /// 2026-01-02T12:00:00Z.
    fn noon() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_767_355_200)
    }

    fn card(id: &str, status: &str, more: Value) -> Value {
        let mut card = json!({ "id": id, "key": id, "title": id, "projectId": "p", "status": status,
            "updatedAt": "2026-01-02T11:00:00.5Z", "linkedRunIds": [], "verticalId": null });
        let more = more.as_object().cloned().unwrap_or_default();
        card.as_object_mut().unwrap().extend(more);
        card
    }

    #[test]
    fn a_card_is_an_agent_only_when_one_took_it_or_when_it_asks() {
        let cards = json!([
            card("roadmap", "in_progress", json!({})),
            card("closed", "done", json!({})),
            card("queued", "todo", json!({ "workerName": "x" })),
            card("elsewhere", "blocked", json!({ "projectId": "gone" })),
            card("stuck", "blocked", json!({})),
            card("checked", "blocked", json!({ "blockedBy": "worker" })),
            card("moved", "in_review", json!({})),
            card(
                "taken",
                "in_progress",
                json!({ "controlPlaneTaskId": "x", "verticalId": "v" })
            ),
            card("given", "in_progress", json!({ "workerName": "auto" })),
        ]);
        let told: Vec<_> = rows(&work(cards, json!([])), noon())
            .into_iter()
            .map(|r| (r.title, r.place, r.state))
            .collect();
        let line = |a: &str, b: &str, c| (a.to_string(), b.to_string(), c);
        assert_eq!(
            told,
            [
                line("Blocked: stuck", "stuck, Shop", Attention::NeedsYou),
                line("taken", "Web, Shop", Attention::Working),
                line("given", "given, Shop", Attention::Working),
            ]
        );
    }

    #[test]
    fn a_run_on_a_card_is_told_once() {
        let run = |id: &str, status: &str| {
            json!({ "id": id, "projectId": "p", "agentId": "a", "status": status, "summary": "",
                "startedAt": "2026-01-02T10:00:00Z", "events": [] })
        };
        let cards = json!([card("c", "in_progress", json!({ "linkedRunIds": ["r1"] }))]);
        let runs = json!([
            run("r1", "running"),
            run("r2", "running"),
            run("r3", "failed")
        ]);
        let keys: Vec<_> = rows(&work(cards, runs), noon())
            .into_iter()
            .map(|r| (r.key, r.title))
            .collect();
        let line = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(keys, [line("c", "c"), line("run:r2", "Tester")]);
    }

    #[test]
    fn only_the_last_six_finished_in_a_day_are_shown() {
        let mut cards: Vec<Value> = (0..8)
            .map(|n| {
                let at = format!("2026-01-02T0{n}:00:00Z");
                card(
                    &format!("d{n}"),
                    "done",
                    json!({ "workerName": "x", "updatedAt": at }),
                )
            })
            .collect();
        let old = json!({ "workerName": "x", "updatedAt": "2026-01-01T11:59:00Z" });
        assert!(
            rows(
                &work(json!([card("old", "done", old.clone())]), json!([])),
                noon()
            )
            .is_empty()
        );
        cards.push(card("old", "done", old));
        let keys: Vec<_> = rows(&work(json!(cards), json!([])), noon())
            .into_iter()
            .map(|r| r.key)
            .collect();
        assert_eq!(keys, ["d7", "d6", "d5", "d4", "d3", "d2"]);
    }

    #[test]
    fn a_moment_is_written_as_the_service_writes_it() {
        assert_eq!(written(noon()), "2026-01-02T12:00:00");
        let leap = UNIX_EPOCH + Duration::from_secs(1_709_164_799);
        assert_eq!(written(leap), "2024-02-28T23:59:59");
        assert_eq!(
            written(leap + Duration::from_secs(1)),
            "2024-02-29T00:00:00"
        );
    }

    fn terminal(id: &str, name: &str, place: &str, folder: &str) -> Terminal {
        let some = |v: &str| Some(v.to_string());
        Terminal {
            id: id.into(),
            name: some(name),
            place: some(place),
            folder: some(folder),
            status: None,
        }
    }

    #[test]
    fn a_terminal_is_called_as_on_the_page_of_today() {
        let told = |t: &Terminal| names(t, &[]);
        let named = terminal("far/t9", "prices", "shop / 1", "/home/me/shop");
        assert_eq!(told(&named), ("prices".into(), "shop · far".into()));
        let placed = terminal("t9", "", "shop / 1", "/home/me/shop");
        assert_eq!(told(&placed), ("shop".into(), "t9".into()));
        assert_eq!(
            told(&terminal("t9", "", "", "/")),
            ("t9".into(), "t9".into())
        );
    }

    #[test]
    fn a_terminal_belongs_to_the_project_of_its_folder_on_its_machine() {
        let project = |name: &str, machine: &str, folder: &str| Project {
            id: name.into(),
            name: name.into(),
            status: "active".into(),
            home_machine: Some(machine.into()).filter(|m: &String| !m.is_empty()),
            home_folder: Some(folder.into()),
        };
        let all = [
            project("far", "server", "/work/shop"),
            project("here", "", "/work/shop"),
            project("inner", "server", "/work/shop/site/"),
            project("none", "", ""),
        ];
        let of = |id: &str, folder: &str| {
            project_of(&terminal(id, "", "", folder), &all).map(|p| p.name.clone())
        };
        assert_eq!(of("server/t1", "/work/shop").as_deref(), Some("far"));
        assert_eq!(of("t1", "/work/shop/api").as_deref(), Some("here"));
        assert_eq!(of("server/t1", "/work/shop/site").as_deref(), Some("inner"));
        assert_eq!(of("server/t1", "/work/shopping"), None);
        assert_eq!(of("other/t1", "/work/shop"), None);
        assert_eq!(of("t1", ""), None);
    }
}
