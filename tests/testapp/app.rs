use std::sync::{Arc, Mutex};
// The application the tests run against: every feature, with the example plugin. It is open to everyone, so run it only on your own machine.
use larakit::action::{Action, Bulk};
#[path = "stars.rs"]
mod stars;

use larakit::{
    Choice, DateRange, EDIT, Layout, Link, Notification, Notifications, Page, Panel, Point,
    Repeater, Resource, ResourcePage, SelectFrom, Series, Stat, TextColumn, TextInput, Theme,
    Visitor, Widget, badge, bar_chart, bar_series, contains, custom, custom_field, date_filter,
    date_picker, date_time_picker, dates, file_upload, image, items, line_chart, line_series, list,
    nothing, radio, repeater, rich_editor, section, select, select_filter, select_filter_from,
    select_from, select_many, stats, tab, tabs, text, text_input, textarea, toggle, toggle_buttons,
    toggle_filter, yes_no_filter,
};
use laravel::Application;
use laravel::db;
use laravel::db::Builder;
use laravel::foundation::ApplicationBuilder;
use laravel::http::Request;
use laravel::model::{BelongsTo, BelongsToMany, Relation, create, model, update};
use laravel::time::{Timestamp, civil};

#[model]
pub struct User {
    pub id: i64,
    pub name: String,
}

#[model]
pub struct Post {
    pub id: i64,
    pub user_id: i64,
    pub title: String,
    pub status: String,
    pub note: String,
    pub group: String,
    pub rating: String,
    pub category: String,
    pub tags: Option<db::Json<Vec<String>>>,
    pub credits: db::Json<Vec<serde_json::Value>>,
    pub featured: bool,
    pub priority: i64,
    pub visibility: String,
    pub layout: String,
    pub publish_on: Option<civil::Date>,
    pub remind_at: Option<Timestamp>,
    pub code: String,
    pub internal: String,
    pub cover: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to_many]
    pub topics: BelongsToMany<Topic>,
}

#[model]
pub struct Topic {
    pub id: i64,
    pub name: String,
}

/// What the note actions ask for.
#[laravel::input]
#[validate(anyone)]
pub struct NoteInput {
    #[validate(required, max_length(200))]
    pub text: String,
}

#[laravel::input]
#[validate(anyone)]
pub struct TopicInput {
    #[validate(required, max_length(40), unique("topics", "name"))]
    pub name: String,
}

#[laravel::input]
#[validate(anyone)]
pub struct UserInput {
    #[validate(required, max_length(40))]
    pub name: String,
}

#[laravel::input]
#[validate(anyone)]
pub struct PostInput {
    #[validate(required, max_length(120))]
    pub title: String,
    #[validate(required, one_of(["draft", "published"]))]
    pub status: String,
    // Laravel turns an empty string into null before validation.
    #[validate(max_length(500))]
    pub note: Option<String>,
    #[validate(one_of(["0", "1", "2", "3", "4", "5"]))]
    pub rating: Option<String>,
    #[validate(exists("users", "id"))]
    pub user_id: Option<i64>,
    #[validate(one_of(["guide", "story", "fix", "feature"]))]
    pub category: Option<String>,
    #[validate(
        max_items(3),
        each(one_of(["go", "rust", "php", "design", "speed", "security"]))
    )]
    pub tags: Option<Vec<String>>,
    pub credits: Option<Vec<serde_json::Value>>,
    #[validate(max_items(5), each(exists("topics", "id")))]
    pub topics: Option<Vec<i64>>,
    #[serde(default)]
    pub featured: bool,
    #[validate(min_value(0), max_value(10))]
    pub priority: Option<i64>,
    #[validate(one_of(["everyone", "members", "nobody"]))]
    pub visibility: Option<String>,
    #[validate(one_of(["narrow", "wide"]))]
    pub layout: Option<String>,
    pub publish_on: Option<civil::Date>,
    pub remind_at: Option<Timestamp>,
    #[validate(max_length(20))]
    pub code: Option<String>,
    #[validate(max_length(20))]
    pub internal: Option<String>,
    #[validate(max_length(255))]
    pub cover: Option<String>,
    #[validate(min_length(8))]
    pub pass: Option<String>,
}

/// The input of the forms that try every kind of field. Nothing is saved from it.
#[laravel::input]
#[validate(anyone)]
pub struct FieldsInput {
    pub title: Option<String>,
    pub status: Option<String>,
    pub body: Option<String>,
    pub code: Option<String>,
    pub md: Option<String>,
    pub otp: Option<String>,
    pub score: Option<i64>,
    pub tags: Option<Vec<String>>,
    pub meta: Option<serde_json::Value>,
    pub items: Option<Vec<serde_json::Value>>,
    pub kind: Option<serde_json::Value>,
    pub markdown: Option<serde_json::Value>,
}

/// Adds a topic, for the selects that may create one.
async fn add_topic(input: TopicInput) -> laravel::Result<Choice> {
    let topic = create!(Topic { name: input.name }).await?;
    Ok(Choice::new(topic.id, topic.name))
}

const TAGS: [&str; 6] = ["go", "rust", "php", "design", "speed", "security"];

pub fn posts() -> Resource<Post> {
    Resource::new("posts", "Posts", || {
        Post::query().with(Post::user).with(Post::topics)
    })
    .icon("file")
    .group("Content")
    .navigation_badge(|| async { Post::query().filter(Post::status.eq("draft")).count().await })
    .columns([
        text("title", "Title", |p: &Post| p.title.clone())
            .sortable(Post::title)
            .searchable(Post::title),
        text("user.name", "Author", |p: &Post| p.user.name.clone())
            .sortable_by(|| {
                db::table("users")
                    .select([User::name])
                    .filter(User::id.eq(Post::user_id))
            })
            .searchable_by(|text| Post::user.exists_where(contains(User::name, text))),
        badge("status", "Status", |p: &Post| p.status.clone())
            .sortable(Post::status)
            .colors([("draft", "warning"), ("published", "success")]),
        text("group", "Group", |p: &Post| p.group.clone())
            .sortable(Post::group)
            .searchable(Post::group)
            .toggleable(),
        custom("stars/stars", "rating", "Rating", |p: &Post| {
            p.rating.clone()
        })
        .props(serde_json::json!({ "max": 5 }))
        .sortable(Post::rating),
        text("created_at", "Created", |p: &Post| p.created_at.to_string())
            .date_time()
            .no_wrap()
            .hidden(),
        text("category", "Category", |p: &Post| p.category.clone())
            .placeholder("None")
            .description(|p: &Post| p.note.clone())
            .hidden(),
        text("internal", "Internal", |p: &Post| p.internal.clone()).hidden(),
        image("cover", "Cover", |p: &Post| p.cover.clone()).toggleable(),
    ])
    .filters([
        select_filter(
            "status",
            "Status",
            Post::status,
            [
                Choice::new("draft", "Draft"),
                Choice::new("published", "Published"),
            ],
        ),
        select_filter(
            "rating",
            "Rating",
            Post::rating,
            [
                Choice::new("0", "None"),
                Choice::new("4", "4 stars"),
                Choice::new("5", "5 stars"),
            ],
        )
        .multiple(),
        select_filter_from("author", "Author", Post::user_id, User::query, User::name),
        date_filter("created_at", "Created", Post::created_at),
        yes_no_filter(
            "tags",
            "Tags",
            || Post::tags.is_not_null(),
            || Post::tags.is_null(),
        )
        .labels("With tags", "Without tags"),
        // The "or" shows that a filter stays apart from the others.
        toggle_filter("release", "Releases only", || {
            Post::group.eq("release") | Post::group.eq("hotfix")
        }),
    ])
    .per_page([10, 25, 50])
    .default_per_page(25)
    .empty("No posts found", "Try another search or fewer filters.")
    .viewable()
    .pages([ResourcePage::edit("posts/Edit")
        .load(|_post: Post| async { Ok(serde_json::json!({ "words": 3 })) })])
    .form(
        items![tabs([
            tab(
                "Post",
                items![
                    text_input("title", "Title", |p: &Post| p.title.clone()),
                    select_from("user_id", "Author", User::query, User::name, |p: &Post| {
                        p.user_id
                    })
                    .default_value("1")
                    .creating(
                        [text_input("name", "Name", nothing)],
                        |input: TopicInput| async move {
                            let user = create!(User { name: input.name }).await?;
                            Ok(Choice::new(user.id, user.name))
                        },
                    )
                    .allow_creating(|_| false),
                    select("status", "Status", &[], |p: &Post| p.status.clone())
                        .choices([
                            Choice::new("draft", "Draft").description("Only you can see it"),
                            Choice::new("published", "Published")
                                .description("Everyone can read it"),
                            Choice::new("archived", "Archived")
                                .description("Not possible yet")
                                .disabled(),
                        ])
                        .default_value("draft"),
                    select("category", "Category", &[], |p: &Post| p.category.clone())
                        .choices([
                            Choice::new("guide", "Guide").group("Articles"),
                            Choice::new("story", "Story").group("Articles"),
                            Choice::new("fix", "Bug fix").group("Releases"),
                            Choice::new("feature", "New feature").group("Releases"),
                        ])
                        .searchable()
                        .clearable()
                        .placeholder("No category"),
                    select("tags", "Tags", &TAGS, |p: &Post| {
                        p.tags.as_ref().map(|t| t.0.clone())
                    })
                    .multiple()
                    .searchable()
                    .max_items(3),
                    select_many("topics", "Topics", Topic::query, Topic::name, |p: &Post| {
                        p.topics.iter().map(|t| t.id).collect()
                    })
                    .max_items(5)
                    .creating([text_input("name", "Name", nothing)], add_topic),
                    textarea("note", "Publishing note", |p: &Post| p.note.clone())
                        .visible_when("status", "published"),
                    custom_field("stars/stars", "rating", "Rating", |p: &Post| {
                        p.rating.clone()
                    })
                    .props(serde_json::json!({ "max": 5 })),
                    file_upload("cover", "Cover", |p: &Post| p.cover.clone())
                        .image()
                        .max_size(2048),
                    Repeater::make(
                        Post::credits,
                        [
                            SelectFrom::keyed("user_id", User::query, User::name),
                            SelectFrom::keyed("topic_id", Topic::query, Topic::name).creating([TextInput::keyed("name")], add_topic),
                            TextInput::keyed("role"),
                        ],
                    ),
                ]
            ),
            tab(
                "Publishing",
                items![
                    section(
                        "Publishing",
                        items![
                            toggle("featured", "Featured", |p: &Post| p.featured)
                                .on_color("success")
                                .helper("Shown first on the home page."),
                            text_input("priority", "Priority", |p: &Post| p.priority)
                                .integer()
                                .min(0)
                                .max(10)
                                .suffix("of 10")
                                .default_value(0)
                                .visible_when("featured", "true"),
                            radio("visibility", "Visible to", &[], |p: &Post| p
                                .visibility
                                .clone())
                            .choices([
                                Choice::new("everyone", "Everyone")
                                    .description("Also without an account"),
                                Choice::new("members", "Members"),
                                Choice::new("nobody", "Nobody").disabled(),
                            ])
                            .default_value("everyone"),
                            toggle_buttons("layout", "Layout", &["narrow", "wide"], |p: &Post| {
                                p.layout.clone()
                            })
                            .grouped()
                            .colors([("wide", "info")])
                            .default_value("narrow"),
                            date_picker("publish_on", "Publish on", |p: &Post| {
                                p.publish_on.map(|d| d.to_string())
                            })
                            .required_when("featured", "true"),
                            date_time_picker("remind_at", "Remind at", |p: &Post| {
                                p.remind_at.map(|t| t.to_string())
                            })
                            .hint("Your time"),
                            text_input("code", "Code", |p: &Post| p.code.clone())
                                .mask("aa-999")
                                .copyable()
                                .placeholder("AB-123")
                                .disabled_on(EDIT),
                            text_input("pass", "Password", |_: &Post| "never sent")
                                .password()
                                .revealable()
                                .span_full(),
                            text_input("internal", "Internal", |p: &Post| p.internal.clone())
                                .default_value("kept")
                                .allow_see(|_| false),
                        ],
                    )
                    .description("When and to whom the post is shown")
                    .columns(2)
                    .collapsible()
                    .span_full(),
                ]
            ),
        ])],
        |input: PostInput| async move {
            let post = create!(Post {
                user_id: input.user_id.unwrap_or(1),
                category: input.category.unwrap_or_default(),
                tags: Some(db::Json(input.tags.unwrap_or_default())),
                credits: db::Json(input.credits.unwrap_or_default()),
                title: input.title,
                status: input.status,
                note: input.note.unwrap_or_default(),
                group: "news".to_string(),
                rating: input.rating.unwrap_or_else(|| "0".to_string()),
                featured: input.featured,
                priority: input.priority.unwrap_or(0),
                visibility: input.visibility.unwrap_or_else(|| "everyone".to_string()),
                layout: input.layout.unwrap_or_else(|| "narrow".to_string()),
                publish_on: input.publish_on,
                remind_at: input.remind_at,
                code: input.code.unwrap_or_default(),
                internal: input.internal.unwrap_or_default(),
                cover: input.cover.unwrap_or_default(),
            })
            .await?;
            post.topics().sync(input.topics.unwrap_or_default()).await?;
            Ok(post)
        },
        |mut post: Post, input: PostInput| async move {
            let note = input.note.unwrap_or_default();
            let rating = input.rating.unwrap_or_else(|| post.rating.clone());
            let user_id = input.user_id.unwrap_or(post.user_id);
            let category = input.category.unwrap_or_default();
            let tags = Some(db::Json(input.tags.unwrap_or_default()));
            let credits = db::Json(input.credits.unwrap_or_default());
            let visibility = input.visibility.unwrap_or_else(|| post.visibility.clone());
            let layout = input.layout.unwrap_or_else(|| post.layout.clone());
            update!(post {
                featured: input.featured,
                priority: input.priority.unwrap_or(0),
                visibility: visibility,
                layout: layout,
                publish_on: input.publish_on,
                remind_at: input.remind_at,
                code: input.code.unwrap_or_default(),
                internal: input.internal.unwrap_or_default(),
                cover: input.cover.unwrap_or_default(),
                user_id: user_id,
                category: category,
                tags: tags,
                credits: credits,
                title: input.title,
                status: input.status,
                note: note,
                rating: rating
            })
            .await?;
            post.topics().sync(input.topics.unwrap_or_default()).await?;
            Ok(post)
        },
    )
    .actions([Action::ask(
        "note",
        "Note",
        [textarea("text", "Note", nothing).required()],
        |post: Post, input: NoteInput| async move {
            // A note that fails, for the error pages (conformance/errors.json).
            if input.text == "boom" {
                return Err(std::io::Error::other("the note failed").into());
            }
            Ok(format!("Noted on {}: {}", post.title, input.text))
        },
    )
    .icon("edit")])
    .header_actions([Action::ask(
        "hello",
        "Say hello",
        [text_input("text", "Name", nothing).required()],
        |_: (), input: NoteInput| async move { Ok(format!("Hello, {}.", input.text)) },
    )
    .icon("help")])
    .record_pages([history()])
    .deletable(remove)
    .allow_delete(|_, post: &Post| post.id != 1)
    .bulk_actions([Bulk::new(
        "publish",
        "Publish",
        |posts: Vec<Post>| async move {
            let done = posts.len();
            for mut post in posts {
                update!(post {
                    status: "published".to_string()
                })
                .await?;
            }
            Ok(format!("{done} published."))
        },
    )])
    // A post titled "Hidden" is kept from everyone, to show a rule for one record.
    .allow_view_record(|_, post: &Post| post.title != "Hidden")
    // The tests stand in for a signed-in author with a header, to show a query for each visitor.
    .query(|request, q| {
        match request
            .header("x-only-author")
            .and_then(|id| id.parse::<i64>().ok())
        {
            Some(id) => q.filter(Post::user_id.eq(id)),
            None => q,
        }
    })
}

async fn remove(post: Post) -> laravel::Result<()> {
    post.topics().sync(Vec::<i64>::new()).await?;
    post.delete().await
}

pub fn stars() -> larakit::Plugin {
    stars::plugin(|| async {
        let posts = Post::query().get().await?;
        let sum: f64 = posts
            .iter()
            .filter_map(|p| p.rating.parse::<f64>().ok())
            .sum();
        Ok(sum / posts.len().max(1) as f64)
    })
}

fn posts_in(range: DateRange) -> Builder<Post> {
    Post::query().filter(Post::created_at.ge(range.from()) & Post::created_at.lt(range.until()))
}

/// Counts new posts for each day.
async fn per_day(range: DateRange) -> laravel::Result<Vec<u64>> {
    let mut values = vec![0; range.days().len()];
    for post in posts_in(range).get().await? {
        let second = post.created_at.as_second() - range.from().as_second();
        values[usize::try_from(second / 86400).unwrap_or(0)] += 1;
    }
    Ok(values)
}

fn day_labels(range: DateRange) -> Vec<String> {
    let days = range.days();
    days.iter()
        .map(|d| d.strftime("%b %-d").to_string())
        .collect()
}

pub fn dashboard() -> Vec<Widget> {
    vec![
        stats("overview", "Overview", || async {
            let all = Post::query().count().await?;
            let published = Post::query()
                .filter(Post::status.eq("published"))
                .count()
                .await?;
            Ok(vec![
                Stat::new("Posts", all).screen("posts"),
                Stat::new("Drafts", all - published),
                Stat::new("Share", format!("{}%", published * 100 / all.max(1))).note("published"),
            ])
        })
        .wide()
        .poll(30),
        bar_chart("by-status", "Posts by status", || async {
            let mut points = Vec::new();
            for status in ["draft", "published"] {
                let n = Post::query()
                    .filter(Post::status.eq(status))
                    .count()
                    .await?;
                points.push(Point::new(status, n));
            }
            Ok(points)
        }),
        line_chart("per-day", "New posts per day", || async {
            let values = per_day(dates()).await?;
            let labels = day_labels(dates());
            Ok(labels
                .into_iter()
                .zip(values)
                .map(|(l, v)| Point::new(l, v))
                .collect())
        }),
        line_series(
            "trend",
            "New posts, this and the previous period",
            || async {
                let now = per_day(dates()).await?;
                let before = per_day(dates().previous()).await?;
                let series = vec![
                    Series::new("This period", now),
                    Series::new("Previous", before),
                ];
                Ok((day_labels(dates()), series))
            },
        ),
        bar_series("by-author", "Posts by author", || async {
            let mut users = User::query().order_by(User::id.asc()).get().await?;
            let posts = posts_in(dates()).get().await?;
            users.retain(|u| posts.iter().any(|p| p.user_id == u.id));
            let series = ["draft", "published"].map(|status| {
                Series::new(
                    status,
                    users.iter().map(|u| {
                        let own = posts
                            .iter()
                            .filter(|p| p.user_id == u.id && p.status == status);
                        own.count()
                    }),
                )
            });
            let labels = users.iter().map(|u| u.name.clone()).collect();
            Ok((labels, series.into()))
        }),
        list(
            "latest",
            "Latest posts",
            5,
            || Post::query().with(Post::user).order_by(Post::id.desc()),
            [
                text("title", "Title", |p: &Post| p.title.clone()),
                text("user.name", "Author", |p: &Post| p.user.name.clone()),
                badge("status", "Status", |p: &Post| p.status.clone()),
                // Its label is made from the key, and lang/tr.json says it in Turkish;
                // labels.title is not used for the title column, whose label is written.
                TextColumn::make(Post::category).into(),
            ],
        )
        .wide(),
        stats("secret", "Secret", || async { Ok(vec![]) }).allow(|_| false),
    ]
}

/// Two lines in memory, the same for everyone. A real application has a table.
fn notifications() -> Notifications {
    let now = laravel::time::Timestamp::now();
    let first = Notification {
        id: "2".into(),
        title: "Post 30 was published".into(),
        body: "Linus published it.".into(),
        icon: "check".into(),
        color: "success".into(),
        href: "/admin/posts".into(),
        at: now,
        read: false,
    };
    let second = Notification {
        id: "1".into(),
        title: "Welcome to Larakit".into(),
        icon: "star".into(),
        at: now - std::time::Duration::from_secs(86400),
        read: true,
        ..Default::default()
    };
    let list = Arc::new(Mutex::new(vec![first, second]));
    let shared = list.clone();
    Notifications::new(
        move |_| {
            let all = shared.lock().unwrap().clone();
            async move { Ok(all) }
        },
        move |_, ids, all| {
            for n in list.lock().unwrap().iter_mut() {
                n.read = n.read || all || ids.contains(&n.id);
            }
            async { Ok(()) }
        },
    )
    .poll(std::time::Duration::from_secs(30))
}

pub fn panel(access: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Panel {
    panel_of(access, true)
}

/// The test panel; without `known`, it doesn't say who the visitor is.
pub fn panel_of(access: impl Fn(&Request) -> bool + Send + Sync + 'static, known: bool) -> Panel {
    let panel = Panel::new("Larakit", "/admin", access)
        .theme(theme())
        .layout(layout())
        .dashboard(dashboard())
        .dates(7)
        // Tests pick the language with a header; a real app reads the user or session.
        .locale_by(|r| {
            r.headers()
                .get("x-lang")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_string()
        })
        .translations("tr", [("form.save", "Kaydet!"), ("labels.title", "Başlık")])
        // The same files as go/internal/testapp/app/lang.
        .lang_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/testapp/lang"));
    let panel = match known {
        true => panel.user(|_| async {
            Ok(Some(Visitor {
                name: "Ada Lovelace".into(),
                detail: "ada@example.com".into(),
                ..Default::default()
            }))
        }),
        false => panel,
    };
    panel
        .user_menu([
            Link::new("Website", "https://larakit.com").icon("globe"),
            Link::new("Say thanks", "/admin/api/plugins/stars/thanks")
                .icon("heart")
                .post(),
            Link::new("Secret", "/secret").allow(|_| false),
        ])
        .links([Link::new("Help", "https://larakit.com").icon("help")])
        .notifications(notifications())
        .plugin(stars())
        .screen(posts())
        .screen(topics())
        .page(reports())
        .page(settings())
        .page(greeting())
}

/// A page that the application's own component draws, with what load answers, a button and calls that the
/// component runs, and one call that nobody may run.
fn greeting() -> Page {
    Page::new("greeting", "Greeting")
        .icon("file")
        .component("pages/Greeting")
        .load(|| async { Ok(serde_json::json!({ "message": "Hello from the server" })) })
        .actions([Action::new("wave", "Wave", |_: ()| async {
            Ok("Waved.".to_owned())
        })])
        .calls([
            Action::call("greet", "Greet", |input: NoteInput| async move {
                Ok(format!("Hello, {}.", input.text))
            }),
            Action::call("never", "Never", |_: NoteInput| async { Ok(String::new()) })
                .authorize(|_, _| false),
        ])
}

/// A page of each post, whose widget and button read the post.
fn history() -> Page {
    Page::new("history", "History")
        .icon("clock")
        .description("What happened to the post.")
        .widgets([stats("about", "About", || async {
            let post = larakit::record::<Post>()?;
            Ok(vec![
                Stat::new("Title", post.title),
                Stat::new("Status", post.status),
            ])
        })])
        .actions([Action::new("look", "Look", |_: ()| async {
            let post = larakit::record::<Post>()?;
            Ok(format!("Looked at {}.", post.title))
        })])
}

/// The form of the settings page.
#[laravel::input]
#[validate(anyone)]
pub struct SettingsInput {
    #[validate(required, max_length(50))]
    pub name: String,
    pub open: bool,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub links: Vec<LinkInput>,
}

/// A row of the settings page's links. Its error names it by the field's label.
#[laravel::input]
pub struct LinkInput {
    #[validate(required)]
    pub title: String,
    #[serde(default)]
    pub address: String,
}

/// The settings are kept in memory: the test application has no table for them.
static KEPT: Mutex<Option<(String, bool, String)>> = Mutex::new(None);

/// A page of the panel with a form.
fn settings() -> Page {
    Page::new("settings", "Settings").icon("gear").form(
        items![
            section(
                "General",
                items![
                    text_input("name", "Blog name", nothing).required(),
                    toggle("open", "Open", |_: &()| false),
                ],
            )
            .columns(2),
            rich_editor("about", "About", nothing),
            repeater(
                "links",
                "Links",
                [
                    text_input("title", "Link text", nothing).required(),
                    text_input("address", "Address", nothing),
                ],
                nothing,
            ),
        ],
        || async {
            let kept = KEPT.lock().unwrap().clone();
            let (name, open, about) = kept.unwrap_or(("Blog".into(), true, String::new()));
            Ok(serde_json::json!({ "name": name, "open": open, "about": about }))
        },
        |input: SettingsInput| async move {
            *KEPT.lock().unwrap() = Some((input.name, input.open, input.about));
            Ok("Saved.".to_string())
        },
    )
}

/// A page of the panel with a widget and buttons, and one of each that nobody sees.
fn reports() -> Page {
    Page::new("reports", "Reports")
        .icon("chart")
        .group("Content")
        .description("How the blog is doing.")
        .widgets([
            stats("totals", "Totals", || async {
                let all = Post::query().count().await?;
                Ok(vec![Stat::new("Posts", all)])
            }),
            stats("secret", "Secret", || async { Ok(vec![]) }).allow(|_| false),
            larakit::component_widget("visits", "Visits", "widgets/Visits", || async {
                Ok(serde_json::json!({ "today": 12 }))
            })
            .wide(),
        ])
        .actions([
            Action::ask(
                "export",
                "Export",
                [text_input("text", "File name", nothing).required()],
                |_: (), input: NoteInput| async move { Ok(format!("Exported {}.", input.text)) },
            )
            .icon("download"),
            Action::new("hidden", "Hidden", |_: ()| async { Ok(String::new()) })
                .authorize(|_, _| false),
        ])
}

/// Only for admins. The demo has none, so nobody sees the screen.
fn topics() -> Resource<Topic> {
    Resource::new("topics", "Topics", Topic::query)
        .columns([text("name", "Name", |t: &Topic| t.name.clone())])
        .allow_view(|_| false)
}

/// People with their roles. Tests add it when roles are on.
#[allow(dead_code)] // the app binary leaves it out
pub fn users() -> Resource<User> {
    Resource::new("users", "Users", User::query)
        .columns([text("name", "Name", |u: &User| u.name.clone())])
        .form(
            [
                text_input("name", "Name", |u: &User| u.name.clone()),
                larakit::roles_field("Roles"),
            ],
            |input: UserInput| async move { create!(User { name: input.name }).await },
            |mut user: User, input: UserInput| async move {
                update!(user { name: input.name }).await?;
                Ok(user)
            },
        )
}

/// Try layouts without editing code: `LARAKIT_NAV=top LARAKIT_WIDTH=narrow LARAKIT_FORM=drawer`.
fn layout() -> Layout {
    let mut layout = Layout::default();
    for (name, value) in [
        ("LARAKIT_NAV", &mut layout.nav),
        ("LARAKIT_TOPBAR", &mut layout.topbar),
        ("LARAKIT_WIDTH", &mut layout.width),
        ("LARAKIT_FORM", &mut layout.form),
    ] {
        if let Ok(set) = std::env::var(name) {
            *value = set;
        }
    }
    layout
}

/// Try looks without editing code: `LARAKIT_PRESET=ocean LARAKIT_PRIMARY=#7c3aed`.
fn theme() -> Theme {
    let mut theme = Theme::default();
    if let Ok(preset) = std::env::var("LARAKIT_PRESET") {
        theme.preset = preset;
    }
    if let Ok(color) = std::env::var("LARAKIT_PRIMARY") {
        theme.tokens.insert("primary".into(), color);
    }
    theme
}

pub fn configure(access: impl Fn(&Request) -> bool + Send + Sync + 'static) -> ApplicationBuilder {
    configure_with(panel(access))
}

laravel::db::migrations!(fn migrations = "tests/testapp/migrations");

pub fn configure_with(panel: Panel) -> ApplicationBuilder {
    Application::configure()
        .with_migrations(migrations())
        .with_providers(move |providers| {
            providers.add(panel);
        })
}
