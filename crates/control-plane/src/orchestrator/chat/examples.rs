//! Plans of this project that worked, shown to the Orchestrator before it plans a new one.
//!
//! A plan worked when every task of its run is `done` (a task only reaches `done` with passing
//! evidence) and the latest review of every task is `ok`. Nothing is copied into a new table: the
//! runs, tasks and reviews already hold it, and a plan that is later reviewed `fail` stops
//! qualifying by itself. The examples come from the project of the chat only, so they never cross
//! into another project. They are facts for the model to imitate in shape, not text to copy.

use std::collections::BTreeSet;

use sqlx::PgPool;
use uuid::Uuid;

/// Finished plans read from the database, newest first, before the similar ones are chosen.
const CANDIDATES: i64 = 100;
/// Plans shown to the model.
const SHOWN: usize = 3;
/// Tasks listed per plan.
const TASKS_PER_PLAN: usize = 10;
/// Characters of the whole block.
const BUDGET: usize = 4_000;

/// Words too common to say what a request is about.
const COMMON: &[&str] = &[
    "that", "this", "with", "from", "have", "make", "need", "want", "please", "should", "into",
    "will", "there", "their", "about", "which", "would", "could", "also", "just", "some", "them",
    "then", "when", "what", "your",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleTask {
    pub agent: String,
    pub title: String,
    pub criteria: String,
    /// How many times a review sent this task back before it passed.
    pub corrections: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    pub goal: String,
    pub tasks: Vec<ExampleTask>,
}

fn clip(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        flat
    } else {
        format!("{}…", flat.chars().take(max).collect::<String>())
    }
}

/// The words of a text that carry meaning: four letters or more, lower case, not on the common list.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|word| word.chars().count() >= 4 && !COMMON.contains(&word.as_str()))
        .collect()
}

/// The words of a plan: its goal and the titles of its tasks.
fn plan_words(example: &Example) -> BTreeSet<String> {
    let mut text = example.goal.clone();
    for task in &example.tasks {
        text.push(' ');
        text.push_str(&task.title);
    }
    words(&text)
}

/// How alike a request and a past plan are: shared words over all words of both, 0 to 1.
fn similarity(request: &BTreeSet<String>, theirs: &BTreeSet<String>) -> f64 {
    let shared = request.intersection(theirs).count();
    let all = request.union(theirs).count();
    if all == 0 {
        0.0
    } else {
        shared as f64 / all as f64
    }
}

/// With enough plans, a word that is in more than half of them says nothing about any one (in any
/// language), so it is left out of the comparison.
fn too_common(candidates: &[BTreeSet<String>]) -> BTreeSet<String> {
    if candidates.len() < 4 {
        return BTreeSet::new();
    }
    let mut seen: std::collections::BTreeMap<&String, usize> = std::collections::BTreeMap::new();
    for plan in candidates {
        for word in plan {
            *seen.entry(word).or_default() += 1;
        }
    }
    seen.into_iter()
        .filter(|(_, count)| *count * 2 > candidates.len())
        .map(|(word, _)| word.clone())
        .collect()
}

/// The plans most like the request, best first. A plan that shares no word with it is never chosen:
/// an unrelated example would only teach the wrong shape. Equal scores keep the newer plan first.
pub fn pick<'a>(request: &str, candidates: &'a [Example], count: usize) -> Vec<&'a Example> {
    let theirs: Vec<BTreeSet<String>> = candidates.iter().map(plan_words).collect();
    let common = too_common(&theirs);
    let wanted: BTreeSet<String> = words(request).difference(&common).cloned().collect();
    let mut scored: Vec<(usize, f64, &Example)> = candidates
        .iter()
        .zip(&theirs)
        .enumerate()
        .map(|(position, (example, plan))| {
            let plan: BTreeSet<String> = plan.difference(&common).cloned().collect();
            (position, similarity(&wanted, &plan), example)
        })
        .filter(|(_, score, _)| *score > 0.0)
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    scored
        .into_iter()
        .take(count)
        .map(|(_, _, example)| example)
        .collect()
}

/// The block appended to the Orchestrator's instructions, or `None` when there is no example.
pub fn compose(examples: &[&Example]) -> Option<String> {
    if examples.is_empty() {
        return None;
    }
    let mut block = String::from(
        "# Plans that worked in this project\n\
         These plans of this project finished: every task done, its tests passed and its review OK. \
         Use them as a guide for which agent takes which kind of work and how large an order is. \
         Do not copy them: the new request decides. A task marked \"sent back\" failed a review before \
         it passed, so write that kind of order more precisely.",
    );
    for (number, example) in examples.iter().enumerate() {
        let mut part = format!("\n\n{}. Goal: {}", number + 1, clip(&example.goal, 200));
        for task in example.tasks.iter().take(TASKS_PER_PLAN) {
            part.push_str(&format!(
                "\n   - {}: {}",
                clip(&task.agent, 60),
                clip(&task.title, 160)
            ));
            if !task.criteria.trim().is_empty() {
                part.push_str(&format!(" (done when: {})", clip(&task.criteria, 160)));
            }
            if task.corrections > 0 {
                part.push_str(&format!(" [sent back {}x]", task.corrections));
            }
        }
        if example.tasks.len() > TASKS_PER_PLAN {
            part.push_str(&format!(
                "\n   - and {} more",
                example.tasks.len() - TASKS_PER_PLAN
            ));
        }
        if block.chars().count() + part.chars().count() > BUDGET {
            break;
        }
        block.push_str(&part);
    }
    Some(block)
}

/// Finished plans of one project: every task `done` and the latest review of each `ok`.
pub async fn finished_plans(pool: &PgPool, project_id: Uuid) -> Result<Vec<Example>, sqlx::Error> {
    let runs: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT r.id, r.goal FROM runs r \
         WHERE r.project_id = $1 \
           AND EXISTS (SELECT 1 FROM tasks t WHERE t.run_id = r.id) \
           AND NOT EXISTS ( \
                SELECT 1 FROM tasks t WHERE t.run_id = r.id AND ( \
                    t.status <> 'done' \
                    OR COALESCE((SELECT tr.verdict FROM task_reviews tr WHERE tr.task_id = t.id \
                                 ORDER BY tr.created_at DESC LIMIT 1), 'none') <> 'ok')) \
         ORDER BY r.updated_at DESC LIMIT $2",
    )
    .bind(project_id)
    .bind(CANDIDATES)
    .fetch_all(pool)
    .await?;
    if runs.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = runs.iter().map(|(id, _)| *id).collect();
    let tasks: Vec<(Uuid, String, String, String, i64)> = sqlx::query_as(
        "SELECT t.run_id, t.agent, t.title, t.acceptance_criteria, \
                (SELECT count(*) FROM task_reviews tr WHERE tr.task_id = t.id AND tr.verdict = 'fail')::bigint \
         FROM tasks t WHERE t.run_id = ANY($1) ORDER BY t.created_at",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await?;
    Ok(runs
        .into_iter()
        .map(|(id, goal)| Example {
            goal,
            tasks: tasks
                .iter()
                .filter(|(run_id, ..)| *run_id == id)
                .map(|(_, agent, title, criteria, corrections)| ExampleTask {
                    agent: agent.clone(),
                    title: title.clone(),
                    criteria: criteria.clone(),
                    corrections: *corrections,
                })
                .collect(),
        })
        .collect())
}

/// The block for one chat turn: the plans of this project most like what the owner just asked.
pub async fn load(pool: &PgPool, project_id: Uuid, request: &str) -> Option<String> {
    let plans = finished_plans(pool, project_id)
        .await
        .map_err(|error| tracing::warn!(%error, "failed to read the project's finished plans"))
        .ok()?;
    compose(&pick(request, &plans, SHOWN))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(agent: &str, title: &str, corrections: i64) -> ExampleTask {
        ExampleTask {
            agent: agent.into(),
            title: title.into(),
            criteria: "tests pass".into(),
            corrections,
        }
    }

    fn plan(goal: &str, tasks: Vec<ExampleTask>) -> Example {
        Example {
            goal: goal.into(),
            tasks,
        }
    }

    #[test]
    fn the_most_alike_plan_comes_first_and_an_unrelated_one_is_left_out() {
        let plans = vec![
            plan(
                "Rotate the signing keys",
                vec![task("Security Engineering", "Rotate the keys", 0)],
            ),
            plan(
                "Add pagination to the orders list",
                vec![task(
                    "Backend Engineering",
                    "Paginate the orders endpoint",
                    0,
                )],
            ),
            plan(
                "Fix the orders page layout on phones",
                vec![task("Frontend Engineering", "Fix the layout", 0)],
            ),
        ];
        let picked = pick("add pagination to the orders endpoint", &plans, 3);
        assert_eq!(
            picked.len(),
            2,
            "the key rotation shares no word with the request"
        );
        assert_eq!(picked[0].goal, "Add pagination to the orders list");
        assert!(picked
            .iter()
            .all(|example| example.goal != "Rotate the signing keys"));
    }

    #[test]
    fn a_word_in_most_plans_does_not_make_a_plan_alike() {
        let plans: Vec<Example> = [
            "update the shared header",
            "update the shared footer",
            "update the shared sidebar",
            "update the shared tests",
            "rotate the signing keys",
        ]
        .into_iter()
        .map(|goal| plan(goal, vec![task("Backend Engineering", "a task", 0)]))
        .collect();
        // "update" and "shared" are in four of five plans: only "signing" says anything.
        let picked = pick("update shared signing", &plans, 3);
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].goal, "rotate the signing keys");
    }

    #[test]
    fn nothing_is_chosen_for_a_request_with_no_meaningful_word() {
        let plans = vec![plan(
            "Add pagination",
            vec![task("Backend Engineering", "Paginate", 0)],
        )];
        assert!(pick("ok do it", &plans, 3).is_empty());
        assert!(compose(&[]).is_none());
    }

    #[test]
    fn the_block_names_the_agent_and_marks_a_task_that_was_sent_back() {
        let only = plan(
            "Add pagination to the orders list",
            vec![task(
                "Backend Engineering",
                "Paginate the orders endpoint",
                2,
            )],
        );
        let block = compose(&[&only]).expect("a block");
        assert!(block.contains("# Plans that worked in this project"));
        assert!(block.contains("Backend Engineering: Paginate the orders endpoint"));
        assert!(block.contains("(done when: tests pass)"));
        assert!(block.contains("[sent back 2x]"));
    }

    #[test]
    fn the_block_stays_inside_its_budget() {
        let long = "word ".repeat(400);
        let plans: Vec<Example> = (0..6)
            .map(|n| {
                plan(
                    &format!("plan {n} {long}"),
                    (0..20)
                        .map(|i| task("Backend Engineering", &format!("{long}{i}"), 0))
                        .collect(),
                )
            })
            .collect();
        let block = compose(&plans.iter().collect::<Vec<_>>()).expect("a block");
        assert!(
            block.chars().count() <= BUDGET + 600,
            "{}",
            block.chars().count()
        );
    }

    /// Runs only with `KEPLER_TEST_DATABASE_URL`, like the other PostgreSQL cases.
    #[tokio::test]
    async fn only_a_plan_with_every_task_done_and_reviewed_ok_counts() {
        let Ok(url) = std::env::var("KEPLER_TEST_DATABASE_URL") else {
            eprintln!("KEPLER_TEST_DATABASE_URL is unset: skipping the finished-plans case");
            return;
        };
        let pool = PgPool::connect(&url).await.expect("test database");
        sqlx::migrate!("../../migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let (organization, project, other_project) =
            (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, 'examples-test')")
            .bind(organization)
            .execute(&pool)
            .await
            .expect("organization");
        for (id, name) in [
            (project, "examples project"),
            (other_project, "another project"),
        ] {
            sqlx::query("INSERT INTO projects (id, organization_id, name) VALUES ($1, $2, $3)")
                .bind(id)
                .bind(organization)
                .bind(name)
                .execute(&pool)
                .await
                .expect("project");
        }

        // One run per case: (goal, project, [(task status, [reviews oldest to newest])]).
        type Case<'a> = (&'a str, Uuid, Vec<(&'a str, Vec<&'a str>)>);
        let cases: [Case; 6] = [
            (
                "works",
                project,
                vec![("done", vec!["fail", "ok"]), ("done", vec!["ok"])],
            ),
            (
                "last review failed",
                project,
                vec![("done", vec!["ok", "fail"])],
            ),
            ("never reviewed", project, vec![("done", vec![])]),
            (
                "a task still running",
                project,
                vec![("done", vec!["ok"]), ("running", vec![])],
            ),
            ("no tasks", project, vec![]),
            (
                "another project's plan",
                other_project,
                vec![("done", vec!["ok"])],
            ),
        ];
        for (goal, owner, tasks) in &cases {
            let run = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO runs (id, project_id, goal, status) VALUES ($1, $2, $3, 'done')",
            )
            .bind(run)
            .bind(owner)
            .bind(goal)
            .execute(&pool)
            .await
            .expect("run");
            for (status, reviews) in tasks {
                let task = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO tasks (id, run_id, agent, title, status, acceptance_criteria) \
                     VALUES ($1, $2, 'Backend Engineering', 'a task', $3, 'tests pass')",
                )
                .bind(task)
                .bind(run)
                .bind(status)
                .execute(&pool)
                .await
                .expect("task");
                for (n, verdict) in reviews.iter().enumerate() {
                    sqlx::query(
                        "INSERT INTO task_reviews (id, organization_id, task_id, run_id, reviewer, verdict, created_at) \
                         VALUES ($1, $2, $3, $4, 'reviewer', $5, now() + make_interval(secs => $6))",
                    )
                    .bind(Uuid::new_v4())
                    .bind(organization)
                    .bind(task)
                    .bind(run)
                    .bind(verdict)
                    .bind(n as f64)
                    .execute(&pool)
                    .await
                    .expect("review");
                }
            }
        }

        let plans = finished_plans(&pool, project).await.expect("plans");
        assert_eq!(
            plans
                .iter()
                .map(|plan| plan.goal.as_str())
                .collect::<Vec<_>>(),
            vec!["works"]
        );
        assert_eq!(plans[0].tasks.len(), 2);
        assert_eq!(
            plans[0]
                .tasks
                .iter()
                .map(|task| task.corrections)
                .collect::<Vec<_>>(),
            vec![1, 0]
        );
        assert!(load(&pool, project, "works")
            .await
            .expect("a block")
            .contains("sent back 1x"));
        assert!(load(&pool, project, "something unrelated entirely")
            .await
            .is_none());
    }
}
