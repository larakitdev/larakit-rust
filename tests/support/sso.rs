//! The plugin sso of conformance/signin.json, the same as ssoPlugin of go/signin_test.go.
use larakit::{HookItem, Plugin};

/// A plugin whose server part draws below the sign-in form. `icon` may be empty.
pub fn sso(icon: &'static str) -> Plugin {
    Plugin::new(
        r#"{"id":"sso","name":"SSO","version":"1.0.0","protocol":1,"languages":["go","rust"]}"#,
    )
    .render_hook("auth.login.after", HookItem::text("or"))
    .render_hook(
        "auth.login.after",
        HookItem::button("Sign in with Example", "/auth/example/redirect").icon(icon),
    )
    .render_hook(
        "auth.login.after",
        HookItem::badge("Hidden").icon("lock").allow(|_| false),
    )
}
