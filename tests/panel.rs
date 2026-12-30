#[path = "../tests/testapp/app.rs"]
mod app;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/sso.rs"]
mod sso;

use larakit::{
    Panel, Point, Series, Stat, Theme, Widget, bar_chart, bar_series, column_chart, dates,
    doughnut_chart, line_series, list, stats, text,
};
use laravel::inertia;
use laravel::testing::prelude::*;
use serde_json::Value;

struct Pages;

impl inertia::Middleware for Pages {}

/// Inertia's middleware in the web group, as a new Laravel app has it, so cases can visit the pages too.
fn with_inertia(middleware: &mut laravel::http::MiddlewareConfig) {
    middleware.web(|web| {
        web.append(inertia::middleware(Pages));
    });
}

/// The test database. Everything in it is deleted.
fn database() -> String {
    std::env::var("LARAKIT_TEST_DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".into())
}

fn create() -> Application {
    app::configure(|_| true)
        .with_middleware(|middleware, _| with_inertia(middleware))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn closed() -> Application {
    app::configure(|_| false)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// Puts saved values in place of the strings that name them, such as `"$added"`.
fn replace(v: &Value, saved: &std::collections::HashMap<String, Value>) -> Value {
    match v {
        Value::String(s) => s
            .strip_prefix('$')
            .and_then(|name| saved.get(name))
            .unwrap_or(v)
            .clone(),
        Value::Array(items) => items.iter().map(|i| replace(i, saved)).collect(),
        Value::Object(map) => map
            .iter()
            .map(|(k, i)| (k.clone(), replace(i, saved)))
            .collect(),
        other => other.clone(),
    }
}

/// Reads `data.0.cells.user.name`, trying the longest key first so dotted keys work.
fn dig<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(v);
    }
    let parts: Vec<&str> = path.split('.').collect();
    (1..=parts.len()).rev().find_map(|n| {
        let (key, rest) = (parts[..n].join("."), parts[n..].join("."));
        let child = match v {
            Value::Object(o) => o.get(&key),
            Value::Array(a) => key.parse::<usize>().ok().and_then(|i| a.get(i)),
            _ => None,
        }?;
        dig(child, &rest)
    })
}

#[laravel::test(app = create)]
async fn conformance(app: Application) {
    run_cases(&app, "../protocol/conformance/cases.json").await;
}

/// The role screen. The visitor is the X-User header, and X-Super makes them a super admin.
fn with_role_screen() -> Application {
    let roles = larakit::Roles::new(|request: Request| async move {
        Ok(request.header("x-user").map(str::to_owned))
    })
    .super_admin(|request: Request| async move { Ok(request.header("x-super") == Some("1")) })
    .super_admins(["6"]);
    app::configure_with(
        app::panel(|_| true)
            .screen(app::users())
            .roles(roles)
            .roles_screen(),
    )
    .with_middleware(|middleware, _| with_inertia(middleware))
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

#[test]
fn the_roles_field_needs_the_roles_screen() {
    let roles = || larakit::Roles::new(|_: Request| async { Ok(None) });
    let panel = || Panel::new("x", "/admin", |_| true).screen(app::users());
    let problem = panel().check().unwrap_err();
    assert!(
        problem.contains("needs roles and the roles screen"),
        "{problem}"
    );
    let problem = panel().roles(roles()).check().unwrap_err();
    assert!(
        problem.contains("needs roles and the roles screen"),
        "{problem}"
    );
    panel().roles(roles()).roles_screen().check().unwrap();
}

#[laravel::test(app = with_role_screen)]
async fn role_conformance(app: Application) {
    run_cases(&app, "../protocol/conformance/roles.json").await;
}

/// The role screen, with every kind of address that would save: a relation manager, a topbar action and a render
/// hook's action besides the screens, pages and plugin of the test app.
fn with_preview() -> Application {
    let roles = larakit::Roles::new(|request: Request| async move {
        Ok(request.header("x-user").map(str::to_owned))
    })
    .super_admin(|request: Request| async move { Ok(request.header("x-super") == Some("1")) });
    let posts = larakit::has_many::<app::User, app::Post, _>(
        "posts",
        "Posts",
        "user_id",
        app::posts(),
        |_, _| {},
    );
    app::configure_with(
        app::panel(|_| true)
            .screen(app::users().relations([posts]))
            .roles(roles)
            .roles_screen()
            .topbar_action(larakit::action::Action::new(
                "ping",
                "Ping",
                |_: ()| async { Ok("pong".to_owned()) },
            ))
            .render_hook(
                "topbar.end",
                larakit::HookItem::action(larakit::action::Action::new(
                    "purge",
                    "Purge",
                    |_: ()| async { Ok("purged".to_owned()) },
                )),
            ),
    )
    .with_middleware(|middleware, _| with_inertia(middleware))
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

/// A role's preview is kept in the session: started and ended at {p}/preview, it holds for every request between, and
/// nothing is saved on any address that would save.
#[laravel::test(app = with_preview)]
async fn preview_conformance(app: Application) {
    run_cases_keeping(&app, "../protocol/conformance/preview.json", true).await;
}

/// Tenants for the visitor in X-User: bob sees only Beta Labs, everyone else Acme Corp and Beta Labs.
fn with_tenants() -> Application {
    let tenants = |request: laravel::http::Request| async move {
        let beta = larakit::Tenant::new("beta", "Beta Labs");
        Ok(match request.header("x-user") {
            Some("bob") => vec![beta],
            _ => vec![larakit::Tenant::new("acme", "Acme Corp"), beta],
        })
    };
    // Acme has the drafts, Beta the published posts.
    let posts = app::posts().globally_searchable().query(|request, q| {
        let status = match larakit::tenant_id(request) {
            Some("acme") => "draft",
            Some("beta") => "published",
            _ => "",
        };
        q.filter(app::Post::status.eq(status))
    });
    app::configure_with(
        Panel::new("Larakit", "/admin", |_| true)
            .plugin(app::stars())
            .tenancy(tenants)
            .screen(posts),
    )
    .with_middleware(|middleware, _| with_inertia(middleware))
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

/// The tenant chosen with the switcher is kept in the session: pages, records, the JSON endpoints and the search
/// all show it, and a record of another tenant is not found.
#[laravel::test(app = with_tenants)]
async fn tenant_conformance(app: Application) {
    run_cases_keeping(&app, "../protocol/conformance/tenant.json", true).await;
}

#[laravel::input]
#[validate(anyone)]
struct MemberInput {
    #[validate(required)]
    name: String,
    /// Has no rule that it is free, so only the database's unique index can tell.
    email: Option<String>,
}

/// Members, whose emails are unique. `X-Blind` hides the email field.
fn with_members() -> Application {
    use laravel::model::{create, update};
    use members::Member;
    let new = |name: String, email: String| async move {
        create!(Member {
            name,
            email,
            password: laravel::hash::make("password").await?,
            remember_token: None,
        })
        .await
    };
    let members = larakit::Resource::new("members", "Members", Member::query)
        .columns([
            text("name", "Name", |m: &Member| m.name.clone()).searchable(Member::name),
            text("email", "Email", |m: &Member| m.email.clone()).editable_text(
                |mut m: Member, email: String| async move {
                    update!(m { email }).await?;
                    Ok(m)
                },
            ),
        ])
        .form(
            [
                larakit::text_input("name", "Name", |m: &Member| m.name.clone()),
                larakit::text_input("email", "Email", |m: &Member| m.email.clone())
                    .allow_see(|r| r.header("x-blind").is_none()),
            ],
            move |input: MemberInput| {
                new(
                    input.name,
                    input.email.unwrap_or_else(|| "ada@example.com".into()),
                )
            },
            |mut m: Member, input: MemberInput| async move {
                let email = input.email.unwrap_or_else(|| m.email.clone());
                update!(m { name: input.name, email }).await?;
                Ok(m)
            },
        )
        .importable(
            [larakit::ImportColumn::new("email", "Email")],
            move |row| async move {
                new("New".into(), row["email"].clone()).await?;
                Ok(())
            },
        );
    app::configure_with(
        Panel::new("Larakit", "/admin", |_| true)
            .plugin(app::stars())
            .screen(app::posts())
            .screen(members),
    )
    .with_middleware(|middleware, _| with_inertia(middleware))
    .with_migrations(member_migrations())
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

/// A value that a unique index has already is an error of its field, and a NUL never reaches the database.
#[laravel::test(app = with_members)]
async fn taken_conformance(app: Application) {
    for (name, email) in [("Ada", "ada@example.com"), ("Bob", "bob@example.com")] {
        app.post("/admin/api/members")
            .json(serde_json::json!({ "name": name, "email": email }))
            .await
            .assert_created();
    }
    run_cases(&app, "../protocol/conformance/taken.json").await;
}

/// Has rules for the title and the note only, so nothing but the choices can refuse the rest.
#[laravel::input]
#[validate(anyone)]
struct PickInput {
    #[validate(required)]
    title: String,
    #[validate(one_of(["a"]))]
    note: Option<String>,
    status: Option<String>,
    visibility: Option<String>,
    layout: Option<String>,
    category: Option<String>,
    priority: Option<i64>,
    tags: Option<Vec<String>>,
    user_id: Option<i64>,
    topics: Option<Vec<i64>>,
    credits: Option<Vec<Value>>,
}

#[laravel::input]
#[validate(anyone)]
struct OptionInput {
    name: String,
    #[allow(dead_code)]
    kind: Option<String>,
}

#[laravel::input]
#[validate(anyone)]
struct MoodInput {
    mood: String,
    #[allow(dead_code)]
    rows: Option<Vec<Value>>,
}

#[laravel::input]
#[validate(anyone)]
struct ThemeInput {
    theme: String,
}

/// How often the row's author was asked for, by the tests that count it.
static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A screen of posts with every kind of field that has choices.
fn picks() -> larakit::Resource<app::Post> {
    use app::{Post, Topic, User};
    use larakit::action::Action;
    use larakit::{
        CheckboxList, Choice, EDIT, Radio, Repeater, Select, SelectFrom, SelectMany, SelectSearch,
        TextColumn, TextInput, ToggleButtons,
    };
    use laravel::db::Json;
    use laravel::model::{create, update};
    let options =
        |values: &[&str]| -> Vec<Choice> { values.iter().map(|v| Choice::new(*v, *v)).collect() };
    larakit::Resource::new("picks", "Picks", || Post::query().with(Post::topics))
        .columns([TextColumn::make(Post::title)])
        .form(
            [
                TextInput::make(Post::title),
                Select::make(Post::note).choices(options(&["a", "b"])),
                Select::make(Post::status).choices([
                    Choice::new("draft", "Draft"),
                    Choice::new("published", "Published"),
                    Choice::new("archived", "Archived").disabled(),
                ]),
                Radio::make(Post::visibility)
                    .choices(options(&["everyone", "members"]))
                    .disabled_on(EDIT),
                ToggleButtons::make(Post::layout).choices(options(&["narrow", "wide"])),
                Select::make(Post::category)
                    .choices(options(&["guide"]))
                    .any_value(),
                Select::make(Post::priority)
                    .choices([Choice::new(9_007_199_254_740_992_i64, "Large")]),
                CheckboxList::computed("tags", |p: &Post| p.tags.as_ref().map(|t| t.0.clone()))
                    .choices(options(&["go", "rust"])),
                SelectFrom::make(
                    Post::user_id,
                    || User::query().filter(User::id.le(2)),
                    User::name,
                ),
                SelectMany::computed(
                    "topics",
                    || Topic::query().filter(Topic::id.ne(3)),
                    Topic::name,
                    |p: &Post| p.topics.iter().map(|t| t.id).collect(),
                )
                .creating(
                    [
                        TextInput::keyed("name"),
                        Select::keyed("kind").choices(options(&["big", "small"])),
                    ],
                    |input: OptionInput| async move {
                        let topic = create!(Topic { name: input.name }).await?;
                        Ok(Choice::new(topic.id, topic.name))
                    },
                ),
                Repeater::make(
                    Post::credits,
                    [
                        SelectSearch::keyed(
                            "user_id",
                            |_| async { Ok(Vec::new()) },
                            |values: Vec<String>| async move {
                                ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                let known = |v: &String| ["1", "2"].contains(&v.as_str());
                                Ok(values
                                    .into_iter()
                                    .filter(known)
                                    .map(|v| Choice::new(v.clone(), v))
                                    .collect())
                            },
                        ),
                        Select::keyed("role").choices(options(&["writer", "editor"])),
                    ],
                ),
            ],
            |input: PickInput| async move {
                let post = create!(Post {
                    user_id: input.user_id.unwrap_or(1),
                    title: input.title,
                    status: input.status.unwrap_or_default(),
                    note: input.note.unwrap_or_default(),
                    group: "news".to_string(),
                    rating: "0".to_string(),
                    category: input.category.unwrap_or_default(),
                    tags: Some(Json(input.tags.unwrap_or_default())),
                    credits: Json(input.credits.unwrap_or_default()),
                    featured: false,
                    priority: input.priority.unwrap_or(0),
                    visibility: input.visibility.unwrap_or_default(),
                    layout: input.layout.unwrap_or_default(),
                    publish_on: None,
                    remind_at: None,
                    code: String::new(),
                    internal: String::new(),
                    cover: String::new(),
                })
                .await?;
                post.topics().sync(input.topics.unwrap_or_default()).await?;
                Ok(post)
            },
            |mut post: Post, input: PickInput| async move {
                let user_id = input.user_id.unwrap_or(post.user_id);
                update!(post {
                    title: input.title,
                    status: input.status.unwrap_or_default(),
                    visibility: input.visibility.unwrap_or_default(),
                    user_id: user_id,
                    tags: Some(Json(input.tags.unwrap_or_default())),
                    credits: Json(input.credits.unwrap_or_default()),
                })
                .await?;
                post.topics().sync(input.topics.unwrap_or_default()).await?;
                Ok(post)
            },
        )
        .header_actions([Action::ask(
            "mark",
            "Mark",
            [
                Select::keyed("mood").choices(options(&["good", "bad"])),
                Repeater::keyed(
                    "rows",
                    [Select::keyed("mood").choices(options(&["good", "bad"]))],
                ),
            ],
            |_: (), input: MoodInput| async move { Ok(format!("Marked {}", input.mood)) },
        )])
}

/// The screen, the same as a relation manager of the users, and a page.
fn with_picks() -> Application {
    use larakit::{Choice, Page, Select};
    let related = larakit::has_many::<app::User, app::Post, _>(
        "picks",
        "Picks",
        "user_id",
        picks(),
        |request, user| {
            let id = user.id;
            request.transform_input(move |input| {
                input.insert("user_id".into(), id.into());
            });
        },
    );
    let users = larakit::Resource::new("users", "Users", app::User::query)
        .columns([text("name", "Name", |u: &app::User| u.name.clone())])
        .relations([related]);
    let look = Page::new("look", "Look").form(
        [Select::keyed("theme")
            .choices([Choice::new("light", "Light"), Choice::new("dark", "Dark")])],
        || async { Ok(serde_json::json!({ "theme": "old" })) },
        |input: ThemeInput| async move { Ok(format!("Saved {}", input.theme)) },
    );
    app::configure_with(
        app::panel(|_| true)
            .screen(picks())
            .screen(users)
            .page(look),
    )
    .with_middleware(|middleware, _| with_inertia(middleware))
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

/// A value that is not among the choices of its field is refused, in every form. Post 2 holds values that are no
/// longer among the choices.
#[laravel::test(app = with_picks)]
async fn choices_conformance(app: Application) {
    use laravel::db::Json;
    let mut post = app::Post::query().find(2).await.unwrap().unwrap();
    let credits = vec![serde_json::json!({ "user_id": 3, "topic_id": null, "role": "gone" })];
    laravel::model::update!(post {
        status: "legacy".to_string(),
        visibility: "secret".to_string(),
        user_id: 3,
        tags: Some(Json(vec!["old".to_string(), "go".to_string()])),
        credits: Json(credits),
    })
    .await
    .unwrap();
    post.topics().sync([3]).await.unwrap();
    run_cases(&app, "../protocol/conformance/choices.json").await;
}

/// The records of a field are asked for once, however many rows and values there are, and not at all when nothing is
/// chosen. A form that is not JSON can't go around the check, and a number is compared exactly as it was sent.
#[laravel::test(app = with_picks)]
async fn choices_ask_once_and_read_every_body(app: Application) {
    use std::sync::atomic::Ordering::SeqCst;
    let row = |id: i64| serde_json::json!({ "user_id": id, "role": "writer" });
    for (want, rows) in [(1, vec![row(1), row(2), row(1), row(2)]), (0, vec![])] {
        ASKED.store(0, SeqCst);
        app.post("/admin/api/picks")
            .json(serde_json::json!({ "title": "x", "status": "draft", "credits": rows }))
            .await
            .assert_created();
        assert_eq!(ASKED.load(SeqCst), want);
    }
    for (mood, status) in [("nope", 422), ("bad", 200)] {
        let answer = app
            .post("/admin/api/picks/actions/mark")
            .header("accept", "application/json")
            .form([("mood", "good"), ("rows[0][mood]", mood)])
            .await;
        assert_eq!(answer.status().as_u16(), status);
        if status == 422 {
            let body: Value = answer.json();
            assert!(body["errors"]["rows.0.mood"].is_array(), "{body}");
        }
    }
    for (key, status) in [
        (9_007_199_254_740_992_i64, 201),
        (9_007_199_254_740_993, 422),
    ] {
        let answer = app
            .post("/admin/api/picks")
            .json(serde_json::json!({ "title": "x", "status": "draft", "priority": key }))
            .await;
        assert_eq!(answer.status().as_u16(), status);
    }
}

/// What the action forms of conformance/action-uploads.json ask for.
#[laravel::input]
#[validate(anyone)]
struct ProofInput {
    #[validate(required)]
    proof: String,
}

#[laravel::input]
#[validate(anyone)]
struct DocsInput {
    #[validate(required)]
    docs: Vec<String>,
}

#[laravel::input]
#[validate(anyone)]
struct LogoInput {
    #[validate(required)]
    logo: String,
}

/// The posts have a row action with a picture, which may not run on post 1, and a header action with up to two
/// files of 1 KB; the topbar has an action with a picture; users have their posts as a relation manager. Tenants:
/// Acme has the drafts, Beta the published posts.
fn with_action_uploads() -> Application {
    use larakit::action::Action;
    let posts = || {
        app::posts()
            .query(|request, q| {
                let status = match larakit::tenant_id(request) {
                    Some("acme") => "draft",
                    _ => "published",
                };
                q.filter(app::Post::status.eq(status))
            })
            .actions([Action::ask(
                "attach",
                "Attach",
                [larakit::file_upload("proof", "Proof", larakit::nothing)
                    .image()
                    .max_size(2048)],
                |post: app::Post, input: ProofInput| async move {
                    Ok(format!("Attached {} to {}", input.proof, post.title))
                },
            )
            .authorize(|_, post: &app::Post| post.id != 1)])
            .header_actions([Action::ask(
                "docs",
                "Documents",
                [larakit::file_upload("docs", "Documents", larakit::nothing)
                    .multiple()
                    .max_items(2)
                    .max_size(1)],
                |_: (), input: DocsInput| async move { Ok(format!("Got {}", input.docs.join(" "))) },
            )])
    };
    let related = larakit::has_many::<app::User, app::Post, _>(
        "posts",
        "Posts",
        "user_id",
        posts(),
        |_, _| {},
    );
    let users = larakit::Resource::new("users", "Users", app::User::query)
        .columns([text("name", "Name", |u: &app::User| u.name.clone())])
        .relations([related]);
    app::configure_with(
        Panel::new("Larakit", "/admin", |_| true)
            .plugin(app::stars())
            .tenancy(|_: laravel::http::Request| async move {
                Ok(vec![
                    larakit::Tenant::new("acme", "Acme Corp"),
                    larakit::Tenant::new("beta", "Beta Labs"),
                ])
            })
            .screen(posts())
            .screen(users)
            .topbar_action(Action::ask(
                "logo",
                "Logo",
                [larakit::file_upload("logo", "Logo", larakit::nothing).image()],
                |_: (), input: LogoInput| async move { Ok(format!("Logo {}", input.logo)) },
            )),
    )
    .with_middleware(|middleware, _| with_inertia(middleware))
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

/// The files of an action's form go to the action's own address and come back to the action as stored paths.
#[laravel::test(app = with_action_uploads)]
async fn action_upload_conformance(app: Application) {
    let _disk = laravel::storage::fake("local").unwrap();
    run_cases_keeping(&app, "../protocol/conformance/action-uploads.json", true).await;
}

/// A file field of an action's form can't be inside a repeater, as in a screen's form.
#[test]
fn action_form_file_in_repeater_is_refused() {
    let action = larakit::action::Action::ask(
        "x",
        "X",
        [larakit::repeater(
            "rows",
            "Rows",
            [larakit::file_upload("logo", "Logo", larakit::nothing)],
            |_: &()| Value::Null,
        )],
        |_: (), _: LogoInput| async move { Ok(String::new()) },
    );
    let problem = Panel::new("Larakit", "/admin", |_| true)
        .topbar_action(action)
        .check()
        .unwrap_err();
    assert!(problem.contains("file"), "{problem}");
}

/// A select of a relationship can't be in a repeater's row, as it saves with the record.
#[test]
fn relationship_select_in_a_row_is_refused() {
    let items = larakit::items![larakit::repeater::<app::Post, _>(
        "items",
        "",
        [larakit::select_many(
            "topics",
            "Topics",
            app::Topic::query,
            app::Topic::name,
            |_: &()| Vec::<i64>::new(),
        )],
        |_: &app::Post| Value::Null,
    )];
    let resource = larakit::Resource::new("posts", "Posts", app::Post::query).form(
        items,
        |_: app::NoteInput| async { app::Post::query().first_or_fail().await },
        |post: app::Post, _: app::NoteInput| async { Ok(post) },
    );
    let problem = Panel::new("Larakit", "/admin", |_| true)
        .screen(resource)
        .check()
        .unwrap_err();
    assert_eq!(
        problem,
        "larakit: field items.topics in a repeater's row can't choose from a relationship"
    );
}

/// A field of a repeater's row that the form of an action or a page can't hold is named with its repeater.
#[test]
fn rows_of_action_and_page_forms_name_the_row_field() {
    use larakit::action::Action;
    use larakit::{Choice, Page, hidden_field, nothing, repeater, select_from, text_input};

    let none = |_: app::TopicInput| async { Ok(Choice::new(1, "a")) };
    let user = || {
        select_from(
            "user_id",
            "User",
            app::User::query,
            app::User::name,
            nothing,
        )
    };
    let rows = || {
        [
            ("user_id", user()),
            (
                "user_id",
                user().creating([text_input("name", "Name", nothing)], none),
            ),
            ("h", hidden_field("h", nothing)),
        ]
    };
    for (key, row) in rows() {
        let action = Action::ask(
            "x",
            "X",
            [repeater("items", "", [row], |_: &()| Value::Null)],
            |_: (), _: app::NoteInput| async { Ok(String::new()) },
        );
        let problem = Panel::new("x", "/admin", |_| true)
            .topbar_action(action)
            .check()
            .unwrap_err();
        assert_eq!(
            problem,
            format!(
                "larakit: action x: field items.{key} of an action's form can't be remote, create options or be hidden"
            )
        );
    }
    for (key, row) in rows() {
        let problem = Panel::new("x", "/admin", |_| true)
            .page(Page::new("made", "Made").form(
                [repeater("lines", "", [row], |_: &()| Value::Null)],
                || async { Ok(serde_json::json!({})) },
                |_: app::FieldsInput| async { Ok(String::new()) },
            ))
            .check()
            .unwrap_err();
        assert_eq!(
            problem,
            format!(
                "larakit: page made: field lines.{key} of a page's form can't be remote, create options, be hidden or upload files"
            )
        );
    }
}

/// What someone might do to get more than they were given.
#[laravel::test(app = with_role_screen)]
async fn attacks(app: Application) {
    run_cases(&app, "../protocol/conformance/attacks.json").await;
}

async fn run_cases(app: &Application, file: &str) {
    run_cases_keeping(app, file, false).await;
}

/// Runs the cases, sending back the cookies of the answers when `keep` is set, as a browser does.
async fn run_cases_keeping(app: &Application, file: &str, keep: bool) {
    let mut jar = std::collections::HashMap::<String, String>::new();
    // `browser: "other"` sends a case from a second browser, with cookies of its own.
    let mut other = std::collections::HashMap::<String, String>::new();
    let Some(cases) = protocol_file(file) else {
        return;
    };
    let cases: Value = serde_json::from_str(&cases).unwrap();
    let mut problems = Vec::new();
    // A saved value goes into paths and headers as text, and replaces a whole "$name" in a
    // body or an expectation, keeping its type.
    let mut saved = std::collections::HashMap::<String, Value>::new();
    let cases = cases.as_array().unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let fill = |text: &str| {
            saved.iter().fold(text.to_owned(), |text, (name, value)| {
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                text.replace(&format!("${name}"), &value)
            })
        };
        let value = |v: &Value| replace(v, &saved);
        let url = format!("/admin{}", fill(case["path"].as_str().unwrap()));
        let jar = match case["browser"].as_str() {
            Some("other") => &mut other,
            _ => &mut jar,
        };
        // `upload` sends a file as multipart, under "file": a small PNG (`image`), `text`, or `kb`
        // kilobytes of zeros.
        let upload = &case["upload"];
        let request = match case["method"].as_str().unwrap() {
            "POST" if upload.is_object() => {
                use laravel::http::client::Attachment;
                let name = upload["name"].as_str().unwrap();
                let file = match (upload["image"].as_bool(), upload["text"].as_str()) {
                    (Some(true), _) => Attachment::fake_image(name, 2, 2),
                    (_, Some(text)) => Attachment::from_data(text.to_owned(), name),
                    _ => {
                        let kb = upload["kb"].as_u64().unwrap_or(0) as usize;
                        Attachment::from_data(vec![0u8; kb * 1024], name)
                    }
                };
                app.post(&url).attach("file", file)
            }
            "GET" => app.get(&url),
            "POST" => app.post(&url).json(value(&case["body"])),
            "PUT" => app.put(&url).json(value(&case["body"])),
            "PATCH" => app.patch(&url).json(value(&case["body"])),
            "DELETE" => app.delete(&url),
            other => panic!("{other}"),
        };
        // An Inertia case is sent as Inertia's client sends it, and `location` is where its answer redirects.
        let inertia = case["inertia"] == Value::Bool(true);
        let mut request = match inertia {
            true => request
                .header("x-inertia", "true")
                .header("accept", "text/html, application/xhtml+xml"),
            false => request.header("accept", "application/json"),
        };
        for (name, value) in jar.iter() {
            request = request.cookie(name, value);
        }
        for (key, value) in case["headers"].as_object().into_iter().flatten() {
            request = request.header(key, fill(value.as_str().unwrap()));
        }
        let response = request.await;
        if keep {
            for set in response.headers().get_all("set-cookie") {
                let name = set
                    .to_str()
                    .unwrap_or_default()
                    .split('=')
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                match response.cookie(&name) {
                    Some(value) if !value.is_empty() => jar.insert(name, value),
                    _ => jar.remove(&name),
                };
            }
        }
        let status = response.status().as_u16();
        if u64::from(status) != case["status"].as_u64().unwrap() {
            problems.push(format!("{name}: status {status}, want {}", case["status"]));
            continue;
        }
        if let Some(want) = case["location"].as_str() {
            let want = format!("/admin{}", fill(want));
            let got = response
                .headers()
                .get("location")
                .and_then(|l| l.to_str().ok())
                .unwrap_or_default()
                .trim_start_matches("http://localhost")
                .to_owned();
            if got != want {
                problems.push(format!("{name}: goes to {got:?}, want {want:?}"));
            }
        }
        if let Some(reference) = case["schema"].as_str() {
            let body: Value = response.json();
            if let Err(e) = schema::conforms(reference, &body) {
                problems.push(format!(
                    "{name}: the answer doesn't follow {reference}: {e}"
                ));
            }
        }
        let expect = case["expect"].as_object().unwrap();
        if expect.is_empty() && case["save"].is_null() {
            continue;
        }
        let body: Value = response.json();
        for (path, want) in expect {
            let want = &match value(want) {
                Value::String(text) => Value::String(fill(&text)),
                want => want,
            };
            let got = dig(&body, path).unwrap_or(&Value::Null);
            // 2 and 2.0 are the same number in JSON.
            let same = got.is_number() && got.as_f64() == want.as_f64();
            if got != want && !same {
                problems.push(format!(
                    "{name}: {path} = {:?}, want {want}",
                    dig(&body, path)
                ));
            }
        }
        for (name, path) in case["save"].as_object().into_iter().flatten() {
            let value = dig(&body, path.as_str().unwrap()).cloned();
            saved.insert(name.clone(), value.unwrap_or_default());
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[laravel::test(app = closed)]
async fn access_is_enforced_on_every_route(app: Application) {
    for path in [
        "",
        "/api/panel",
        "/api/dashboard/overview",
        "/api/plugins/stars/about",
        "/stars/ratings",
        "/api/posts",
        "/api/posts/1",
        "/api/posts/options/user_id",
        "/api/posts/filters/author",
    ] {
        assert_eq!(
            app.get(format!("/admin{path}")).await.status().as_u16(),
            403,
            "{path}"
        );
    }
    let body = serde_json::json!({});
    assert_eq!(
        app.post("/admin/api/posts")
            .json(body.clone())
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.post("/admin/api/posts/bulk/publish")
            .json(serde_json::json!({ "all": true }))
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.put("/admin/api/posts/1")
            .json(body.clone())
            .await
            .status()
            .as_u16(),
        403
    );
    assert_eq!(
        app.post("/admin/api/posts/2/actions/delete")
            .json(body)
            .await
            .status()
            .as_u16(),
        403
    );
}

#[test]
fn themes_are_checked() {
    let bad = |change: fn(&mut Theme)| {
        let mut theme = Theme::default();
        change(&mut theme);
        Panel::new("x", "/admin", |_| true)
            .theme(theme)
            .check()
            .is_err()
    };
    assert!(bad(|t| t.preset = "nope".into()));
    assert!(bad(|t| t.mode = "nope".into()));
    assert!(bad(|t| drop(t.tokens.insert("nope".into(), "red".into()))));
    assert!(bad(|t| drop(
        t.dark.insert("bg".into(), "red; } body {".into())
    )));
    assert!(bad(|t| drop(
        t.light
            .insert("bg".into(), "URL(https://example.com)".into())
    )));
    assert!(!bad(|t| drop(
        t.tokens.insert("primary".into(), "#7c3aed".into())
    )));
}

#[test]
fn theme_names_match_the_protocol() {
    let Some(names) = protocol_file("../protocol/theme.json") else {
        return;
    };
    let names: Value = serde_json::from_str(&names).unwrap();
    assert_eq!(names["presets"], serde_json::json!(larakit::PRESETS));
    assert_eq!(names["tokens"], serde_json::json!(larakit::TOKENS));
}

#[test]
fn widgets_are_checked() {
    let bad = |widgets: Vec<Widget>| {
        Panel::new("x", "/admin", |_| true)
            .dashboard(widgets)
            .check()
            .is_err()
    };
    let bar = |name| bar_chart(name, "", || async { Ok(vec![]) });
    let many = |limit| {
        list(
            "a",
            "",
            limit,
            app::Post::query,
            [text("title", "", |p: &app::Post| p.title.clone())],
        )
    };
    assert!(bad(vec![bar("Bad name")]));
    assert!(bad(vec![bar("a"), bar("a")]));
    assert!(bad(vec![bar("a").poll(1)]));
    assert!(bad(vec![many(0)]));
    assert!(bad(vec![many(101)]));
    assert!(!bad(vec![bar("a").poll(5), bar("b")]));
    assert!(!bad(vec![many(100)]));
    assert!(bad(vec![bar("a").screen("posts")]));
    assert!(!bad(vec![many(5).screen("posts")]));
}

#[test]
fn a_widget_goes_after_the_dashboard() {
    let bar = |name| bar_chart(name, "", || async { Ok(vec![]) });
    let panel = || Panel::new("x", "/admin", |_| true);
    // .widget adds to the list .dashboard sets: the same name twice is refused, as in one list.
    assert!(panel().dashboard([bar("a")]).widget(bar("b")).check().is_ok());
    assert!(
        panel()
            .dashboard([bar("a")])
            .widget(bar("a"))
            .check()
            .is_err()
    );
    assert!(panel().widget(bar("a")).widget(bar("a")).check().is_err());
}

fn kinds() -> Application {
    let mut widgets = app::dashboard();
    widgets.push(
        list(
            "recent",
            "Recent",
            3,
            app::Post::query,
            [text("title", "Title", |p: &app::Post| p.title.clone())],
        )
        .screen("posts")
        .link("View all", "posts?sort=-id")
        .link("Drafts", "posts?filter.status=draft"),
    );
    widgets.push(doughnut_chart("split", "Split", || async {
        Ok(vec![
            Point::new("a", 2).href("posts?filter.status=draft"),
            Point::new("b", 0),
        ])
    }));
    widgets.push(doughnut_chart("below", "", || async {
        Ok(vec![Point::new("a", -1)])
    }));
    widgets.push(column_chart("days", "Days", || async {
        Ok(vec![Point::new("Mon", -3)])
    }));
    widgets.push(stats("fancy", "", || async {
        Ok(vec![
            Stat::new("A", 1)
                .icon("star")
                .color("success")
                .chart([1, 2])
                .href("posts/1"),
        ])
    }));
    widgets.push(stats("pink", "", || async {
        Ok(vec![Stat::new("A", 1).color("pink")])
    }));
    widgets.push(stats("spark-nan", "", || async {
        Ok(vec![Stat::new("A", 1).chart([f64::NAN])])
    }));
    let panel = app::panel(|_| true).dashboard(widgets);
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = kinds)]
async fn widget_links_and_kinds(app: Application) {
    let panel = app.get("/admin/api/panel").await.json();
    let widget = |name: &str| {
        panel["dashboard"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["name"] == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        widget("recent"),
        serde_json::json!({"name": "recent", "label": "Recent", "type": "list", "wide": false, "poll": 0, "screen": "posts",
            "links": [{"label": "View all", "href": "posts?sort=-id"}, {"label": "Drafts", "href": "posts?filter.status=draft"}]})
    );
    assert_eq!(
        widget("split"),
        serde_json::json!({"name": "split", "label": "Split", "type": "doughnut", "wide": false, "poll": 0, "screen": "", "links": []})
    );
    for (name, want) in [
        (
            "split",
            serde_json::json!({"points": [{"label": "a", "value": 2, "href": "posts?filter.status=draft"}, {"label": "b", "value": 0, "href": ""}]}),
        ),
        (
            "days",
            serde_json::json!({"points": [{"label": "Mon", "value": -3, "href": ""}]}),
        ),
        (
            "fancy",
            serde_json::json!({"stats": [{"label": "A", "value": 1, "note": "", "screen": "", "href": "posts/1", "icon": "star", "color": "success", "chart": [1, 2]}]}),
        ),
    ] {
        let got = app.get(format!("/admin/api/dashboard/{name}")).await.json();
        assert_eq!(got, want, "{name}");
    }
    for name in ["below", "pink", "spark-nan"] {
        let url = format!("/admin/api/dashboard/{name}");
        assert_eq!(app.get(&url).await.status().as_u16(), 500, "{name}");
    }
}

fn broken() -> Application {
    let mut widgets = app::dashboard();
    widgets.push(bar_chart("broken", "", || async {
        Err(laravel::Error::msg("secret detail"))
    }));
    widgets.push(bar_chart("nan", "", || async {
        Ok(vec![Point::new("x", f64::NAN)])
    }));
    widgets.push(bar_chart("empty", "", || async { Ok(vec![]) }));
    let x = || vec!["x".to_string()];
    widgets.push(line_series("s-nan", "", move || async move {
        Ok((x(), vec![Series::new("a", [f64::NAN])]))
    }));
    widgets.push(line_series("s-short", "", move || async move {
        Ok((x(), vec![Series::new("a", [1, 2])]))
    }));
    widgets.push(bar_series("s-many", "", || async {
        let many = (0..5).map(|_| Series::new("a", [0; 0])).collect();
        Ok((vec![], many))
    }));
    widgets.push(bar_series("s-empty", "", || async { Ok((vec![], vec![])) }));
    widgets.push(bar_chart("days", "", || async {
        let before = dates().previous();
        assert_eq!(before.until(), dates().from());
        Ok(vec![Point::new(
            before.days()[0].to_string(),
            dates().days().len(),
        )])
    }));
    let panel = app::panel(|_| true).dashboard(widgets).dates(30);
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = broken)]
async fn one_broken_widget_leaves_the_others(app: Application) {
    for (query, first, days) in [
        ("", None, 30),
        ("?from=2024-01-01&to=2024-01-31", Some("2023-12-01"), 31),
    ] {
        let answer = app
            .get(format!("/admin/api/dashboard/days{query}"))
            .await
            .json();
        assert_eq!(answer["points"][0]["value"], days);
        if let Some(first) = first {
            assert_eq!(answer["points"][0]["label"], first);
        }
    }
    let too_many = Panel::new("x", "/admin", |_| true).dates(367);
    assert!(too_many.check().is_err());
    for (name, status) in [
        ("broken", 500),
        ("nan", 500),
        ("s-nan", 500),
        ("s-short", 500),
        ("s-many", 500),
        ("s-empty", 200),
        ("overview", 200),
    ] {
        let url = format!("/admin/api/dashboard/{name}");
        assert_eq!(app.get(&url).await.status().as_u16(), status, "{name}");
    }
    assert_eq!(
        app.get("/admin/api/dashboard/empty").await.text(),
        r#"{"points":[]}"#
    );
}

#[test]
fn plugins_are_checked() {
    use larakit::{Plugin, Preset};
    let bad = |panel: Panel| panel.check().unwrap_err();
    let panel = || Panel::new("x", "/admin", |_| true);
    let with = |manifest: &'static str| panel().plugin(Plugin::new(manifest));
    for (problem, manifest) in [
        ("can't be read", "{"),
        ("plugin id", r#"{"id":"../x"}"#),
        ("a name and a version", r#"{"id":"x","version":"1"}"#),
        ("a name and a version", r#"{"id":"x","name":"x"}"#),
        (
            "protocol 2",
            r#"{"id":"x","name":"x","version":"1","protocol":2}"#,
        ),
        (
            "list rust",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["go"]}"#,
        ),
        (
            "only the embedded UI of Larakit 0.4 loaded",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"ui","script":"plugin.js"}"#,
        ),
        (
            "only the embedded UI of Larakit 0.4 loaded",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"ui","style":""}"#,
        ),
        (
            "but no ui",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"fields":["a"]}"#,
        ),
        (
            "is not a folder below larakit.json",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"../ui","fields":["a"]}"#,
        ),
        (
            "is not a folder below larakit.json",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"/ui","fields":["a"]}"#,
        ),
        (
            "is not a folder below larakit.json",
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"web/../../x","fields":["a"]}"#,
        ),
    ] {
        let got = bad(with(manifest));
        assert!(
            got.starts_with("larakit: ") && got.contains(problem),
            "{problem}: {got}"
        );
    }
    let name = Plugin::new(
        r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"ui","columns":["a/b"]}"#,
    );
    assert!(bad(panel().plugin(name)).contains("a/b"));
    assert!(bad(panel().plugin(app::stars()).plugin(app::stars())).contains("twice"));
    assert!(bad(panel().plugin(app::stars().preset("A b", Preset::default()))).contains("preset"));
    let page = || larakit::Page::new("ratings", "x").load(|| async { Ok(Value::Null) });
    assert!(bad(panel().plugin(app::stars().page(page()))).contains("used twice"));
    let other = larakit::Page::new("other", "x").load(|| async { Ok(Value::Null) });
    assert!(bad(panel().plugin(app::stars().page(other))).contains("does not list the page"));
    let page = || larakit::Page::new("a", "A");
    let chart = || bar_chart("b", "", || async { Ok(vec![]) });
    let act = || larakit::action::Action::new("b", "B", |_: ()| async { Ok(String::new()) });
    let with_page = |page: larakit::Page| {
        Plugin::new(
            r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"ui","pages":["a"]}"#,
        )
        .page(page)
    };
    assert!(bad(panel().plugin(with_page(page()))).contains("no load"));
    let busy = page().load(|| async { Ok(Value::Null) }).widgets([chart()]);
    assert!(bad(panel().plugin(with_page(busy))).contains("for a page of the panel"));
    let loads = page().load(|| async { Ok(Value::Null) });
    assert!(bad(panel().page(loads)).contains("only a page with a component"));
    // A page with a component draws all of it: it loads data and has calls, but no widgets or form.
    let call = || larakit::action::Action::new("go", "Go", |_: ()| async { Ok(String::new()) });
    let drawn = || larakit::Page::new("a", "A").component("pages/A");
    assert!(
        panel()
            .page(drawn().load(|| async { Ok(Value::Null) }).calls([call()]))
            .check()
            .is_ok()
    );
    assert!(
        bad(panel().page(larakit::Page::new("a", "A").component("../A"))).contains(
            "page a: the component \"../A\" is not a path under resources/js/larakit/components"
        )
    );
    assert!(bad(panel().page(drawn().widgets([chart()]))).contains("can't have widgets or a form"));
    assert!(bad(panel().page(larakit::Page::new("a", "A").calls([call()]))).contains("has calls"));
    assert!(
        bad(panel().page(drawn().actions([call()]).calls([call()])))
            .contains("two actions named go")
    );
    let busy = page()
        .load(|| async { Ok(Value::Null) })
        .component("pages/A");
    assert!(bad(panel().plugin(with_page(busy))).contains("a form or a component"));
    assert!(bad(panel().page(larakit::Page::new("a", ""))).contains("no label"));
    assert!(bad(panel().page(larakit::Page::new("A b", "A"))).contains("page name"));
    assert!(bad(panel().page(larakit::Page::new("dashboard", "A"))).contains("page name"));
    assert!(bad(panel().page(page()).page(page())).contains("page name"));
    assert!(bad(panel().page(page().icon("nope"))).contains("nope"));
    assert!(bad(panel().page(page().widgets([chart(), chart()]))).contains("unique name"));
    assert!(bad(panel().page(page().actions([act(), act()]))).contains("two actions"));
    assert!(bad(panel().page(page().actions([act().color("pink")]))).contains("pink"));
    let form = |fields: Vec<larakit::Field<()>>| {
        page().form(
            fields,
            || async { Ok(Value::Null) },
            |_: app::SettingsInput| async { Ok(String::new()) },
        )
    };
    assert!(bad(panel().page(form(vec![]))).contains("no fields"));
    let file = larakit::file_upload("f", "F", |_: &()| Value::Null);
    assert!(bad(panel().page(form(vec![file]))).contains("upload files"));
    let text = || larakit::text_input("a", "A", |_: &()| Value::Null);
    assert!(bad(panel().page(form(vec![text(), text()]))).contains("two fields"));
    let loads = page().load(|| async { Ok(Value::Null) });
    let both = loads.form(
        [text()],
        || async { Ok(Value::Null) },
        |_: app::SettingsInput| async { Ok(String::new()) },
    );
    assert!(bad(panel().plugin(with_page(both))).contains("a form or a component"));
    let posts = || larakit::Resource::new("posts", "Posts", app::Post::query);
    let edit = posts().record_pages([larakit::Page::new("edit", "Edit")]);
    assert!(bad(panel().screen(edit)).contains("other than edit and new"));
    let formed = posts().record_pages([form(vec![text()])]);
    assert!(bad(panel().screen(formed)).contains("only a page of the panel"));
    // A resource's own pages can each be drawn by the application's component, named like a part's.
    use larakit::{ResourcePage, Screen};
    let own = posts().pages([
        ResourcePage::list("posts/List").load(|| async { Ok(Value::Null) }),
        ResourcePage::edit("posts/Edit").load(|_post: app::Post| async { Ok(Value::Null) }),
    ]);
    assert_eq!(
        own.own_pages(),
        vec![("list", "posts/List"), ("edit", "posts/Edit")]
    );
    assert!(
        panel()
            .screen(own)
            .check()
            .err()
            .is_none_or(|e| !e.contains("page"))
    );
    let request = |_: &laravel::http::Request| async { Ok(Value::Null) };
    let with_request = |_: &laravel::http::Request, _: app::Post| async { Ok(Value::Null) };
    let viewable = posts().viewable().pages([
        ResourcePage::create("posts/New").load_with_request(request),
        ResourcePage::view("posts/View").load_with_request(with_request),
    ]);
    assert!(
        panel()
            .screen(viewable)
            .check()
            .err()
            .is_none_or(|e| !e.contains("page"))
    );
    for (pages, problem) in [
        (
            vec![
                ResourcePage::edit("posts/Edit"),
                ResourcePage::edit("posts/Other"),
            ],
            "larakit: posts: page edit is given twice",
        ),
        (
            vec![ResourcePage::edit("")],
            "larakit: posts: page edit: name its component",
        ),
        (
            vec![ResourcePage::edit("../Edit")],
            "posts: page edit: the component \"../Edit\" is not a path under resources/js/larakit/components",
        ),
        (
            vec![ResourcePage::view("posts/View")],
            "larakit: posts: page view: the resource has no view page; make it viewable",
        ),
        (
            vec![
                ResourcePage::list("posts/List").load(|_post: app::Post| async { Ok(Value::Null) }),
            ],
            "larakit: posts: page list: the page has no record, so its load takes none: || async { ... }",
        ),
        (
            vec![ResourcePage::create("posts/New").load_with_request(with_request)],
            "larakit: posts: page create: the page has no record, so its load takes none: || async { ... }",
        ),
        (
            vec![ResourcePage::edit("posts/Edit").load(|| async { Ok(Value::Null) })],
            "larakit: posts: page edit: its load takes the record the page shows: |record| async move { ... }",
        ),
        (
            vec![ResourcePage::edit("posts/Edit").load_with_request(request)],
            "larakit: posts: page edit: its load takes the record the page shows: |record| async move { ... }",
        ),
    ] {
        let got = bad(panel().screen(posts().pages(pages)));
        assert!(got.contains(problem), "{got}");
    }
    // A later call replaces the pages of an earlier one.
    let again = posts()
        .pages([ResourcePage::edit("posts/Edit")])
        .pages([ResourcePage::list("posts/List")]);
    assert_eq!(again.own_pages(), vec![("list", "posts/List")]);
    // The deprecated page_component still works, and a page given there and in pages is given twice.
    #[allow(deprecated)]
    {
        let old = posts()
            .page_component("list", "posts/List")
            .page_component("edit", "posts/Edit");
        assert_eq!(
            old.own_pages(),
            vec![("list", "posts/List"), ("edit", "posts/Edit")]
        );
        assert!(
            panel()
                .screen(old)
                .check()
                .err()
                .is_none_or(|e| !e.contains("page"))
        );
        for (page, component, problem) in [
            (
                "index",
                "posts/List",
                "posts: there is no page \"index\" of a resource; there are list, create, edit, view",
            ),
            ("edit", "", "posts: page edit: name its component"),
            (
                "view",
                "posts/View",
                "posts: page view: the resource has no view page; make it viewable",
            ),
        ] {
            let got = bad(panel().screen(posts().page_component(page, component)));
            assert!(got.contains(problem), "{got}");
        }
        let both = posts()
            .page_component("edit", "posts/Edit")
            .pages([ResourcePage::edit("posts/Other")]);
        let got = bad(panel().screen(both));
        assert!(
            got.contains("larakit: posts: page edit is given twice"),
            "{got}"
        );
    }
    assert!(bad(panel().screen(app::posts())).contains("no installed plugin has the column"));
    let widget = larakit::custom_widget("stars/stars", "a", "", || async { Ok(Value::Null) });
    assert!(bad(panel().plugin(app::stars()).dashboard([widget])).contains("widget type"));
    let column = larakit::custom("stars/stars", "a", "", |_: &app::Post| "");
    let widget = list("a", "", 5, app::Post::query, [column]);
    assert!(bad(panel().dashboard([widget])).contains("column type"));
    let same = bar_chart("stars-average", "", || async { Ok(vec![]) });
    assert!(bad(panel().plugin(app::stars()).dashboard([same])).contains("used twice"));
    let screens = panel()
        .plugin(app::stars().screen(app::posts()))
        .screen(app::posts());
    assert!(bad(screens).contains("used twice"));
    let replacing = |replaces: &str| {
        let manifest = format!(
            r#"{{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"ui","replaces":{replaces}}}"#
        );
        Plugin::new(manifest.leak())
    };
    assert_eq!(replacing(r#"["nav", "form"]"#).check(), Ok(()));
    let unknown = panel().plugin(replacing(r#"["footer"]"#));
    assert!(bad(unknown).contains("not a part"));
    let twice = panel().plugin(replacing(r#"["nav", "nav"]"#));
    assert!(bad(twice).contains("nav twice"));
    let other = Plugin::new(
        r#"{"id":"y","name":"y","version":"1","protocol":1,"languages":["rust"],"ui":"ui","replaces":["nav"]}"#,
    );
    // Plugins may replace the same part: the application's larakit({ plugins }) says which one draws it.
    let both = panel().plugin(replacing(r#"["nav"]"#)).plugin(other);
    assert_eq!(both.check(), Ok(()));
    let ui = Plugin::new(
        r#"{"id":"z","name":"z","version":"1","protocol":1,"languages":["rust"],"ui":"web/ui","replaces":["nav"],"hooks":["topbar.end"]}"#,
    );
    assert_eq!(ui.check(), Ok(()));
    let no_code = r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"replaces":["nav"]}"#;
    assert!(bad(with(no_code)).contains("has no ui"));
    for layout in [
        larakit::Layout {
            nav: "bottom".into(),
            ..Default::default()
        },
        larakit::Layout {
            width: "".into(),
            ..Default::default()
        },
        larakit::Layout {
            form: "modal".into(),
            ..Default::default()
        },
        larakit::Layout {
            groups: "folded".into(),
            ..Default::default()
        },
    ] {
        assert!(bad(panel().layout(layout)).contains("unknown layout"));
    }
    let reserved = larakit::Resource::new("plugins", "", app::Post::query);
    assert!(bad(panel().screen(reserved)).contains("reserved"));
    let theme = || Theme {
        preset: "stars/night".into(),
        ..Theme::default()
    };
    assert!(bad(panel().theme(theme())).contains("preset"));
    assert!(panel().theme(theme()).plugin(app::stars()).check().is_ok());
    assert_eq!(app::stars().check(), Ok(()));
    let mut colors = larakit::Tokens::new();
    colors.insert("bg".into(), "url(x)".into());
    let dark = Preset {
        dark: colors,
        ..Preset::default()
    };
    assert!(app::stars().preset("x", dark).check().is_err());
}

/// The application's own policy, which wins over the panel's.
struct AppPolicy;

impl laravel::http::Middleware for AppPolicy {
    async fn handle(
        &self,
        request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        let mut response = next.run(request).await;
        response.headers_mut().insert(
            "content-security-policy",
            "default-src 'none'".parse().unwrap(),
        );
        Ok(response)
    }
}

fn own_policy() -> Application {
    app::configure_with(app::panel(|_| true).csp("default-src 'self'"))
        .with_middleware(|middleware, _| {
            with_inertia(middleware);
            middleware.web(|web| {
                web.append(AppPolicy);
            });
        })
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// The panel's headers come with every answer (conformance/headers.json); a policy the application sets itself wins
/// over the panel's.
#[laravel::test(app = own_policy)]
async fn security_headers_keep_the_applications_policy(app: Application) {
    let res = app.get("/admin/posts").header("x-inertia", "true").await;
    assert_eq!(res.status().as_u16(), 200);
    assert_eq!(
        res.header("content-security-policy"),
        Some("default-src 'none'")
    );
    assert_eq!(res.header("x-frame-options"), Some("DENY"));
    assert_eq!(res.header("x-robots-tag"), Some("noindex"));
}

/// The test app with a policy of the panel's.
fn with_csp() -> Application {
    app::configure_with(app::panel(|_| true).csp("default-src 'self'"))
        .with_middleware(|middleware, _| with_inertia(middleware))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn signed_out() -> Application {
    app::configure_with(app::panel(|_| false).auth(larakit::app_auth("/login")))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = signed_out)]
async fn login_keeps_the_form_open(app: Application) {
    let page = app.get("/admin").await;
    assert_eq!(page.status().as_u16(), 302);
    assert_eq!(page.headers()["location"], "/login");
    let saved = app
        .put("/admin/api/posts/1")
        .json(serde_json::json!({}))
        .await;
    assert_eq!(saved.status().as_u16(), 401);
    let body: Value = saved.json();
    assert_eq!(body["login"], "/login");
    assert_eq!(app.get("/admin/api/panel").await.status().as_u16(), 401);
}

fn night() -> Application {
    let mut theme = Theme {
        preset: "stars/night".into(),
        ..Theme::default()
    };
    theme.tokens.insert("bg".into(), "#111".into());
    theme.dark.insert("surface".into(), "#222".into());
    app::configure_with(app::panel(|_| true).theme(theme))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = night)]
async fn plugin_presets_and_files(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    for (path, want) in [
        ("theme.light.primary", "#7c3aed"),
        ("theme.light.bg", "#111"),
        ("theme.dark.primary", "#a78bfa"),
        ("theme.dark.bg", "#111"),
        ("theme.dark.surface", "#222"),
        ("theme.dark.radius", "1rem"),
    ] {
        assert_eq!(dig(&body, path), Some(&Value::from(want)), "{path}");
    }
}

fn hidden() -> Application {
    let plugin = larakit::Plugin::new(
        r#"{"id":"x","name":"x","version":"1","protocol":1,"languages":["rust"],"ui":"ui","pages":["open","shut"]}"#,
    )
    .page(larakit::Page::new("open", "Open").load(|| async { Ok(serde_json::json!({})) }))
    .page(larakit::Page::new("shut", "Shut").load(|| async { Ok(serde_json::json!({})) }).allow(|_| false));
    let closed = larakit::Page::new("closed", "Closed")
        .allow(|_| false)
        .widgets([bar_chart("a", "", || async { Ok(vec![]) })])
        .actions([larakit::action::Action::new("b", "B", |_: ()| async {
            Ok(String::new())
        })]);
    app::configure_with(app::panel(|_| true).plugin(plugin).page(closed))
        .with_middleware(|middleware, _| with_inertia(middleware))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = hidden)]
async fn pages_are_guarded(app: Application) {
    for (name, status) in [("open", 200), ("shut", 403), ("gone", 404)] {
        let url = format!("/admin/x/{name}");
        let res = app.get(url).header("x-inertia", "true").await;
        assert_eq!(res.status().as_u16(), status, "{name}");
    }
    assert_eq!(
        app.get("/admin/api/closed/widgets/a")
            .await
            .status()
            .as_u16(),
        403
    );
    let act = app
        .post("/admin/api/closed/actions/b")
        .json(serde_json::json!({}))
        .await;
    assert_eq!(act.status().as_u16(), 403);
    let body: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(dig(&body, "pages.4.type"), Some(&Value::from("x/open")));
    assert_eq!(dig(&body, "pages.5"), None);
}

#[test]
fn choices_are_checked() {
    use larakit::{Choice, nothing, select, select_from, text_input};
    let s = || select("status", "", &[], |p: &app::Post| p.status.clone());
    let from = || {
        select_from(
            "user_id",
            "",
            app::User::query,
            app::User::name,
            |p: &app::Post| p.user_id,
        )
    };
    let name = || text_input("name", "", nothing::<()>);
    let none = |_: app::TopicInput| async { Ok(Choice::new(1, "a")) };
    for (name, field) in [
        (
            "not a select",
            text_input("title", "", |p: &app::Post| p.title.clone()).searchable(),
        ),
        ("native search", s().native().searchable()),
        ("native multiple", s().native().multiple()),
        ("max", s().max_items(2)),
        (
            "twice",
            s().choices([Choice::new("1", "a"), Choice::new(1, "b")]),
        ),
        ("no label", s().choices([Choice::new("a", "")])),
        ("no value", s().choices([Choice::new("", "a")])),
        ("kind", s().choices([Choice::new(1.5, "a")])),
        ("create without fields", from().creating([], none)),
        ("create from a list", s().creating([name()], none)),
        ("allow without create", from().allow_creating(|_| true)),
        ("same key", from().creating([name(), name()], none)),
        (
            "select in create",
            from().creating(
                [select_from(
                    "x",
                    "",
                    app::User::query,
                    app::User::name,
                    nothing::<()>,
                )],
                none,
            ),
        ),
        ("list", from().choices([Choice::new("a", "a")])),
    ] {
        let screen = larakit::Resource::new("posts", "", app::Post::query).form(
            [field],
            |_: app::PostInput| async { Err(laravel::abort(500)) },
            |p: app::Post, _: app::PostInput| async { Ok(p) },
        );
        let problem = Panel::new("x", "/admin", |_| true).screen(screen).check();
        assert!(
            problem.is_err_and(|p| p.starts_with("larakit: field ")),
            "{name}"
        );
    }
}

/// A form that is not JSON must not get around fields that nobody may change.
#[laravel::test(app = create)]
async fn guarded_fields_need_json(app: Application) {
    let response = app
        .post("/admin/api/posts")
        .header("accept", "application/json")
        .form([("title", "x"), ("status", "draft"), ("internal", "stolen")])
        .await;
    assert_eq!(response.status().as_u16(), 415);
}

#[test]
fn bar_is_checked() {
    use larakit::Link;
    let panel = || Panel::new("x", "/admin", |_| true);
    for bad in [
        panel().links([Link::new("", "/x")]),
        panel().user_menu([Link::new("x", "javascript:alert(1)")]),
        panel().links([Link::new("x", "//evil.example")]),
        panel().user_menu([Link::new("x", "https://x.example").post()]),
        panel().links([Link::new("x", "/x").icon("nope")]),
        panel().icon("x", "M0 0\"><script>"),
        panel().logo("//evil.example/x.png"),
        panel().screen(larakit::Resource::new("posts", "", app::Post::query).icon("nope")),
        panel().screen(larakit::Resource::new(
            "notifications",
            "",
            app::Post::query,
        )),
        panel().layout(larakit::Layout {
            topbar: "maybe".into(),
            ..Default::default()
        }),
    ] {
        assert!(bad.check().is_err());
    }
    let good = panel()
        .icon("rocket", "M4 4l8-8")
        .links([Link::new("x", "/").icon("rocket")])
        .logo("/logo.svg");
    assert_eq!(good.check(), Ok(()));
}

fn denied() -> Application {
    app::configure_with(app::panel(|_| true).can(|_, _| false))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// Fails when an address of the panel can be reached without a permission. A new address must
/// ask `Panel::can`, or this test names it.
#[laravel::test(app = denied)]
async fn every_address_asks_can(app: Application) {
    let fill = |uri: &str| {
        [
            ("{id}", "1"),
            ("{action}", "delete"),
            ("{field}", "user_id"),
            ("{filter}", "author"),
            ("{widget}", "overview"),
            ("{page}", "ratings"),
        ]
        .iter()
        .fold(uri.to_owned(), |path, (from, to)| path.replace(from, to))
    };
    let routes: Vec<_> = app
        .routes()
        .iter()
        .filter(|r| r.uri.starts_with("/admin/"))
        // The definition and the search ask each screen: see below and `search_asks_can`.
        .filter(|r| {
            !["/admin/api/panel", "/admin/api/search", "/admin/api/badges"]
                .contains(&r.uri.as_str())
        })
        // A plugin's own requests check for themselves.
        .filter(|r| !r.uri.starts_with("/admin/api/plugins/"))
        // The switch of the previewed role, the choice of tenant (tenant.json) and the catch-alls ask for
        // themselves; light or dark is the visitor's own (signin.json).
        .filter(|r| {
            ![
                "/admin/preview",
                "/admin/tenant",
                "/admin/mode",
                "/admin/{*rest}",
                "/admin/api/{*rest}",
            ]
            .contains(&r.uri.as_str())
        })
        .map(|r| (r.methods.clone(), fill(&r.uri)))
        .collect();
    let mut checked = 0;
    let body = serde_json::json!({ "ids": ["1"], "all": true });
    for (methods, path) in routes {
        for method in methods {
            let response = match method.as_str() {
                "GET" => app.get(&path).header("accept", "application/json").await,
                "POST" => app.post(&path).json(body.clone()).await,
                "PUT" => app.put(&path).json(body.clone()).await,
                _ => continue,
            };
            checked += 1;
            let status = response.status().as_u16();
            assert_eq!(
                status, 403,
                "{method} {path} answered {status} without a permission"
            );
        }
    }
    assert!(checked >= 10, "only {checked} addresses were checked");
    let panel: Value = app.get("/admin/api/panel").await.json();
    for part in ["resources", "dashboard", "pages"] {
        assert_eq!(panel[part], serde_json::json!([]), "{part}");
    }
    assert_eq!(panel["notifications"], Value::Null);
}

fn search_denied() -> Application {
    let panel = Panel::new("x", "/admin", |_| true)
        .plugin(app::stars())
        .screen(app::posts().globally_searchable())
        .can(|_, _| false);
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// The search finds nothing on a screen the visitor may not see.
#[laravel::test(app = search_denied)]
async fn search_asks_can(app: Application) {
    let body: Value = app.get("/admin/api/search?q=post").await.json();
    assert_eq!(body["groups"], serde_json::json!([]));
    // The menu has no number of a screen the visitor may not see.
    let body: Value = app.get("/admin/api/badges").await.json();
    assert_eq!(body["badges"], serde_json::json!({}));
}

fn one_permission() -> Application {
    let given = ["posts.view", "posts.action.delete"];
    app::configure_with(app::panel(|_| true).can(move |_, name| given.contains(&name)))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn may_open_settings() -> Application {
    app::configure_with(app::panel(|_| true).can(|_, name| name == "page.settings"))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// A visitor who may open the page but not save sees the form read only.
#[laravel::test(app = may_open_settings)]
async fn form_page_needs_save(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(dig(&body, "pages.0.name"), Some(&Value::from("settings")));
    assert_eq!(
        dig(&body, "pages.0.form.canSave"),
        Some(&Value::from(false))
    );
    assert_eq!(
        app.get("/admin/api/settings/form").await.status().as_u16(),
        200
    );
    let save = app
        .post("/admin/api/settings/form")
        .json(serde_json::json!({ "name": "x" }))
        .await;
    assert_eq!(save.status().as_u16(), 403);
}

/// Gives only what `can` names.
#[laravel::test(app = one_permission)]
async fn can_opens_one_permission(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(panel["resources"][0]["name"], "posts");
    assert_eq!(panel["resources"][0]["canCreate"], false);
    let list: Value = app.get("/admin/api/posts").await.json();
    assert_eq!(list["data"][1]["can"]["update"], false);
    assert_eq!(
        list["data"][1]["can"]["actions"],
        serde_json::json!(["delete"])
    );
    assert_eq!(
        list["data"][1]["can"]["bulk"],
        serde_json::json!(["delete"])
    );
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();
    let new = serde_json::json!({ "title": "x", "status": "draft" });
    assert_eq!(status(app.post("/admin/api/posts").json(new).await), 403);
    let ids = serde_json::json!({ "ids": ["2"] });
    assert_eq!(
        status(app.post("/admin/api/posts/bulk/publish").json(ids).await),
        403
    );
    let option = serde_json::json!({ "name": "x" });
    assert_eq!(
        status(
            app.post("/admin/api/posts/options/topics")
                .json(option)
                .await
        ),
        403
    );
    let empty = serde_json::json!({});
    assert_eq!(
        status(
            app.post("/admin/api/posts/2/actions/delete")
                .json(empty)
                .await
        ),
        200
    );
}

/// A select in a repeater's row asks at options/{repeater}/{field}. The Go test is the same.
#[laravel::test(app = create)]
async fn options_of_a_row_select(app: Application) {
    let got: Value = app
        .get("/admin/api/posts/options/credits/user_id?search=lin")
        .await
        .json();
    assert_eq!(got["options"][0]["label"], "Linus");
    for path in ["credits/role", "credits/nope", "title/user_id"] {
        let status = app
            .get(format!("/admin/api/posts/options/{path}"))
            .await
            .status()
            .as_u16();
        assert_eq!(status, 404, "{path}");
    }
    let created = app
        .post("/admin/api/posts/options/credits/topic_id")
        .json(serde_json::json!({ "name": "Row topic" }))
        .await;
    assert_eq!(created.status().as_u16(), 201);
    let created: Value = created.json();
    assert_eq!(created["option"]["label"], "Row topic");
    let status = app
        .post("/admin/api/posts/options/credits/user_id")
        .json(serde_json::json!({ "name": "Eve" }))
        .await
        .status()
        .as_u16();
    assert_eq!(status, 404, "add to a select that can't");
    // The other routes of a record are still there.
    let status = app
        .post("/admin/api/posts/1/actions/nope")
        .json(serde_json::json!({}))
        .await
        .status()
        .as_u16();
    assert_ne!(status, 405);
}

#[laravel::test(app = with_roles)]
async fn viewer_gets_labels_held_in_rows(app: Application) {
    larakit::save_role(&role("viewer", "Viewer", &["posts.view"]))
        .await
        .unwrap();
    larakit::give_role("2", "viewer").await.unwrap();
    let options = |query: &'static str| {
        app.get(format!("/admin/api/posts/options/credits/user_id?{query}"))
            .header("x-user", "2")
    };
    let got: Value = options("value=2&record=2").await.json();
    assert_eq!(got["options"][0]["label"], "Linus");
    for query in ["value=1&record=2", "value=2&record=1"] {
        assert_eq!(options(query).await.status().as_u16(), 403, "{query}");
    }
}

/// What the demo panel lets people do. The Go test has the same list.
#[test]
fn permissions_come_from_the_panel() {
    let names: Vec<String> = app::panel(|_| true)
        .permissions()
        .into_iter()
        .inspect(|p| assert!(!p.label.is_empty() && !p.group.is_empty(), "{}", p.name))
        .map(|p| p.name)
        .collect();
    let want = [
        "posts.view",
        "posts.create",
        "posts.update",
        "posts.action.note",
        "posts.action.delete",
        "posts.action.hello",
        "posts.bulk.publish",
        "posts.page.history",
        "posts.page.history.action.look",
        "topics.view",
        "page.reports",
        "page.reports.action.export",
        "page.reports.action.hidden",
        "page.settings",
        "page.settings.save",
        "page.greeting",
        "page.greeting.action.wave",
        "page.greeting.action.greet",
        "page.greeting.action.never",
        "page.stars/ratings",
        "page.stars/ratings.action.thank",
        "widget.overview",
        "widget.by-status",
        "widget.per-day",
        "widget.trend",
        "widget.by-author",
        "widget.latest",
        "widget.secret",
        "widget.stars-average",
        "notifications",
    ];
    assert_eq!(names, want);
}

/// Roles turned on. The visitor is the X-User header, and X-Super makes them a super admin.
fn with_roles() -> Application {
    let roles = larakit::Roles::new(|request: Request| async move {
        Ok(request.header("x-user").map(str::to_owned))
    })
    .super_admin(|request: Request| async move { Ok(request.header("x-super") == Some("1")) });
    app::configure_with(app::panel(|_| true).roles(roles))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

fn role(name: &str, label: &str, permissions: &[&str]) -> larakit::Role {
    larakit::Role {
        name: name.into(),
        label: label.into(),
        permissions: permissions.iter().map(|p| (*p).into()).collect(),
    }
}

#[laravel::test(app = with_roles)]
async fn roles_give_what_they_say(app: Application) {
    let editor = role(
        "editor",
        "Editor",
        &["posts.view", "posts.update", "gone.view"],
    );
    larakit::save_role(&editor).await.unwrap();
    larakit::give_role("7", "editor").await.unwrap();
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();

    // Nobody, and someone without a role, see an empty panel.
    for user in ["", "8"] {
        let panel: Value = app
            .get("/admin/api/panel")
            .header("x-user", user)
            .await
            .json();
        assert_eq!(panel["resources"], serde_json::json!([]), "{user:?}");
        assert_eq!(panel["dashboard"], serde_json::json!([]), "{user:?}");
        assert_eq!(
            status(app.get("/admin/api/posts").header("x-user", user).await),
            403
        );
    }

    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "7")
        .await
        .json();
    assert_eq!(panel["resources"].as_array().map(Vec::len), Some(1));
    assert_eq!(panel["resources"][0]["name"], "posts");
    assert_eq!(panel["resources"][0]["canCreate"], false);
    let list: Value = app
        .get("/admin/api/posts")
        .header("x-user", "7")
        .await
        .json();
    assert_eq!(list["data"][1]["can"]["update"], true);
    assert_eq!(list["data"][1]["can"]["actions"], serde_json::json!([]));
    let new = serde_json::json!({ "title": "x", "status": "draft" });
    assert_eq!(
        status(
            app.post("/admin/api/posts")
                .header("x-user", "7")
                .json(new)
                .await
        ),
        403
    );
    let delete = app
        .post("/admin/api/posts/2/actions/delete")
        .header("x-user", "7");
    assert_eq!(status(delete.json(serde_json::json!({})).await), 403);

    // A role that is taken counts from the next request.
    larakit::take_role("7", "editor").await.unwrap();
    assert_eq!(
        status(app.get("/admin/api/posts").header("x-user", "7").await),
        403
    );

    // Saving replaces the permissions, and deleting takes them from everyone.
    larakit::give_role("7", "editor").await.unwrap();
    larakit::save_role(&role(
        "editor",
        "Editors",
        &["posts.view", "posts.action.delete"],
    ))
    .await
    .unwrap();
    let list: Value = app
        .get("/admin/api/posts")
        .header("x-user", "7")
        .await
        .json();
    assert_eq!(list["data"][1]["can"]["update"], false);
    assert_eq!(
        list["data"][1]["can"]["actions"],
        serde_json::json!(["delete"])
    );
    assert_eq!(larakit::roles_of("7").await.unwrap(), ["editor"]);
    assert!(larakit::give_role("7", "nobody").await.is_err());
    larakit::delete_role("editor").await.unwrap();
    assert_eq!(
        status(app.get("/admin/api/posts").header("x-user", "7").await),
        403
    );
    assert!(larakit::roles_of("7").await.unwrap().is_empty());
}

#[laravel::test(app = with_roles)]
async fn super_admin_still_follows_the_code(app: Application) {
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-super", "1")
        .await
        .json();
    assert_eq!(panel["resources"][0]["canCreate"], true);
    assert_eq!(panel["notifications"]["poll"], 30);
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();
    // The demo's code never lets post 1 be deleted, and hides the topics screen.
    let ids = serde_json::json!({ "ids": ["1"] });
    let bulk = app
        .post("/admin/api/posts/bulk/delete")
        .header("x-super", "1");
    assert_eq!(status(bulk.json(ids).await), 403);
    assert_eq!(
        status(app.get("/admin/api/topics").header("x-super", "1").await),
        403
    );
}

fn super_admins_by_id() -> Application {
    let roles = larakit::Roles::new(|request: Request| async move {
        Ok(request.header("x-user").map(str::to_owned))
    })
    .super_admins(["9"]);
    app::configure_with(app::panel(|_| true).roles(roles))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

#[laravel::test(app = super_admins_by_id)]
async fn super_admins_are_listed_by_id(app: Application) {
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "9")
        .await
        .json();
    assert_eq!(panel["resources"][0]["canCreate"], true);
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "8")
        .await
        .json();
    assert_eq!(panel["resources"], serde_json::json!([]));
}

fn guests_out() -> Application {
    app::configure_with(app::panel(|request| larakit::user_id(request).is_some()))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// Without a login, `user_id` is nobody, so the panel stays shut.
#[laravel::test(app = guests_out)]
async fn user_id_keeps_guests_out(app: Application) {
    assert_eq!(app.get("/admin").await.status().as_u16(), 403);
    assert_eq!(app.get("/admin/api/panel").await.status().as_u16(), 403);
}

#[test]
fn roles_take_the_place_of_can() {
    let roles = larakit::Roles::new(|_: Request| async { Ok(None) });
    let both = Panel::new("Admin", "/admin", |_| true)
        .roles(roles)
        .can(|_, _| true);
    assert!(
        both.check().is_err(),
        "a panel with both roles and can was accepted"
    );
}

/// Keeps the door shut when the permissions can't be read.
#[laravel::test(app = with_roles)]
async fn unreadable_roles_give_nothing(app: Application) {
    larakit::save_role(&role("editor", "Editor", &["posts.view"]))
        .await
        .unwrap();
    larakit::give_role("7", "editor").await.unwrap();
    // Outside a tenanted request, the global roles.
    assert_eq!(larakit::list_roles().await.unwrap().len(), 1);
    let editor = larakit::get_role("editor").await.unwrap().unwrap();
    assert_eq!(editor.permissions, ["posts.view"]);
    assert!(larakit::get_role("nobody").await.unwrap().is_none());
    let status = |r: laravel::testing::TestResponse| r.status().as_u16();
    assert_eq!(
        status(app.get("/admin/api/posts").header("x-user", "7").await),
        200
    );
    laravel::db::query!("DROP TABLE larakit_role_users")
        .statement()
        .await
        .unwrap();
    assert_eq!(
        status(app.get("/admin/api/posts").header("x-user", "7").await),
        403
    );
}

// The panel's own policy doesn't replace a file's sandbox.
#[laravel::test(app = with_csp)]
async fn uploads(app: Application) {
    use laravel::http::client::Attachment;
    let disk = laravel::storage::fake("local").unwrap();
    let url = "/admin/api/posts/uploads/cover";
    let send = |file: Attachment| {
        app.post(url)
            .header("accept", "application/json")
            .attach("file", file)
    };
    // Only the kinds of file the field accepts.
    let text = send(Attachment::from_data("just text", "a.png")).await;
    assert_eq!(text.status().as_u16(), 422);
    let other = app
        .post("/admin/api/posts/uploads/title")
        .attach("file", Attachment::fake_image("a.png", 2, 2))
        .await;
    assert_eq!(other.status().as_u16(), 404);

    let done = send(Attachment::fake_image("a.png", 2, 2)).await;
    assert_eq!(done.status().as_u16(), 201);
    let mine = done.session("larakit.uploads").cloned().unwrap();
    let body: Value = done.json();
    let path = body["value"].as_str().unwrap().to_owned();
    assert_eq!(body["name"], "a.png");
    disk.assert_exists(&path).await;
    let file = app
        .get(format!("/admin/api/posts/files/cover?path={path}"))
        .with_session(serde_json::json!({ "larakit.uploads": mine.clone() }))
        .await;
    assert_eq!(file.status().as_u16(), 200);
    assert!(
        file.header("content-security-policy")
            .unwrap()
            .starts_with("sandbox")
    );
    let outside = app.get("/admin/api/posts/files/cover?path=../.env").await;
    assert_eq!(outside.status().as_u16(), 404);

    // A path this visitor did not upload is refused; their own is kept.
    let post = |cover: Value| {
        app.post("/admin/api/posts")
            .with_session(serde_json::json!({ "larakit.uploads": mine.clone() }))
            .json(serde_json::json!({ "title": "Cover", "status": "draft", "cover": cover }))
    };
    let foreign = post("posts/someone-elses.png".into()).await;
    assert_eq!(foreign.status().as_u16(), 422);
    let two = post(serde_json::json!([path, path])).await;
    assert_eq!(two.status().as_u16(), 422);
    let made = post(path.clone().into()).await;
    assert_eq!(made.status().as_u16(), 201);

    // A file the record lets go of is deleted once the change is saved, and the rest when the
    // record goes.
    let id = made.json()["id"].as_str().unwrap().to_owned();
    let next = send(Attachment::fake_image("b.png", 2, 2)).await;
    let mine = next.session("larakit.uploads").cloned().unwrap();
    let next = next.json()["value"].as_str().unwrap().to_owned();
    let record: Value = app.get(format!("/admin/api/posts/{id}")).await.json();
    let changed = app
        .put(format!("/admin/api/posts/{id}"))
        .header("x-larakit-version", record["version"].as_str().unwrap())
        .with_session(serde_json::json!({ "larakit.uploads": mine }))
        .json(serde_json::json!({ "title": "Cover", "status": "draft", "cover": next }))
        .await;
    assert_eq!(changed.status().as_u16(), 200);
    disk.assert_missing(&path).await;
    disk.assert_exists(&next).await;
    // Someone else gets a file only through a record they may see that has it.
    for (record, want) in [("", 404), (id.as_str(), 200), ("1", 404)] {
        let url = format!("/admin/api/posts/files/cover?path={next}&record={record}");
        assert_eq!(
            app.get(url).await.status().as_u16(),
            want,
            "record {record:?}"
        );
    }
    let gone = app
        .post(format!("/admin/api/posts/{id}/actions/delete"))
        .json(serde_json::json!({}))
        .await;
    assert_eq!(gone.status().as_u16(), 200);
    disk.assert_missing(&next).await;
}

#[test]
fn buttons_are_checked() {
    use larakit::{Button, action::Action};
    let note = || Action::new("note", "Note", |_: app::Post| async { Ok(String::new()) });
    let posts = app::posts;
    for (problem, posts) in [
        (
            r#"has no color "pink""#,
            posts().actions(vec![note().color("pink")]),
        ),
        ("so it needs one", posts().actions(vec![note().icon_only()])),
        (
            "view button has no",
            posts().view_button(Button {
                color: "pink",
                ..Default::default()
            }),
        ),
        (
            "both an icon only and",
            posts().edit_button(Button {
                icon_only: true,
                no_icon: true,
                ..Default::default()
            }),
        ),
    ] {
        let err = Panel::new("x", "/admin", |_| true)
            .screen(posts)
            .check()
            .unwrap_err();
        assert!(err.contains(problem), "{problem}: {err}");
    }
}

fn buttons() -> Application {
    use larakit::{Button, action::Action};
    let posts = app::posts()
        .actions(vec![
            Action::new("ship", "Ship", |_: app::Post| async { Ok(String::new()) })
                .icon("check")
                .color("success")
                .icon_only()
                .in_menu(),
        ])
        .edit_button(Button {
            color: "gray",
            no_icon: true,
            in_menu: true,
            ..Default::default()
        });
    app::configure_with(
        Panel::new("x", "/admin", |_| true)
            .plugin(app::stars())
            .screen(posts),
    )
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

#[laravel::test(app = buttons)]
async fn buttons_are_described(app: Application) {
    let body: Value = app.get("/admin/api/panel").await.json();
    let posts = &body["resources"][0];
    assert_eq!(posts["actions"][0]["color"], "success");
    assert_eq!(posts["actions"][0]["iconOnly"], true);
    assert_eq!(posts["actions"][0]["place"], "menu");
    assert_eq!(posts["table"]["editButton"]["color"], "gray");
    assert_eq!(posts["table"]["editButton"]["noIcon"], true);
    assert_eq!(posts["table"]["editButton"]["inMenu"], true);
}

fn searched(hide: &'static str) -> Application {
    let posts = app::posts()
        .globally_searchable()
        .allow_view_record(move |_, post: &app::Post| post.title != hide);
    app::configure_with(
        Panel::new("x", "/admin", |_| true)
            .plugin(app::stars())
            .screen(posts),
    )
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

fn search_shows_all() -> Application {
    searched("")
}

fn search_hides_one() -> Application {
    searched("Post 07")
}

#[laravel::test(app = search_shows_all)]
async fn global_search_finds_records(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(panel["resources"][0]["globalSearch"], true);
    let body: Value = app.get("/admin/api/search?q=post%2007").await.json();
    assert_eq!(body["groups"][0]["screen"], "posts");
    assert_eq!(body["groups"][0]["label"], "Posts");
    assert_eq!(body["groups"][0]["results"][0]["title"], "Post 07");
    let created = app
        .post("/admin/api/posts")
        .json(serde_json::json!({ "title": "üç", "status": "draft", "note": "" }))
        .await;
    assert_eq!(created.status().as_u16(), 201);
    for query in ["uc", "UC", "%C3%9C%C3%87"] {
        let body: Value = app.get(format!("/admin/api/search?q={query}")).await.json();
        assert_eq!(body["groups"][0]["results"][0]["title"], "üç", "{query}");
    }
    let one: Value = app.get("/admin/api/search?q=p").await.json();
    assert_eq!(one["groups"], serde_json::json!([]));
    let long = format!("/admin/api/search?q={}", "a".repeat(101));
    let too_long = app.get(&long).header("accept", "application/json").await;
    assert_eq!(too_long.status().as_u16(), 422);
}

#[laravel::test(app = search_hides_one)]
async fn global_search_keeps_hidden_records(app: Application) {
    let body: Value = app.get("/admin/api/search?q=post%2007").await.json();
    assert_eq!(body["groups"], serde_json::json!([]));
}

#[test]
fn global_search_needs_a_searchable_column() {
    let posts = larakit::Resource::new("posts", "Posts", app::Post::query)
        .columns(vec![text("title", "Title", |p: &app::Post| {
            p.title.clone()
        })])
        .globally_searchable();
    let err = Panel::new("x", "/admin", |_| true)
        .screen(posts)
        .check()
        .unwrap_err();
    assert!(err.contains("needs a searchable column"), "{err}");
}

/// Reads a file of the shared protocol, which only the Larakit repository has: the read-only
/// larakit-rust copy skips the tests that need it.
fn protocol_file(path: &str) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipped: the protocol files are in the Larakit repository");
            None
        }
        Err(e) => panic!("{path}: {e}"),
    }
}

#[test]
fn cents_are_for_money() {
    let panel = |column: larakit::Column<app::Post>| {
        Panel::new("x", "/admin", |_| true)
            .screen(larakit::Resource::new("posts", "Posts", app::Post::query).columns([column]))
            .check()
    };
    let title = || text("title", "Title", |p: &app::Post| p.title.clone());
    assert_eq!(panel(title().money("EUR").cents()), Ok(()));
    let got = panel(title().number(2).cents()).unwrap_err();
    assert!(got.contains("only money"), "{got}");
}

#[test]
fn locales_match_the_protocol() {
    let Some(raw) = protocol_file("../protocol/locales.json") else {
        return;
    };
    let proto: Value = serde_json::from_str(&raw).unwrap();
    let expected: Vec<&str> = proto["locales"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(larakit::LOCALES, expected.as_slice());
}

#[laravel::input]
#[validate(anyone)]
struct ComposeIn {
    body: String,
    color: String,
}

fn localized_panel() -> Application {
    let tmp = std::env::temp_dir().join(format!("larakit-rust-lang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("tr.json"),
        r#"{"nav.dashboard": "Kontrol Paneli"}"#,
    )
    .unwrap();
    std::fs::write(
        tmp.join("eo.json"),
        r#"{"_dir": "rtl", "nav.dashboard": "Panelo"}"#,
    )
    .unwrap();

    let page = larakit::Page::new("compose", "Compose")
        .form(
            [larakit::section(
                "Content",
                [
                    larakit::rich_editor("body", "Body", larakit::nothing)
                        .toolbar(["bold", "italic", "link"]),
                    larakit::text_input("color", "Accent", larakit::nothing).color(),
                ],
            )
            .columns(2)],
            || async {
                Ok(serde_json::json!({
                    "body": "<p>Hi</p>",
                    "color": "#0e7a4d",
                }))
            },
            |_: ComposeIn| async { Ok("Saved.".into()) },
        )
        .form_columns(2);

    let panel = Panel::new("Larakit", "/admin", |_| true)
        .lang_dir(tmp.to_string_lossy().into_owned())
        .locale("eo")
        .locale_by(|r| {
            r.uri()
                .query()
                .and_then(|q| {
                    q.split('&')
                        .find_map(|p| p.strip_prefix("lang="))
                        .map(str::to_string)
                })
                .unwrap_or_default()
        })
        .translations("tr", [("form.save", "Kaydet Özel")])
        .translations_by(|r, _| {
            if r.uri().query().is_some_and(|q| q.contains("req=1")) {
                std::collections::HashMap::from([("form.save".into(), "İstek Özel".into())])
            } else {
                std::collections::HashMap::new()
            }
        })
        .layout(larakit::Layout {
            loading_delay: 0,
            ..larakit::Layout::default()
        })
        .page(page);

    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .create()
}

#[laravel::test(app = localized_panel)]
async fn locales_are_checked_and_served(app: Application) {
    assert!(
        Panel::new("x", "/admin", |_| true)
            .no_lang_dir()
            .locale("xx_NOPE")
            .check()
            .is_err()
    );

    let eo: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(eo["locale"], "eo");
    assert_eq!(eo["dir"], "rtl");
    assert_eq!(eo["messages"]["nav.dashboard"], "Panelo");
    assert_eq!(eo["messages"]["_dir"], Value::Null);
    assert_eq!(eo["messages"]["form.cancel"], "Cancel");
    assert_eq!(eo["layout"]["loadingDelay"], 0);
    assert_eq!(eo["pages"][0]["form"]["columns"], 2);
    assert_eq!(eo["pages"][0]["form"]["items"][0]["type"], "section");
    assert_eq!(eo["pages"][0]["form"]["fields"][0]["type"], "rich");
    assert_eq!(
        eo["pages"][0]["form"]["fields"][1]["look"]["input"],
        "color"
    );

    let tr: Value = app.get("/admin/api/panel?lang=tr-TR").await.json();
    assert_eq!(tr["locale"], "tr");
    assert_eq!(tr["dir"], "ltr");
    assert_eq!(tr["messages"]["nav.dashboard"], "Kontrol Paneli");
    assert_eq!(tr["messages"]["form.save"], "Kaydet Özel");

    let tr_req: Value = app.get("/admin/api/panel?lang=tr&req=1").await.json();
    assert_eq!(tr_req["messages"]["form.save"], "İstek Özel");

    // The server's own messages are in the visitor's language too.
    let long = format!("/admin/api/search?lang=tr&q={}", "a".repeat(101));
    let too_long = app.get(&long).header("accept", "application/json").await;
    assert_eq!(too_long.status().as_u16(), 422);
    let body: Value = too_long.json();
    assert_eq!(body["errors"]["q"][0], "En fazla 100 harfle arayın.");
}

#[test]
fn every_locale_has_every_text() {
    let read = |code: &str| -> std::collections::HashMap<String, String> {
        let path = format!("{}/locales/{code}.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    };
    let en = read("en");
    for code in larakit::LOCALES {
        let m = read(code);
        let missing: Vec<_> = en.keys().filter(|k| !m.contains_key(*k)).collect();
        assert!(missing.is_empty(), "{code} has no {missing:?}");
    }
}

/// Every address of the role screen needs the `roles.view` permission.
#[laravel::test(app = with_role_screen)]
async fn every_role_address_asks_permission(app: Application) {
    larakit::save_role(&role("editor", "Editor", &["posts.view"]))
        .await
        .unwrap();
    larakit::give_role("7", "editor").await.unwrap();
    let routes: Vec<_> = app
        .routes()
        .iter()
        .filter(|r| r.uri.starts_with("/admin/api/roles"))
        .map(|r| {
            let path = r.uri.replace("{id}", "1").replace("{action}", "delete");
            (r.methods.clone(), path)
        })
        .collect();
    let body = serde_json::json!({ "name": "x", "label": "X", "user": "3" });
    let mut checked = 0;
    for (methods, path) in routes {
        for method in methods {
            let request = match method.as_str() {
                "GET" => app.get(&path),
                "POST" => app.post(&path).json(body.clone()),
                "PUT" => app.put(&path).json(body.clone()),
                "DELETE" => app.delete(&path),
                _ => continue,
            };
            let response = request
                .header("accept", "application/json")
                .header("x-user", "7")
                .await;
            checked += 1;
            let status = response.status().as_u16();
            assert_eq!(
                status, 403,
                "{method} {path} answered {status} without the roles permission"
            );
        }
    }
    assert!(checked >= 6, "only {checked} addresses were checked");
    let panel: Value = app
        .get("/admin/api/panel")
        .header("x-user", "7")
        .await
        .json();
    let names: Vec<&str> = panel["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["name"].as_str())
        .collect();
    assert!(!names.contains(&"roles"), "{names:?}");
}

static SHOP: std::sync::Mutex<Option<(String, bool, String)>> = std::sync::Mutex::new(None);

/// A page form whose fields have rules for who sees and changes them.
fn with_shop_form() -> Application {
    let nothing = |_: &()| Value::Null;
    let page = larakit::Page::new("shop", "Shop").form(
        [
            larakit::text_input("name", "Name", nothing),
            larakit::toggle("open", "Open", |_: &()| false).allow_see(|_| false),
            larakit::text_input("about", "About", nothing).allow_change(|_| false),
        ],
        || async { Ok(serde_json::json!({ "name": "shop", "open": true, "about": "kept" })) },
        |input: app::SettingsInput| async move {
            *SHOP.lock().unwrap() = Some((input.name, input.open, input.about));
            Ok("Saved.".to_string())
        },
    );
    app::configure_with(app::panel(|_| true).page(page))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

/// What a visitor may not see isn't sent to them, and what they may not change, or what is no
/// field, never reaches save.
#[laravel::test(app = with_shop_form)]
async fn page_form_keeps_field_rules(app: Application) {
    let values: Value = app.get("/admin/api/shop/form").await.json();
    assert_eq!(values["values"].get("open"), None);
    assert_eq!(values["values"]["about"], "kept");
    let save = app
        .post("/admin/api/shop/form")
        .json(serde_json::json!({ "name": "x", "open": false, "about": "evil", "extra": 1 }))
        .await;
    assert_eq!(save.status().as_u16(), 200);
    let saved = SHOP.lock().unwrap().clone();
    assert_eq!(saved, Some(("x".into(), true, "kept".into())));
}

#[test]
fn extended_tones_variants_tokens_and_parts_are_checked() {
    let post = larakit::Resource::new("posts", "Posts", app::Post::query)
        .columns([
            larakit::text("title", "Title", |p: &app::Post| p.title.clone()),
            larakit::badge("status", "Status", |p: &app::Post| p.status.clone()).colors([
                ("a", "indigo"),
                ("b", "purple"),
                ("c", "rose"),
                ("d", "orange"),
                ("e", "teal"),
                ("f", "cyan"),
            ]),
        ])
        .actions([
            larakit::action::Action::new("pub", "Publish", |_: app::Post| async {
                Ok(String::new())
            })
            .color("indigo")
            .solid()
            .size("sm"),
        ])
        .bulk_actions([
            larakit::action::Bulk::new("arch", "Archive", |_: Vec<app::Post>| async {
                Ok(String::new())
            })
            .color("teal")
            .outline()
            .size("xs"),
        ])
        .view_button(larakit::Button {
            color: "cyan",
            variant: "ghost",
            size: "sm",
            ..Default::default()
        })
        .edit_button(larakit::Button {
            color: "rose",
            variant: "link",
            size: "xs",
            ..Default::default()
        })
        .form(
            [
                larakit::toggle_buttons("status", "Status", &[], |p: &app::Post| p.status.clone())
                    .choices([
                        larakit::Choice::new("a", "A"),
                        larakit::Choice::new("b", "B"),
                    ])
                    .colors([("a", "indigo"), ("b", "rose")])
                    .solid()
                    .size("md"),
            ],
            |_: app::PostInput| async { Err(laravel::abort(500)) },
            |p: app::Post, _: app::PostInput| async { Ok(p) },
        );

    let mut theme = larakit::Theme::default();
    theme.tokens.insert("surface-2".into(), "#f3f4f6".into());
    theme.tokens.insert("btn-radius".into(), "9999px".into());

    assert!(
        Panel::new("x", "/admin", |_| true)
            .theme(theme)
            .screen(post)
            .plugin(
                larakit::Plugin::new(
                    r#"{"id":"ui","name":"UI","version":"1.0.0","protocol":1,"languages":["rust"],"ui":"ui","replaces":["nav","topbar","header","breadcrumb","table","cell","badge","empty","pagination","filters","form","field","button","section","tabs","modal","dashboard","widget","stat","toast","loading"]}"#,
                )
            )
            .check()
            .is_ok()
    );

    assert!(
        Panel::new("x", "/admin", |_| true)
            .screen(
                larakit::Resource::new("posts", "Posts", app::Post::query).actions([
                    larakit::action::Action::new("bad", "Bad", |_: app::Post| async {
                        Ok(String::new())
                    })
                    .variant("3d")
                ])
            )
            .check()
            .is_err()
    );
    assert!(
        Panel::new("x", "/admin", |_| true)
            .screen(
                larakit::Resource::new("posts", "Posts", app::Post::query).form(
                    [
                        larakit::toggle_buttons("status", "Status", &[], |p: &app::Post| p
                            .status
                            .clone())
                        .choices([larakit::Choice::new("a", "A")])
                        .variant("ghost"),
                    ],
                    |_: app::PostInput| async { Err(laravel::abort(500)) },
                    |p: app::Post, _: app::PostInput| async { Ok(p) },
                )
            )
            .check()
            .is_err()
    );
}

#[laravel::test(app = empty_filter_app)]
async fn empty_filter_filters_null_and_non_null_rows(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(
        dig(&panel, "resources.0.filters.0.options.0.label"),
        Some(&Value::from("With tags"))
    );
    assert_eq!(
        dig(&panel, "resources.0.filters.0.options.1.label"),
        Some(&Value::from("Without tags"))
    );

    let before_all: Value = app.get("/admin/api/posts").await.json();
    let before_yes: Value = app.get("/admin/api/posts?filter.tags=yes").await.json();
    let before_no: Value = app.get("/admin/api/posts?filter.tags=no").await.json();
    assert_eq!(
        before_yes["total"].as_u64().unwrap() + before_no["total"].as_u64().unwrap(),
        before_all["total"].as_u64().unwrap()
    );

    let with_tags = app
        .post("/admin/api/posts")
        .json(serde_json::json!({ "title": "Tagged", "status": "draft", "tags": ["rust"] }))
        .await;
    assert_eq!(with_tags.status().as_u16(), 201);
    let without_tags = app
        .post("/admin/api/posts")
        .json(serde_json::json!({ "title": "Untagged", "status": "draft" }))
        .await;
    assert_eq!(without_tags.status().as_u16(), 201);

    let yes: Value = app
        .get("/admin/api/posts?filter.tags=yes&sort=-id")
        .await
        .json();
    assert_eq!(
        yes["total"].as_u64().unwrap(),
        before_yes["total"].as_u64().unwrap() + 1
    );
    assert_eq!(yes["data"][0]["cells"]["title"], "Tagged");

    let no: Value = app
        .get("/admin/api/posts?filter.tags=no&sort=-id")
        .await
        .json();
    assert_eq!(
        no["total"].as_u64().unwrap(),
        before_no["total"].as_u64().unwrap() + 1
    );
    assert_eq!(no["data"][0]["cells"]["title"], "Untagged");

    let bad = app
        .get("/admin/api/posts?filter.tags=maybe")
        .header("accept", "application/json")
        .await;
    assert_eq!(bad.status().as_u16(), 422);
}

fn empty_filter_app() -> Application {
    let posts = larakit::Resource::new("posts", "Posts", app::Post::query)
        .columns([
            text("id", "ID", |p: &app::Post| p.id).sortable(app::Post::id),
            text("title", "Title", |p: &app::Post| p.title.clone()),
        ])
        .filters([larakit::empty_filter("tags", "Tags", app::Post::tags)
            .labels("With tags", "Without tags")])
        .form(
            [
                larakit::text_input("title", "Title", |p: &app::Post| p.title.clone()),
                larakit::text_input("status", "Status", |p: &app::Post| p.status.clone()),
                larakit::select("tags", "Tags", &["rust", "go"], |p: &app::Post| {
                    serde_json::json!(p.tags.as_ref().map(|t| &t.0))
                })
                .multiple(),
            ],
            |input: app::PostInput| async move {
                laravel::model::create!(app::Post {
                    credits: laravel::db::Json(Vec::new()),
                    user_id: 1,
                    title: input.title,
                    status: input.status,
                    note: String::new(),
                    group: String::new(),
                    rating: "0".to_string(),
                    category: "guide".to_string(),
                    tags: input.tags.map(laravel::db::Json),
                    featured: false,
                    priority: 0,
                    visibility: "everyone".to_string(),
                    layout: "narrow".to_string(),
                    publish_on: None,
                    remind_at: None,
                    code: String::new(),
                    internal: String::new(),
                    cover: String::new(),
                })
                .await
            },
            |p: app::Post, _: app::PostInput| async { Ok(p) },
        );

    let panel = Panel::new("EmptyFilter", "/admin", |_| true).screen(posts);
    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .refresh_database()
        .create()
}

const EMBEDDED_LANGS: &[(&str, &[u8])] = &[
    (
        "tr.json",
        br#"{"nav.dashboard":"FS Panel","form.save":"FS Kaydet","table.new":"FS Yeni"}"#,
    ),
    (
        "vendor/larakit/fr.json",
        br#"{"nav.dashboard":"Panneau Vendor"}"#,
    ),
    ("zz.json", br#"{"_dir":"rtl","nav.dashboard":"Zeta"}"#),
];

fn lang_fs_panel() -> Application {
    let tmp = std::env::temp_dir().join(format!("larakit-rust-langfs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("tr.json"), r#"{"nav.dashboard":"Dir Panel"}"#).unwrap();

    let fs = laravel::embed::Embedded::__new("", EMBEDDED_LANGS);
    let panel = Panel::new("LangFS", "/admin", |_| true)
        .lang_fs(fs)
        .lang_dir(tmp.to_string_lossy().into_owned())
        .locale("zz")
        .locale_by(|r| {
            r.uri()
                .query()
                .and_then(|q| {
                    q.split('&')
                        .find_map(|p| p.strip_prefix("lang="))
                        .map(str::to_string)
                })
                .unwrap_or_default()
        })
        .translations("tr", [("form.save", "Map Kaydet")])
        .translations_by(|r, _| {
            if r.uri().query().is_some_and(|q| q.contains("req=1")) {
                std::collections::HashMap::from([("form.save".into(), "Req Kaydet".into())])
            } else {
                std::collections::HashMap::new()
            }
        });

    app::configure_with(panel)
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .create()
}

#[laravel::test(app = lang_fs_panel)]
async fn lang_fs_is_checked_and_precedence_matches_go(app: Application) {
    let bad_fs = laravel::embed::Embedded::__new("", &[("tr.json", b"{not valid json")]);
    assert!(
        Panel::new("x", "/admin", |_| true)
            .no_lang_dir()
            .lang_fs(bad_fs)
            .check()
            .is_err()
    );

    let zz: Value = app.get("/admin/api/panel").await.json();
    assert_eq!(zz["locale"], "zz");
    assert_eq!(zz["dir"], "rtl");
    assert_eq!(zz["messages"]["nav.dashboard"], "Zeta");
    assert_eq!(zz["messages"]["form.cancel"], "Cancel");

    let fr: Value = app.get("/admin/api/panel?lang=fr").await.json();
    assert_eq!(fr["locale"], "fr");
    assert_eq!(fr["messages"]["nav.dashboard"], "Panneau Vendor");

    // Precedence: built-in < lang_fs < lang_dir < translations < translations_by
    let tr: Value = app.get("/admin/api/panel?lang=tr").await.json();
    assert_eq!(tr["messages"]["table.new"], "FS Yeni");
    assert_eq!(tr["messages"]["nav.dashboard"], "Dir Panel");
    assert_eq!(tr["messages"]["form.save"], "Map Kaydet");

    let tr_req: Value = app.get("/admin/api/panel?lang=tr&req=1").await.json();
    assert_eq!(tr_req["messages"]["form.save"], "Req Kaydet");
}

#[laravel::test(app = create)]
async fn optimistic_lock_version_is_deterministic_sha256(app: Application) {
    let first: Value = app.get("/admin/api/posts/1").await.json();
    let second: Value = app.get("/admin/api/posts/1").await.json();
    let v1 = first["version"].as_str().unwrap();
    let v2 = second["version"].as_str().unwrap();
    assert_eq!(v1.len(), 64);
    assert!(
        v1.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    assert_eq!(v1, v2);

    let updated = app
        .put("/admin/api/posts/1")
        .header("x-larakit-version", v1)
        .json(serde_json::json!({ "title": "Renamed", "status": "draft" }))
        .await;
    assert_eq!(updated.status().as_u16(), 200);

    let stale = app
        .put("/admin/api/posts/1")
        .header("x-larakit-version", v1)
        .json(serde_json::json!({ "title": "Again", "status": "draft" }))
        .await;
    assert_eq!(stale.status().as_u16(), 409);
    let body: Value = stale.json();
    let v3 = body["version"].as_str().unwrap();
    assert_eq!(v3.len(), 64);
    assert_ne!(v3, v1);
}

#[test]
fn action_ask_and_page_form_are_checked_at_panel_check() {
    use larakit::action::Action;
    use larakit::{Choice, Page, hidden_field, nothing, select, select_from, text_input, textarea};

    // Constructing Action::ask with hidden or file fields must not panic.
    let make_row = |fields: Vec<larakit::Field<()>>| {
        Action::ask(
            "bad",
            "Bad",
            fields,
            |_: app::Post, _: app::NoteInput| async { Ok(String::new()) },
        )
    };
    let make_header = |fields: Vec<larakit::Field<()>>| {
        Action::ask("bad", "Bad", fields, |_: (), _: app::NoteInput| async {
            Ok(String::new())
        })
    };
    let none = |_: app::TopicInput| async { Ok(Choice::new(1, "a")) };
    let bad_fields = || {
        vec![
            ("hidden", vec![hidden_field("h", nothing)]),
            (
                "remote",
                vec![select_from(
                    "user_id",
                    "User",
                    app::User::query,
                    app::User::name,
                    nothing,
                )],
            ),
            (
                "creating",
                vec![
                    select("s", "S", &["a"], nothing)
                        .creating([text_input("name", "Name", nothing)], none),
                ],
            ),
            (
                "choosing",
                vec![select("s", "S", &["a"], nothing).native().searchable()],
            ),
            (
                "duplicate",
                vec![
                    text_input("dup", "A", nothing),
                    text_input("dup", "B", nothing),
                ],
            ),
            ("field check", vec![textarea("bio", "Bio", nothing).email()]),
        ]
    };

    for (label, fields) in bad_fields() {
        let err = Panel::new("x", "/admin", |_| true)
            .screen(
                larakit::Resource::new("posts", "Posts", app::Post::query)
                    .actions([make_row(fields)]),
            )
            .check();
        assert!(err.is_err(), "row action should fail check for {label}");
    }
    for (label, fields) in bad_fields() {
        let err = Panel::new("x", "/admin", |_| true)
            .screen(
                larakit::Resource::new("posts", "Posts", app::Post::query)
                    .header_actions([make_header(fields)]),
            )
            .check();
        assert!(err.is_err(), "header action should fail check for {label}");
    }
    for (label, fields) in bad_fields() {
        let err = Panel::new("x", "/admin", |_| true)
            .page(Page::new("tools", "Tools").actions([make_header(fields)]))
            .check();
        assert!(err.is_err(), "page action should fail check for {label}");
    }

    // PageForm fields must also validate choices via choosing.check().
    let bad_page_form = Panel::new("x", "/admin", |_| true)
        .page(Page::new("tools", "Tools").form(
            [select("s", "S", &["a"], nothing).native().searchable()],
            || async { Ok(serde_json::json!({ "s": "a" })) },
            |_: app::FieldsInput| async { Ok(String::new()) },
        ))
        .check();
    assert!(bad_page_form.is_err());
}

fn new_fields_panel() -> Application {
    use larakit::{
        Choice, Page, Resource, callout, code_editor, key_value, markdown_editor, nothing,
        one_time_code, repeater, rich_editor, select, slider, step, tags_input, text_input,
        toggle_buttons, wizard,
    };

    let resource = Resource::new("posts", "Posts", app::Post::query).form(
        [
            callout("Publishing notice")
                .description("Changes go live immediately.")
                .icon("warning")
                .color("warning"),
            wizard([
                step(
                    "Basics",
                    [
                        text_input("title", "Title", |p: &app::Post| p.title.clone()).required(),
                        tags_input("tags", "Tags", |p: &app::Post| {
                            serde_json::json!(p.tags.as_ref().map(|t| &t.0))
                        })
                        .separator(",")
                        .suggestions(["go", "rust"])
                        .min_items(1)
                        .max_items(5)
                        .tone("indigo")
                        .placeholder("Add tag"),
                        key_value("meta", "Metadata", nothing)
                            .key_label("Key")
                            .value_label("Value")
                            .key_placeholder("k")
                            .value_placeholder("v")
                            .add_label("Add pair")
                            .disable_editing_keys()
                            .disable_editing_values()
                            .reorderable(),
                        toggle_buttons(
                            "status",
                            "Status",
                            &["draft", "published"],
                            |p: &app::Post| p.status.clone(),
                        )
                        .full_width(),
                        select("kind", "Kind", &[], nothing)
                            .choices([Choice::new("a", "A").icon("check")]),
                    ],
                )
                .description("Core fields")
                .icon("edit")
                .badge("Required")
                .badge_color("primary"),
                step(
                    "Advanced",
                    [
                        repeater(
                            "items",
                            "Items",
                            [
                                text_input("name", "Name", nothing).required(),
                                select("role", "Role", &["admin", "user"], nothing),
                            ],
                            nothing,
                        )
                        .min_items(1)
                        .max_items(4)
                        .add_label("Add row")
                        .reorderable()
                        .item_label("name")
                        .collapsed()
                        .cloneable()
                        .table()
                        .columns(2),
                        slider("score", "Score", |p: &app::Post| p.priority)
                            .min(0)
                            .max(100)
                            .step(5)
                            .range()
                            .marks()
                            .tone("success"),
                        code_editor("code", "Code", |_: &app::Post| Option::<String>::None)
                            .language("rust")
                            .wrap()
                            .rows(12),
                        markdown_editor("md", "Markdown", |_: &app::Post| Option::<String>::None)
                            .min_height(120)
                            .max_height(400),
                        rich_editor("body", "Body", |p: &app::Post| p.note.clone())
                            .min_height(100)
                            .max_height(300),
                        one_time_code("otp", "OTP", |_: &app::Post| Option::<String>::None)
                            .length(6)
                            .numeric()
                            .submit_on_completion(),
                    ],
                )
                .description("Markup & verification")
                .icon("code"),
            ])
            .skippable(),
        ],
        |_: app::FieldsInput| async { Err(laravel::abort(500)) },
        |p: app::Post, _: app::FieldsInput| async { Ok(p) },
    );

    let bare_page = Page::new("bare", "Bare").form(
        [
            tags_input("tags", "Tags", nothing),
            key_value("meta", "Meta", nothing),
            slider("score", "Score", nothing),
            code_editor("code", "Code", nothing),
            markdown_editor("md", "Markdown", nothing),
            one_time_code("otp", "OTP", nothing),
        ],
        || async { Ok(serde_json::json!({})) },
        |_: app::FieldsInput| async { Ok(String::new()) },
    );

    app::configure_with(
        Panel::new("Fields", "/admin", |_| true)
            .screen(resource)
            .page(bare_page),
    )
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

#[laravel::test(app = new_fields_panel)]
async fn new_form_fields_and_layout_groups_serialize_accurately(app: Application) {
    let panel: Value = app.get("/admin/api/panel").await.json();

    // Unset look omits `look` key on bare new fields.
    for i in 0..6 {
        assert_eq!(
            dig(&panel, &format!("pages.0.form.fields.{i}.look")),
            None,
            "expected look to be omitted on bare field {i}"
        );
    }

    let checks: &[(&str, Value)] = &[
        ("resources.0.form.items.0.type", Value::from("callout")),
        (
            "resources.0.form.items.0.heading",
            Value::from("Publishing notice"),
        ),
        (
            "resources.0.form.items.0.description",
            Value::from("Changes go live immediately."),
        ),
        ("resources.0.form.items.0.icon", Value::from("warning")),
        ("resources.0.form.items.0.color", Value::from("warning")),
        ("resources.0.form.items.1.type", Value::from("wizard")),
        ("resources.0.form.items.1.skippable", Value::from(true)),
        ("resources.0.form.items.1.items.0.type", Value::from("step")),
        (
            "resources.0.form.items.1.items.0.heading",
            Value::from("Basics"),
        ),
        (
            "resources.0.form.items.1.items.0.description",
            Value::from("Core fields"),
        ),
        ("resources.0.form.items.1.items.0.icon", Value::from("edit")),
        (
            "resources.0.form.items.1.items.0.badge",
            Value::from("Required"),
        ),
        (
            "resources.0.form.items.1.items.0.badgeColor",
            Value::from("primary"),
        ),
        ("resources.0.form.items.1.items.1.type", Value::from("step")),
        (
            "resources.0.form.items.1.items.1.heading",
            Value::from("Advanced"),
        ),
        // tags
        ("resources.0.fields.1.type", Value::from("tags")),
        ("resources.0.fields.1.look.separator", Value::from(",")),
        ("resources.0.fields.1.look.suggestions.0", Value::from("go")),
        (
            "resources.0.fields.1.look.suggestions.1",
            Value::from("rust"),
        ),
        ("resources.0.fields.1.look.minItems", Value::from(1)),
        ("resources.0.fields.1.look.maxItems", Value::from(5)),
        ("resources.0.fields.1.look.color", Value::from("indigo")),
        (
            "resources.0.fields.1.look.placeholder",
            Value::from("Add tag"),
        ),
        // keyvalue
        ("resources.0.fields.2.type", Value::from("keyvalue")),
        ("resources.0.fields.2.look.keyLabel", Value::from("Key")),
        ("resources.0.fields.2.look.valueLabel", Value::from("Value")),
        ("resources.0.fields.2.look.keyPlaceholder", Value::from("k")),
        (
            "resources.0.fields.2.look.valuePlaceholder",
            Value::from("v"),
        ),
        (
            "resources.0.fields.2.look.addLabel",
            Value::from("Add pair"),
        ),
        ("resources.0.fields.2.look.editableKeys", Value::from(false)),
        (
            "resources.0.fields.2.look.editableValues",
            Value::from(false),
        ),
        ("resources.0.fields.2.look.reorderable", Value::from(true)),
        // toggle buttons fullWidth
        ("resources.0.fields.3.type", Value::from("buttons")),
        ("resources.0.fields.3.look.fullWidth", Value::from(true)),
        // Choice::icon
        ("resources.0.fields.4.options.0.icon", Value::from("check")),
        // repeater
        ("resources.0.fields.5.type", Value::from("repeater")),
        (
            "resources.0.fields.5.look.fields.0.key",
            Value::from("name"),
        ),
        (
            "resources.0.fields.5.look.fields.0.look.required",
            Value::from(true),
        ),
        (
            "resources.0.fields.5.look.fields.1.key",
            Value::from("role"),
        ),
        ("resources.0.fields.5.look.minItems", Value::from(1)),
        ("resources.0.fields.5.look.maxItems", Value::from(4)),
        ("resources.0.fields.5.look.addLabel", Value::from("Add row")),
        ("resources.0.fields.5.look.reorderable", Value::from(true)),
        ("resources.0.fields.5.look.itemLabel", Value::from("name")),
        ("resources.0.fields.5.look.collapsible", Value::from(true)),
        ("resources.0.fields.5.look.collapsed", Value::from(true)),
        ("resources.0.fields.5.look.cloneable", Value::from(true)),
        ("resources.0.fields.5.look.table", Value::from(true)),
        ("resources.0.fields.5.look.columns", Value::from(2)),
        // slider
        ("resources.0.fields.6.type", Value::from("slider")),
        ("resources.0.fields.6.look.min", Value::from(0)),
        ("resources.0.fields.6.look.max", Value::from(100)),
        ("resources.0.fields.6.look.step", Value::from(5)),
        ("resources.0.fields.6.look.range", Value::from(true)),
        ("resources.0.fields.6.look.marks", Value::from(true)),
        ("resources.0.fields.6.look.color", Value::from("success")),
        // code
        ("resources.0.fields.7.type", Value::from("code")),
        ("resources.0.fields.7.look.language", Value::from("rust")),
        ("resources.0.fields.7.look.wrap", Value::from(true)),
        ("resources.0.fields.7.look.rows", Value::from(12)),
        // markdown
        ("resources.0.fields.8.type", Value::from("markdown")),
        ("resources.0.fields.8.look.minHeight", Value::from(120)),
        ("resources.0.fields.8.look.maxHeight", Value::from(400)),
        // rich
        ("resources.0.fields.9.type", Value::from("rich")),
        ("resources.0.fields.9.look.minHeight", Value::from(100)),
        ("resources.0.fields.9.look.maxHeight", Value::from(300)),
        // otp
        ("resources.0.fields.10.type", Value::from("otp")),
        ("resources.0.fields.10.look.length", Value::from(6)),
        ("resources.0.fields.10.look.numeric", Value::from(true)),
        (
            "resources.0.fields.10.look.submitOnCompletion",
            Value::from(true),
        ),
    ];
    for (path, want) in checks {
        assert_eq!(dig(&panel, path), Some(want), "{path}");
    }
    assert_eq!(
        dig(&panel, "resources.0.fields.10.look.input"),
        None,
        "otp numeric() must not set look.input"
    );

    // Null values for code, markdown, and otp read as "" in record form responses.
    let record: Value = app.get("/admin/api/posts/1").await.json();
    assert_eq!(record["values"]["code"], Value::from(""));
    assert_eq!(record["values"]["md"], Value::from(""));
    assert_eq!(record["values"]["otp"], Value::from(""));
}

#[test]
fn new_form_fields_and_groups_are_checked() {
    use larakit::{
        Choice, Page, Resource, callout, code_editor, custom_field, file_upload, key_value,
        markdown_editor, nothing, one_time_code, repeater, rich_editor, section, select, slider,
        step, tab, tabs, tags_input, text_input, textarea, toggle_buttons, wizard,
    };

    let check_item = |item: larakit::Item<app::Post>| {
        let screen = Resource::new("posts", "Posts", app::Post::query).form(
            [item],
            |_: app::FieldsInput| async { Err(laravel::abort(500)) },
            |p: app::Post, _: app::FieldsInput| async { Ok(p) },
        );
        Panel::new("x", "/admin", |_| true).screen(screen).check()
    };

    // Valid comprehensive form passes check.
    let valid = Panel::new("x", "/admin", |_| true)
        .screen(
            Resource::new("posts", "Posts", app::Post::query).form(
                [
                    callout("Heads up")
                        .description("Fill all fields.")
                        .icon("warning")
                        .color("warning"),
                    wizard([
                        step(
                            "Details",
                            [
                                text_input("title", "Title", |p: &app::Post| p.title.clone()),
                                tags_input("tags", "Tags", nothing)
                                    .separator(",")
                                    .suggestions(["a", "b"])
                                    .min_items(1)
                                    .max_items(4)
                                    .tone("primary"),
                                key_value("meta", "Meta", nothing)
                                    .key_label("K")
                                    .value_label("V")
                                    .disable_editing_keys()
                                    .reorderable(),
                            ],
                        )
                        .description("Basic")
                        .icon("file")
                        .badge("1")
                        .badge_color("info"),
                        step(
                            "Content",
                            [
                                repeater(
                                    "items",
                                    "Items",
                                    [
                                        text_input("label", "Label", nothing),
                                        select("status", "Status", &[], nothing)
                                            .choices([Choice::new("ok", "OK").icon("check")]),
                                    ],
                                    nothing,
                                )
                                .min_items(1)
                                .max_items(3)
                                .collapsible()
                                .cloneable()
                                .table()
                                .item_label("label"),
                                slider("score", "Score", nothing)
                                    .min(0)
                                    .max(10)
                                    .step(1)
                                    .range()
                                    .marks()
                                    .tone("success"),
                                code_editor("code", "Code", nothing)
                                    .language("rust")
                                    .wrap()
                                    .rows(10),
                                markdown_editor("markdown", "Markdown", nothing)
                                    .min_height(120)
                                    .max_height(320),
                                rich_editor("body", "Body", nothing)
                                    .min_height(100)
                                    .max_height(240),
                                one_time_code("otp", "OTP", nothing)
                                    .length(6)
                                    .numeric()
                                    .submit_on_completion(),
                                toggle_buttons(
                                    "status",
                                    "Status",
                                    &["draft", "published"],
                                    nothing,
                                )
                                .full_width(),
                            ],
                        )
                        .description("Advanced")
                        .icon("code"),
                    ])
                    .skippable(),
                ],
                |_: app::FieldsInput| async { Err(laravel::abort(500)) },
                |p: app::Post, _: app::FieldsInput| async { Ok(p) },
            ),
        )
        .check();
    assert_eq!(valid, Ok(()));

    let bad_fields: Vec<(&str, larakit::Field<app::Post>, &str)> = vec![
        (
            "invalid tags tone",
            tags_input("tags", "Tags", nothing).tone("pink"),
            "no color",
        ),
        (
            "invalid slider tone",
            slider("score", "Score", nothing).tone("pink"),
            "no color",
        ),
        (
            "tone on text",
            text_input("title", "Title", nothing).tone("primary"),
            "tone color",
        ),
        (
            "fullWidth on text",
            text_input("title", "Title", nothing).full_width(),
            "full width",
        ),
        (
            "minHeight on textarea",
            textarea("body", "Body", nothing).min_height(100),
            "min or max height",
        ),
        (
            "minHeight > maxHeight",
            rich_editor("body", "Body", nothing)
                .min_height(300)
                .max_height(200),
            "exceed",
        ),
        (
            "separator on text",
            text_input("title", "Title", nothing).separator(","),
            "tags input",
        ),
        (
            "suggestions on text",
            text_input("title", "Title", nothing).suggestions(["a"]),
            "tags input",
        ),
        (
            "minItems on select",
            select("status", "Status", &["a"], nothing)
                .multiple()
                .min_items(1),
            "minItems or maxItems",
        ),
        (
            "minItems > maxItems",
            tags_input("tags", "Tags", nothing)
                .min_items(5)
                .max_items(2),
            "exceed",
        ),
        (
            "keyLabel on text",
            text_input("title", "Title", nothing).key_label("K"),
            "key-value",
        ),
        (
            "disableEditingKeys on text",
            text_input("title", "Title", nothing).disable_editing_keys(),
            "key-value",
        ),
        (
            "disableEditingValues on text",
            text_input("title", "Title", nothing).disable_editing_values(),
            "key-value",
        ),
        (
            "addLabel on text",
            text_input("title", "Title", nothing).add_label("Add"),
            "addLabel or reorderable",
        ),
        (
            "reorderable on text",
            text_input("title", "Title", nothing).reorderable(),
            "addLabel or reorderable",
        ),
        (
            "itemLabel on text",
            text_input("title", "Title", nothing).item_label("x"),
            "only a repeater",
        ),
        (
            "collapsible on text",
            text_input("title", "Title", nothing).collapsible(),
            "only a repeater",
        ),
        (
            "collapsed on text",
            text_input("title", "Title", nothing).collapsed(),
            "only a repeater",
        ),
        (
            "cloneable on text",
            text_input("title", "Title", nothing).cloneable(),
            "only a repeater",
        ),
        (
            "table on text",
            text_input("title", "Title", nothing).table(),
            "only a repeater",
        ),
        (
            "empty repeater",
            repeater("items", "Items", [], nothing),
            "at least one field",
        ),
        (
            "repeater empty subfield key",
            repeater("items", "Items", [text_input("", "A", nothing)], nothing),
            "unique non-empty keys",
        ),
        (
            "repeater duplicate subfield key",
            repeater(
                "items",
                "Items",
                [text_input("a", "A", nothing), text_input("a", "B", nothing)],
                nothing,
            ),
            "unique non-empty keys",
        ),
        (
            "nested repeater",
            repeater(
                "items",
                "Items",
                [repeater(
                    "sub",
                    "Sub",
                    [text_input("x", "X", nothing)],
                    nothing,
                )],
                nothing,
            ),
            "nested repeater or file",
        ),
        (
            "file in repeater",
            repeater("items", "Items", [file_upload("f", "F", nothing)], nothing),
            "nested repeater or file",
        ),
        (
            "invalid look inside repeater",
            repeater(
                "items",
                "Items",
                [text_input("x", "X", nothing).revealable()],
                nothing,
            ),
            "revealable needs",
        ),
        (
            "unknown field type inside repeater",
            repeater(
                "items",
                "Items",
                [custom_field("missing/widget", "x", "X", nothing)],
                nothing,
            ),
            "missing/widget",
        ),
        (
            "range on text",
            text_input("title", "Title", nothing).range(),
            "only a slider",
        ),
        (
            "marks on text",
            text_input("title", "Title", nothing).marks(),
            "only a slider",
        ),
        (
            "language on text",
            text_input("title", "Title", nothing).language("rust"),
            "only a code editor",
        ),
        (
            "wrap on text",
            text_input("title", "Title", nothing).wrap(),
            "only a code editor",
        ),
        (
            "rows on text",
            text_input("title", "Title", nothing).rows(5),
            "textarea or code editor",
        ),
        (
            "autosize on code",
            code_editor("code", "Code", nothing).autosize(),
            "autosize",
        ),
        (
            "length on text",
            text_input("title", "Title", nothing).length(6),
            "one-time code",
        ),
        (
            "numeric on non-otp textarea",
            textarea("bio", "Bio", nothing).numeric(),
            "only a text input",
        ),
        (
            "submitOnCompletion on text",
            text_input("title", "Title", nothing).submit_on_completion(),
            "one-time code",
        ),
        (
            "otp length too small",
            one_time_code("otp", "OTP", nothing).length(1),
            "between 2 and 12",
        ),
        (
            "otp length too large",
            one_time_code("otp", "OTP", nothing).length(13),
            "between 2 and 12",
        ),
        (
            "unknown choice icon",
            select("status", "Status", &[], nothing)
                .choices([Choice::new("a", "A").icon("nonexistent-icon")]),
            "unknown icon",
        ),
        (
            "unknown choice icon inside repeater",
            repeater(
                "items",
                "Items",
                [select("status", "Status", &[], nothing)
                    .choices([Choice::new("a", "A").icon("nonexistent-icon")])],
                nothing,
            ),
            "unknown icon",
        ),
    ];

    for (name, field, want) in bad_fields {
        let err = check_item(field.into()).unwrap_err();
        assert!(err.contains(want), "{name}: got {err:?}, want {want:?}");
    }

    let bad_groups: Vec<(&str, larakit::Group<app::Post>, &str)> = vec![
        (
            "non-step in wizard",
            wizard([section("A", [text_input("title", "Title", nothing)])]),
            "wizard holds steps",
        ),
        (
            "step outside wizard",
            step("S", [text_input("title", "Title", nothing)]),
            "wizard holds steps",
        ),
        (
            "skippable on section",
            section("S", [text_input("title", "Title", nothing)]).skippable(),
            "only a wizard",
        ),
        (
            "color on section",
            section("S", [text_input("title", "Title", nothing)]).color("info"),
            "only a callout",
        ),
        (
            "invalid callout color",
            callout("C").color("pink"),
            "no color pink",
        ),
        (
            "invalid badgeColor",
            tabs([tab("T", [text_input("title", "Title", nothing)]).badge_color("pink")]),
            "no color pink",
        ),
        (
            "description on tab",
            tabs([tab("T", [text_input("title", "Title", nothing)]).description("nope")]),
            "only a section, callout or step",
        ),
        (
            "unknown group icon",
            section("S", [text_input("title", "Title", nothing)]).icon("nonexistent-icon"),
            "unknown icon",
        ),
    ];

    for (name, group, want) in bad_groups {
        let err = check_item(group.into()).unwrap_err();
        assert!(err.contains(want), "{name}: got {err:?}, want {want:?}");
    }

    // PageForm checks group icons, new fields, and repeater subfields.
    let bad_page = Panel::new("x", "/admin", |_| true)
        .page(Page::new("settings", "Settings").form(
            larakit::items![
                callout("Notice").icon("bad-icon").color("info"),
                code_editor("code", "Code", nothing).language("json"),
            ],
            || async { Ok(serde_json::json!({})) },
            |_: app::FieldsInput| async { Ok(String::new()) },
        ))
        .check()
        .unwrap_err();
    assert!(bad_page.contains("unknown icon"), "{bad_page}");

    let good_page = Panel::new("x", "/admin", |_| true)
        .page(
            Page::new("settings", "Settings").form(
                [wizard([step(
                    "Step 1",
                    larakit::items![
                        callout("Notice")
                            .description("Check carefully")
                            .icon("check")
                            .color("info"),
                        tags_input("tags", "Tags", nothing).suggestions(["alpha", "beta"]),
                    ],
                )
                .description("Step one")
                .icon("gear")
                .badge("New")
                .badge_color("primary")])
                .skippable()],
                || async { Ok(serde_json::json!({})) },
                |_: app::FieldsInput| async { Ok(String::new()) },
            ),
        )
        .check();
    assert_eq!(good_page, Ok(()));
}

mod members {
    use laravel::auth::{Authenticatable, RememberToken};
    use laravel::hash::PasswordHash;
    use laravel::model::model;
    use laravel::time::Timestamp;

    /// Someone who signs in to the test panel with an email and a password.
    #[model]
    #[derive(Authenticatable)]
    pub struct Member {
        pub id: i64,
        pub name: String,
        pub email: String,
        #[serde(skip)]
        pub password: PasswordHash,
        #[serde(skip)]
        pub remember_token: Option<RememberToken>,
        pub created_at: Timestamp,
        pub updated_at: Timestamp,
    }
}

laravel::db::migrations!(fn member_migrations = "tests/auth_migrations");

/// The test panel with its own sign-in page, for members.
fn signing_in(pages: larakit::AuthPages) -> Application {
    members_app(members_panel().auth(pages))
        .refresh_database()
        .create()
}

fn members_panel() -> Panel {
    app::panel_of(|r| larakit::user_id(r).is_some(), false)
}

/// An application with the panel and a table of members.
fn members_app(panel: Panel) -> laravel::foundation::ApplicationBuilder {
    app::configure_with(panel)
        .with_middleware(|middleware, _| with_inertia(middleware))
        .with_migrations(member_migrations())
        .with_auth(|auth, _| {
            auth.session::<laravel::model::Users<members::Member>>();
        })
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
}

fn with_auth() -> Application {
    signing_in(larakit::auth::<members::Member>())
}

/// Ada and Bob, who both sign in with "password".
async fn seed_members() {
    let password = laravel::hash::make("password").await.unwrap();
    for (name, email) in [("Ada", "ada@example.com"), ("Bob", "bob@example.com")] {
        laravel::db::table("members")
            .insert(
                laravel::db::Values::new()
                    .set("name", name)
                    .set("email", email)
                    .set("password", password.as_ref().to_owned())
                    .set("created_at", laravel::time::Timestamp::now())
                    .set("updated_at", laravel::time::Timestamp::now()),
            )
            .await
            .unwrap();
    }
}

#[laravel::test(app = with_auth)]
async fn auth_conformance(app: Application) {
    seed_members().await;
    run_cases_keeping(&app, "../protocol/conformance/auth.json", true).await;
}

#[laravel::test(app = with_auth)]
async fn guests_go_to_the_sign_in_page(app: Application) {
    seed_members().await;
    app.get("/admin").await.assert_redirect_to("/admin/login");
    app.get("/admin/login")
        .header("x-inertia", "true")
        .await
        .assert_inertia()
        .component("larakit/Auth/Login")
        .equals("auth.home", "/admin")
        .equals("auth.login", "/admin/login");
    let signed = app
        .post("/admin/api/auth/login")
        .json(serde_json::json!({ "email": "ada@example.com", "password": "password" }))
        .await;
    signed.assert_status(200);
    app.get("/admin")
        .header("x-inertia", "true")
        .with_cookies_from(&signed)
        .await
        .assert_inertia()
        .component("larakit/Dashboard");
    // Signed in, the sign-in page goes to the panel.
    app.get("/admin/login")
        .with_cookies_from(&signed)
        .await
        .assert_redirect_to("/admin");
    let out = app.post("/admin/logout").with_cookies_from(&signed).await;
    out.assert_redirect_to("/admin/login");
    app.get("/admin")
        .with_cookies_from(&out)
        .await
        .assert_redirect_to("/admin/login");
}

fn with_moved_auth() -> Application {
    signing_in(larakit::auth::<members::Member>().path("/sign-in"))
}

#[laravel::test(app = with_moved_auth)]
async fn the_sign_in_page_can_move(app: Application) {
    app.get("/admin").await.assert_redirect_to("/sign-in");
    app.get("/sign-in")
        .header("x-inertia", "true")
        .await
        .assert_inertia()
        .component("larakit/Auth/Login");
    app.get("/admin/api/panel")
        .header("accept", "application/json")
        .await
        .assert_status(401)
        .assert_json_path("login", "/sign-in");
}

#[laravel::test(app = with_auth)]
async fn a_password_is_reset_by_email(app: Application) {
    seed_members().await;
    let mails = laravel::mail::fake();
    app.post("/admin/api/auth/forgot")
        .json(serde_json::json!({ "email": "ada@example.com" }))
        .await
        .assert_status(200);
    let sent = mails.queued::<laravel::auth::ResetPasswordEmail>();
    assert_eq!(sent.len(), 1);
    let link = sent[0].mailable().url.clone();
    let path = link
        .split_once("/admin/")
        .map(|(_, p)| format!("/admin/{p}"))
        .unwrap();
    assert!(
        path.starts_with("/admin/reset-password/") && path.ends_with("?email=ada%40example.com"),
        "{link}"
    );
    let token = path
        .trim_start_matches("/admin/reset-password/")
        .split('?')
        .next()
        .unwrap()
        .to_owned();
    app.get(&path)
        .header("x-inertia", "true")
        .await
        .assert_inertia()
        .component("larakit/Auth/ResetPassword")
        .equals("email", "ada@example.com")
        .equals("token", token.as_str());
    let reset = |password: &str| {
        app.post("/admin/api/auth/reset")
            .header("accept", "application/json")
            .json(serde_json::json!({ "email": "ada@example.com", "token": token, "password": password, "password_confirmation": password }))
    };
    reset("new-password")
        .await
        .assert_status(200)
        .assert_json_path("redirect", "/admin/login");
    // The link works once.
    reset("other-password").await.assert_status(422);
    let sign_in = |password: &str| {
        app.post("/admin/api/auth/login")
            .header("accept", "application/json")
            .json(serde_json::json!({ "email": "ada@example.com", "password": password }))
    };
    sign_in("password").await.assert_status(422);
    let signed = sign_in("new-password").await;
    signed.assert_status(200);
    // The user menu opens the profile at its address.
    let panel = app.get("/admin/api/panel").with_cookies_from(&signed).await;
    assert_eq!(panel.json()["userMenu"][0]["href"], "/admin/profile");
    // An unknown email gets the same answer, and no email.
    app.post("/admin/api/auth/forgot")
        .json(serde_json::json!({ "email": "nobody@example.com" }))
        .await
        .assert_status(200);
    assert_eq!(mails.queued::<laravel::auth::ResetPasswordEmail>().len(), 1);
}

fn with_plain_auth() -> Application {
    signing_in(
        larakit::auth::<members::Member>()
            .no_password_reset()
            .no_profile(),
    )
}

#[laravel::test(app = with_plain_auth)]
async fn without_password_reset(app: Application) {
    seed_members().await;
    app.get("/admin/login")
        .header("x-inertia", "true")
        .await
        .assert_inertia()
        .component("larakit/Auth/Login")
        .equals("auth.reset", false);
    app.post("/admin/api/auth/forgot")
        .json(serde_json::json!({ "email": "ada@example.com" }))
        .await
        .assert_status(404);
    let signed = app
        .post("/admin/api/auth/login")
        .json(serde_json::json!({ "email": "ada@example.com", "password": "password" }))
        .await;
    signed.assert_status(200);
    app.get("/admin/api/profile")
        .with_cookies_from(&signed)
        .await
        .assert_status(404);
    let panel = app.get("/admin/api/panel").with_cookies_from(&signed).await;
    assert!(panel.json().get("profile").is_none());
}

static SIGNED_IN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn with_sign_in_hook() -> Application {
    signing_in(larakit::auth::<members::Member>().on_sign_in(
        |request: laravel::http::Request, member: members::Member| async move {
            let held = laravel_http::auth::user_id(&request).await?;
            assert!(held.is_some(), "the session doesn't hold the user yet");
            SIGNED_IN.lock().unwrap().push(member.email);
            Ok(())
        },
    ))
}

#[laravel::test(app = with_sign_in_hook)]
async fn on_sign_in_runs_after_a_sign_in(app: Application) {
    seed_members().await;
    let sign_in = |password: &str| {
        app.post("/admin/api/auth/login")
            .header("accept", "application/json")
            .json(serde_json::json!({ "email": "ada@example.com", "password": password }))
    };
    sign_in("wrong").await.assert_status(422);
    assert!(SIGNED_IN.lock().unwrap().is_empty());
    sign_in("password").await.assert_status(200);
    assert_eq!(*SIGNED_IN.lock().unwrap(), ["ada@example.com"]);
}

fn with_failing_sign_in_hook() -> Application {
    signing_in(
        larakit::auth::<members::Member>().on_sign_in(|_, _: members::Member| async {
            Err(laravel::Error::msg("no last login"))
        }),
    )
}

#[laravel::test(app = with_failing_sign_in_hook)]
async fn on_sign_in_fails_the_sign_in(app: Application) {
    seed_members().await;
    let failed = app
        .post("/admin/api/auth/login")
        .header("accept", "application/json")
        .json(serde_json::json!({ "email": "ada@example.com", "password": "password" }))
        .await;
    failed.assert_status(500);
    app.get("/admin/api/panel")
        .header("accept", "application/json")
        .with_cookies_from(&failed)
        .await
        .assert_status(401);
}

fn with_sign_in_pages() -> Application {
    signing_in(larakit::auth::<members::Member>())
}

/// A form sent before the scripts run posts to the address of its page, which sends the browser back.
#[laravel::test(app = with_sign_in_pages)]
async fn a_form_sent_early_goes_back_to_its_page(app: Application) {
    seed_members().await;
    let form = [("email", "ada@example.com"), ("password", "password")];
    for at in [
        "/admin/login?from=mail",
        "/admin/forgot-password",
        "/admin/reset-password/abc?email=ada%40example.com",
    ] {
        let sent = app.post(at).header("accept", "text/html").form(form).await;
        sent.assert_status(303);
        assert_eq!(sent.header("location"), Some(at), "POST {at}");
    }
    let signed = app
        .post("/admin/api/auth/login")
        .json(serde_json::json!({ "email": "ada@example.com", "password": "password" }))
        .await;
    signed.assert_status(200);
    for at in ["/admin", "/admin/profile"] {
        let sent = app
            .post(at)
            .header("accept", "text/html")
            .with_cookies_from(&signed)
            .form(form)
            .await;
        sent.assert_status(303);
        assert_eq!(sent.header("location"), Some(at), "POST {at}");
    }
    // What the scripts send, what isn't a form and what isn't a page are answered as before.
    app.post("/admin/profile")
        .header("accept", "application/json")
        .with_cookies_from(&signed)
        .json(serde_json::json!({}))
        .await
        .assert_status(404);
    app.post("/admin/nowhere")
        .header("accept", "application/json")
        .with_cookies_from(&signed)
        .form(form)
        .await
        .assert_status(404);
    app.post("/admin/profile")
        .header("x-inertia", "true")
        .with_cookies_from(&signed)
        .form(form)
        .await
        .assert_status(404);
}

#[test]
fn on_sign_in_takes_the_user_type_of_the_pages() {
    #[derive(Clone)]
    struct Stranger;
    impl laravel::auth::Authenticatable for Stranger {
        type Id = i64;
        fn auth_id(&self) -> i64 {
            0
        }
        fn auth_password(&self) -> Option<&laravel::hash::PasswordHash> {
            None
        }
        fn remember_token(&self) -> Option<&str> {
            None
        }
    }
    let checked = Panel::new("x", "/admin", |_| true)
        .auth(larakit::auth::<members::Member>().on_sign_in(|_, _: Stranger| async { Ok(()) }))
        .check()
        .unwrap_err();
    assert!(checked.contains("Stranger"), "{checked}");
}

#[test]
fn the_sign_in_page_is_checked() {
    let panel = || Panel::new("x", "/admin", |_| true);
    for bad in [
        larakit::app_auth(""),
        larakit::app_auth("/admin"),
        larakit::app_auth("login"),
        larakit::app_auth("//evil.example/login"),
        larakit::app_auth("/login").logout("logout"),
        larakit::app_auth("/login").logout("/admin"),
    ] {
        assert!(panel().auth(bad).check().is_err());
    }
    for good in [
        "/login",
        "/admin/sign-in",
        "https://accounts.example.com/login?app=shop",
    ] {
        let checked = panel()
            .auth(larakit::app_auth(good).logout("/logout"))
            .check();
        assert!(checked.is_ok(), "{good}: {checked:?}");
    }
    assert!(
        panel()
            .auth(larakit::auth::<members::Member>().path("/admin"))
            .check()
            .is_err()
    );
}

#[laravel::test(app = with_auth)]
async fn make_user_asks(app: Application) {
    seed_members().await;
    app.command("larakit:user")
        .expects_question("Name", "Cy")
        .expects_question("Email", "cy@example.com")
        .expects_password("Password", "secret-password")
        .await
        .assert_successful()
        .assert_error_output_contains("cy@example.com can sign in at /admin/login. Their id is 3.");
    let signed = app
        .post("/admin/api/auth/login")
        .json(serde_json::json!({ "email": "cy@example.com", "password": "secret-password" }))
        .await;
    signed.assert_status(200);
    app.get("/admin/api/panel")
        .with_cookies_from(&signed)
        .await
        .assert_json_path("user.name", "Cy");
}

#[laravel::test(app = with_auth)]
async fn make_user_takes_options(app: Application) {
    app.command("larakit:user --name Di --email di@example.com --password long-enough")
        .await
        .assert_successful();
    app.post("/admin/api/auth/login")
        .json(serde_json::json!({ "email": "di@example.com", "password": "long-enough" }))
        .await
        .assert_status(200);
}

#[laravel::test(app = with_auth)]
async fn make_user_takes_the_password_from_the_environment(app: Application) {
    // larakit install hands the password over this way: an option shows in the process list.
    // SAFETY: the tests run on one thread (AGENTS.md), and no other test reads this variable.
    unsafe { std::env::set_var("LARAKIT_USER_PASSWORD", "from-the-env") };
    let made = app
        .command("larakit:user --name Di --email di@example.com")
        .await;
    unsafe { std::env::remove_var("LARAKIT_USER_PASSWORD") };
    made.assert_successful();
    app.post("/admin/api/auth/login")
        .json(serde_json::json!({ "email": "di@example.com", "password": "from-the-env" }))
        .await
        .assert_status(200);
}

#[laravel::test(app = with_auth)]
async fn make_user_checks_the_answers(app: Application) {
    seed_members().await;
    for (line, problem) in [
        (
            "--name Ada --email ada@example.com --password long-enough",
            "another account uses ada@example.com. Their id is ",
        ),
        (
            "--name Di --email di --password long-enough",
            "enter an email address",
        ),
        (
            "--name Di --email di@example.com --password short",
            "at least 8 characters",
        ),
    ] {
        app.command(&format!("larakit:user {line}"))
            .await
            .assert_failed()
            .assert_error_output_contains(problem);
    }
}

#[laravel::test(app = with_auth)]
async fn make_user_offers_a_new_password_when_the_email_is_taken(app: Application) {
    seed_members().await;
    app.command("larakit:user")
        .expects_question("Name", "Ada")
        .expects_question("Email", "ada@example.com")
        .expects_confirmation(
            "ada@example.com has an account already. Give it a new password?",
            true,
        )
        .expects_password("New password", "new-password")
        .await
        .assert_successful()
        .assert_error_output_contains(
            "ada@example.com has a new password and can sign in at /admin/login. Their id is 1.",
        );
    app.post("/admin/api/auth/login")
        .json(serde_json::json!({ "email": "ada@example.com", "password": "new-password" }))
        .await
        .assert_status(200);
    app.command("larakit:user")
        .expects_question("Name", "Bob")
        .expects_question("Email", "bob@example.com")
        .expects_confirmation(
            "bob@example.com has an account already. Give it a new password?",
            false,
        )
        .await
        .assert_failed()
        .assert_error_output_contains("another account uses bob@example.com. Their id is 2.");
}

#[laravel::test(app = with_auth)]
async fn reset_user(app: Application) {
    seed_members().await;
    let login = async |password: &str| {
        app.post("/admin/api/auth/login")
            .json(serde_json::json!({ "email": "ada@example.com", "password": password }))
            .await
    };
    let signed = login("password").await;
    signed.assert_status(200);
    app.command("larakit:user --reset --email ada@example.com --password new-password")
        .await
        .assert_successful()
        .assert_error_output_contains(
            "ada@example.com has a new password and can sign in at /admin/login. Their id is 1.",
        );
    // Whoever was signed in with the old password no longer is.
    app.get("/admin/api/panel")
        .with_cookies_from(&signed)
        .await
        .assert_status(401);
    login("password").await.assert_status(422);
    let signed = login("new-password").await;
    signed.assert_status(200);
    app.get("/admin/api/panel")
        .with_cookies_from(&signed)
        .await
        .assert_json_path("user.name", "Ada");
}

#[laravel::test(app = with_auth)]
async fn reset_user_checks_the_answers(app: Application) {
    seed_members().await;
    for (line, problem) in [
        (
            "--email cy@example.com --password long-enough",
            "no account uses cy@example.com",
        ),
        (
            "--email ada@example.com --password short",
            "at least 8 characters",
        ),
        (
            "--name Eve --email ada@example.com --password long-enough",
            "leave --name out",
        ),
    ] {
        app.command(&format!("larakit:user --reset {line}"))
            .await
            .assert_failed()
            .assert_error_output_contains(problem);
    }
}

#[laravel::test(app = with_auth)]
async fn doctor_finds_passwords_that_are_not_hashed(app: Application) {
    const WARNING: &str = "can't sign in, as their password isn't hashed";
    seed_members().await;
    app.command("larakit:doctor")
        .await
        .assert_error_output_missing(WARNING);
    // An empty password is that of someone who signs in another way.
    for (email, password) in [("ada@example.com", "password"), ("bob@example.com", "")] {
        laravel::db::table("members")
            .filter(laravel::db::col("email").eq(email))
            .update(laravel::db::Values::new().set("password", password))
            .await
            .unwrap();
    }
    app.command("larakit:doctor")
        .await
        .assert_error_output_contains(&format!("1 person {WARNING} (id 1)."))
        .assert_error_output_contains("1 person can sign in at /admin/login.");
    app.command("larakit:user --reset --email ada@example.com --password new-password")
        .await
        .assert_successful();
    app.command("larakit:doctor")
        .await
        .assert_error_output_missing(WARNING)
        .assert_error_output_contains("2 people can sign in at /admin/login.");
}

/// In production, a panel whose queue has no table and whose mailer only logs, which matters only to password reset
/// emails. `refresh_database` runs only in `testing`, so the database is always one in memory, migrated by hand.
fn doctor_without_reset_mail(sso: larakit::Plugin) -> Application {
    let panel = members_panel()
        .auth(larakit::auth::<members::Member>())
        .plugin(sso);
    members_app(panel)
        .with_env("DATABASE_URL", "sqlite::memory:")
        .with_env("APP_ENV", "production")
        .with_env("APP_DEBUG", "false")
        .with_config(|config, _| {
            let mut queue = laravel::config::queue::DatabaseQueue::new();
            queue.table = "no_jobs".into();
            config.queue.default = "database".into();
            config.queue.connections.insert(
                "database".into(),
                laravel::config::queue::ConnectionConfig::Database(queue),
            );
            config.mail.default = "log".into();
        })
        .create()
}

/// What `larakit:doctor` says of passwords, with one password of two not hashed.
const PASSWORD_WARNINGS: [&str; 3] = [
    "password isn't hashed",
    "The table no_jobs is missing",
    "MAIL_MAILER is log in production",
];

async fn doctor_with_an_unhashed_password(
    app: &Application,
) -> laravel::testing::TestCommandResult {
    app.command("migrate --force").await.assert_successful();
    seed_members().await;
    laravel::db::table("members")
        .filter(laravel::db::col("email").eq("ada@example.com"))
        .update(laravel::db::Values::new().set("password", "password"))
        .await
        .unwrap();
    app.command("larakit:doctor").await
}

fn doctor_passwords_on() -> Application {
    doctor_without_reset_mail(sso::sso(""))
}

fn doctor_passwords_off() -> Application {
    doctor_without_reset_mail(sso::sso("").no_password())
}

#[laravel::test(app = doctor_passwords_on)]
async fn doctor_with_passwords_on(app: Application) {
    let said = doctor_with_an_unhashed_password(&app).await;
    for warning in PASSWORD_WARNINGS {
        said.assert_error_output_contains(warning);
    }
    said.assert_error_output_contains("1 person can sign in at /admin/login.");
}

/// With passwords off, nobody's password matters and no reset email is sent, so the doctor says nothing of them.
#[laravel::test(app = doctor_passwords_off)]
async fn doctor_with_passwords_off(app: Application) {
    let said = doctor_with_an_unhashed_password(&app).await;
    for warning in PASSWORD_WARNINGS {
        said.assert_error_output_missing(warning);
    }
    said.assert_error_output_missing("can sign in at")
        .assert_error_output_contains(
            "Passwords are off: a plugin signs people in at /admin/login. The users' table has 2 people.",
        );
    // The table says who has an account, not who can sign in, so an empty one is no reason to add someone.
    for (email, left) in [
        ("bob@example.com", "1 person"),
        ("ada@example.com", "0 people"),
    ] {
        laravel::db::table("members")
            .filter(laravel::db::col("email").eq(email))
            .delete()
            .await
            .unwrap();
        app.command("larakit:doctor")
            .await
            .assert_error_output_missing("Nobody can sign in yet")
            .assert_error_output_contains(&format!("The users' table has {left}."));
    }
}

#[laravel::test(app = create)]
async fn make_user_needs_auth(app: Application) {
    app.command("larakit:user --name Di --email di@example.com --password long-enough")
        .await
        .assert_failed()
        .assert_error_output_contains("the panel has no sign-in page of its own");
}

#[laravel::test(app = with_auth)]
async fn doctor(app: Application) {
    seed_members().await;
    app.command("larakit:doctor")
        .await
        .assert_error_output_contains("APP_KEY is set.")
        .assert_error_output_contains("The database answers.")
        .assert_error_output_contains("2 people can sign in at /admin/login.")
        // The test app has no components, such as that of the posts' edit page.
        .assert_error_output_contains(
            "posts/Edit.tsx is missing, which draws the edit page of posts.",
        );
    laravel::db::table("members").delete().await.unwrap();
    app.command("larakit:doctor")
        .await
        .assert_error_output_contains("Nobody can sign in yet. Add someone with larakit:user.");
}

/// The doctor's test app, without tables: `refresh_database` runs only in `testing`.
fn doctor_app(env: &str, csp: &str) -> Application {
    app::configure_with(app::panel(|_| true).csp(csp))
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_env("DATABASE_URL", database())
        .with_env("APP_ENV", env)
        .with_env("APP_DEBUG", "false")
        .create()
}

/// In production, `larakit:doctor` warns about a panel without a Content-Security-Policy of its own. It can't see a
/// policy that the application's middleware or a proxy adds, so the warning says so.
#[laravel::test]
async fn doctor_warns_about_a_panel_without_a_policy() {
    let warning = "The panel sends no Content-Security-Policy of its own";
    doctor_app("production", "")
        .command("larakit:doctor")
        .await
        .assert_error_output_contains(warning)
        .assert_error_output_contains("If your application or a proxy sends one");
    doctor_app("production", "default-src 'self'")
        .command("larakit:doctor")
        .await
        .assert_error_output_missing(warning);
    doctor_app("local", "")
        .command("larakit:doctor")
        .await
        .assert_error_output_missing(warning);
}

fn auth_without_its_table() -> Application {
    app::configure_with(
        app::panel_of(|r| larakit::user_id(r).is_some(), false)
            .auth(larakit::auth::<members::Member>()),
    )
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

#[laravel::test(app = auth_without_its_table)]
async fn doctor_finds_a_missing_table(app: Application) {
    app.command("larakit:doctor")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("The table members is missing");
}

#[test]
fn version_is_the_crate_version() {
    assert_eq!(larakit::version(), env!("CARGO_PKG_VERSION"));
    assert!(larakit::version().split('.').count() >= 3);
}

#[test]
fn form_fields_need_a_place_in_the_input() {
    use larakit::{Page, Resource, text_input, textarea};
    let post = |_: &app::Post| Value::Null;
    let screen = |fields: Vec<larakit::Field<app::Post>>| {
        let posts = Resource::new("posts", "Posts", app::Post::query).form(
            fields,
            |_: app::PostInput| async { Err(laravel::abort(500)) },
            |p: app::Post, _: app::PostInput| async { Ok(p) },
        );
        Panel::new("x", "/admin", |_| true).screen(posts).check()
    };
    // A field that no form lets anyone change needs no place in the input.
    let ok = screen(vec![
        text_input("title", "Title", post),
        textarea("note", "Note", post),
        text_input("slug", "Slug", post).disabled(),
    ]);
    assert_eq!(ok, Ok(()));
    let err = screen(vec![
        text_input("title", "Title", post),
        text_input("slug", "Slug", post),
    ])
    .unwrap_err();
    assert!(
        err.contains("posts: PostInput has no field for the form's field \"slug\""),
        "{err}"
    );

    let page = |_: &()| Value::Null;
    let err = Panel::new("x", "/admin", |_| true)
        .page(Page::new("shop", "Shop").form(
            [
                text_input("name", "Name", page),
                text_input("owner", "Owner", page),
            ],
            || async { Ok(serde_json::json!({})) },
            |_: app::SettingsInput| async { Ok(String::new()) },
        ))
        .check()
        .unwrap_err();
    assert!(
        err.contains("page shop: SettingsInput has no field for the form's field \"owner\""),
        "{err}"
    );
}

/// How often the list page's load ran, in [`with_own_pages`].
static LIST_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The posts' list and edit pages are drawn by the application's components, each with a load.
fn with_own_pages() -> Application {
    use larakit::ResourcePage;
    let posts = app::posts().pages([
        ResourcePage::list("posts/List").load(|| async {
            let n = LIST_LOADS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            Ok(serde_json::json!({ "loads": n }))
        }),
        ResourcePage::edit("posts/Edit").load_with_request(
            |request: &laravel::http::Request, post: app::Post| {
                let lang = request.header("x-lang").unwrap_or("").to_owned();
                async move {
                    Ok(serde_json::json!({ "id": post.id, "title": post.title, "lang": lang }))
                }
            },
        ),
    ]);
    app::configure_with(
        Panel::new("Larakit", "/admin", |_| true)
            .plugin(app::stars())
            .screen(posts),
    )
    .with_middleware(|middleware, _| with_inertia(middleware))
    .for_testing(env!("CARGO_MANIFEST_DIR"))
    .with_env("DATABASE_URL", database())
    .refresh_database()
    .create()
}

/// A resource's own page with a load comes with its answer as `data`: the edit page's load gets the record the
/// page shows, and the list page's takes nothing. A partial reload of `data` runs only the load again; pages
/// without a load have no `data`.
#[laravel::test(app = with_own_pages)]
async fn own_pages_come_with_their_data(app: Application) {
    use std::sync::atomic::Ordering;
    let visit = |path: &'static str| app.get(path).header("x-inertia", "true");
    let res = visit("/admin/posts").await;
    res.assert_ok();
    let page = res.assert_inertia();
    page.equals("screen.pageComponents.list", "posts/List")
        .equals("screen.pageComponents.edit", "posts/Edit");
    let first = page.prop("data.loads").and_then(Value::as_u64).unwrap();
    // A reload of the table doesn't run the load; a reload of `data` does.
    page.reload_only(&["table"])
        .await
        .missing("data")
        .has("table");
    assert_eq!(LIST_LOADS.load(Ordering::SeqCst) as u64, first);
    page.reload_only(&["data"])
        .await
        .equals("data.loads", first + 1)
        .missing("table");

    let res = visit("/admin/posts/2/edit").header("x-lang", "tr").await;
    res.assert_ok();
    let page = res.assert_inertia();
    let title = page.prop("modal.record.values.title").cloned().unwrap();
    page.equals("modal.mode", "edit")
        .equals("data.id", 2)
        .equals("data.title", title)
        .equals("data.lang", "tr");
    page.reload_only(&["data"])
        .await
        .equals("data.id", 2)
        .missing("table")
        .missing("modal");
    // A record the visitor may not see stays hidden, and its load doesn't run.
    visit("/admin/posts/999999/edit").await.assert_not_found();

    // The view and create pages have no load, so no data.
    visit("/admin/posts/2")
        .await
        .assert_inertia()
        .missing("data");
    visit("/admin/posts/create")
        .await
        .assert_inertia()
        .missing("data");
}

/// Without a load the page has no `data`, as before.
#[laravel::test(app = create)]
async fn pages_without_a_load_have_no_data(app: Application) {
    app.get("/admin/posts")
        .header("x-inertia", "true")
        .await
        .assert_inertia()
        .missing("data");
}

/// What a form with a repeater of items sends.
#[laravel::input]
#[validate(anyone)]
struct RowsInput {
    #[serde(default)]
    #[allow(dead_code)]
    items: Vec<std::collections::HashMap<String, String>>,
}

/// A repeater's rows are read and saved whole, so a rule about who sees or changes one field of them would do nothing.
#[test]
fn rules_of_a_row_field_are_refused() {
    use larakit::{CREATE, EDIT, Field, Page, nothing, repeater, text_input};

    let refused = "larakit: field items.cost in a repeater's row can't have allow_see, allow_change, hidden, hidden_on, visible_on, disabled or disabled_on: rows are read and saved whole, so give the rule to items";
    let secret = "larakit: field items.cost in a repeater's row can't be a password: rows are sent to the form whole";
    let field = || -> Field<()> { text_input("cost", "Cost", nothing) };
    type Rule = fn(Field<()>) -> Field<()>;
    let cases: [(&str, Rule, &str); 11] = [
        ("allow_see", |f| f.allow_see(|_| false), refused),
        ("allow_change", |f| f.allow_change(|_| false), refused),
        ("hidden", |f| f.hidden(), refused),
        ("hidden_on", |f| f.hidden_on(EDIT), refused),
        ("visible_on", |f| f.visible_on(CREATE), refused),
        ("disabled", |f| f.disabled(), refused),
        ("disabled_on", |f| f.disabled_on(EDIT), refused),
        ("password", |f| f.password(), secret),
        ("visible_on both", |f| f.visible_on([CREATE, EDIT]), ""),
        ("disabled_when", |f| f.disabled_when("cost", "x"), ""),
        ("without such rules", |f| f, ""),
    ];
    for (name, rule, want) in cases {
        let resource = larakit::Resource::new("posts", "Posts", app::Post::query).form(
            [repeater(
                "items",
                "Items",
                [rule(field())],
                |_: &app::Post| Value::Null,
            )],
            |_: RowsInput| async { app::Post::query().first_or_fail().await },
            |post: app::Post, _: RowsInput| async { Ok(post) },
        );
        let page = Page::new("made", "Made").form(
            [repeater("items", "Items", [rule(field())], |_: &()| {
                Value::Null
            })],
            || async { Ok(serde_json::json!({})) },
            |_: RowsInput| async { Ok(String::new()) },
        );
        for (kind, panel) in [
            (
                "resource",
                Panel::new("x", "/admin", |_| true).screen(resource),
            ),
            ("page", Panel::new("x", "/admin", |_| true).page(page)),
        ] {
            let got = panel.check().err().unwrap_or_default();
            assert_eq!(got, want, "{name} in a row of a {kind}");
        }
    }
}
