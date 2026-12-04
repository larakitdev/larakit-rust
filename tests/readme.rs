//! The example of docs/getting-started/first-screen.md, so that it keeps working. Keep the two the same.

use laravel::model::model;
use laravel::time::Timestamp;

#[model]
pub struct Post {
    pub id: i64,
    pub title: String,
    pub status: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
use larakit::action::Action;
use larakit::{
    Choice, Panel, Point, Resource, Stat, badge, bar_chart, date_filter, items, list, select,
    select_filter, stats, text, text_input,
};
use laravel::model::{create, update};

#[laravel::input]
#[validate(anyone)]
pub struct PostInput {
    #[validate(required, max_length(120))]
    pub title: String,
    #[validate(required, one_of("draft", "published"))]
    pub status: String,
}

pub fn posts() -> Resource<Post> {
    Resource::new("posts", "Posts", Post::query)
        .icon("file")
        .globally_searchable()
        .columns([
            text("title", "Title", |p: &Post| p.title.clone())
                .sortable(Post::title)
                .searchable(Post::title),
            badge("status", "Status", |p: &Post| p.status.clone())
                .colors([("draft", "warning"), ("published", "success")]),
            text("created_at", "Created", |p: &Post| p.created_at.to_string())
                .date_time()
                .sortable(Post::created_at),
        ])
        .default_sort("-created_at")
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
            date_filter("created_at", "Created", Post::created_at),
        ])
        .form(
            items![
                text_input("title", "Title", |p: &Post| p.title.clone()).required(),
                select("status", "Status", &["draft", "published"], |p: &Post| p
                    .status
                    .clone())
                .default_value("draft"),
            ],
            |input: PostInput| async move {
                create!(Post {
                    title: input.title,
                    status: input.status
                })
                .await
            },
            |mut post: Post, input: PostInput| async move {
                update!(post {
                    title: input.title,
                    status: input.status
                })
                .await?;
                Ok(post)
            },
        )
        .actions([
            Action::new("publish", "Publish", |mut post: Post| async move {
                update!(post {
                    status: "published".to_string()
                })
                .await?;
                Ok("Published.".to_string())
            })
            .icon("send")
            .authorize(|_, post: &Post| post.status == "draft"),
        ])
}

pub fn panel() -> Panel {
    Panel::new("Admin", "/admin", |request| {
        larakit::user_id(request).is_some()
    })
    .screen(posts())
    .dashboard([
        stats("overview", "Overview", || async {
            let posts = Post::query().count().await?;
            Ok(vec![Stat::new("Posts", posts).icon("file").screen("posts")])
        })
        .wide(),
        bar_chart("by-status", "Posts by status", || async {
            let mut points = Vec::new();
            for status in ["draft", "published"] {
                let n = Post::query()
                    .filter(Post::status.eq(status))
                    .count()
                    .await?;
                points.push(Point::new(status, n).href(format!("posts?filter.status={status}")));
            }
            Ok(points)
        }),
        list(
            "latest",
            "Latest posts",
            5,
            || Post::query().order_by(Post::created_at.desc()),
            [text("title", "Title", |p: &Post| p.title.clone())],
        )
        .screen("posts")
        .link("View all", "posts"),
    ])
}

#[test]
fn readme_panel_is_valid() {
    panel().check().unwrap();
}
