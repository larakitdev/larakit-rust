<img src="https://raw.githubusercontent.com/larakitdev/larakit/main/docs/images/icon.svg" alt="" width="64">

# Larakit for Rust

Admin panels for [Laravel Rust](https://laravel.com/rust): tables, forms, actions, dashboards, roles, themes and plugins.
You describe the screens in Rust; Larakit sends them as Inertia pages, and your application's React frontend draws
them with the `@larakit/react` package.

![A Larakit dashboard](https://raw.githubusercontent.com/larakitdev/larakit/main/docs/images/dashboard.png)

> Larakit is before 1.0. Until then, a minor version may change the API.

## Install

In a Laravel Rust project:

```bash
npx larakit install
```

It adds this crate and `@larakit/core` and `@larakit/react`, writes the panel to `src/admin.rs`, registers it,
adds the panel's pages to your frontend, builds and creates the first admin. Coming from 0.4, run
`npx larakit upgrade` instead.

## A panel

```rust
// src/admin.rs
use larakit::action::Action;
use larakit::{
    Choice, Panel, Resource, Select, SelectFrom, Stat, TextInput, badge, items, select_filter, stats,
    text,
};
use laravel::model::{create, update};

use crate::models::{Post, PostInput, User};

/// The admin panel at /admin.
pub fn panel() -> Panel {
    // Only people who are logged in may enter.
    Panel::new("Admin", "/admin", |request| larakit::user_id(request).is_some())
        .auth(larakit::auth::<User>())
        .screen(posts())
        .dashboard([stats("overview", "Overview", || async {
            let posts = Post::query().count().await?;
            Ok(vec![Stat::new("Posts", posts).icon("file").screen("posts")])
        })])
}

/// The screen of blog posts: a table, a filter, a form and a button.
pub fn posts() -> Resource<Post> {
    Resource::new("posts", "Posts", || Post::query().with(Post::user))
        .icon("file")
        .globally_searchable()
        .columns([
            text("title", "Title", |p: &Post| p.title.clone())
                .sortable(Post::title)
                .searchable(Post::title),
            text("user.name", "Author", |p: &Post| p.user.name.clone()),
            badge("status", "Status", |p: &Post| p.status.clone())
                .colors([("draft", "warning"), ("published", "success")]),
            text("created_at", "Created", |p: &Post| p.created_at.to_string())
                .date_time()
                .sortable(Post::created_at),
        ])
        .default_sort("-created_at")
        .filters([select_filter(
            "status",
            "Status",
            Post::status,
            [
                Choice::new("draft", "Draft"),
                Choice::new("published", "Published"),
            ],
        )])
        .form(
            items![
                TextInput::make(Post::title).required(),
                Select::make(Post::status)
                    .choices([
                        Choice::new("draft", "Draft"),
                        Choice::new("published", "Published"),
                    ])
                    .default_value("draft"),
                SelectFrom::make(Post::user_id, User::query, User::name)
                    .label("Author")
                    .required(),
            ],
            |input: PostInput| async move {
                create!(Post {
                    title: input.title,
                    status: input.status,
                    user_id: input.user_id
                })
                .await
            },
            |mut post: Post, input: PostInput| async move {
                update!(post {
                    title: input.title,
                    status: input.status,
                    user_id: input.user_id
                })
                .await?;
                Ok(post)
            },
        )
        .actions([Action::new("publish", "Publish", |mut post: Post| async move {
            update!(post {
                status: "published".to_string()
            })
            .await?;
            Ok("Published.".to_string())
        })
        .icon("send")
        .authorize(|_, post: &Post| post.status == "draft")])
}
```


## More

The documentation is at [larakit.com/docs](https://larakit.com/docs): installation by hand, your first screen, forms,
actions, dashboards, roles, themes, layout parts, plugins and the command line.
[larakitdev/demo](https://github.com/larakitdev/demo) is a demo shop. Larakit needs Rust 1.99 or later and laravel-rust
0.2.

MIT license. Laravel is a trademark of Laravel Holdings Inc. Larakit is an independent project.
