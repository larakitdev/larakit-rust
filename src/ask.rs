//! Actions with a form, and actions above the table.
use std::future::Future;
use std::sync::Arc;

use laravel::http::Request;
use laravel::validation::ValidatesRequest;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::action::Action;
use crate::resource::Field;
use crate::rich::{clean_rich_input, rich_keys};

impl<M: Send + 'static> Action<M> {
    /// An action with a form. The user fills in `fields` first; `run` gets what they typed,
    /// validated by the rules of `In`:
    /// `Action::ask("reject", "Reject", [textarea("reason", "Reason", nothing)], |post: Post, input: Reason| async move { .. })`.
    /// For an action above the table, `M` is `()`.
    pub fn ask<In, F, Fut>(
        name: &'static str,
        label: &'static str,
        fields: impl IntoIterator<Item = Field<()>>,
        run: F,
    ) -> Self
    where
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        F: Fn(M, In) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        let fields: Arc<Vec<Field<()>>> = Arc::new(fields.into_iter().collect());
        if let Some(f) = fields
            .iter()
            .find(|f| f.file.is_some() || f.kind == "hidden")
        {
            panic!(
                "larakit: action {name}: field {} of an action's form can't be hidden or upload files",
                f.key
            );
        }
        if let Some(f) = fields.iter().find(|f| !f.form.plain()) {
            panic!(
                "larakit: action {name}: field {} of an action's form is for everyone who may run it, so it can't have allow_see, allow_change, hidden_on or disabled_on",
                f.key
            );
        }
        let kinds = fields.iter().map(|f| f.kind).collect();
        let rich = rich_keys(&fields);
        let run = Arc::new(run);
        let mut action = Self::new(name, label, |_: M| async { Err(laravel::abort(422)) });
        let shown = fields.clone();
        action.form = Some((
            Arc::new(move |request: &Request| {
                Value::Array(shown.iter().map(|f| f.define(request)).collect())
            }),
            kinds,
            Arc::new(move |m: M, mut request: Request| {
                let run = run.clone();
                clean_rich_input(&mut request, &rich);
                Box::pin(async move {
                    let input = request.validate::<In>().await?;
                    run(m, input).await
                })
            }),
        ));
        action
    }
}
