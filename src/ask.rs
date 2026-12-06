//! Actions with a form, and actions above the table.
use std::future::Future;
use std::sync::Arc;

use laravel::http::Request;
use laravel::validation::ValidatesRequest;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::action::{Action, ActionForm};
use crate::form;
use crate::resource::Field;
use crate::rich::{clean_rich_input, rich_keys};

fn check_fields(name: &str, fields: &[Field<()>]) -> Result<(), String> {
    form::check(&format!("action {name}"), fields, &[])?;
    for f in fields {
        if f.key.is_empty() {
            return Err(format!("larakit: action {name}: a field needs a key"));
        }
        let odd = f.choosing.remote.is_some() || f.choosing.creating.is_some();
        if odd || f.kind == "hidden" {
            return Err(format!(
                "larakit: action {name}: field {} of an action's form can't be remote, create options or be hidden",
                f.key
            ));
        }
        f.choosing.check(f.key, f.kind)?;
        if let Some(children) = &f.repeater {
            for child in children.iter() {
                let odd = child.choosing.remote.is_some() || child.choosing.creating.is_some();
                if odd || child.kind == "hidden" || child.file.is_some() {
                    return Err(format!(
                        "larakit: action {name}: field {} of an action's form can't be remote, create options, be hidden or upload files",
                        child.key
                    ));
                }
            }
        }
    }
    Ok(())
}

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
        Self::ask_with_request(name, label, fields, move |_, model, input| {
            run(model, input)
        })
    }

    /// Request-aware variant of [`Action::ask`], passing `&Request` alongside the model and
    /// validated form input.
    pub fn ask_with_request<In, F, Fut>(
        name: &'static str,
        label: &'static str,
        fields: impl IntoIterator<Item = Field<()>>,
        run: F,
    ) -> Self
    where
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        F: Fn(&Request, M, In) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        let fields: Arc<Vec<Field<()>>> = Arc::new(fields.into_iter().collect());
        let kinds = fields
            .iter()
            .flat_map(|f| {
                let rep = f.repeater.iter().flat_map(|r| r.iter());
                std::iter::once(f.kind).chain(rep.map(|c| c.kind))
            })
            .collect();
        if let Some(f) = fields.iter().find(|f| !f.form.plain()) {
            panic!(
                "larakit: action {name}: field {} of an action's form is for everyone who may run it, so it can't have allow_see, allow_change, hidden_on or disabled_on",
                f.key
            );
        }
        let icons = fields.iter().flat_map(Field::icons).collect();
        let rich = rich_keys(&fields);
        let named = crate::labels::labels(&fields);
        let run = Arc::new(run);
        let mut action = Self::new(name, label, |_: M| async { Err(laravel::abort(422)) });
        let shown = fields.clone();
        let files = fields.clone();
        let checked = fields.clone();
        action.form = Some(ActionForm {
            define: Arc::new(move |request: &Request| {
                Value::Array(shown.iter().map(|f| f.define(request)).collect())
            }),
            kinds,
            icons,
            run: Arc::new(move |m: M, mut request: Request| {
                let (run, named) = (run.clone(), named.clone());
                let checked = crate::resource::check_action_files(&request, &files);
                clean_rich_input(&mut request, &rich);
                Box::pin(async move {
                    checked?;
                    let (request, copy) = crate::permission::twice(request);
                    let input = request
                        .validate::<In>()
                        .await
                        .map_err(|e| crate::labels::label_nested(e, &named))?;
                    run(&copy, m, input).await
                })
            }),
            check: Arc::new(move || check_fields(name, &checked)),
            fields,
        });
        action
    }
}

impl Action<()> {
    /// What a page's component runs on the server with `run(name, payload)`, which is not a
    /// button: [`Page::calls`](crate::Page::calls) puts it on a page. `run` gets the payload,
    /// decoded and validated by the rules of `In`, and answers with a message, which the page
    /// shows: `Action::call("rename", "Rename", |input: Rename| async move { .. })`.
    pub fn call<In, F, Fut>(name: &'static str, label: &'static str, run: F) -> Self
    where
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        F: Fn(In) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        Self::call_with_request(name, label, move |_, input| run(input))
    }

    /// Request-aware variant of [`Action::call`], passing `&Request` alongside the validated
    /// payload.
    pub fn call_with_request<In, F, Fut>(name: &'static str, label: &'static str, run: F) -> Self
    where
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        F: Fn(&Request, In) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        // An action whose form has no fields: what it gets is validated, as a form's.
        Self::ask_with_request(name, label, [], move |request, (), input| {
            run(request, input)
        })
    }
}
