//! What every customizable part of a screen shares: a section, a column, a field and an action can each be drawn
//! by the application's own React component, given data, and named for CSS, with the same three calls.

use serde_json::{Value, json};

/// The application's component for a part, the data it gets and the part's key.
#[derive(Clone, Debug, Default)]
pub(crate) struct Custom {
    /// A file under `resources/js/larakit/components`, without its extension.
    pub(crate) component: &'static str,
    /// What the component gets as `data`.
    pub(crate) props: Option<Value>,
    /// The part's `data-key` in the page, for CSS and tests.
    pub(crate) part_key: &'static str,
}

/// Where the application keeps the components that `.component(...)` names.
pub(crate) const COMPONENTS: &str = "resources/js/larakit/components";

/// Turns `.props(...)` into JSON. Something that isn't a JSON object stays, so that `check` can say so.
pub(crate) fn props(data: impl serde::Serialize) -> Value {
    serde_json::to_value(data).unwrap_or_else(|e| Value::String(e.to_string()))
}

/// Whether `name` names a file under `resources/js/larakit/components`, such as `OrderSection` or `orders/Header`.
pub(crate) fn component_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('/').all(|part| {
            part.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

/// Says what is wrong with a part's component, its data or its key. `what` names the part, such as `column status`.
pub(crate) fn check(
    what: &str,
    component: &str,
    props: Option<&Value>,
    part_key: &str,
) -> Result<(), String> {
    if !component.is_empty() && !component_name(component) {
        return Err(format!(
            "larakit: {what}: the component {component:?} is not a path under {COMPONENTS}, such as OrderSection or orders/Header"
        ));
    }
    if props.is_some_and(|data| !data.is_object()) {
        return Err(format!("larakit: {what}: props are a JSON object"));
    }
    let fine = part_key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !fine {
        return Err(format!(
            "larakit: {what}: the key {part_key:?} has letters, digits, dots, dashes and underscores only"
        ));
    }
    Ok(())
}

impl Custom {
    /// Says what is wrong with the part's customization. `what` names the part, such as `column status`.
    pub(crate) fn check(&self, what: &str) -> Result<(), String> {
        check(what, self.component, self.props.as_ref(), self.part_key)
    }

    /// Puts the component, its data and the key into the part's JSON.
    pub(crate) fn define(&self, v: &mut serde_json::Map<String, Value>) {
        if !self.component.is_empty() {
            v.insert("component".into(), json!(self.component));
        }
        if let Some(props) = &self.props {
            v.insert("props".into(), props.clone());
        }
        if !self.part_key.is_empty() {
            v.insert("partKey".into(), json!(self.part_key));
        }
    }
}

/// The three calls of a customizable part, for a type whose [`Custom`] is at `self.$field`.
macro_rules! custom_methods {
    ($($field:ident).+) => {
        /// Draws this part with the application's own React component instead of Larakit's:
        /// `.component("OrderStatus")` is `resources/js/larakit/components/OrderStatus.tsx`. The component gets
        /// what Larakit's own drawing gets, [`props`](Self::props) as `data`, and Larakit's drawing as `Default`.
        /// `larakit:doctor` checks that the file is there.
        pub fn component(mut self, name: &'static str) -> Self {
            self.$($field).+.component = name;
            self
        }

        /// Data for the part's [`component`](Self::component), which gets it as `data`: anything that serializes
        /// to a JSON object, such as `json!({ "icon": "truck" })` or a struct.
        pub fn props(mut self, data: impl serde::Serialize) -> Self {
            self.$($field).+.props = Some(crate::custom::props(data));
            self
        }

        /// The part's `data-key` in the page, for CSS and tests, such as `orders.status`. Without one the
        /// part's own key or name is used.
        pub fn part_key(mut self, key: &'static str) -> Self {
            self.$($field).+.part_key = key;
            self
        }
    };
}
pub(crate) use custom_methods;

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::action::Action;
    use crate::resource::{text, text_input};

    struct Order;

    fn request() -> laravel::http::Request {
        laravel::http::Request::from_http(laravel::axum::http::Request::new(
            laravel::axum::body::Body::empty(),
        ))
    }

    /// A column, a field and an action take the same three calls, and say them in their JSON.
    #[test]
    fn every_part_takes_a_component() {
        let column = text("status", "Status", |_: &Order| "paid")
            .component("orders/Status")
            .props(json!({ "icon": "truck" }))
            .part_key("orders.status");
        let field = text_input("total", "Total", |_: &Order| 0)
            .component("MoneyInput")
            .props(json!({ "currency": "TRY" }));
        let action: Action<Order> =
            Action::new("ship", "Ship", |_: Order| async { Ok(String::new()) })
                .component("ShipButton")
                .part_key("orders.ship");
        let defined = column.define(&crate::words::Words::default());
        assert_eq!(defined["component"], "orders/Status");
        assert_eq!(defined["props"], json!({ "icon": "truck" }));
        assert_eq!(defined["partKey"], "orders.status");
        let defined = field.define(&request());
        assert_eq!(defined["component"], "MoneyInput");
        assert_eq!(defined["props"]["currency"], "TRY");
        let defined = action.define(&request());
        assert_eq!(defined["component"], "ShipButton");
        assert_eq!(defined["partKey"], "orders.ship");
        assert!(column.check().is_ok() && field.check().is_ok() && action.check("action").is_ok());

        let wrong = text("status", "Status", |_: &Order| "paid").component("../x");
        assert!(
            wrong
                .check()
                .unwrap_err()
                .contains("column status: the component")
        );
        let wrong = text_input("total", "Total", |_: &Order| 0).props("cents");
        assert!(
            wrong
                .check()
                .unwrap_err()
                .contains("field total: props are a JSON object")
        );
        let wrong: Action<Order> =
            Action::new("ship", "Ship", |_: Order| async { Ok(String::new()) }).part_key("a b");
        assert!(
            wrong
                .check("action")
                .unwrap_err()
                .contains("action ship: the key")
        );
    }

    /// A part of the layout goes to the application's component by name.
    #[test]
    fn the_panel_gives_layout_parts_away() {
        let panel = || crate::Panel::new("Admin", "/admin", |_| true);
        assert!(panel().part("brand", "PanelBrand").check().is_ok());
        let err = panel().part("sidebar", "Side").check().unwrap_err();
        assert!(err.contains("there is no part \"sidebar\""), "{err}");
        let err = panel().part("brand", "../Brand").check().unwrap_err();
        assert!(err.contains("part brand: the component"), "{err}");
    }

    /// The layout's parts are those of protocol/conformance/parts.json, which panel.schema.json lists too, and a
    /// panel with each set of parts starts, or doesn't, with the words Go uses.
    #[test]
    fn layout_parts_conform() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../protocol/");
        let Ok(raw) = std::fs::read_to_string(format!("{root}conformance/parts.json")) else {
            return; // The protocol files are in the Larakit repository.
        };
        let file: Value = serde_json::from_str(&raw).unwrap();
        let parts: Vec<&str> = file["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        assert_eq!(crate::LAYOUT_PARTS.as_slice(), parts.as_slice());
        let schema: Value = serde_json::from_str(
            &std::fs::read_to_string(format!("{root}panel.schema.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(schema["$defs"]["layoutPart"]["enum"], file["parts"]);

        for case in file["cases"].as_array().unwrap() {
            let mut panel = crate::Panel::new("Admin", "/admin", |_| true);
            for (part, component) in case["parts"].as_object().unwrap() {
                let leak = |s: &str| -> &'static str { Box::leak(s.to_owned().into_boxed_str()) };
                panel = panel.part(leak(part), leak(component.as_str().unwrap()));
            }
            let got = panel.check().err();
            assert_eq!(got.as_deref(), case["error"].as_str(), "{}", case["name"]);
        }
        for case in file["plugins"].as_array().unwrap() {
            let mut panel = crate::Panel::new("Admin", "/admin", |_| true);
            for (i, parts) in case["replaces"].as_array().unwrap().iter().enumerate() {
                let id = format!("p{}", i + 1);
                let manifest = serde_json::json!({
                    "id": id, "name": format!("P{}", i + 1), "version": "1", "protocol": 1,
                    "languages": ["go", "rust"], "ui": "ui", "replaces": parts,
                })
                .to_string();
                panel = panel.plugin(crate::Plugin::new(Box::leak(manifest.into_boxed_str())));
            }
            let got = panel.check().err();
            assert_eq!(got.as_deref(), case["error"].as_str(), "{}", case["name"]);
        }
    }
}
