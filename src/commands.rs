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
    pub(crate) gated: bool,
    pub(crate) roles: bool,
    pub(crate) csp: String,
    /// The application's React components that the screens name with `.component(...)`.
    pub(crate) components: Vec<String>,
    /// The plugins that draw in the browser.
    pub(crate) plugins: Vec<PluginPackage>,
}

/// A plugin that draws in the browser, as its `larakit.json` says: with an npm package, or (`npm` empty) with a
/// plain script that only the embedded UI loads.
pub(crate) struct PluginPackage {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) npm: String,
}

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
    /// The user's password; asked, hidden, when left out.
    #[arg(long)]
    password: Option<String>,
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
        let name = match self.name {
            Some(name) => name,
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
        let password = match self.password {
            Some(password) => password,
            None => {
                console
                    .password("Password")
                    .validate(|v: &String| check_password(v))
                    .await?
            }
        };
        let (name, email) = (name.trim().to_string(), email.trim().to_string());
        let problem = check_name(&name)
            .and_then(|()| check_email(&email))
            .and_then(|()| check_password(&password));
        if let Err(problem) = problem {
            console.error(problem);
            return Ok(1);
        }
        if auth.taken(&email).await? {
            console.error(format!("another account uses {email}"));
            return Ok(1);
        }
        let id = auth.create(&name, &email, &password).await?;
        let login = setup.login.clone().unwrap_or_default();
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

/// Whether every component that a screen names is a file of the application.
fn components(names: &[String], dir: &std::path::Path) -> Vec<Finding> {
    if names.is_empty() {
        return Vec::new();
    }
    let missing: Vec<String> = names
        .iter()
        .filter(|name| {
            !["tsx", "jsx", "ts", "js"]
                .iter()
                .any(|ext| dir.join(format!("{name}.{ext}")).is_file())
        })
        .map(|name| format!("{}/{name}.tsx", dir.display()))
        .collect();
    if missing.is_empty() {
        let said = match names.len() {
            1 => "The component that a screen names is in".to_owned(),
            n => format!("The {n} components that the screens name are in"),
        };
        return vec![Finding::Ok(format!("{said} {}.", dir.display()))];
    }
    missing
        .into_iter()
        .map(|file| {
            Finding::Problem(format!(
                "{file} is missing, which a screen names with .component(...)."
            ))
        })
        .collect()
}

/// Whether the application has the npm package of every plugin that draws with one: in `package.json`, imported by
/// a file under `resources/js` (where `app.tsx` passes it to `larakit({ plugins })`), and installed in the version of
/// the plugin's crate. Whether the import really reaches `larakit({ plugins })` is seen only in the browser: a
/// plugin's page then says what is missing.
fn plugin_packages(all: &[PluginPackage], root: &std::path::Path) -> Vec<Finding> {
    let mut out: Vec<Finding> = all
        .iter()
        .filter(|m| m.npm.is_empty())
        .map(|m| Finding::Warning(format!(
            "The plugin {} draws with a plain script, which only the embedded UI loads: nothing of it shows on the panel's pages. Give it an npm package (npm in its larakit.json).",
            m.name
        )))
        .collect();
    let plugins: Vec<&PluginPackage> = all.iter().filter(|m| !m.npm.is_empty()).collect();
    if plugins.is_empty() {
        return out;
    }
    let Ok(raw) = std::fs::read_to_string(root.join("package.json")) else {
        out.push(Finding::Warning(
            "There is no package.json, so the npm packages of the plugins can't be checked.".into(),
        ));
        return out;
    };
    let app: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(app) => app,
        Err(e) => {
            out.push(Finding::Problem(format!("package.json can't be read: {e}")));
            return out;
        }
    };
    let sources = frontend_sources(&root.join("resources/js"));
    let warned = out.len();
    for m in &plugins {
        let npm = &m.npm;
        if app["dependencies"].get(npm).is_none() && app["devDependencies"].get(npm).is_none() {
            out.push(Finding::Problem(format!(
                "The plugin {} draws with the npm package {npm}, which package.json doesn't have. Run npm install {npm}.",
                m.name
            )));
            continue;
        }
        if !sources
            .iter()
            .any(|s| s.contains(&format!("'{npm}'")) || s.contains(&format!("\"{npm}\"")))
        {
            out.push(Finding::Problem(format!(
                "No file in resources/js imports {npm}: pass the plugin {} to larakit({{ plugins: [...] }}) in app.tsx.",
                m.name
            )));
            continue;
        }
        let Ok(installed) =
            std::fs::read_to_string(root.join("node_modules").join(npm).join("package.json"))
        else {
            out.push(Finding::Warning(format!(
                "{npm} is not installed in node_modules. Run npm install."
            )));
            continue;
        };
        let version = serde_json::from_str::<serde_json::Value>(&installed)
            .ok()
            .and_then(|p| p["version"].as_str().map(str::to_owned));
        if let Some(version) = version.filter(|v| *v != m.version) {
            out.push(Finding::Warning(format!(
                "{npm} is version {version} in node_modules, the plugin {} is {}. Install the same version of both.",
                m.name, m.version
            )));
        }
    }
    if out.len() == warned {
        out.push(Finding::Ok(match plugins.len() {
            1 => "The npm package of the plugin is installed and imported.".into(),
            n => format!("The npm packages of the {n} plugins are installed and imported."),
        }));
    }
    out
}

/// The TypeScript and JavaScript files under `dir`, at most 2 MB in all.
fn frontend_sources(dir: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let (mut size, mut dirs) = (0, vec![dir.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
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
             a proxy sends one on the panel's pages, this is fine; else set .csp(...): see docs/security.md."
                .into(),
        ));
    }

    out.extend(components(
        &setup.components,
        std::path::Path::new(COMPONENTS),
    ));
    out.extend(plugin_packages(&setup.plugins, std::path::Path::new(".")));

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
    match auth.count().await {
        Err(e) => out.push(Finding::Problem(format!("The users can't be read: {e}"))),
        Ok(0) => out.push(Finding::Warning(
            "Nobody can sign in yet. Add someone with larakit:user.".into(),
        )),
        Ok(n) => out.push(Finding::Ok(format!(
            "{} can sign in at {}.",
            plural(n, "person", "people"),
            setup.login.clone().unwrap_or_default()
        ))),
    }
    if auth.no_reset {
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
        let found = components(&names, &dir);
        assert_eq!(found.len(), 2);
        assert!(matches!(&found[0], Finding::Problem(m) if m.contains("Team.tsx is missing")));

        std::fs::create_dir_all(dir.join("teams")).unwrap();
        std::fs::write(dir.join("Team.tsx"), "export default () => null").unwrap();
        std::fs::write(dir.join("teams/More.jsx"), "export default () => null").unwrap();
        let found = components(&names, &dir);
        assert!(matches!(&found[..], [Finding::Ok(m)] if m.contains("2 components")));
        assert!(components(&[], &dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `larakit:doctor` finds a plugin whose npm package the application doesn't have, doesn't import or has in
    /// another version.
    #[test]
    fn doctor_finds_plugin_packages() {
        let dir = std::env::temp_dir().join(format!("larakit-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let plugins = [PluginPackage {
            name: "Stars".into(),
            version: "1.2.0".into(),
            npm: "@acme/stars".into(),
        }];
        let write = |path: &str, body: &str| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        };
        let says = |ok: fn(&Finding) -> bool, words: &str| {
            let found = plugin_packages(&plugins, &dir);
            let message = match &found[..] {
                [Finding::Ok(m) | Finding::Warning(m) | Finding::Problem(m)] => m.clone(),
                _ => panic!("{} findings", found.len()),
            };
            assert!(ok(&found[0]) && message.contains(words), "{message}");
        };
        let warning = |f: &Finding| matches!(f, Finding::Warning(_));
        let problem = |f: &Finding| matches!(f, Finding::Problem(_));
        says(warning, "There is no package.json");
        write("package.json", r#"{"dependencies":{"react":"^19"}}"#);
        says(
            problem,
            "package.json doesn't have. Run npm install @acme/stars.",
        );
        write(
            "package.json",
            r#"{"devDependencies":{"@acme/stars":"^1.2.0"}}"#,
        );
        says(problem, "No file in resources/js imports @acme/stars");
        write(
            "resources/js/app.tsx",
            "import { larakit } from '@larakit/react';\nimport stars from '@acme/stars';\nlarakit({ plugins: [stars()] });\n",
        );
        says(warning, "not installed in node_modules");
        write(
            "node_modules/@acme/stars/package.json",
            r#"{"version":"1.1.0"}"#,
        );
        says(
            warning,
            "is version 1.1.0 in node_modules, the plugin Stars is 1.2.0",
        );
        write(
            "node_modules/@acme/stars/package.json",
            r#"{"version":"1.2.0"}"#,
        );
        says(
            |f| matches!(f, Finding::Ok(_)),
            "The npm package of the plugin is installed and imported.",
        );
        assert!(plugin_packages(&[], &dir).is_empty());
        let plain = [PluginPackage {
            name: "Themes".into(),
            version: "1".into(),
            npm: String::new(),
        }];
        assert!(matches!(&plugin_packages(&plain, &dir)[..],
            [Finding::Warning(m)] if m.contains("The plugin Themes draws with a plain script")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
