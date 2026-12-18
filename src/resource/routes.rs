use std::future::Future;
use std::sync::Arc;

use laravel::http::{IntoResponse, Json, Request};
use laravel::model::Model;
use laravel::routing::{Params, Router};
use serde_json::json;

use super::Resource;
use crate::action::{BoxFuture, run_action};

fn with_seen<M, F, Fut, R>(
    s: &Arc<Resource<M>>,
    handler: F,
) -> impl Fn(Request) -> BoxFuture<laravel::Result<R>> + Clone + Send + Sync + 'static
where
    M: Model,
    F: Fn(Arc<Resource<M>>, Request) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<R>> + Send + 'static,
    R: IntoResponse + Send + 'static,
{
    let s = s.clone();
    move |request: Request| {
        let s = s.clone();
        let handler = handler.clone();
        Box::pin(async move {
            s.seen(&request)?;
            handler(s, request).await
        })
    }
}

fn with_seen_params<M, P, F, Fut, R>(
    s: &Arc<Resource<M>>,
    handler: F,
) -> impl Fn(Params<P>, Request) -> BoxFuture<laravel::Result<R>> + Clone + Send + Sync + 'static
where
    M: Model,
    P: Send + 'static,
    F: Fn(Arc<Resource<M>>, P, Request) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<R>> + Send + 'static,
    R: IntoResponse + Send + 'static,
{
    let s = s.clone();
    move |Params(params): Params<P>, request: Request| {
        let s = s.clone();
        let handler = handler.clone();
        Box::pin(async move {
            s.seen(&request)?;
            handler(s, params, request).await
        })
    }
}

impl<M: Model> Resource<M> {
    pub(crate) fn register_routes(self: Arc<Self>, route: &mut Router, prefix: &str) {
        let base = format!("{prefix}/api/{}", self.name);
        if !self.record_pages.is_empty() {
            self.route_pages(route, &base);
        }
        for rel in &self.relations {
            rel.routes(self.clone(), route, &base);
        }
        route.get(
            &base,
            with_seen(&self, |s, req| async move { s.index(&req).await.map(Json) }),
        );
        route.get(
            &format!("{base}/filters/{{filter}}"),
            with_seen_params(&self, |s, filter: String, req| async move {
                s.filter_choices(&filter, &req).await.map(Json)
            }),
        );
        route.post(
            &format!("{base}/bulk/{{action}}"),
            with_seen_params(&self, |s, action: String, req| async move {
                s.run_bulk(&action, req).await.map(Json)
            }),
        );
        crate::action::action_routes(
            route,
            &format!("{base}/actions/{{action}}"),
            with_seen_params(
                &self,
                |s, (action, _): (String, Option<String>), req| async move {
                    let exists = s.headers.iter().any(|a| a.name == action);
                    if exists && !s.allows(&req, &format!("action.{action}")) {
                        return Err(laravel::abort(403));
                    }
                    let words = crate::words::of(&req);
                    crate::action::answer(&s.headers, &action, req, ())
                        .await
                        .map(|answer| {
                            answer.or_said(|message| json!({ "message": words.word(&message) }))
                        })
                },
            ),
        );
        route.get(
            &format!("{base}/options/{{field}}"),
            with_seen_params(&self, |s, field: String, req| async move {
                s.choose(None, &field, &req).await.map(Json)
            }),
        );
        route.post(
            &format!("{base}/options/{{field}}"),
            with_seen_params(&self, |s, field: String, req| async move {
                s.add_choice(None, &field, req).await
            }),
        );
        route.get(
            &format!("{base}/options/{{repeater}}/{{field}}"),
            with_seen_params(
                &self,
                |s, (repeater, field): (String, String), req| async move {
                    s.choose(Some(&repeater), &field, &req).await.map(Json)
                },
            ),
        );
        route.post(
            &format!("{base}/options/{{repeater}}/{{field}}"),
            with_seen_params(
                &self,
                |s, (repeater, field): (String, String), req| async move {
                    s.add_choice(Some(&repeater), &field, req).await
                },
            ),
        );
        route.post(
            &format!("{base}/uploads/{{field}}"),
            with_seen_params(&self, |s, field: String, req| async move {
                s.upload(&field, req).await
            }),
        );
        route.get(
            &format!("{base}/files/{{field}}"),
            with_seen_params(&self, |s, field: String, req| async move {
                s.file(&field, &req).await
            }),
        );
        route.post(
            &base,
            with_seen(&self, |s, req| async move { s.store(req).await }),
        );
        route.get(
            &format!("{base}/export"),
            with_seen(&self, |s, req| async move { s.export(req).await }),
        );
        route.post(
            &format!("{base}/import"),
            with_seen(&self, |s, req| async move { s.import(req).await }),
        );
        route.post(
            &format!("{base}/reorder"),
            with_seen(&self, |s, req| async move { s.reorder(req).await }),
        );
        route.get(
            &format!("{base}/{{id}}"),
            with_seen_params(&self, |s, id: String, req| async move {
                s.show(&req, &id).await.map(Json)
            }),
        );
        route.put(
            &format!("{base}/{{id}}"),
            with_seen_params(
                &self,
                |s, id: String, req| async move { s.edit(&id, req).await },
            ),
        );
        route.patch(
            &format!("{base}/{{id}}/cell"),
            with_seen_params(&self, |s, id: String, req| async move {
                s.patch_cell(&id, req).await
            }),
        );
        crate::action::action_routes(
            route,
            &format!("{base}/{{id}}/actions/{{action}}"),
            with_seen_params(
                &self,
                |s, (id, action, _): (String, String, Option<String>), req| async move {
                    let model = s.found(&req, &id).await?;
                    let Some(found) = s.all_actions().find(|a| a.name == action) else {
                        return Err(laravel::abort(404));
                    };
                    if !s.allows(&req, &format!("action.{action}")) {
                        return Err(laravel::abort(403));
                    }
                    let words = crate::words::of(&req);
                    run_action(found, req, model).await.map(|answer| {
                        answer.or_said(|message| json!({ "message": words.word(&message) }))
                    })
                },
            ),
        );
    }
}
