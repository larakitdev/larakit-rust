//! The panel's commands: `larakit:user`, which adds someone who signs in, and `larakit:doctor`,
//! which looks for what stops the panel from working or leaves it open.

use laravel::config::app::Environment;
use laravel::config::queue::ConnectionConfig;
use laravel::console::{Console, clap, command};
use laravel::container::Inject;
use laravel::db;

use crate::auth::AuthPages;

/// What the commands know of the panel. The panel puts it in the container.
pub(crate) struct Setup {
    pub(crate) login: Option<String>,
    pub(crate) auth: Option<AuthPages>,
    /// Whether a plugin turned passwords off.
    pub(crate) passwords_off: bool,
    pub(crate) gated: bool,
    pub(crate) roles: bool,
    pub(crate) csp: String,
    /// The application's React components that the screens name with `.component(...)`.
    pub(crate) components: Vec<String>,
    /// The components of the panel's pages, with each page's name.
    pub(crate) pages: Vec<(String, String)>,
    /// The plugins that draw in the browser.
    pub(crate) plugins: Vec<PluginUi>,
}

/// A plugin that draws in the browser, as its `larakit.json` says: with a `ui` folder.
pub(crate) struct PluginUi {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) version: String,
}

/// Where `larakit:user` takes the password from when `--password` is left out.
const USER_PASSWORD_ENV: &str = "LARAKIT_USER_PASSWORD";

/// Add someone who signs in to the panel with an email and a password.
#[derive(clap::Parser)]
#[command(name = "larakit:user")]
pub(crate) struct MakeUser {
    /// The user's name; asked when left out.
    #[arg(long)]
    name: Option<String>,
    /// The user's email; asked when left out.
    #[arg(long)]
    email: Option<String>,
    /// The user's password; read from LARAKIT_USER_PASSWORD, or asked, hidden, when left out. A flag shows in the
    /// process list, the environment doesn't.
    #[arg(long)]
    password: Option<String>,
    /// Give the user who has the email a new password, in place of adding someone.
    #[arg(long)]
    reset: bool,
}

fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("enter a name".into());
    }
    Ok(())
}

fn check_email(email: &str) -> Result<(), String> {
    let email = email.trim();
    let valid = match email.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
                && !email.contains(char::is_whitespace)
        }
        None => false,
    };
    if valid {
        Ok(())
    } else {
        Err("enter an email address, such as name@example.com".into())
    }
}

fn check_password(password: &str) -> Result<(), String> {
    if password.chars().count() < 8 {
        return Err("use at least 8 characters".into());
    }
    Ok(())
}

#[command]
impl MakeUser {
    async fn handle(self, console: &mut Console, setup: Inject<Setup>) -> laravel::Result<u8> {
        let Some(auth) = &setup.auth else {
            console.error(
                "the panel has no sign-in page of its own: give it .auth(larakit::auth::<User>())",
            );
            return Ok(1);
        };
        if self.reset && self.name.is_some() {
            console.error("--reset changes only the password: leave --name out");
            return Ok(1);
        }
        let name = match self.name {
            Some(name) => name,
            None if self.reset => String::new(),
            None => {
                console
                    .ask("Name")
                    .validate(|v: &String| check_name(v))
                    .await?
            }
        };
        let email = match self.email {
            Some(email) => email,
            None => {
                console
                    .ask("Email")
                    .validate(|v: &String| check_email(v))
                    .await?
            }
        };
        let (name, email) = (name.trim().to_string(), email.trim().to_string());
        let named = if self.reset {
            Ok(())
        } else {
            check_name(&name)
        };
        if let Err(problem) = named.and_then(|()| check_email(&email)) {
            console.error(problem);
            return Ok(1);
        }
        // Programs that make users, such as larakit install, hand the password over in the environment: unlike a
        // flag, it doesn't show in the process list.
        let from_env = std::env::var(USER_PASSWORD_ENV)
            .ok()
            .filter(|v| !v.is_empty());
        let given = self.password.or(from_env);
        let owner = auth.owner(&email).await?;
        let mut reset = self.reset;
        if reset && owner.is_none() {
            console.error(format!("no account uses {email}"));
            return Ok(1);
        }
        if let Some(owner) = owner.filter(|_| !reset) {
            // Someone who types the password can still choose; a program that passed it gets the error.
            if given.is_none() {
                reset = console
                    .confirm(format!(
                        "{email} has an account already. Give it a new password?"
                    ))
                    .default(false)
                    .await?;
            }
            if !reset {
                console.info("To give that account a new password, run larakit:user --reset.");
                // The id lets larakit install make that account the first super admin.
                console.error(format!(
                    "another account uses {email}. Their id is {owner}."
                ));
                return Ok(1);
            }
        }
        let password = match given {
            Some(password) => password,
            None => {
                console
                    .password(if reset { "New password" } else { "Password" })
                    .validate(|v: &String| check_password(v))
                    .await?
            }
        };
        if let Err(problem) = check_password(&password) {
            console.error(problem);
            return Ok(1);
        }
        let login = setup.login.clone().unwrap_or_default();
        if let Some(owner) = owner.filter(|_| reset) {
            auth.set_password(owner, &password).await?;
            console.success(format!(
                "{email} has a new password and can sign in at {login}. Their id is {owner}."
            ));
            return Ok(0);
        }
        let id = auth.create(&name, &email, &password).await?;
        console.success(format!("{email} can sign in at {login}. Their id is {id}."));
        if setup.roles {
            console.info(format!(
                "To let them do everything, add \"{id}\" to the roles' super admins."
            ));
        }
        Ok(0)
    }
}

/// Check the panel's settings, tables and users for problems.
#[derive(clap::Parser)]
#[command(name = "larakit:doctor")]
pub(crate) struct Doctor;

/// One line of `larakit:doctor`.
enum Finding {
    Ok(String),
    Warning(String),
    Problem(String),
}

/// Where the application keeps the React components that `.component(...)` names.
const COMPONENTS: &str = "resources/js/larakit/components";

/// Whether every component that a screen or a page names is a file of the application. A page's
/// component draws all of the page: without its file the page is empty.
fn components(names: &[String], pages: &[(String, String)], dir: &std::path::Path) -> Vec<Finding> {
    if names.is_empty() && pages.is_empty() {
        return Vec::new();
    }
    let lacks = |name: &str| {
        !["tsx", "jsx", "ts", "js"]
            .iter()
            .any(|ext| dir.join(format!("{name}.{ext}")).is_file())
    };
    let missing: Vec<Finding> = names
        .iter()
        .filter(|name| lacks(name))
        .map(|name| {
            Finding::Problem(format!(
                "{}/{name}.tsx is missing, which a screen names with .component(...).",
                dir.display()
            ))
        })
        .chain(
            pages
                .iter()
                .filter(|(name, _)| lacks(name))
                .map(|(name, page)| {
                    Finding::Problem(format!(
                        "{}/{name}.tsx is missing, which draws the {page}.",
                        dir.display()
                    ))
                }),
        )
        .collect();
    if missing.is_empty() {
        let said = match names.len() + pages.len() {
            1 => "The component that a screen names is in".to_owned(),
            n => format!("The {n} components that the screens name are in"),
        };
        return vec![Finding::Ok(format!("{said} {}.", dir.display()))];
    }
    missing
}

/// Whether the application has a copy of the ui of every plugin that draws with one, at
/// `resources/js/larakit/plugins/{id}`, of the plugin's version, and imports it (where `app.tsx` passes it to
/// `larakit({ plugins })`). The copy's version is that of the `larakit.json` copied beside it. Whether the import
/// really reaches `larakit({ plugins })` is seen only in the browser: a plugin's page then says what is missing. A
/// copy that was changed by hand, or a ui changed without a new version, is not seen.
fn plugin_copies(all: &[PluginUi], root: &std::path::Path) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    let plugins: Vec<&PluginUi> = all.iter().collect();
    if plugins.is_empty() {
        return out;
    }
    let js = root.join("resources/js");
    let copies = js.join("larakit/plugins");
    let sources = frontend_sources(&js, &copies);
    let warned = out.len();
    for m in &plugins {
        let (id, name) = (&m.id, &m.name);
        let at = format!("resources/js/larakit/plugins/{id}");
        let Ok(raw) = std::fs::read_to_string(copies.join(id).join("larakit.json")) else {
            out.push(Finding::Warning(format!(
                "The plugin {name} has no copy of its ui at {at}. Copy its ui folder there, with its larakit.json beside it: npx larakit plugin update {id}"
            )));
            continue;
        };
        let copied: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
        if copied["id"].as_str() != Some(id.as_str()) {
            out.push(Finding::Warning(format!(
                "{at}/larakit.json is not the plugin {name}'s. Copy its ui folder there again, with its larakit.json beside it: npx larakit plugin update {id} --force"
            )));
            continue;
        }
        let version = copied["version"].as_str().unwrap_or_default();
        if version != m.version {
            out.push(Finding::Warning(format!(
                "The copy of the plugin {name}'s ui at {at} is version {version}, the plugin is {}. Copy its ui folder there again: npx larakit plugin update {id}",
                m.version
            )));
        }
        if !sources.iter().any(|s| imports(s, id)) {
            out.push(Finding::Problem(format!(
                "No file in resources/js imports ./larakit/plugins/{id}: pass the plugin {name} to larakit({{ plugins: [...] }}) in app.tsx."
            )));
        }
    }
    if out.len() == warned {
        out.push(Finding::Ok(match plugins.len() {
            1 => "The ui of the plugin is copied and imported.".into(),
            n => format!("The ui of the {n} plugins is copied and imported."),
        }));
    }
    out
}

/// Whether `source` names the copy of a plugin's ui in quotes: `larakit/plugins/{id}`, or its `index` with or
/// without `.ts`, `.tsx`, `.js` or `.jsx`.
fn imports(source: &str, id: &str) -> bool {
    let at = format!("larakit/plugins/{id}");
    source.match_indices(&at).any(|(i, _)| {
        let mut rest = &source[i + at.len()..];
        if let Some(after) = rest.strip_prefix("/index") {
            rest = [".tsx", ".ts", ".jsx", ".js"]
                .iter()
                .find_map(|ext| after.strip_prefix(ext))
                .unwrap_or(after);
        }
        rest.starts_with(['\'', '"'])
    })
}

/// The TypeScript and JavaScript files under `dir` but not under `skip`, at most 2 MB in all.
fn frontend_sources(dir: &std::path::Path, skip: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let (mut size, mut dirs) = (0, vec![dir.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path != skip {
                    dirs.push(path);
                }
            } else if size <= 2 << 20
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| matches!(e, "ts" | "tsx" | "js" | "jsx" | "mts" | "mjs"))
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                size += text.len();
                out.push(text);
            }
        }
    }
    out
}

fn plural(n: u64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

#[command]
impl Doctor {
    async fn handle(self, console: &mut Console, setup: Inject<Setup>) -> laravel::Result<u8> {
        let (mut problems, mut warnings) = (0, 0);
        for finding in findings(&setup).await {
            match finding {
                Finding::Ok(message) => console.success(message),
                Finding::Warning(message) => {
                    warnings += 1;
                    console.warn(message);
                }
                Finding::Problem(message) => {
                    problems += 1;
                    console.error(message);
                }
            }
        }
        if problems > 0 {
            console.line(format!(
                "{}, {}.",
                plural(problems, "problem", "problems"),
                plural(warnings, "warning", "warnings")
            ));
            return Ok(1);
        }
        if warnings > 0 {
            console.line(format!(
                "No problems, {}.",
                plural(warnings, "warning", "warnings")
            ));
        } else {
            console.line("No problems.");
        }
        Ok(0)
    }
}

async fn findings(setup: &Setup) -> Vec<Finding> {
    let mut out = Vec::new();
    let config = laravel::config::config();
    let production = config.app.env == Environment::Production;
    if config.app.key.as_deref().unwrap_or_default().is_empty() {
        out.push(Finding::Problem(
            "APP_KEY is empty: sessions and signed links don't work. Run key:generate.".into(),
        ));
    } else {
        out.push(Finding::Ok("APP_KEY is set.".into()));
    }
    if production {
        if config.app.debug {
            out.push(Finding::Problem(
                "APP_DEBUG is on in production: errors show their code and settings to anyone."
                    .into(),
            ));
        }
        if config.session.secure == Some(false) {
            out.push(Finding::Warning(
                "SESSION_SECURE_COOKIE is false in production: the session cookie may travel without HTTPS."
                    .into(),
            ));
        }
        if config.app.url.starts_with("http://") {
            out.push(Finding::Warning(format!(
                "APP_URL is {}: links in emails, such as a password reset, use plain HTTP.",
                config.app.url
            )));
        }
    }
    if !setup.gated && !setup.roles {
        out.push(Finding::Warning(
            "Everyone whom Access lets in may do everything. Give the panel can or roles to limit it.".into(),
        ));
    }
    if production && setup.csp.is_empty() {
        // Only Larakit's own option can be seen from here: a policy that the application's middleware or a proxy
        // adds is invisible to a command, so the warning says so.
        out.push(Finding::Warning(
            "The panel sends no Content-Security-Policy of its own (.csp(...) is not set). If your application or \
             a proxy sends one on the panel's pages, this is fine; else set .csp(...): see docs/advanced/security.md."
                .into(),
        ));
    }

    out.extend(components(
        &setup.components,
        &setup.pages,
        std::path::Path::new(COMPONENTS),
    ));
    out.extend(plugin_copies(&setup.plugins, std::path::Path::new(".")));

    let conn = match db::default_connection() {
        Ok(conn) => conn,
        Err(e) => {
            out.push(Finding::Problem(format!(
                "The application has no database: {e}"
            )));
            return out;
        }
    };
    if let Err(e) = conn.query("select 1").statement().await {
        out.push(Finding::Problem(format!(
            "The database can't be reached: {e}"
        )));
        return out;
    }
    out.push(Finding::Ok("The database answers.".into()));
    let migrate = async |table: &str, why: &str, out: &mut Vec<Finding>| {
        if matches!(conn.schema().has_table(table).await, Ok(true)) {
            return true;
        }
        out.push(Finding::Problem(format!(
            "The table {table} is missing, {why}. Run migrate."
        )));
        false
    };
    if setup.roles
        && migrate("larakit_roles", "which keeps the roles", &mut out).await
        && migrate(
            "larakit_role_permissions",
            "which keeps the roles' permissions",
            &mut out,
        )
        .await
        && migrate(
            "larakit_role_users",
            "which keeps who has which role",
            &mut out,
        )
        .await
    {
        out.push(Finding::Ok("The tables of the roles are there.".into()));
    }
    let Some(auth) = &setup.auth else {
        return out;
    };
    if !migrate(
        auth.table(),
        "where the people who sign in are kept",
        &mut out,
    )
    .await
    {
        return out;
    }
    // A password written to the table by hand, not hashed, never matches at sign-in.
    let (plain, ids) = if setup.passwords_off {
        (0, Vec::new())
    } else {
        auth.unhashed().await.unwrap_or_default()
    };
    if plain > 0 {
        let mut ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
        if plain > ids.len() as u64 {
            ids.push("...".into());
        }
        out.push(Finding::Warning(format!(
            "{} can't sign in, as their password isn't hashed (id {}). Give them a new one with larakit:user --reset.",
            plural(plain, "person", "people"),
            ids.join(", ")
        )));
    }
    match auth.count().await {
        Err(e) => out.push(Finding::Problem(format!("The users can't be read: {e}"))),
        // The table doesn't say who the plugin signs in, or whether it adds people itself.
        Ok(n) if setup.passwords_off => out.push(Finding::Ok(format!(
            "Passwords are off: a plugin signs people in at {}. The users' table has {}.",
            setup.login.clone().unwrap_or_default(),
            plural(n, "person", "people")
        ))),
        Ok(0) => out.push(Finding::Warning(
            "Nobody can sign in yet. Add someone with larakit:user.".into(),
        )),
        Ok(n) if n > plain => out.push(Finding::Ok(format!(
            "{} can sign in at {}.",
            plural(n - plain, "person", "people"),
            setup.login.clone().unwrap_or_default()
        ))),
        Ok(_) => {}
    }
    if auth.no_reset || setup.passwords_off {
        return out;
    }
    if let Some(ConnectionConfig::Database(queue)) =
        config.queue.connections.get(&config.queue.default)
        && !matches!(
            conn.schema().has_table(queue.table.as_str()).await,
            Ok(true)
        )
    {
        out.push(Finding::Problem(format!(
            "The table {} is missing, where the password reset emails wait to be sent. Add a migration with queue::tables! and run migrate, or set QUEUE_CONNECTION to another queue.",
            queue.table
        )));
    }
    let mailer = config.mail.default.as_str();
    if mailer.is_empty() {
        out.push(Finding::Warning(
            "MAIL_MAILER is empty, so password reset emails go nowhere.".into(),
        ));
    } else if production && (mailer == "log" || mailer == "array") {
        out.push(Finding::Warning(format!(
            "MAIL_MAILER is {mailer} in production, so password reset emails don't reach anyone."
        )));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `larakit:doctor` finds a component that a screen names but the application doesn't have.
    #[test]
    fn doctor_finds_missing_components() {
        let dir = std::env::temp_dir().join(format!("larakit-components-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let names = ["Team".to_owned(), "teams/More".to_owned()];
        let found = components(&names, &[], &dir);
        assert_eq!(found.len(), 2);
        assert!(matches!(&found[0], Finding::Problem(m) if m.contains("Team.tsx is missing")));

        std::fs::create_dir_all(dir.join("teams")).unwrap();
        std::fs::write(dir.join("Team.tsx"), "export default () => null").unwrap();
        std::fs::write(dir.join("teams/More.jsx"), "export default () => null").unwrap();
        let found = components(&names, &[], &dir);
        assert!(matches!(&found[..], [Finding::Ok(m)] if m.contains("2 components")));
        assert!(components(&[], &[], &dir).is_empty());

        // A page's component draws all of the page.
        let page = [("pages/Test".to_owned(), "page test".to_owned())];
        let found = components(&[], &page, &dir);
        assert!(
            matches!(&found[..], [Finding::Problem(m)] if m.contains("pages/Test.tsx is missing, which draws the page test."))
        );
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(dir.join("pages/Test.tsx"), "export default () => null").unwrap();
        assert!(matches!(
            &components(&[], &page, &dir)[..],
            [Finding::Ok(_)]
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `larakit:doctor` finds a plugin whose ui the application hasn't copied, has copied in another version or
    /// doesn't import.
    #[test]
    fn doctor_finds_plugin_copies() {
        let dir = std::env::temp_dir().join(format!("larakit-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plugins = [PluginUi {
            id: "stars".into(),
            name: "Stars".into(),
            version: "1.2.0".into(),
        }];
        let write = |path: &str, body: &str| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        };
        // Each is "0 ", "1 " or "2 " (ok, warning, problem) and words of the message.
        let says = |want: &[&str]| {
            let found = plugin_copies(&plugins, &dir);
            assert_eq!(found.len(), want.len(), "{want:?}");
            for (f, w) in found.iter().zip(want) {
                let (level, message) = match f {
                    Finding::Ok(m) => ("0", m),
                    Finding::Warning(m) => ("1", m),
                    Finding::Problem(m) => ("2", m),
                };
                assert!(
                    level == &w[..1] && message.contains(&w[2..]),
                    "{w}: {message}"
                );
            }
        };
        says(&[
            "1 The plugin Stars has no copy of its ui at resources/js/larakit/plugins/stars. Copy its ui folder there, with its larakit.json beside it: npx larakit plugin update stars",
        ]);
        write(
            "resources/js/larakit/plugins/stars/index.tsx",
            "export default function stars() {}\n",
        );
        says(&["1 The plugin Stars has no copy of its ui"]);
        write(
            "resources/js/larakit/plugins/stars/larakit.json",
            r#"{"id":"other","version":"1.2.0"}"#,
        );
        says(&["1 resources/js/larakit/plugins/stars/larakit.json is not the plugin Stars's."]);
        write(
            "resources/js/larakit/plugins/stars/larakit.json",
            r#"{"id":"stars","version":"1.1.0"}"#,
        );
        // The copy's own files don't count as importing it.
        write(
            "resources/js/larakit/plugins/stars/more.tsx",
            "import x from '../../plugins/stars';\n",
        );
        says(&[
            "1 is version 1.1.0, the plugin is 1.2.0",
            "2 No file in resources/js imports ./larakit/plugins/stars",
        ]);
        write(
            "resources/js/larakit/plugins/stars/larakit.json",
            r#"{"id":"stars","version":"1.2.0"}"#,
        );
        write(
            "resources/js/app.tsx",
            "import { larakit } from '@larakit/react';\nimport stars from './larakit/plugins/stars';\nlarakit({ plugins: [stars()] });\n",
        );
        says(&["0 The ui of the plugin is copied and imported."]);
        write(
            "resources/js/app.tsx",
            "import stars from \"./larakit/plugins/stars/index.tsx\";\n",
        );
        says(&["0 The ui of the plugin is copied and imported."]);
        write(
            "resources/js/app.tsx",
            "import stars from './larakit/plugins/starsx';\n",
        );
        says(&["2 No file in resources/js imports ./larakit/plugins/stars"]);
        assert!(plugin_copies(&[], &dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
