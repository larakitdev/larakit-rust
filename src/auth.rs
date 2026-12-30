//! The panel's own pages for signing in, resetting a forgotten password and changing one's profile.

use std::any::{Any, TypeId};
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use laravel::auth::{Auth, Authenticatable, Passwords};
use laravel::axum::extract::FromRequestParts;
use laravel::db::{self, Values};
use laravel::hash::Password;
use laravel::http::{IntoResponse, Json, Middleware, Next, Request, Response};
use laravel::model::Model;
use laravel::rate_limit::{self, Limit, TooManyAttempts};
use laravel::validation::{FromInput, InvalidInput, Validate};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::action::BoxFuture;
use crate::bar::{FindVisitor, SignOut, Visitor};
use crate::locale::LocaleConfig;
use crate::words::{self, Words};

/// Five tries a minute.
const TRIES: Limit = Limit::per_minute(5);

/// What the pages do with the users of one type.
trait Users: Send + Sync {
    /// Signs in the user with this email and password and gives them, or `None`.
    fn sign_in(
        &self,
        request: Request,
        email: String,
        password: String,
        remember: bool,
    ) -> BoxFuture<laravel::Result<Option<Box<dyn Any + Send>>>>;
    /// Who is signed in, as JSON.
    fn current(&self, request: Request) -> BoxFuture<laravel::Result<Option<Value>>>;
    fn sign_out(&self, request: Request) -> BoxFuture<laravel::Result<()>>;
    /// Sends a reset link, which `link` makes of the token.
    fn send_reset(
        &self,
        request: Request,
        email: String,
        link: Arc<dyn Fn(&str) -> String + Send + Sync>,
    ) -> BoxFuture<laravel::Result<()>>;
    /// Whether the token was right and the password is changed.
    fn reset(
        &self,
        request: Request,
        email: String,
        token: String,
        password: String,
    ) -> BoxFuture<laravel::Result<bool>>;
    /// Saves the name and email of who is signed in, unless another user has the email: then false.
    fn save(
        &self,
        request: Request,
        columns: (String, String),
        name: String,
        email: String,
    ) -> BoxFuture<laravel::Result<bool>>;
    /// Whether the password is the signed-in user's.
    fn check_password(
        &self,
        request: Request,
        password: String,
    ) -> BoxFuture<laravel::Result<bool>>;
    fn update_password(&self, request: Request, password: String)
    -> BoxFuture<laravel::Result<()>>;
    /// The id of the user with this email, if there is one.
    fn owner(&self, column: String, email: String) -> BoxFuture<laravel::Result<Option<i64>>>;
    /// Adds a user and gives their id.
    fn create(
        &self,
        columns: (String, String),
        name: String,
        email: String,
        password: String,
    ) -> BoxFuture<laravel::Result<i64>>;
    /// Gives the user with this id a new password, hashed, which ends the sessions they have.
    fn set_password(&self, id: i64, password: String) -> BoxFuture<laravel::Result<()>>;
    /// How many users there are.
    fn count(&self) -> BoxFuture<laravel::Result<u64>>;
    /// How many users have a password that isn't a hash, so that nobody can sign in with it, and
    /// the ids of the first of them.
    fn unhashed(&self) -> BoxFuture<laravel::Result<(u64, Vec<i64>)>>;
    /// The table of the users.
    fn table(&self) -> &'static str;
    /// The type of the users.
    fn user_type(&self) -> TypeId;
}

struct Of<U>(PhantomData<fn() -> U>);

/// The connection of the users' table.
fn connection_of<U: Model>() -> laravel::Result<db::Connection> {
    match U::META.connection {
        Some(name) => db::connection(name),
        None => db::default_connection(),
    }
}

async fn guard<U: Authenticatable>(request: Request) -> laravel::Result<Auth<U>> {
    let (mut parts, _) = request.into_http().into_parts();
    Auth::<U>::from_request_parts(&mut parts, &()).await
}

impl<U> Users for Of<U>
where
    U: Authenticatable<Id = <U as Model>::Key> + Model + serde::Serialize,
{
    fn sign_in(
        &self,
        request: Request,
        email: String,
        password: String,
        remember: bool,
    ) -> BoxFuture<laravel::Result<Option<Box<dyn Any + Send>>>> {
        Box::pin(async move {
            let auth = guard::<U>(request).await?;
            let Some(user) = auth.validate(&email, &Password::from(password)).await? else {
                return Ok(None);
            };
            auth.login(&user).remember(remember).await?;
            Ok(Some(Box::new(user) as Box<dyn Any + Send>))
        })
    }

    fn current(&self, request: Request) -> BoxFuture<laravel::Result<Option<Value>>> {
        Box::pin(async move {
            let user = guard::<U>(request).await?.user().await?;
            Ok(user.map(|u| serde_json::to_value(&u)).transpose()?)
        })
    }

    fn sign_out(&self, request: Request) -> BoxFuture<laravel::Result<()>> {
        Box::pin(async move { guard::<U>(request).await?.logout().await })
    }

    fn send_reset(
        &self,
        request: Request,
        email: String,
        link: Arc<dyn Fn(&str) -> String + Send + Sync>,
    ) -> BoxFuture<laravel::Result<()>> {
        Box::pin(async move {
            let (mut parts, _) = request.into_http().into_parts();
            let passwords =
                <Passwords<U> as laravel::axum::extract::FromRequestParts<()>>::from_request_parts(
                    &mut parts,
                    &(),
                )
                .await?;
            let to = email.clone();
            passwords
                .send_reset_link_with(&email, async move |_, token| {
                    let url = link(&token);
                    laravel::mail::to(to.as_str())
                        .queue(laravel::auth::ResetPasswordEmail { url, token })
                        .await
                })
                .await
        })
    }

    fn reset(
        &self,
        request: Request,
        email: String,
        token: String,
        password: String,
    ) -> BoxFuture<laravel::Result<bool>> {
        Box::pin(async move {
            let (mut parts, _) = request.into_http().into_parts();
            let passwords =
                <Passwords<U> as laravel::axum::extract::FromRequestParts<()>>::from_request_parts(
                    &mut parts,
                    &(),
                )
                .await?;
            if passwords.validate(&email, &token).await?.is_none() {
                return Ok(false);
            }
            match passwords
                .reset(&email, &token, &Password::from(password))
                .await
            {
                Ok(_) => Ok(true),
                // Another request used the link first.
                Err(e) if e.downcast_ref::<InvalidInput>().is_some() => Ok(false),
                Err(e) => Err(e),
            }
        })
    }

    fn save(
        &self,
        request: Request,
        (name_column, email_column): (String, String),
        name: String,
        email: String,
    ) -> BoxFuture<laravel::Result<bool>> {
        Box::pin(async move {
            let Some(user) = guard::<U>(request).await?.user().await? else {
                return Err(laravel::abort(401));
            };
            let conn = connection_of::<U>()?;
            let key = U::META.key.name();
            let id = user.auth_id();
            let taken = conn
                .table(U::META.table)
                .filter(db::col(email_column.as_str()).eq(email.clone()))
                .filter(db::col(key).ne(id.clone()))
                .exists()
                .await?;
            if taken {
                return Ok(false);
            }
            conn.table(U::META.table)
                .filter(db::col(key).eq(id))
                .update(
                    Values::new()
                        .set(name_column.as_str(), name)
                        .set(email_column.as_str(), email),
                )
                .await?;
            Ok(true)
        })
    }

    fn check_password(
        &self,
        request: Request,
        password: String,
    ) -> BoxFuture<laravel::Result<bool>> {
        Box::pin(async move {
            guard::<U>(request)
                .await?
                .check_password(&Password::from(password))
                .await
        })
    }

    fn update_password(
        &self,
        request: Request,
        password: String,
    ) -> BoxFuture<laravel::Result<()>> {
        Box::pin(async move {
            guard::<U>(request)
                .await?
                .update_password(&Password::from(password))
                .await
        })
    }

    fn owner(&self, column: String, email: String) -> BoxFuture<laravel::Result<Option<i64>>> {
        Box::pin(async move {
            connection_of::<U>()?
                .table(U::META.table)
                .filter(db::col(column.as_str()).eq(email))
                .value::<i64>(U::META.key.name())
                .await
        })
    }

    fn create(
        &self,
        (name_column, email_column): (String, String),
        name: String,
        email: String,
        password: String,
    ) -> BoxFuture<laravel::Result<i64>> {
        Box::pin(async move {
            let hashed = laravel::hash::make(&password).await?;
            let mut row = Values::new()
                .set(name_column.as_str(), name)
                .set(email_column.as_str(), email)
                .set("password", hashed.into_string());
            for stamp in [&U::META.created_at, &U::META.updated_at]
                .into_iter()
                .flatten()
            {
                row = row.set(stamp.name, laravel::time::Timestamp::now());
            }
            connection_of::<U>()?
                .table(U::META.table)
                .insert_get_id(row, U::META.key.name())
                .await
        })
    }

    fn set_password(&self, id: i64, password: String) -> BoxFuture<laravel::Result<()>> {
        Box::pin(async move {
            let hashed = laravel::hash::make(&password).await?;
            let mut row = Values::new().set("password", hashed.into_string());
            if let Some(stamp) = &U::META.updated_at {
                row = row.set(stamp.name, laravel::time::Timestamp::now());
            }
            connection_of::<U>()?
                .table(U::META.table)
                .filter(db::col(U::META.key.name()).eq(id))
                .update(row)
                .await?;
            Ok(())
        })
    }

    fn count(&self) -> BoxFuture<laravel::Result<u64>> {
        Box::pin(async move { connection_of::<U>()?.table(U::META.table).count().await })
    }

    fn unhashed(&self) -> BoxFuture<laravel::Result<(u64, Vec<i64>)>> {
        Box::pin(async move {
            // Every hash the framework reads is bcrypt's. An empty password is that of someone
            // who signs in another way.
            let plain = connection_of::<U>()?
                .table(U::META.table)
                .filter(db::col("password").ne(""))
                .filter(!db::col("password").like("$2%"));
            let n = plain.clone().count().await?;
            if n == 0 {
                return Ok((0, Vec::new()));
            }
            let key = U::META.key.name();
            Ok((n, plain.order_by(key).limit(3).pluck::<i64>(key).await?))
        })
    }

    fn table(&self) -> &'static str {
        U::META.table
    }

    fn user_type(&self) -> TypeId {
        TypeId::of::<U>()
    }
}

/// Who signs people in to the panel, for [`Panel::auth`](crate::Panel::auth): Larakit's own pages
/// ([`auth`]), or the application's own sign-in ([`app_auth`]).
#[derive(Clone)]
pub struct SignIn(pub(crate) Kind);

#[derive(Clone)]
pub(crate) enum Kind {
    Pages(AuthPages),
    App(AppSignIn),
}

impl From<AuthPages> for SignIn {
    fn from(pages: AuthPages) -> Self {
        Self(Kind::Pages(pages))
    }
}

impl From<AppSignIn> for SignIn {
    fn from(app: AppSignIn) -> Self {
        Self(Kind::App(app))
    }
}

impl SignIn {
    /// Larakit's own pages, or `None` for the application's sign-in.
    pub(crate) fn pages(&self) -> Option<&AuthPages> {
        match &self.0 {
            Kind::Pages(pages) => Some(pages),
            Kind::App(_) => None,
        }
    }

    /// Where guests sign in.
    pub(crate) fn login_path(&self, panel: &str) -> String {
        match &self.0 {
            Kind::Pages(pages) => pages.login_path(panel),
            Kind::App(app) => app.login.clone(),
        }
    }

    /// Where "Log out" in the user menu posts to, if anywhere.
    pub(crate) fn logout_path(&self, panel: &str) -> Option<String> {
        match &self.0 {
            Kind::Pages(_) => Some(format!("{panel}/logout")),
            Kind::App(app) => app.logout.clone(),
        }
    }

    pub(crate) fn check(&self, panel: &str) -> Result<(), String> {
        match &self.0 {
            Kind::Pages(pages) => pages.check(panel),
            Kind::App(app) => app.check(panel),
        }
    }
}

/// The application's own sign-in, for a panel that has none of its own. Make it with [`app_auth`].
#[derive(Clone)]
pub struct AppSignIn {
    login: String,
    logout: Option<String>,
}

/// Sends the panel's guests to the application's own sign-in page, such as `/login`, in place of
/// Larakit's:
///
/// ```ignore
/// Panel::new("Admin", "/admin", |r| larakit::user_id(r).is_some())
///     .auth(larakit::app_auth("/login").logout("/logout"))
/// ```
///
/// A guest who opens a page of the panel goes there, and the session keeps the page as the intended
/// URL, so that a sign-in which ends with `Redirect::intended(...)` lands back on it. The panel's JSON
/// requests answer 401 with where to sign in. Larakit adds no sign-in, password reset or profile pages
/// of its own, so the user menu shows who is signed in only with [`Panel::user`](crate::Panel::user).
pub fn app_auth(path: impl Into<String>) -> AppSignIn {
    AppSignIn {
        login: path.into(),
        logout: None,
    }
}

impl AppSignIn {
    /// Puts "Log out" at the end of the user menu: a POST, with the CSRF token, to the application's
    /// own sign-out route, such as `/logout`, whose answer the browser follows. Without it the menu
    /// has no "Log out".
    #[must_use]
    pub fn logout(mut self, path: impl Into<String>) -> Self {
        self.logout = Some(path.into());
        self
    }

    fn check(&self, panel: &str) -> Result<(), String> {
        let login = &self.login;
        let page = crate::bar::good_path(login)
            || login.starts_with("https://")
            || login.starts_with("http://");
        if !page || login == panel || login.contains([' ', '"', '\'', '<', '>']) {
            return Err(format!(
                "larakit: the sign-in page {login:?} must be a path such as /login, other than the panel's, or a URL"
            ));
        }
        if let Some(logout) = &self.logout
            && (!crate::bar::good_path(logout)
                || logout == panel
                || logout.contains(|c: char| !(c.is_ascii_alphanumeric() || c == '/' || c == '-')))
        {
            return Err(format!(
                "larakit: the sign-out route {logout:?} must be a path such as /logout, other than the panel's"
            ));
        }
        Ok(())
    }
}

/// Where the session keeps the page a guest tried to open, as the framework's own sign-in does.
pub(crate) const INTENDED: &str = "url.intended";

/// The panel's own pages for signing in, resetting a forgotten password and changing one's
/// profile. Make them with [`auth`].
#[derive(Clone)]
pub struct AuthPages {
    pub(crate) login: Option<String>,
    pub(crate) no_reset: bool,
    pub(crate) no_profile: bool,
    name: String,
    email: String,
    users: Arc<dyn Users>,
    on_sign_in: Option<OnSignIn>,
}

type RunOnSignIn =
    Arc<dyn Fn(Request, Box<dyn Any + Send>) -> BoxFuture<laravel::Result<()>> + Send + Sync>;

/// What runs after a sign-in, for the users of one type.
#[derive(Clone)]
struct OnSignIn {
    user: TypeId,
    user_name: &'static str,
    run: RunOnSignIn,
}

/// Gives the panel its own sign-in page, for the users of type `U`, the model of the
/// application's session guard:
///
/// ```ignore
/// Panel::new("Admin", "/admin", |r| larakit::user_id(r).is_some()).auth(larakit::auth::<User>())
/// ```
///
/// Guests who open the panel go to the sign-in page, at the panel's path and `/login`, and "Log
/// out" brings them back to it. People who forgot their password ask for a link by email there,
/// and the user menu gets "Profile", where people change their name, email and password.
pub fn auth<U>() -> AuthPages
where
    U: Authenticatable<Id = <U as Model>::Key> + Model + serde::Serialize,
{
    AuthPages {
        login: None,
        no_reset: false,
        no_profile: false,
        name: "name".into(),
        email: "email".into(),
        users: Arc::new(Of::<U>(PhantomData)),
        on_sign_in: None,
    }
}

impl AuthPages {
    /// Moves the sign-in page, such as to `/login`. The default is the panel's path and `/login`.
    #[must_use]
    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.login = Some(path.into());
        self
    }

    /// Leaves out "Forgot your password?", such as when the application has its own page for it.
    #[must_use]
    pub fn no_password_reset(mut self) -> Self {
        self.no_reset = true;
        self
    }

    /// Leaves "Profile" out of the user menu.
    #[must_use]
    pub fn no_profile(mut self) -> Self {
        self.no_profile = true;
        self
    }

    /// Runs `hook` when someone signs in on the sign-in page, once the session holds them. `U` is
    /// the type given to [`auth`]. An error from `hook` signs them back out and fails the sign-in's
    /// response. A failed sign-in doesn't run it.
    ///
    /// ```ignore
    /// larakit::auth::<User>().on_sign_in(|_, user: User| async move { user.touch_last_login().await })
    /// ```
    #[must_use]
    pub fn on_sign_in<U, F>(
        mut self,
        hook: impl Fn(Request, U) -> F + Send + Sync + 'static,
    ) -> Self
    where
        U: Authenticatable,
        F: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        self.on_sign_in = Some(OnSignIn {
            user: TypeId::of::<U>(),
            user_name: std::any::type_name::<U>(),
            run: Arc::new(move |request, user| {
                let user = user.downcast::<U>().expect("check matched the user types");
                Box::pin(hook(request, *user))
            }),
        });
        self
    }

    /// Names the columns of the user's name and email, which are `name` and `email` by default.
    #[must_use]
    pub fn columns(mut self, name: impl Into<String>, email: impl Into<String>) -> Self {
        self.name = name.into();
        self.email = email.into();
        self
    }

    /// The id of the user with this email, if there is one.
    pub(crate) async fn owner(&self, email: &str) -> laravel::Result<Option<i64>> {
        self.users
            .owner(self.email.clone(), email.to_string())
            .await
    }

    /// Adds a user and gives their id.
    pub(crate) async fn create(
        &self,
        name: &str,
        email: &str,
        password: &str,
    ) -> laravel::Result<i64> {
        self.users
            .create(
                (self.name.clone(), self.email.clone()),
                name.to_string(),
                email.to_string(),
                password.to_string(),
            )
            .await
    }

    /// Gives the user with this id a new password.
    pub(crate) async fn set_password(&self, id: i64, password: &str) -> laravel::Result<()> {
        self.users.set_password(id, password.to_string()).await
    }

    /// How many users have a password that isn't a hash, and the ids of the first of them.
    pub(crate) async fn unhashed(&self) -> laravel::Result<(u64, Vec<i64>)> {
        self.users.unhashed().await
    }

    /// How many users there are.
    pub(crate) async fn count(&self) -> laravel::Result<u64> {
        self.users.count().await
    }

    /// The table of the users.
    pub(crate) fn table(&self) -> &'static str {
        self.users.table()
    }

    /// Where guests sign in.
    pub(crate) fn login_path(&self, panel: &str) -> String {
        self.login
            .clone()
            .unwrap_or_else(|| format!("{panel}/login"))
    }

    pub(crate) fn check(&self, panel: &str) -> Result<(), String> {
        let login = self.login_path(panel);
        if !crate::bar::good_path(&login) || login == panel || login.contains(['?', '#']) {
            return Err(format!(
                "larakit: the sign-in page {login:?} must be a path such as /admin/login, other than the panel's"
            ));
        }
        if let Some(hook) = &self.on_sign_in
            && hook.user != self.users.user_type()
        {
            return Err(format!(
                "larakit: on_sign_in takes a {}, which isn't the user type given to larakit::auth",
                hook.user_name
            ));
        }
        Ok(())
    }

    pub(crate) fn sign_out(&self) -> SignOut {
        let users = self.users.clone();
        Arc::new(move |request| users.sign_out(request))
    }

    /// Who is signed in, for the user menu.
    pub(crate) fn visitor(&self) -> FindVisitor {
        let (users, name, email) = (self.users.clone(), self.name.clone(), self.email.clone());
        Arc::new(move |request| {
            let (users, name, email) = (users.clone(), name.clone(), email.clone());
            Box::pin(async move {
                Ok(users.current(request).await?.map(|u| Visitor {
                    name: text(&u, &name),
                    detail: text(&u, &email),
                    ..Default::default()
                }))
            })
        })
    }
}

/// A field of a user, as text.
fn text(user: &Value, field: &str) -> String {
    match &user[field] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Puts the panel's texts in the requests of the guests' pages.
#[derive(Clone)]
pub(crate) struct Speak(pub(crate) LocaleConfig);

impl Middleware for Speak {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let (_, _, _, messages) = self.0.resolve(Some(&request));
        let mut request = request.into_http();
        request
            .extensions_mut()
            .insert(Words(Some(Arc::new(messages))));
        let mut request = Request::from_http(request);
        crate::form::clean_nul(&mut request);
        Ok(next.run(request).await)
    }
}

/// A 422 with `message` on `field`.
fn invalid(field: &str, message: String) -> laravel::Error {
    InvalidInput::new().with(field, message).into()
}

/// The answer to a guest who tried too often, with how long to wait.
fn too_many(words: &Words, field: &str, wait: &TooManyAttempts) -> Response {
    let seconds = std::time::Duration::from(wait.retry_after())
        .as_secs_f64()
        .ceil()
        .max(1.0) as u64;
    let message = words.say("auth.tooMany", &[("seconds", seconds.to_string())]);
    let mut response =
        Json(json!({ "message": message, "errors": { field: [message] } })).into_response();
    *response.status_mut() = laravel::http::StatusCode::TOO_MANY_REQUESTS;
    response
}

/// Whether `email` looks like an email address.
fn email_like(email: &str) -> bool {
    let Some((name, host)) = email.split_once('@') else {
        return false;
    };
    !name.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && !email.contains(char::is_whitespace)
        && !host.contains('@')
        && email.len() <= 255
}

/// What is wrong with a new password, if anything.
fn check_new(words: &Words, password: &str, confirmation: &str) -> laravel::Result<()> {
    if password.chars().count() < 8 {
        return Err(invalid("password", words.say("auth.passwordShort", &[])));
    }
    if password.len() > 200 {
        return Err(invalid("password", words.say("auth.passwordLong", &[])));
    }
    if password != confirmation {
        return Err(invalid(
            "password_confirmation",
            words.say("auth.passwordMismatch", &[]),
        ));
    }
    Ok(())
}

/// The body of a request, or a 422 on `field`.
fn body<T: FromInput>(request: &Request, field: &str) -> laravel::Result<T> {
    request
        .json::<T>()
        .map_err(|_| invalid(field, words::say(request, "server.notJson")))
}

#[derive(Deserialize, Validate)]
struct SignInBody {
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    remember: Option<bool>,
}

#[derive(Deserialize, Validate)]
struct Forgot {
    #[serde(default)]
    email: Option<String>,
}

#[derive(Deserialize, Validate)]
struct Reset {
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    password_confirmation: Option<String>,
}

#[derive(Deserialize, Validate)]
struct Profile {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    email: Option<String>,
}

#[derive(Deserialize, Validate)]
struct NewPassword {
    #[serde(default)]
    current_password: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    password_confirmation: Option<String>,
}

impl AuthPages {
    pub(crate) async fn sign_in(&self, home: &str, request: Request) -> laravel::Result<Response> {
        let words = words::of(&request);
        let input: SignInBody = body(&request, "email")?;
        let session = request.session().ok().cloned();
        let email = input.email.unwrap_or_default().trim().to_owned();
        if email.is_empty() {
            return Err(invalid("email", words.say("auth.emailRequired", &[])));
        }
        if input.password.as_deref().unwrap_or_default().is_empty() {
            return Err(invalid("password", words.say("auth.passwordRequired", &[])));
        }
        // Five tries a minute for an email from one IPv4 address or IPv6 /64 network, so nobody can guess a password.
        let key = format!(
            "larakit:login:{}|{}",
            email.to_lowercase(),
            request.ip_network()
        );
        if let Err(wait) = rate_limit::check(&key, TRIES).await? {
            return Ok(too_many(&words, "email", &wait));
        }
        let (request, after) = match self.on_sign_in {
            Some(_) => {
                let (request, copy) = crate::permission::twice(request);
                (request, Some(copy))
            }
            None => (request, None),
        };
        let Some(user) = self
            .users
            .sign_in(
                request,
                email,
                input.password.unwrap_or_default(),
                input.remember.unwrap_or_default(),
            )
            .await?
        else {
            rate_limit::hit(&key, TRIES).await?;
            return Err(invalid("email", words.say("auth.failed", &[])));
        };
        rate_limit::clear(&key).await?;
        if let (Some(hook), Some(after)) = (&self.on_sign_in, after) {
            self.after_sign_in(hook, after, user).await?;
        }
        // Back to the page the guest tried to open, which the session then forgets.
        let to = session
            .and_then(|s| s.pull::<String>(INTENDED))
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| home.to_owned());
        Ok(Json(json!({ "redirect": to })).into_response())
    }

    /// Runs the hook, and signs the user back out when it fails, so that a failed hook is a failed
    /// sign-in.
    async fn after_sign_in(
        &self,
        hook: &OnSignIn,
        request: Request,
        user: Box<dyn Any + Send>,
    ) -> laravel::Result<()> {
        let (request, again) = crate::permission::twice(request);
        if let Err(failed) = (hook.run)(request, user).await {
            // The hook's error is the one to see; one from signing out only adds to it.
            return Err(match self.users.sign_out(again).await {
                Ok(()) => failed,
                Err(out) => failed.context(format!("signing the user back out failed too: {out}")),
            });
        }
        Ok(())
    }

    pub(crate) async fn forgot(&self, panel: &str, request: Request) -> laravel::Result<Response> {
        let words = words::of(&request);
        let input: Forgot = body(&request, "email")?;
        let email = input.email.unwrap_or_default().trim().to_owned();
        if !email_like(&email) {
            return Err(invalid("email", words.say("auth.emailInvalid", &[])));
        }
        if let Err(wait) =
            rate_limit::attempt(&format!("larakit:forgot:{}", request.ip_network()), TRIES).await?
        {
            return Ok(too_many(&words, "email", &wait));
        }
        let (base, address) = (panel.to_owned(), email.clone());
        let link: Arc<dyn Fn(&str) -> String + Send + Sync> = Arc::new(move |token| {
            let query: String = form_urlencoded::Serializer::new(String::new())
                .append_pair("email", &address)
                .finish();
            laravel::url::to(&format!("{base}/reset-password/{token}?{query}"))
        });
        self.users.send_reset(request, email, link).await?;
        // The answer is the same whether or not the email has an account.
        Ok(Json(json!({ "message": words.say("auth.linkSent", &[]) })).into_response())
    }

    pub(crate) async fn reset(&self, panel: &str, request: Request) -> laravel::Result<Value> {
        let words = words::of(&request);
        let input: Reset = body(&request, "password")?;
        let (password, confirmation) = (
            input.password.unwrap_or_default(),
            input.password_confirmation.unwrap_or_default(),
        );
        check_new(&words, &password, &confirmation)?;
        let email = input.email.unwrap_or_default().trim().to_owned();
        if !self
            .users
            .reset(request, email, input.token.unwrap_or_default(), password)
            .await?
        {
            return Err(invalid("password", words.say("auth.resetInvalid", &[])));
        }
        Ok(
            json!({ "message": words.say("auth.passwordReset", &[]), "redirect": self.login_path(panel) }),
        )
    }

    pub(crate) async fn profile(
        &self,
        request: Request,
        passwords_off: bool,
    ) -> laravel::Result<Value> {
        let Some(user) = self.users.current(request).await? else {
            return Err(laravel::abort(401));
        };
        let mut out = json!({ "name": text(&user, &self.name), "email": text(&user, &self.email) });
        if passwords_off {
            out["passwords"] = json!(false);
        }
        Ok(out)
    }

    pub(crate) async fn save_profile(&self, request: Request) -> laravel::Result<Value> {
        let words = words::of(&request);
        let input: Profile = body(&request, "name")?;
        let (name, email) = (
            input.name.unwrap_or_default().trim().to_owned(),
            input.email.unwrap_or_default().trim().to_owned(),
        );
        if name.is_empty() {
            return Err(invalid("name", words.say("auth.nameRequired", &[])));
        }
        if name.chars().count() > 255 {
            return Err(invalid("name", words.say("auth.nameLong", &[])));
        }
        if !email_like(&email) {
            return Err(invalid("email", words.say("auth.emailInvalid", &[])));
        }
        let columns = (self.name.clone(), self.email.clone());
        if !self
            .users
            .save(request, columns, name.clone(), email.clone())
            .await?
        {
            return Err(invalid("email", words.say("auth.emailTaken", &[])));
        }
        Ok(json!({ "message": words.say("auth.profileSaved", &[]), "name": name, "email": email }))
    }

    pub(crate) async fn save_password(&self, request: Request) -> laravel::Result<Response> {
        let words = words::of(&request);
        let input: NewPassword = body(&request, "current_password")?;
        let who = crate::permission::user_id(&request)
            .unwrap_or_default()
            .to_owned();
        let key = format!("larakit:password:{who}");
        if let Err(wait) = rate_limit::check(&key, TRIES).await? {
            return Ok(too_many(&words, "current_password", &wait));
        }
        let (request, again) = crate::permission::twice(request);
        if !self
            .users
            .check_password(request, input.current_password.unwrap_or_default())
            .await?
        {
            rate_limit::hit(&key, TRIES).await?;
            return Err(invalid(
                "current_password",
                words.say("auth.currentWrong", &[]),
            ));
        }
        let (password, confirmation) = (
            input.password.unwrap_or_default(),
            input.password_confirmation.unwrap_or_default(),
        );
        check_new(&words, &password, &confirmation)?;
        self.users.update_password(again, password).await?;
        Ok(Json(json!({ "message": words.say("auth.passwordSaved", &[]) })).into_response())
    }

    /// Whether someone is signed in.
    pub(crate) async fn signed_in(request: &Request) -> bool {
        laravel_http::auth::user_id(request)
            .await
            .ok()
            .flatten()
            .is_some()
    }
}
