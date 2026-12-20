//! What the Orchestrator may change in the app itself, and the names it needs to do it.
//!
//! The model only writes the request. The interface shows it to the owner and, on their click, runs it
//! with their own session and the same calls as the buttons: text read from a project can never act.

use uuid::Uuid;

use crate::state::AppState;

const LISTED: usize = 40;

const ACTIONS: &str = r#"# Changing the app
You can also set up Kepler itself for the owner. When they ask for one of the changes below, write one line per change, exactly `ACTION: ` followed by one JSON object, then say in one sentence what will happen. The owner already authorized the change by asking in chat, so these actions execute directly and no confirmation click is needed; only automations marked human_first wait for the owner. Write an action only when the owner asks for that change. Do not write orders for these changes. Keep a note title under 60 characters with no slash or colon in it, because the Brain reads a slash as a folder. One answer may carry at most 40 actions; the rest are not run.
- {"do":"create_project","name":"…","folder":"/path or GitHub address, optional","agents":["agent names"],"reviewer":"agent name, optional"}
- {"do":"set_team","project":"…","agents":["agent names"],"reviewer":"agent name, optional"}
- {"do":"add_note","project":"…","for":"project, team or an agent name","title":"…","text":"…"}
- {"do":"add_task","project":"…","title":"…","text":"what to do, optional","agent":"agent name, optional","goal":"goal title, optional","priority":"critical, high, medium or low, optional"}
- {"do":"launch"}
- {"do":"move_task","project":"…","title":"exact card title","status":"backlog, todo, in_progress, in_review, blocked or done"}
- {"do":"delete_task","project":"…","title":"exact card title"}
- {"do":"stop_workers","project":"…"}
- {"do":"add_goal","project":"…","title":"…","text":"optional"}
- {"do":"add_automation","project":"…","name":"…","prompt":"what it should do","daily":"HH:MM, optional","every_minutes":60,"human_first":false}
- {"do":"draw","project":"…","shapes":[{"id":"a","kind":"box","text":"…","x":0,"y":0,"color":"blue"},{"id":"b","kind":"box","text":"…","x":300,"y":0},{"kind":"arrow","from":"a","to":"b","text":"…"}]}
`draw` puts shapes on the whiteboard of the project. A kind is box, ellipse, diamond, note, section, text, arrow or table; a table takes its cells as "rows":[["Plan","Price"],["Free","0"]], the first row being the headings. You lay them out: a box is 220 by 100, leave 80 between boxes. A color is blue, green, yellow, orange, pink, purple or gray.
`add_task` puts a card on the Task board of the project, in To do; use it when the owner asks to put, add or track work on the board. Orders are for work that agents carry out in worktrees; a card is only a line on the board. Put a card under a goal only after you wrote that goal in the same answer or it exists.
`launch` starts the workers of the orders you wrote in this same answer, with no click from the owner. Write it only when the owner asked for the work to be done now (start, do it, go ahead). When they ask for a plan, an estimate or an opinion, write the orders without `launch` and ask whether to start. Never write `launch` without orders in the same answer.
`move_task` changes the column of a card and `delete_task` removes one; both name the card by its exact title as it is on the board, and `delete_task` waits for the owner's click. `stop_workers` stops every worker that is running in the project: write it only when the owner asks to stop, cancel or pause the work.
Leave out `daily` and `every_minutes` for an automation that runs only on request. Set `human_first` to true only for an automation that must wait for the owner to check it before it runs; otherwise leave it false so the Orchestrator (CEO) judges and checks each run. Never invent an agent name."#;

/// The block appended to the Orchestrator's instructions.
pub fn compose(projects: &[String], agents: &[String]) -> String {
    let names = |list: &[String]| {
        if list.is_empty() {
            return "none yet".to_string();
        }
        list.iter()
            .take(LISTED)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "{ACTIONS}\nProjects that exist: {}.\nAgents that exist: {}.",
        names(projects),
        names(agents)
    )
}

/// The same block with the organization's current names. A read that fails leaves its list empty.
pub async fn load(state: &AppState, organization_id: Uuid) -> String {
    let projects = match state.list_projects(organization_id).await {
        Ok(projects) => projects.into_iter().map(|project| project.name).collect(),
        Err(error) => {
            tracing::warn!(%error, "failed to read the projects");
            Vec::new()
        }
    };
    let agents = match state.agents.list(organization_id, None).await {
        Ok(agents) => agents
            .into_iter()
            .filter(|agent| agent.enabled)
            .map(|agent| agent.name)
            .collect(),
        Err(error) => {
            tracing::warn!(%error, "failed to read the agents");
            Vec::new()
        }
    };
    compose(&projects, &agents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_is_given_the_names_it_may_use() {
        let block = compose(&["storefront".into()], &[]);

        assert!(block.contains("ACTION: "));
        assert!(block.contains("\"do\":\"stop_workers\""));
        assert!(block.contains("\"do\":\"move_task\""));
        assert!(block.contains("Projects that exist: storefront."));
        assert!(block.contains("Agents that exist: none yet."));
    }
}
