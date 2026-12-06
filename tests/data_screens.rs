#[path = "../tests/testapp/app.rs"]
#[allow(dead_code)]
mod app;

use larakit::action::Action;
use larakit::{DataResource, GroupBy, Panel, Resource, Summary, nothing, text, text_input};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

/// One job of a queue. It has no `Clone`: an action gets the row that load gives.
struct Job {
    id: &'static str,
    queue: &'static str,
    took: Option<i64>,
}

#[laravel::input]
#[validate(anyone)]
struct Note {
    #[validate(required)]
    note: String,
}

fn load() -> Vec<Job> {
    vec![
        Job {
            id: "j1",
            queue: "mail",
            took: Some(3),
        },
        Job {
            id: "j2",
            queue: "default",
            took: None,
        },
        Job {
            id: "j3",
            queue: "mail",
            took: Some(1),
        },
    ]
}

fn jobs() -> DataResource<Job> {
    DataResource::new("jobs", "Jobs", || async { Ok(load()) })
        .row_key(|j: &Job| j.id.to_owned())
        .columns([
            text("queue", "Queue", |j: &Job| j.queue)
                .can_sort()
                .can_search(),
            text("took", "Took", |j: &Job| j.took)
                .can_sort()
                .summarize([Summary::count(), Summary::sum()]),
        ])
        .groups([GroupBy::new("queue", "Queue")])
        .default_group("queue", "desc")
        .default_sort("took")
        .icon_actions()
        .text_buttons()
        .actions([
            Action::new("retry", "Retry", |j: Job| async move {
                Ok(format!("Retried {}.", j.id))
            })
            .icon("refresh")
            .authorize(|_, j: &Job| j.took.is_some()),
            Action::ask(
                "note",
                "Note",
                [text_input("note", "Note", nothing).required()],
                |j: Job, input: Note| async move { Ok(format!("{}: {}", j.id, input.note)) },
            ),
        ])
        .header_actions([Action::new("flush", "Flush", |_: ()| async {
            Ok("Flushed.".to_owned())
        })
        .icon("trash")])
}

fn create_app() -> Application {
    let panel = Panel::new("Data", "/admin", |_| true)
        .can(|request, perm| {
            request
                .header("x-deny-perm")
                .is_none_or(|denied| denied != perm)
        })
        .screen(jobs());
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = create_app)]
async fn data_screen_actions_and_looks(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.assert_ok().json();
    let jobs = panel["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "jobs")
        .unwrap()
        .clone();
    assert_eq!(jobs["table"]["iconActions"], true);
    assert_eq!(jobs["table"]["textButtons"], true);
    assert_eq!(jobs["actions"][0]["name"], "retry");
    assert!(!jobs["actions"][1]["form"].is_null(), "{}", jobs["actions"]);
    assert_eq!(jobs["headerActions"][0]["name"], "flush");

    let list: Value = app.get("/admin/api/jobs").await.assert_ok().json();
    // Grouped by queue (descending), then sorted by took: j3, j1, then j2.
    let ids: Vec<&str> = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["j3", "j1", "j2"]);
    assert_eq!(list["data"][0]["can"]["actions"], json!(["retry", "note"]));
    // j2 took nothing, so it may not be retried.
    assert_eq!(list["data"][2]["can"]["actions"], json!(["note"]));
    // A count counts the values, not the rows.
    assert_eq!(list["summaries"]["took"]["count"], 2);
    assert_eq!(list["summaries"]["took"]["sum"], 4);

    let ran: Value = app
        .post("/admin/api/jobs/j1/actions/retry")
        .json(json!({}))
        .await
        .assert_ok()
        .json();
    assert_eq!(ran["message"], "Retried j1.");
    let noted: Value = app
        .post("/admin/api/jobs/j3/actions/note")
        .json(json!({ "note": "slow" }))
        .await
        .assert_ok()
        .json();
    assert_eq!(noted["message"], "j3: slow");
    app.post("/admin/api/jobs/j3/actions/note")
        .json(json!({}))
        .await
        .assert_status(422);
    app.post("/admin/api/jobs/j2/actions/retry")
        .json(json!({}))
        .await
        .assert_status(403);
    app.post("/admin/api/jobs/nope/actions/retry")
        .json(json!({}))
        .await
        .assert_status(404);
    app.post("/admin/api/jobs/j1/actions/nope")
        .json(json!({}))
        .await
        .assert_status(404);
    app.post("/admin/api/jobs/j1/actions/retry")
        .header("x-deny-perm", "jobs.action.retry")
        .json(json!({}))
        .await
        .assert_status(403);

    let flushed: Value = app
        .post("/admin/api/jobs/actions/flush")
        .json(json!({}))
        .await
        .assert_ok()
        .json();
    assert_eq!(flushed["message"], "Flushed.");
    app.post("/admin/api/jobs/actions/flush")
        .header("x-deny-perm", "jobs.action.flush")
        .json(json!({}))
        .await
        .assert_status(403);
    let denied: Value = app
        .get("/admin/api/jobs")
        .header("x-deny-perm", "jobs.action.retry")
        .await
        .assert_ok()
        .json();
    assert_eq!(denied["data"][0]["can"]["actions"], json!(["note"]));
}

#[test]
fn data_screen_checks() {
    let refused = |screen: DataResource<Job>, want: &str| {
        let err = Panel::new("x", "/admin", |_| true)
            .screen(screen)
            .check()
            .unwrap_err();
        assert!(err.contains(want), "{err}");
    };
    let none = || async { Ok(Vec::<Job>::new()) };
    refused(
        DataResource::new("jobs", "Jobs", none).actions([
            Action::new("a", "A", |_: Job| async { Ok(String::new()) }),
            Action::new("a", "A", |_: Job| async { Ok(String::new()) }),
        ]),
        "needs a unique name",
    );
    refused(
        DataResource::new("jobs", "Jobs", none)
            .actions([Action::new("a", "A", |_: Job| async { Ok(String::new()) })])
            .header_actions([Action::new("a", "A", |_: ()| async { Ok(String::new()) })]),
        "no other action has",
    );
    refused(
        DataResource::new("jobs", "Jobs", none)
            .actions([
                Action::new("a", "A", |_: Job| async { Ok(String::new()) }).icon("not-an-icon")
            ]),
        "not-an-icon",
    );
    refused(
        DataResource::new("jobs", "Jobs", none).header_actions([Action::new(
            "a",
            "A",
            |_: ()| async { Ok(String::new()) },
        )
        .color("neon")]),
        "neon",
    );
    refused(
        DataResource::new("jobs", "Jobs", none)
            .columns([text("took", "Took", |j: &Job| j.took)
                .summarize([Summary::count(), Summary::count()])]),
        "duplicate summary",
    );

    let permissions = jobs();
    let panel = Panel::new("x", "/admin", |_| true).screen(permissions);
    panel.check().unwrap();
}

#[test]
fn resource_summary_columns_are_checked_at_start() {
    let err = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query).columns([text(
                "words",
                "Words",
                |p: &app::Post| p.title.len() as i64,
            )
            .summarize([Summary::sum()])]),
        )
        .check()
        .unwrap_err();
    assert!(err.contains("no column \"words\""), "{err}");
    Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query).columns([text(
                "priority",
                "Priority",
                |p: &app::Post| p.priority,
            )
            .summarize([Summary::sum(), Summary::count()])]),
        )
        .check()
        .unwrap();
}
