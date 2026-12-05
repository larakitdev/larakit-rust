use std::marker::PhantomData;

use serde_json::{Map, Value, json};

use super::{OneOf, When};
use crate::column::TONES;
use crate::resource::Field;

/// What a form consists of: a field or a group of them. [`items!`](crate::items) makes a list.
pub enum Item<M> {
    Field(Box<Field<M>>),
    Group(Group<M>),
}

impl<M> From<Field<M>> for Item<M> {
    fn from(field: Field<M>) -> Self {
        Self::Field(Box::new(field))
    }
}

impl<M> From<Group<M>> for Item<M> {
    fn from(group: Group<M>) -> Self {
        Self::Group(group)
    }
}

/// Arranges fields or infolist entries.
pub struct Group<M, L = Item<M>> {
    kind: &'static str,
    heading: &'static str,
    icon: &'static str,
    set: Map<String, Value>,
    visible: Vec<When>,
    items: Vec<L>,
    _marker: PhantomData<fn() -> M>,
}

pub(crate) struct GroupParts<L> {
    pub(crate) kind: &'static str,
    pub(crate) heading: &'static str,
    pub(crate) icon: &'static str,
    pub(crate) set: Map<String, Value>,
    pub(crate) visible: Vec<When>,
    pub(crate) wrong: Result<(), String>,
    pub(crate) items: Vec<L>,
}

fn group<M, L, I: Into<L>>(
    kind: &'static str,
    heading: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M, L> {
    Group {
        kind,
        heading,
        icon: "",
        set: Map::new(),
        visible: Vec::new(),
        items: items.into_iter().map(Into::into).collect(),
        _marker: PhantomData,
    }
}

/// A card with a heading.
pub fn section<M, L, I: Into<L>>(
    heading: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M, L> {
    group("section", heading, items)
}

/// A border with a label.
pub fn fieldset<M, L, I: Into<L>>(
    label: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M, L> {
    group("fieldset", label, items)
}

/// Tabs, of which one is shown at a time. Each of them is a [`tab`].
pub fn tabs<M, L: From<Group<M, L>>>(tabs: impl IntoIterator<Item = Group<M, L>>) -> Group<M, L> {
    group("tabs", "", tabs)
}

/// One tab of [`tabs`]. A tab with an error opens by itself.
pub fn tab<M, L, I: Into<L>>(
    label: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M, L> {
    group("tab", label, items)
}

/// Puts items next to each other. On a phone they are below each other.
pub fn grid<M, L, I: Into<L>>(columns: u8, items: impl IntoIterator<Item = I>) -> Group<M, L> {
    group("grid", "", items).columns(columns)
}

/// A notice banner inside a form or infolist.
pub fn callout<M, L>(heading: &'static str) -> Group<M, L> {
    group::<M, L, L>("callout", heading, [])
}

/// Shows one [`step`] at a time in order.
pub fn wizard<M>(steps: impl IntoIterator<Item = Group<M>>) -> Group<M> {
    group("wizard", "", steps)
}

/// One step of [`wizard`].
pub fn step<M, I: Into<Item<M>>>(
    heading: &'static str,
    items: impl IntoIterator<Item = I>,
) -> Group<M> {
    group("step", heading, items)
}

impl<M, L> Group<M, L> {
    fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.set.insert(key.into(), value.into());
        self
    }

    /// Small text below the heading of a section.
    pub fn description(self, text: &'static str) -> Self {
        self.with("description", text)
    }

    /// How many fields are next to each other.
    pub fn columns(self, n: u8) -> Self {
        self.with("columns", n)
    }

    /// How many columns of the form around it the group takes.
    pub fn span(self, n: u8) -> Self {
        self.with("span", n)
    }

    /// Makes the group as wide as the form around it.
    pub fn span_full(self) -> Self {
        self.with("span", -1)
    }

    /// Lets users close a section.
    pub fn collapsible(self) -> Self {
        self.with("collapsible", true)
    }

    /// Closes a section at first. Users can open it.
    pub fn collapsed(self) -> Self {
        self.collapsible().with("collapsed", true)
    }

    /// Puts the heading of a section next to its fields.
    pub fn aside(self) -> Self {
        self.with("aside", true)
    }

    /// Makes a section smaller.
    pub fn compact(self) -> Self {
        self.with("compact", true)
    }

    /// An icon name shown in the group header.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    /// Colors a callout banner.
    pub fn color(self, color: &'static str) -> Self {
        self.with("color", color)
    }

    /// Short badge text shown on the group header.
    pub fn badge(self, text: &'static str) -> Self {
        self.with("badge", text)
    }

    /// Colors the group's badge.
    pub fn badge_color(self, color: &'static str) -> Self {
        self.with("badgeColor", color)
    }

    /// Draws the section with the application's own React component instead of Larakit's:
    /// `.component("OrderSection")` is `resources/js/larakit/components/OrderSection.tsx`. The component gets
    /// the section's heading, its fields as `children` and [`props`](Self::props) as `data`.
    /// `larakit:doctor` checks that the file is there.
    pub fn component(self, name: &'static str) -> Self {
        self.with("component", name)
    }

    /// Data for the section's [`component`](Self::component), which gets it as `data`: anything that serializes
    /// to a JSON object, such as `json!({ "image": "/images/order.svg" })` or a struct.
    pub fn props(self, data: impl serde::Serialize) -> Self {
        let data = serde_json::to_value(data).unwrap_or_else(|e| Value::String(e.to_string()));
        self.with("props", data)
    }

    /// Allows users to jump to any step in a [`wizard`].
    pub fn skippable(self) -> Self {
        self.with("skippable", true)
    }

    /// Shows the group only while a field has one of the values, or any with [`FILLED`](super::FILLED).
    pub fn visible_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        let values = values.values();
        self.visible.push(When {
            field,
            values,
            not: false,
        });
        self
    }

    /// Hides the group while a field has one of the values, or any with [`FILLED`](super::FILLED).
    pub fn hidden_when(mut self, field: &'static str, values: impl OneOf) -> Self {
        let values = values.values();
        self.visible.push(When {
            field,
            values,
            not: true,
        });
        self
    }

    fn check(&self) -> Result<(), String> {
        let name = format!("{} {}", self.kind, self.heading);
        for (key, low) in [("columns", 1), ("span", -1)] {
            let n = self.set.get(key).and_then(Value::as_i64).unwrap_or(1);
            if !(low..=12).contains(&n) {
                return Err(format!("larakit: {name}: a form has from 1 to 12 columns"));
            }
        }
        if self.set.contains_key("description")
            && !["section", "callout", "step"].contains(&self.kind)
        {
            return Err(format!(
                "larakit: {name}: only a section, callout or step can have a description"
            ));
        }
        let section_only = ["collapsible", "collapsed", "aside", "compact"];
        if self.kind != "section" && section_only.iter().any(|k| self.set.contains_key(*k)) {
            return Err(format!(
                "larakit: {name}: only a section can close, be aside or compact"
            ));
        }
        if (self.set.contains_key("component") || self.set.contains_key("props"))
            && self.kind != "section"
        {
            return Err(format!(
                "larakit: {name}: only a section has a component or props"
            ));
        }
        if let Some(component) = self.set.get("component").and_then(Value::as_str)
            && !component_name(component)
        {
            return Err(format!(
                "larakit: {name}: the component {component:?} is not a path under resources/js/larakit/components, such as OrderSection or orders/Header"
            ));
        }
        if self.set.get("props").is_some_and(|data| !data.is_object()) {
            return Err(format!("larakit: {name}: props are a JSON object"));
        }
        if self.set.contains_key("props") && !self.set.contains_key("component") {
            return Err(format!(
                "larakit: {name}: props go to a component, which the section doesn't have"
            ));
        }
        if self.set.contains_key("skippable") && self.kind != "wizard" {
            return Err(format!("larakit: {name}: only a wizard can be skippable"));
        }
        if let Some(color) = self.set.get("color").and_then(Value::as_str) {
            if self.kind != "callout" {
                return Err(format!("larakit: {name}: only a callout has a color"));
            }
            if !TONES.contains(&color) {
                return Err(format!("larakit: {name}: there is no color {color}"));
            }
        }
        if let Some(color) = self.set.get("badgeColor").and_then(Value::as_str)
            && !TONES.contains(&color)
        {
            return Err(format!("larakit: {name}: there is no color {color}"));
        }
        Ok(())
    }

    pub(crate) fn into_parts(self) -> GroupParts<L> {
        let wrong = self.check();
        GroupParts {
            kind: self.kind,
            heading: self.heading,
            icon: self.icon,
            set: self.set,
            visible: self.visible,
            wrong,
            items: self.items,
        }
    }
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

/// Where the fields of a form are.
pub(crate) enum Place {
    Field(&'static str),
    Group {
        kind: &'static str,
        heading: &'static str,
        icon: &'static str,
        set: Map<String, Value>,
        visible: Vec<When>,
        wrong: Result<(), String>,
        items: Vec<Place>,
    },
}

/// Gives the places, and puts the fields in order into `fields`.
pub(crate) fn layout<M>(items: Vec<Item<M>>, fields: &mut Vec<Field<M>>) -> Vec<Place> {
    items
        .into_iter()
        .map(|item| match item {
            Item::Field(f) => {
                let key = f.key;
                fields.push(*f);
                Place::Field(key)
            }
            Item::Group(g) => Place::Group {
                wrong: g.check(),
                kind: g.kind,
                heading: g.heading,
                icon: g.icon,
                set: g.set,
                visible: g.visible,
                items: layout(g.items, fields),
            },
        })
        .collect()
}

impl Place {
    pub fn icons(list: &[Self]) -> Vec<&'static str> {
        let mut out = Vec::new();
        for place in list {
            if let Self::Group { icon, items, .. } = place {
                if !icon.is_empty() {
                    out.push(*icon);
                }
                out.extend(Self::icons(items));
            }
        }
        out
    }

    /// The application's components that the groups name with `.component(...)`.
    pub fn components(list: &[Self]) -> Vec<String> {
        let mut out = Vec::new();
        for place in list {
            if let Self::Group { set, items, .. } = place {
                if let Some(name) = set.get("component").and_then(Value::as_str) {
                    out.push(name.to_owned());
                }
                out.extend(Self::components(items));
            }
        }
        out
    }

    pub fn define(list: &[Self]) -> Value {
        Self::define_as(list, "field")
    }

    pub fn define_entries(list: &[Self]) -> Value {
        Self::define_as(list, "entry")
    }

    fn define_as(list: &[Self], leaf_key: &str) -> Value {
        list.iter()
            .map(|place| match place {
                Self::Field(key) => json!({ leaf_key: key }),
                Self::Group {
                    kind,
                    heading,
                    icon,
                    set,
                    visible,
                    items,
                    ..
                } => {
                    let mut v = set.clone();
                    v.insert("type".into(), json!(kind));
                    if !heading.is_empty() {
                        v.insert("heading".into(), json!(heading));
                    }
                    if !icon.is_empty() {
                        v.insert("icon".into(), json!(icon));
                    }
                    if !visible.is_empty() {
                        v.insert("visibleWhen".into(), When::define(visible));
                    }
                    v.insert("items".into(), Self::define_as(items, leaf_key));
                    Value::Object(v)
                }
            })
            .collect()
    }

    pub fn check(list: &[Self], keys: &[&str]) -> Result<(), String> {
        Self::check_in(list, keys, "")
    }

    fn check_in(list: &[Self], keys: &[&str], parent: &str) -> Result<(), String> {
        for place in list {
            let kind = match place {
                Self::Group { kind, .. } => *kind,
                Self::Field(_) => "field",
            };
            if (parent == "tabs") != (kind == "tab") {
                return Err("larakit: tabs hold tabs, and a tab is only in tabs".into());
            }
            if (parent == "wizard") != (kind == "step") {
                return Err("larakit: a wizard holds steps, and a step is only in a wizard".into());
            }
            if let Self::Group {
                heading,
                visible,
                wrong,
                items,
                ..
            } = place
            {
                wrong.clone()?;
                When::check(visible, heading, keys)?;
                Self::check_in(items, keys, kind)?;
            }
        }
        Ok(())
    }
}

/// Checks the fields of a form together.
pub(crate) fn check<M>(name: &str, fields: &[Field<M>], places: &[Place]) -> Result<(), String> {
    let keys: Vec<&str> = fields.iter().map(|f| f.key).collect();
    for (i, f) in fields.iter().enumerate() {
        if keys[..i].contains(&f.key) {
            return Err(format!("larakit: {name} has two fields named {}", f.key));
        }
        f.check()?;
        for list in [&f.form.visible, &f.form.needed, &f.form.locked] {
            When::check(list, f.key, &keys)?;
        }
    }
    Place::check(places, &keys)
}

#[cfg(test)]
mod component_tests {
    use super::*;

    fn section_of(heading: &'static str) -> Group<()> {
        section::<(), Item<()>, Item<()>>(heading, [])
    }

    /// A section can be drawn by the application's own component, which gets props as data.
    #[test]
    fn a_section_names_its_component() {
        #[derive(serde::Serialize)]
        struct Look {
            image: &'static str,
        }
        let mut fields = Vec::new();
        let places = layout(
            vec![Item::Group(
                section_of("Team")
                    .component("teams/Header")
                    .props(Look { image: "/a.svg" }),
            )],
            &mut fields,
        );
        let defined = Place::define(&places);
        assert_eq!(defined[0]["component"], "teams/Header");
        assert_eq!(defined[0]["props"], json!({ "image": "/a.svg" }));
        assert_eq!(Place::components(&places), ["teams/Header"]);

        for (group, want) in [
            (
                fieldset::<(), Item<()>, Item<()>>("F", []).component("A"),
                "only a section has a component",
            ),
            (section_of("S").component("../secret"), "is not a path"),
            (section_of("S").component("a b"), "is not a path"),
            (
                section_of("S").component("A").props([1, 2]),
                "props are a JSON object",
            ),
            (
                section_of("S").props(json!({ "a": 1 })),
                "props go to a component",
            ),
        ] {
            let err = group.check().unwrap_err();
            assert!(err.contains(want), "{err} does not say {want}");
        }
        for ok in ["OrderSection", "orders/Header", "my-thing_2"] {
            assert!(component_name(ok), "{ok}");
        }
    }
}
