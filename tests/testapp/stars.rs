// An example plugin. It uses only Larakit's public API.
use std::future::Future;
use std::sync::Arc;

use larakit::action::Action;
use larakit::{Page, Plugin, Preset, Tokens, custom_widget};
use laravel::http::Json;
use serde_json::json;

fn tokens(pairs: &[(&str, &str)]) -> Tokens {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Shows ratings as stars. `average` is what the dashboard shows.
pub fn plugin<F>(average: impl Fn() -> F + Send + Sync + 'static) -> Plugin
where
    F: Future<Output = laravel::Result<f64>> + Send + 'static,
{
    let average = Arc::new(average);
    let data = move || {
        let average = average();
        async move { Ok(json!({ "average": average.await?, "max": 5 })) }
    };
    Plugin::new(include_str!("stars/larakit.json"))
        .widget(custom_widget(
            "stars/average",
            "stars-average",
            "Average rating",
            data.clone(),
        ))
        .page(
            Page::new("ratings", "Ratings")
                .load(data)
                .icon("star")
                .group("Content")
                .calls([Action::new("thank", "Thank", |_: ()| async {
                    Ok("Thank you".to_owned())
                })]),
        )
        .preset(
            "night",
            Preset {
                tokens: tokens(&[("primary", "#7c3aed"), ("radius", "1rem")]),
                dark: tokens(&[
                    ("primary", "#a78bfa"),
                    ("on-primary", "#1e1b4b"),
                    ("bg", "#0b0a1a"),
                    ("surface", "#17152b"),
                ]),
                ..Preset::default()
            },
        )
        .routes(|route, prefix| {
            route.get(&format!("{prefix}/about"), || async {
                Json(json!({ "name": "Stars" }))
            });
            route.post(&format!("{prefix}/thanks"), || async {
                Json(json!({ "message": "Thank you" }))
            });
        })
}
