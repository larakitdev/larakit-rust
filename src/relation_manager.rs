//! Relation managers: scoped child resources under a parent record.
use std::any::Any;
use std::future::Future;
use std::sync::Arc;

use laravel::db::{self, Builder, Condition};
use laravel::http::{IntoResponse, Json, Request};
use laravel::model::Model;
use laravel::routing::{Params, Router};
use serde_json::{Value, json};

use crate::action::{BoxFuture, run_action};
use crate::permission::{Gate, Permission};
use crate::resource::Resource;

tokio::task_local! {
    static PARENT: Arc<dyn Any + Send + Sync>;
}

/// Returns the parent record while handling a relation manager request.
/// Outside a relation manager request, returns 404.
pub fn parent_record<P: Clone + 'static>() -> laravel::Result<P> {
    PARENT
        .try_with(|p| p.downcast_ref::<P>().cloned())
        .ok()
        .flatten()
        .ok_or_else(|| laravel::abort(404))
}

#[derive(Clone)]
pub(crate) struct AttachParent(pub(crate) Arc<dyn Fn(&mut Request) + Send + Sync>);

#[derive(Clone)]
struct ParentContext<P: Clone + Send + Sync + 'static> {
    id: String,
    model: P,
}

type ScopeFn<P, C> = Arc<dyn Fn(&str, &P, Builder<C>) -> Builder<C> + Send + Sync>;
type AttachFn<P> = Arc<dyn Fn(&mut Request, &P) + Send + Sync>;

trait RelationOps<P: Model>: Send + Sync {
    fn name(&self) -> &'static str;
    fn check(&self) -> Result<(), String>;
    fn types(&self) -> Vec<(&'static str, &'static str)>;
    fn icons(&self) -> Vec<&'static str>;
    fn visible(&self, request: &Request) -> bool;
    fn define(&self, request: &Request, icon: &'static str) -> Value;
    fn bind(&self, gate: Gate);
    fn permissions(&self) -> Vec<Permission>;
    fn routes(&self, parent: Arc<Resource<P>>, route: &mut Router, base: &str);
}

struct RelationImpl<P: Model, C: Model> {
    name: &'static str,
    label: &'static str,
    child: Arc<Resource<C>>,
    attach: AttachFn<P>,
}

/// A child [`Resource`] scoped to a parent [`Resource`] record under
/// `{prefix}/api/{parent}/{id}/relations/{rel}`.
pub struct RelationManager<P: Model> {
    icon: &'static str,
    ops: Arc<dyn RelationOps<P>>,
}

impl<P: Model> RelationManager<P> {
    /// Sets the icon shown for this relation tab/section.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    pub(crate) fn name(&self) -> &'static str {
        self.ops.name()
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        self.ops.check()
    }

    pub(crate) fn types(&self) -> Vec<(&'static str, &'static str)> {
        self.ops.types()
    }

    pub(crate) fn icons(&self) -> Vec<&'static str> {
        let mut out = self.ops.icons();
        if !self.icon.is_empty() {
            out.push(self.icon);
        }
        out
    }

    pub(crate) fn visible(&self, request: &Request) -> bool {
        self.ops.visible(request)
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        self.ops.define(request, self.icon)
    }

    pub(crate) fn bind(&self, gate: Gate) {
        self.ops.bind(gate);
    }

    pub(crate) fn permissions(&self) -> Vec<Permission> {
        self.ops.permissions()
    }

    pub(crate) fn routes(&self, parent: Arc<Resource<P>>, route: &mut Router, base: &str) {
        self.ops.routes(parent, route, base);
    }
}

/// Wraps a child [`Resource<C>`] with custom parent query scoping and request attachment.
pub fn relation_manager<P, C, S, A>(
    name: &'static str,
    label: &'static str,
    child: Resource<C>,
    scope_query: S,
    attach_parent: A,
) -> RelationManager<P>
where
    P: Model,
    C: Model,
    S: Fn(&str, &P, Builder<C>) -> Builder<C> + Send + Sync + 'static,
    A: Fn(&mut Request, &P) + Send + Sync + 'static,
{
    let scope: ScopeFn<P, C> = Arc::new(scope_query);
    let scoped = child.query(move |request, q| {
        if let Some(ctx) = request.extension::<ParentContext<P>>() {
            scope(&ctx.id, &ctx.model, q)
        } else {
            // Fail closed if queried without an authenticated/verified parent scope.
            q.filter(db::any(std::iter::empty::<Condition>()))
        }
    });
    RelationManager {
        icon: "",
        ops: Arc::new(RelationImpl {
            name,
            label,
            child: Arc::new(scoped),
            attach: Arc::new(attach_parent),
        }),
    }
}

/// Wraps a child [`Resource<C>`] as a `has_many` relation scoped by `fk_col` = parent primary key.
pub fn has_many<P, C, A>(
    name: &'static str,
    label: &'static str,
    fk_col: &'static str,
    child: Resource<C>,
    attach_parent: A,
) -> RelationManager<P>
where
    P: Model,
    C: Model,
    A: Fn(&mut Request, &P) + Send + Sync + 'static,
{
    let qualified = if fk_col.contains('.') {
        fk_col.to_owned()
    } else {
        format!("{}.{}", C::META.table, fk_col)
    };
    relation_manager(
        name,
        label,
        child,
        move |_parent_id, parent, q| {
            let pk = P::META.key.get(parent).clone();
            q.filter(db::col(qualified.as_str()).eq(pk))
        },
        attach_parent,
    )
}

async fn prepare<P: Model, C: Model>(
    parent: &Resource<P>,
    child: &Resource<C>,
    parent_id: &str,
    mut request: Request,
    attach: Option<&AttachFn<P>>,
) -> laravel::Result<(Arc<P>, Request)> {
    parent.seen(&request)?;
    let p = parent.found(&request, parent_id).await?;
    child.seen(&request)?;
    request.extensions_mut().insert(ParentContext {
        id: parent_id.to_owned(),
        model: p.clone(),
    });
    if let Some(attach) = attach {
        let attach_fn = attach.clone();
        let p_for_hook = p.clone();
        let hook = AttachParent(Arc::new(move |req: &mut Request| {
            attach_fn(req, &p_for_hook);
        }));
        (hook.0)(&mut request);
        request.extensions_mut().insert(hook);
    }
    Ok((Arc::new(p), request))
}

trait SplitParent {
    type Rest: Send + 'static;
    fn split_parent(self) -> (String, Self::Rest);
}

impl SplitParent for String {
    type Rest = ();
    fn split_parent(self) -> (String, ()) {
        (self, ())
    }
}

impl SplitParent for (String, String) {
    type Rest = String;
    fn split_parent(self) -> (String, String) {
        self
    }
}

/// The address of a row's select, `options/{repeater}/{field}`, under its parent.
impl SplitParent for (String, String, String) {
    type Rest = (String, String);
    fn split_parent(self) -> (String, (String, String)) {
        (self.0, (self.1, self.2))
    }
}

/// An action's address, whose last parameter is the field at its `uploads/{field}` and
/// `files/{field}`; [`crate::action::run_action`] reads it from the route.
impl SplitParent for (String, String, Option<String>) {
    type Rest = String;
    fn split_parent(self) -> (String, String) {
        (self.0, self.1)
    }
}

impl SplitParent for (String, String, String, Option<String>) {
    type Rest = (String, String);
    fn split_parent(self) -> (String, (String, String)) {
        (self.0, (self.1, self.2))
    }
}

type RelFut<R> = BoxFuture<laravel::Result<R>>;

fn wrap0<P, C, F, Fut, R>(
    parent: &Arc<Resource<P>>,
    child: &Arc<Resource<C>>,
    attach: Option<&AttachFn<P>>,
    handler: F,
) -> impl Fn(Params<String>, Request) -> RelFut<R> + Clone + Send + Sync + 'static
where
    P: Model,
    C: Model,
    F: Fn(Arc<Resource<C>>, (), Request) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<R>> + Send + 'static,
    R: IntoResponse + Send + 'static,
{
    wrap_rel::<P, C, String, F, Fut, R>(parent, child, attach, handler)
}

fn wrap1<P, C, F, Fut, R>(
    parent: &Arc<Resource<P>>,
    child: &Arc<Resource<C>>,
    attach: Option<&AttachFn<P>>,
    handler: F,
) -> impl Fn(Params<(String, String)>, Request) -> RelFut<R> + Clone + Send + Sync + 'static
where
    P: Model,
    C: Model,
    F: Fn(Arc<Resource<C>>, String, Request) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<R>> + Send + 'static,
    R: IntoResponse + Send + 'static,
{
    wrap_rel::<P, C, (String, String), F, Fut, R>(parent, child, attach, handler)
}

fn wrap_rel<P, C, T, F, Fut, R>(
    parent: &Arc<Resource<P>>,
    child: &Arc<Resource<C>>,
    attach: Option<&AttachFn<P>>,
    handler: F,
) -> impl Fn(Params<T>, Request) -> RelFut<R> + Clone + Send + Sync + 'static
where
    P: Model,
    C: Model,
    T: SplitParent + Send + 'static,
    F: Fn(Arc<Resource<C>>, T::Rest, Request) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<R>> + Send + 'static,
    R: IntoResponse + Send + 'static,
{
    let parent = parent.clone();
    let child = child.clone();
    let attach = attach.cloned();
    move |Params(params): Params<T>, request: Request| {
        let parent = parent.clone();
        let child = child.clone();
        let attach = attach.clone();
        let handler = handler.clone();
        let (parent_id, rest) = params.split_parent();
        Box::pin(async move {
            let (p_arc, req) =
                prepare(&parent, &child, &parent_id, request, attach.as_ref()).await?;
            PARENT.scope(p_arc, handler(child, rest, req)).await
        })
    }
}

impl<P: Model, C: Model> RelationOps<P> for RelationImpl<P, C> {
    fn name(&self) -> &'static str {
        self.name
    }

    fn check(&self) -> Result<(), String> {
        crate::resource::Screen::check(&*self.child)
    }

    fn types(&self) -> Vec<(&'static str, &'static str)> {
        crate::resource::Screen::types(&*self.child)
    }

    fn icons(&self) -> Vec<&'static str> {
        crate::resource::Screen::icons(&*self.child)
    }

    fn visible(&self, request: &Request) -> bool {
        crate::resource::Screen::visible(&*self.child, request)
    }

    fn define(&self, request: &Request, icon: &'static str) -> Value {
        let mut v = crate::resource::Screen::define(&*self.child, request);
        if let Some(obj) = v.as_object_mut() {
            obj.insert("name".into(), json!(self.name));
            obj.insert("label".into(), json!(self.label));
            if !icon.is_empty() {
                obj.insert("icon".into(), json!(icon));
            }
        }
        v
    }

    fn bind(&self, gate: Gate) {
        crate::resource::Screen::bind(&*self.child, gate);
    }

    fn permissions(&self) -> Vec<Permission> {
        crate::resource::Screen::permissions(&*self.child)
    }

    fn routes(&self, parent: Arc<Resource<P>>, route: &mut Router, base: &str) {
        let rel_base = format!("{base}/{{id}}/relations/{}", self.name);
        let c = &self.child;
        let attach = &self.attach;

        route.get(
            &rel_base,
            wrap0(&parent, c, None, |s, (), req| async move {
                s.index(&req).await.map(Json)
            }),
        );
        route.get(
            &format!("{rel_base}/filters/{{filter}}"),
            wrap1(&parent, c, None, |s, filter, req| async move {
                s.filter_choices(&filter, &req).await.map(Json)
            }),
        );
        route.post(
            &format!("{rel_base}/bulk/{{action}}"),
            wrap1(&parent, c, None, |s, action, req| async move {
                s.run_bulk(&action, req).await.map(Json)
            }),
        );
        crate::action::action_routes(
            route,
            &format!("{rel_base}/actions/{{action}}"),
            wrap_rel::<P, C, (String, String, Option<String>), _, _, _>(
                &parent,
                c,
                None,
                |s, action, req| async move {
                    let exists = s.headers.iter().any(|a| a.name == action);
                    if exists && !s.allows(&req, &format!("action.{action}")) {
                        return Err(laravel::abort(403));
                    }
                    crate::action::answer(&s.headers, &action, req, ())
                        .await
                        .map(|answer| answer.or_said(|message| json!({ "message": message })))
                },
            ),
        );
        route.get(
            &format!("{rel_base}/options/{{field}}"),
            wrap1(&parent, c, None, |s, field, req| async move {
                s.choose(None, &field, &req).await.map(Json)
            }),
        );
        route.post(
            &format!("{rel_base}/options/{{field}}"),
            wrap1(&parent, c, Some(attach), |s, field, req| async move {
                s.add_choice(None, &field, req).await
            }),
        );
        route.get(
            &format!("{rel_base}/options/{{repeater}}/{{field}}"),
            wrap_rel::<P, C, (String, String, String), _, _, _>(
                &parent,
                c,
                None,
                |s, (repeater, field), req| async move {
                    s.choose(Some(&repeater), &field, &req).await.map(Json)
                },
            ),
        );
        route.post(
            &format!("{rel_base}/options/{{repeater}}/{{field}}"),
            wrap_rel::<P, C, (String, String, String), _, _, _>(
                &parent,
                c,
                Some(attach),
                |s, (repeater, field), req| async move {
                    s.add_choice(Some(&repeater), &field, req).await
                },
            ),
        );
        route.post(
            &format!("{rel_base}/uploads/{{field}}"),
            wrap1(&parent, c, None, |s, field, req| async move {
                s.upload(&field, req).await
            }),
        );
        route.get(
            &format!("{rel_base}/files/{{field}}"),
            wrap1(&parent, c, None, |s, field, req| async move {
                s.file(&field, &req).await
            }),
        );
        route.post(
            &rel_base,
            wrap0(&parent, c, Some(attach), |s, (), req| async move {
                s.store(req).await
            }),
        );
        route.get(
            &format!("{rel_base}/export"),
            wrap0(
                &parent,
                c,
                None,
                |s, (), req| async move { s.export(req).await },
            ),
        );
        route.post(
            &format!("{rel_base}/import"),
            wrap0(&parent, c, Some(attach), |s, (), req| async move {
                s.import(req).await
            }),
        );
        route.post(
            &format!("{rel_base}/reorder"),
            wrap0(&parent, c, None, |s, (), req| async move {
                s.reorder(req).await
            }),
        );
        route.get(
            &format!("{rel_base}/{{child}}"),
            wrap1(&parent, c, None, |s, child_id, req| async move {
                s.show(&req, &child_id).await.map(Json)
            }),
        );
        route.put(
            &format!("{rel_base}/{{child}}"),
            wrap1(&parent, c, Some(attach), |s, child_id, req| async move {
                s.edit(&child_id, req).await
            }),
        );
        route.patch(
            &format!("{rel_base}/{{child}}/cell"),
            wrap1(&parent, c, None, |s, child_id, req| async move {
                s.patch_cell(&child_id, req).await
            }),
        );
        crate::action::action_routes(
            route,
            &format!("{rel_base}/{{child}}/actions/{{action}}"),
            wrap_rel::<P, C, (String, String, String, Option<String>), _, _, _>(
                &parent,
                c,
                None,
                |s, (child_id, action), req| async move {
                    let model = s.found(&req, &child_id).await?;
                    let Some(found) = s.all_actions().find(|a| a.name == action) else {
                        return Err(laravel::abort(404));
                    };
                    if !s.allows(&req, &format!("action.{action}")) {
                        return Err(laravel::abort(403));
                    }
                    run_action(found, req, model)
                        .await
                        .map(|answer| answer.or_said(|message| json!({ "message": message })))
                },
            ),
        );
    }
}
