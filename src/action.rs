//! Named server actions on a model. This module knows nothing about panels or
//! HTML, so other front ends can use it too.
use std::{
    future::Future,
    ops::{Deref, DerefMut},
    pin::Pin,
    sync::Arc,
};

use laravel::http::Request;
use serde_json::{Value, json};

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
type Run<M> = Arc<dyn Fn(&Request, M) -> BoxFuture<laravel::Result<String>> + Send + Sync>;
type Check<M> = Arc<dyn Fn(&Request, &M) -> bool + Send + Sync>;
pub(crate) type Asked<M> =
    Arc<dyn Fn(M, Request) -> BoxFuture<laravel::Result<String>> + Send + Sync>;
pub(crate) type Define = Arc<dyn Fn(&Request) -> Value + Send + Sync>;
pub(crate) type FormCheck = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

/// Shared metadata and button styling for [`Action`] and [`Bulk`].
#[derive(Clone, Debug)]
pub struct ActionMeta {
    pub name: &'static str,
    pub label: &'static str,
    pub confirm: &'static str,
    pub danger: bool,
    pub icon: &'static str,
    /// The color of the button: gray, primary, info, success, warning, danger, indigo, purple, rose, orange, teal or cyan.
    pub color: &'static str,
    /// The button style variant: solid, soft, outline, ghost or link.
    pub variant: &'static str,
    /// The button size: xs, sm, md or lg.
    pub size: &'static str,
    /// Shows only the icon, with the label as its tooltip.
    pub icon_only: bool,
    /// Small uppercase label shown above the modal heading.
    pub eyebrow: &'static str,
    /// Supporting copy shown under the modal heading.
    pub description: &'static str,
    /// Opens the action's modal as a slide-over drawer.
    pub slide_over: bool,
    /// Modal width: sm, md, lg, xl, 2xl or full.
    pub modal_width: &'static str,
    /// Custom label for the modal submit button.
    pub submit_label: &'static str,
    /// Custom label for the modal cancel button.
    pub cancel_label: &'static str,
    /// The application's component for the button, its data and its key.
    pub(crate) custom: crate::custom::Custom,
}

impl ActionMeta {
    pub(crate) fn new(name: &'static str, label: &'static str) -> Self {
        Self {
            name,
            label,
            confirm: "",
            danger: false,
            icon: "",
            color: "",
            variant: "",
            size: "",
            icon_only: false,
            eyebrow: "",
            description: "",
            slide_over: false,
            modal_width: "",
            submit_label: "",
            cancel_label: "",
            custom: crate::custom::Custom::default(),
        }
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        let mut v = json!({
            "name": self.name,
            "label": crate::words::word(request, self.label),
            "confirm": crate::words::word(request, self.confirm),
            "danger": self.danger,
            "icon": self.icon,
        });
        if !self.color.is_empty() {
            v["color"] = self.color.into();
        }
        if !self.variant.is_empty() {
            v["variant"] = self.variant.into();
        }
        if !self.size.is_empty() {
            v["size"] = self.size.into();
        }
        if self.icon_only {
            v["iconOnly"] = true.into();
        }
        if !self.eyebrow.is_empty() {
            v["eyebrow"] = self.eyebrow.into();
        }
        if !self.description.is_empty() {
            v["description"] = self.description.into();
        }
        if self.slide_over {
            v["slideOver"] = true.into();
        }
        if !self.modal_width.is_empty() {
            v["modalWidth"] = self.modal_width.into();
        }
        if !self.submit_label.is_empty() {
            v["submitLabel"] = self.submit_label.into();
        }
        if !self.cancel_label.is_empty() {
            v["cancelLabel"] = self.cancel_label.into();
        }
        if let Some(v) = v.as_object_mut() {
            self.custom.define(v);
        }
        v
    }

    pub(crate) fn check(&self, kind: &str) -> Result<(), String> {
        self.custom.check(&format!("{kind} {}", self.name))?;
        crate::resource::looks(
            kind,
            self.name,
            self.color,
            self.variant,
            self.size,
            self.icon_only,
            self.icon,
        )?;
        if !self.modal_width.is_empty()
            && !["sm", "md", "lg", "xl", "2xl", "full"].contains(&self.modal_width)
        {
            return Err(format!(
                "larakit: {kind} {:?} has no modal width {:?}",
                self.name, self.modal_width
            ));
        }
        Ok(())
    }
}

/// The form attached to an [`Action::ask`] action.
pub(crate) struct ActionForm<M> {
    pub define: Define,
    pub kinds: Vec<&'static str>,
    pub icons: Vec<&'static str>,
    pub run: Asked<M>,
    pub check: FormCheck,
    /// The form's fields: their files go to the action's address, `uploads/{field}`.
    pub fields: Arc<Vec<crate::resource::Field<()>>>,
}

/// A named operation on one model.
pub struct Action<M> {
    pub meta: ActionMeta,
    /// `menu` or `row` for an action of a row. Empty lets the table decide: a row with more
    /// than one such action puts them in a menu.
    pub place: &'static str,
    authorize: Option<Check<M>>,
    run: Run<M>,
    pub(crate) auto: bool,
    /// The form that the user fills in first, and the field types it uses.
    pub(crate) form: Option<ActionForm<M>>,
}

type RunBulk<M> = Arc<dyn Fn(&Request, Vec<M>) -> BoxFuture<laravel::Result<String>> + Send + Sync>;

/// A named operation on several models.
pub struct Bulk<M> {
    pub meta: ActionMeta,
    authorize: Option<Check<M>>,
    run: RunBulk<M>,
    pub(crate) auto: bool,
}

impl<M> Deref for Action<M> {
    type Target = ActionMeta;

    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl<M> DerefMut for Action<M> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.meta
    }
}

impl<M> Deref for Bulk<M> {
    type Target = ActionMeta;

    fn deref(&self) -> &Self::Target {
        &self.meta
    }
}

impl<M> DerefMut for Bulk<M> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.meta
    }
}

macro_rules! action_builders {
    ($($ty:ident),+ $(,)?) => {
        $(
            impl<M: 'static> $ty<M> {
                crate::custom::custom_methods!(meta.custom);

                /// Asks a question before running.
                pub fn confirm(mut self, question: &'static str) -> Self {
                    self.meta.confirm = question;
                    self
                }

                /// The picture on the button. Without one, the button shows its label only.
                pub fn icon(mut self, name: &'static str) -> Self {
                    self.meta.icon = name;
                    self
                }

                pub fn danger(mut self) -> Self {
                    self.meta.danger = true;
                    self
                }

                /// The color of the button: gray, primary, info, success, warning, danger, indigo, purple, rose, orange, teal or cyan.
                pub fn color(mut self, tone: &'static str) -> Self {
                    self.meta.color = tone;
                    self
                }

                /// Sets the button style: solid, soft, outline, ghost or link.
                pub fn variant(mut self, variant: &'static str) -> Self {
                    self.meta.variant = variant;
                    self
                }

                pub fn solid(self) -> Self {
                    self.variant("solid")
                }

                pub fn soft(self) -> Self {
                    self.variant("soft")
                }

                pub fn outline(self) -> Self {
                    self.variant("outline")
                }

                pub fn ghost(self) -> Self {
                    self.variant("ghost")
                }

                pub fn link(self) -> Self {
                    self.variant("link")
                }

                /// Sets the button size: xs, sm, md or lg.
                pub fn size(mut self, size: &'static str) -> Self {
                    self.meta.size = size;
                    self
                }

                /// Shows only the icon, with the label as its tooltip.
                pub fn icon_only(mut self) -> Self {
                    self.meta.icon_only = true;
                    self
                }

                /// Sets the small eyebrow text above the action modal heading.
                pub fn modal_eyebrow(mut self, eyebrow: &'static str) -> Self {
                    self.meta.eyebrow = eyebrow;
                    self
                }

                /// Sets supporting text below the action modal heading.
                pub fn modal_description(mut self, description: &'static str) -> Self {
                    self.meta.description = description;
                    self
                }

                /// Opens the action modal as a slide-over drawer.
                pub fn slide_over(mut self) -> Self {
                    self.meta.slide_over = true;
                    self
                }

                /// Sets the modal width: sm, md, lg, xl, 2xl or full.
                pub fn modal_width(mut self, width: &'static str) -> Self {
                    self.meta.modal_width = width;
                    self
                }

                /// Sets the modal submit button label.
                pub fn modal_submit_label(mut self, label: &'static str) -> Self {
                    self.meta.submit_label = label;
                    self
                }

                /// Sets the modal cancel button label.
                pub fn modal_cancel_label(mut self, label: &'static str) -> Self {
                    self.meta.cancel_label = label;
                    self
                }

                /// Decides whether the action may run on a model. The default allows it.
                pub fn authorize(
                    mut self,
                    check: impl Fn(&Request, &M) -> bool + Send + Sync + 'static,
                ) -> Self {
                    self.authorize = Some(Arc::new(check));
                    self
                }

                pub fn allowed(&self, request: &Request, model: &M) -> bool {
                    self.authorize
                        .as_ref()
                        .is_none_or(|check| check(request, model))
                }
            }
        )+
    };
}

action_builders!(Action, Bulk);

impl<M: 'static> Action<M> {
    pub fn new<F, Fut>(name: &'static str, label: &'static str, run: F) -> Self
    where
        F: Fn(M) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        Self::new_with_request(name, label, move |_, model| run(model))
    }

    /// Request-aware variant of [`Action::new`], passing `&Request` so handlers can inspect
    /// the current user or tenant.
    pub fn new_with_request<F, Fut>(name: &'static str, label: &'static str, run: F) -> Self
    where
        F: Fn(&Request, M) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        Self {
            meta: ActionMeta::new(name, label),
            place: "",
            authorize: None,
            run: Arc::new(move |request, m| Box::pin(run(request, m))),
            auto: false,
            form: None,
        }
    }

    /// Puts the action of a row in its ⋮ menu.
    pub fn in_menu(mut self) -> Self {
        self.place = "menu";
        self
    }

    /// Keeps the action of a row out of its ⋮ menu, as a button of its own.
    pub fn outside(mut self) -> Self {
        self.place = "row";
        self
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        let mut v = self.meta.define(request);
        if !self.place.is_empty() {
            v["place"] = self.place.into();
        }
        if let Some(form) = &self.form {
            v["form"] = (form.define)(request);
        }
        v
    }
}

impl<M: 'static> Bulk<M> {
    /// `run` gets only models that it may run on.
    pub fn new<F, Fut>(name: &'static str, label: &'static str, run: F) -> Self
    where
        F: Fn(Vec<M>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        Self::new_with_request(name, label, move |_, items| run(items))
    }

    /// Request-aware variant of [`Bulk::new`], passing `&Request` to `run`.
    pub fn new_with_request<F, Fut>(name: &'static str, label: &'static str, run: F) -> Self
    where
        F: Fn(&Request, Vec<M>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<String>> + Send + 'static,
    {
        Self {
            meta: ActionMeta::new(name, label),
            authorize: None,
            run: Arc::new(move |request, items| Box::pin(run(request, items))),
            auto: false,
        }
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        self.meta.define(request)
    }

    /// Does the work. The caller has checked that it is allowed for every item.
    pub async fn run(&self, items: Vec<M>) -> laravel::Result<String> {
        let empty = Request::from_http(laravel::axum::http::Request::new(
            laravel::axum::body::Body::empty(),
        ));
        (self.run)(&empty, items).await
    }

    pub(crate) async fn run_with_request(
        &self,
        request: &Request,
        items: Vec<M>,
    ) -> laravel::Result<String> {
        (self.run)(request, items).await
    }
}

/// What an action's address answers: the action's message once it ran, or, at its
/// `uploads/{field}` and `files/{field}`, a file of its form.
pub(crate) enum Answer {
    Said(String),
    File(laravel::http::Response),
}

impl Answer {
    /// The answer as a response, with the message as `said` puts it.
    pub(crate) fn or_said(self, said: impl FnOnce(String) -> Value) -> laravel::http::Response {
        use laravel::http::IntoResponse;
        match self {
            Answer::Said(message) => laravel::http::Json(said(message)).into_response(),
            Answer::File(response) => response,
        }
    }
}

/// Checks authorization and runs a single resolved action: 403 when refused. At the action's
/// `uploads/{field}` and `files/{field}`, it stores or sends a file of its form instead, with the
/// same checks.
pub(crate) async fn run_action<M: 'static>(
    action: &Action<M>,
    request: Request,
    model: M,
) -> laravel::Result<Answer> {
    if !action.allowed(&request, &model) {
        return Err(laravel::abort(403));
    }
    if let Some(field) = crate::resource::action_field(&request) {
        let Some(form) = &action.form else {
            return Err(laravel::abort(404));
        };
        return crate::resource::action_files(action.name, &form.fields, &field, &request)
            .await
            .map(Answer::File);
    }
    let said = match &action.form {
        Some(form) => (form.run)(model, request).await,
        None => (action.run)(&request, model).await,
    };
    said.map(Answer::Said)
}

/// Finds the action by name, checks it, and runs it: 404 when there is none, 403 when refused.
pub async fn execute<M: 'static>(
    actions: &[Action<M>],
    name: &str,
    request: Request,
    model: M,
) -> laravel::Result<String> {
    match answer(actions, name, request, model).await? {
        Answer::Said(message) => Ok(message),
        Answer::File(_) => Err(laravel::abort(404)),
    }
}

/// Registers where an action runs, and where the files of its form go and are read back. All
/// three take the same handler, whose parameters end with the field, `None` where the action
/// runs; [`run_action`] tells them apart.
#[track_caller]
pub(crate) fn action_routes<H, T>(route: &mut laravel::routing::Router, at: &str, handler: H)
where
    H: laravel::routing::Handler<T> + Clone,
    T: 'static,
{
    route.post(at, handler.clone());
    route.post(&format!("{at}/uploads/{{field}}"), handler.clone());
    route.get(&format!("{at}/files/{{field}}"), handler);
}

/// Finds the action by name and answers its address, as [`run_action`] does.
pub(crate) async fn answer<M: 'static>(
    actions: &[Action<M>],
    name: &str,
    request: Request,
    model: M,
) -> laravel::Result<Answer> {
    let Some(action) = actions.iter().find(|a| a.name == name) else {
        return Err(laravel::abort(404));
    };
    run_action(action, request, model).await
}

/// Validates a unit-scoped panel action (metadata, icons, and any attached `ask` form).
pub(crate) fn check_panel_action(
    kind: &str,
    action: &Action<()>,
    icons: &crate::bar::Icons,
    installed: &crate::plugin::Installed,
) -> Result<(), String> {
    if action.name.is_empty() {
        return Err(format!("larakit: {kind} needs a name"));
    }
    action.meta.check(kind)?;
    crate::bar::check_icon(icons, action.icon)?;
    if let Some(form) = &action.form {
        (form.check)()?;
        for field_kind in &form.kinds {
            installed.check("field", field_kind)?;
        }
        for icon in &form.icons {
            crate::bar::check_icon(icons, icon)?;
        }
    }
    Ok(())
}

/// Executes a resolved panel action after verifying permission and visibility gates.
pub(crate) async fn run_panel_action(
    action: Option<&Action<()>>,
    extra_allowed: bool,
    gate: &crate::permission::Gate,
    permission: &str,
    request: Request,
) -> laravel::Result<laravel::http::Response> {
    if !crate::permission::allows(gate, &request, permission) {
        return Err(laravel::abort(403));
    }
    let Some(action) = action else {
        return Err(laravel::abort(404));
    };
    if !extra_allowed {
        return Err(laravel::abort(403));
    }
    let answer = run_action(action, request, ()).await?;
    Ok(answer.or_said(|message| json!({ "message": message })))
}
