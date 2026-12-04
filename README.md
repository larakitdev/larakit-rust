<img src="https://raw.githubusercontent.com/larakitdev/larakit/main/docs/images/icon.svg" alt="" width="64">

# Larakit for Rust

Admin panels for [Laravel Rust](https://laravel.com/rust): tables, forms, actions, dashboards, themes, plugins and
roles, with a polished React UI built into the crate. Your project needs no Node and no build step.

![A Larakit dashboard](https://raw.githubusercontent.com/larakitdev/larakit/main/docs/images/dashboard.png)

> Larakit is in beta. Until 1.0, a minor version may change the API.

## Install

```bash
npx larakit install
```

The command writes the panel to `src/admin.rs`, registers it in your application and adds this crate.
It shows every change and asks first. To do it by hand, `cargo add larakit@0.1.0-beta.1`, then:

```rust
use larakit::Panel;

pub fn panel() -> Panel {
    // Only people who are logged in may enter.
    Panel::new("Admin", "/admin", |request| larakit::user_id(request).is_some())
        .screen(posts())
}
```

and add `providers.add(crate::admin::panel());` to `with_providers` in your application.

## A screen

```rust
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
```

`PostInput` is a `#[laravel::input]` struct with its validation rules. The form validates it before `create` or
`update` runs.

## A dashboard

```rust
.dashboard([
    stats("overview", "Overview", || async {
        let posts = Post::query().count().await?;
        Ok(vec![Stat::new("Posts", posts).icon("file").screen("posts")])
    })
    .wide(),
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
```

There are also `bar_chart`, `line_chart`, `column_chart`, `doughnut_chart` and series of up to four values.
`.dates(30)` on the panel adds a date filter, which widgets read with `larakit::dates()`.

## More

The [Larakit repository](https://github.com/larakitdev/larakit) has the full tour: themes and layouts,
permissions and roles, plugins and large tables. [larakitdev/demo](https://github.com/larakitdev/demo) is a full
demo shop. Larakit needs Rust 1.99 or later and laravel-rust 0.2.

MIT license. Laravel is a trademark of Laravel Holdings Inc. Larakit is an independent project.
