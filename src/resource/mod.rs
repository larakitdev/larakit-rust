use std::future::Future;
use std::sync::{Arc, OnceLock};

use laravel::db::{Builder, Condition, Decode, Order};
use laravel::http::Request;
use laravel::model::{Column as ModelColumn, Model};
use laravel::routing::Router;
use laravel::validation::ValidatesRequest;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::action::{Action, BoxFuture, Bulk};
pub(crate) use crate::choice::select;
use crate::choice::{Choice, Choosing};
use crate::column::{BUTTON_SIZES, BUTTON_VARIANTS, Look, TONES};
use crate::filter::Filter;
use crate::form::{Form, Item, Place, layout};
use crate::infolist::{Entry, InfolistItem, check_infolist, layout_infolist};
use crate::permission::{Gate, Permission, allows};
use crate::plugin::segment;
use crate::relation_manager::RelationManager;
use crate::words::Words;

mod bulk;
mod delete;
mod export;
mod handlers;
mod import;
mod inline;
mod own_pages;
mod record;
mod reorder;
mod routes;
mod search;
mod summaries;
mod tabs;
mod taken;
mod upload;

pub(crate) use export::{csv_line, csv_value, export_columns, format_export_cell};
pub(crate) use handlers::all;
use import::Import;
pub use import::ImportColumn;
use inline::Editable;
pub use own_pages::{PageLoader, PageRequestLoader, ResourcePage};
pub use record::record;
use reorder::Reorder;
pub use reorder::{ColumnName, GroupBy};
pub(crate) use search::fold_turkish;
pub use search::{Text, contains};
pub use summaries::Summary;
pub(crate) use summaries::{compute_memory_summaries, compute_summaries};
pub use tabs::Tab;
pub(crate) use upload::FileSettings;
pub use upload::file_upload;
pub(crate) use upload::{action_field, action_files, check_action_files};

pub(crate) const FIELD_TYPES: &[&str] = &[
    "text",
    "textarea",
    "rich",
    "select",
    "checkbox",
    "toggle",
    "radio",
    "checkboxes",
    "buttons",
    "date",
    "datetime",
    "time",
    "hidden",
    "file",
    "tags",
    "keyvalue",
    "repeater",
    "slider",
    "code",
    "markdown",
    "otp",
];
const PAGE_SIZE: u64 = 25;
const MAX_PAGE_SIZE: u64 = 500;
/// How many records a request may name.
const BULK_NAMED: usize = 500;
/// How many records a bulk action gets at once.
const BULK_LIMIT: usize = 5000;
/// How many records of a screen the panel's search shows.
const FOUND: u64 = 5;

pub(crate) type Read<M> = Arc<dyn Fn(&M) -> Value + Send + Sync>;
type Rule = Arc<dyn Fn(&Request) -> bool + Send + Sync>;
type RecordRule<M> = Arc<dyn Fn(&Request, &M) -> bool + Send + Sync>;
type Start<M> = Arc<dyn Fn(&Request) -> Builder<M> + Send + Sync>;
type Remove<M> = Arc<dyn Fn(M) -> BoxFuture<laravel::Result<()>> + Send + Sync>;
pub(crate) type Sort = Arc<dyn Fn(bool) -> Order + Send + Sync>;
pub(crate) type Search = Arc<dyn Fn(&str) -> Condition + Send + Sync>;
type Make<M> = Box<dyn FnOnce() -> BoxFuture<laravel::Result<M>> + Send>;
type Create<M> = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Make<M>>> + Send + Sync>;
type Write<M> = Box<dyn FnOnce(M) -> BoxFuture<laravel::Result<M>> + Send>;
type Update<M> = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Write<M>>> + Send + Sync>;
type AutoDelete<M> = (Option<Action<M>>, Option<Bulk<M>>);
/// Counts what the menu shows next to a screen.
type Count = Arc<dyn Fn(&Request) -> BoxFuture<laravel::Result<u64>> + Send + Sync>;

/// Changes a row's View or Edit button. Fields left empty keep what it has.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Button {
    #[serde(skip_serializing_if = "str::is_empty")]
    pub label: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub icon: &'static str,
    /// The color of the icon and text: gray, primary, info, success, warning, danger, indigo, purple, rose, orange, teal or cyan.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub color: &'static str,
    /// The button style: solid, soft, outline, ghost or link.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub variant: &'static str,
    /// The button size: xs, sm, md or lg.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub size: &'static str,
    /// Shows only the icon, with the label as its tooltip.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub icon_only: bool,
    /// Shows only the label.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub no_icon: bool,
    /// Puts the button in the row's ⋮ menu.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_menu: bool,
}

/// Checks how an action's button looks.
pub(crate) fn looks(
    kind: &str,
    name: &str,
    color: &str,
    variant: &str,
    size: &str,
    icon_only: bool,
    icon: &str,
) -> Result<(), String> {
    if !color.is_empty() && !TONES.contains(&color) {
        return Err(format!("larakit: {kind} {name:?} has no color {color:?}"));
    }
    if !variant.is_empty() && !BUTTON_VARIANTS.contains(&variant) {
        return Err(format!(
            "larakit: {kind} {name:?} has no variant {variant:?}"
        ));
    }
    if !size.is_empty() && !BUTTON_SIZES.contains(&size) {
        return Err(format!("larakit: {kind} {name:?} has no size {size:?}"));
    }
    if icon_only && icon.is_empty() {
        return Err(format!(
            "larakit: {kind} {name:?} shows only its icon, so it needs one"
        ));
    }
    Ok(())
}

/// One table column. A column made from a model's column, such as
/// [`TextColumn::make`](crate::TextColumn::make), is a `Column<M, Typed>` until a resource or a
/// list takes it.
pub struct Column<M, K = Plain> {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) custom: crate::custom::Custom,
    pub(crate) read: Read<M>,
    pub(crate) look: Look<M>,
    pub(crate) sort: Option<Sort>,
    pub(crate) search: Option<Search>,
    pub(crate) summaries: Vec<Summary>,
    pub(crate) editable: Option<Editable<M>>,
    pub(crate) data_sortable: bool,
    pub(crate) data_searchable: bool,
    /// What a column made from a model's column knows of it.
    pub(crate) mode: K,
    /// A mistake found while the column was made, reported by the panel's check.
    pub(crate) problem: Option<&'static str>,
    /// The label was made from the key, so the visitor's language may have its own: see
    /// [`Words::label`].
    pub(crate) made: bool,
}

/// The mode of a column made with a key, a label and a closure, such as [`text`].
pub struct Plain;

/// Shows a value as text.
pub fn text<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Column<M> {
    Column {
        key,
        label,
        kind: "text",
        custom: crate::custom::Custom::default(),
        read: Arc::new(move |m| read(m).into()),
        look: Look::default(),
        sort: None,
        search: None,
        summaries: Vec::new(),
        editable: None,
        data_sortable: false,
        data_searchable: false,
        mode: Plain,
        problem: None,
        made: false,
    }
}

/// Shows a value as a badge.
pub fn badge<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Column<M> {
    Column {
        kind: "badge",
        ..text(key, label, read)
    }
}

/// Shows a value as a check or a cross.
pub fn boolean<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Column<M> {
    Column {
        kind: "boolean",
        ..text(key, label, read)
    }
}

/// Shows a picture. The value is its address.
pub fn image<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Column<M> {
    Column {
        kind: "image",
        ..text(key, label, read)
    }
}

/// Shows a CSS color, such as `#bef264`.
pub fn color<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Column<M> {
    Column {
        kind: "color",
        ..text(key, label, read)
    }
}

/// Shows a value with a plugin's component. `kind` is `plugin/name`.
pub fn custom<M, V: Into<Value>>(
    kind: &'static str,
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Column<M> {
    Column {
        kind,
        ..text(key, label, read)
    }
}

impl<M, K> Column<M, K> {
    crate::custom::custom_methods!(custom);

    /// The same column in another mode.
    pub(crate) fn with_mode<L>(self, mode: L) -> Column<M, L> {
        Column {
            key: self.key,
            label: self.label,
            kind: self.kind,
            custom: self.custom,
            read: self.read,
            look: self.look,
            sort: self.sort,
            search: self.search,
            summaries: self.summaries,
            editable: self.editable,
            data_sortable: self.data_sortable,
            data_searchable: self.data_searchable,
            mode,
            problem: self.problem,
            made: self.made,
        }
    }
}

impl<M: Model> Column<M> {
    /// Lets users sort. The compiler checks that the column exists.
    pub fn sortable<T: Decode + Send + Sync + 'static>(
        mut self,
        column: ModelColumn<M, T>,
    ) -> Self {
        self.sort = Some(Arc::new(
            move |desc| if desc { column.desc() } else { column.asc() },
        ));
        self
    }

    /// Includes a text column in search.
    pub fn searchable<T: Text + 'static>(mut self, column: ModelColumn<M, T>) -> Self {
        self.search = Some(Arc::new(move |text| contains(column, text)));
        self
    }
}

impl<M: Model, K> Column<M, K> {
    /// Lets users sort by a value of a related row. `value` selects that one value
    /// for the current row:
    /// `|| db::table("users").select([User::name]).filter(User::id.eq(Post::user_id))`.
    pub fn sortable_by<S: 'static>(
        mut self,
        value: impl Fn() -> Builder<S> + Send + Sync + 'static,
    ) -> Self {
        self.sort = Some(Arc::new(
            move |desc| if desc { value().desc() } else { value().asc() },
        ));
        self
    }

    /// Includes a related row in search:
    /// `|text| Post::user.exists_where(larakit::contains(User::name, text))`.
    pub fn searchable_by(
        mut self,
        condition: impl Fn(&str) -> Condition + Send + Sync + 'static,
    ) -> Self {
        self.search = Some(Arc::new(condition));
        self
    }
}

/// One form field.
pub struct Field<M> {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) choosing: Choosing,
    pub(crate) start: Option<Value>,
    pub(crate) custom: crate::custom::Custom,
    pub(crate) form: Form,
    pub(crate) read: Read<M>,
    pub(crate) file: Option<FileSettings>,
    pub(crate) repeater: Option<Arc<Vec<Field<()>>>>,
    /// A roles field, whose value is kept with the roles, not in the model.
    pub(crate) roles: bool,
    /// The label was made from the key, so the visitor's language may have its own: see
    /// [`Words::label`].
    pub(crate) made: bool,
}

pub(crate) fn field<M, V: Into<Value>>(
    kind: &'static str,
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        key,
        label,
        kind,
        choosing: Choosing::default(),
        start: None,
        custom: crate::custom::Custom::default(),
        form: Form::default(),
        read: Arc::new(move |m| read(m).into()),
        file: None,
        repeater: None,
        roles: false,
        made: false,
    }
}

/// Edits a line of text.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`TextInput`](crate::TextInput).
pub fn text_input<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("text", key, label, read)
}

/// Edits several lines of text.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`Textarea`](crate::Textarea).
pub fn textarea<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("textarea", key, label, read)
}

/// A rich prose editor that sends sanitized HTML.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`RichEditor`](crate::RichEditor).
pub fn rich_editor<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("rich", key, label, read)
}

/// Edits a value with a plugin's component. `kind` is `plugin/name`.
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`CustomField`](crate::CustomField).
pub fn custom_field<M, V: Into<Value>>(
    kind: &'static str,
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field(kind, key, label, read)
}

impl<M> Field<M> {
    crate::custom::custom_methods!(custom);

    /// Replaces the label made from the field's key.
    pub fn label(mut self, label: &'static str) -> Self {
        self.label = label;
        self.made = false;
        self
    }

    /// The field's label in the visitor's language: one made from the key is looked up, one
    /// written with [`label`](Field::label) or a function's label is shown as written.
    pub(crate) fn label_in(&self, words: &Words) -> String {
        words.label(self.key, self.label, self.made)
    }

    pub(crate) fn icons(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = self
            .choosing
            .options
            .iter()
            .map(|o| o.icon)
            .filter(|i| !i.is_empty())
            .collect();
        if let Some(creating) = &self.choosing.creating {
            for f in creating.fields.iter() {
                out.extend(f.icons());
            }
        }
        if let Some(rep) = &self.repeater {
            for f in rep.iter() {
                out.extend(f.icons());
            }
        }
        out
    }

    pub(crate) fn check(&self) -> Result<(), String> {
        self.choosing.check(self.key, self.kind)?;
        self.custom.check(&format!("field {}", self.key))?;
        self.form.check(self.key, self.kind, self.start.is_some())?;
        if self.kind == "repeater" || self.repeater.is_some() {
            if self.kind != "repeater" {
                return Err(format!(
                    "larakit: field {}: only a repeater has itemLabel, collapsible, collapsed, cloneable, table or subfields",
                    self.key
                ));
            }
            let Some(children) = &self.repeater else {
                return Err(format!(
                    "larakit: field {}: repeater must have at least one field",
                    self.key
                ));
            };
            if children.is_empty() {
                return Err(format!(
                    "larakit: field {}: repeater must have at least one field",
                    self.key
                ));
            }
            let child_keys: Vec<&str> = children.iter().map(|c| c.key).collect();
            for (i, child) in children.iter().enumerate() {
                if child.key.is_empty() || child_keys[..i].contains(&child.key) {
                    return Err(format!(
                        "larakit: field {}: repeater fields must have unique non-empty keys",
                        self.key
                    ));
                }
                if child.kind == "repeater" || child.kind == "file" || child.file.is_some() {
                    return Err(format!(
                        "larakit: field {}: repeater cannot contain a nested repeater or file field",
                        self.key
                    ));
                }
                if child.choosing.linked {
                    return Err(format!(
                        "larakit: field {}.{} in a repeater's row can't choose from a relationship",
                        self.key, child.key
                    ));
                }
                // Rows are read and saved whole. A row that was moved, added or taken out has no old one to take a
                // value back from, so the server can't hold a visitor to a rule about one field of them.
                if !child.form.plain() {
                    return Err(format!(
                        "larakit: field {}.{} in a repeater's row can't have allow_see, allow_change, hidden, hidden_on, visible_on, disabled or disabled_on: rows are read and saved whole, so give the rule to {}",
                        self.key, child.key, self.key
                    ));
                }
                child.check()?;
                for list in [&child.form.visible, &child.form.needed, &child.form.locked] {
                    crate::form::When::check(list, child.key, &child_keys)?;
                }
            }
        }
        Ok(())
    }

    /// Refuses a password in a repeater's row, in a form that starts with saved values: the rows are sent whole, the
    /// password with them.
    pub(crate) fn check_row_secrets(&self) -> Result<(), String> {
        let rows = self.repeater.iter().flat_map(|r| r.iter());
        match rows.into_iter().find(|c| c.form.secret()) {
            Some(child) => Err(format!(
                "larakit: field {}.{} in a repeater's row can't be a password: rows are sent to the form whole",
                self.key, child.key
            )),
            None => Ok(()),
        }
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        let label = self.label_in(&crate::words::of(request));
        let mut v = json!({ "key": self.key, "label": label, "type": self.kind });
        if !self.choosing.options.is_empty() {
            v["options"] = self.choosing.options.iter().map(Choice::define).collect();
        }
        if self.roles {
            let choices = request.extension::<crate::rolesfield::RoleChoices>();
            v["options"] = json!(choices.map(|c| c.options.clone()).unwrap_or_default());
            if let Some(c) = choices {
                v["props"] = c.props.clone();
            }
        }
        let new = self
            .choosing
            .creating
            .as_ref()
            .filter(|c| c.allowed(request));
        let new = new.map(|c| c.fields.iter().map(|f| f.define(request)).collect());
        if self.define_file(&mut v) {
        } else if let Some(select) = self.choosing.define(new) {
            v["select"] = select;
        }
        if let Some(start) = &self.start {
            v["default"] = start.clone();
        }
        self.form.define(&mut v, request);
        if let Some(fields) = &self.repeater {
            let defined: Vec<Value> = fields.iter().map(|f| f.define(request)).collect();
            if let Some(look) = v.get_mut("look").and_then(Value::as_object_mut) {
                look.insert("fields".into(), Value::Array(defined));
            } else {
                v["look"] = json!({ "fields": defined });
            }
        }
        if let Some(v) = v.as_object_mut() {
            self.custom.define(v);
        }
        v
    }
}

/// A screen for one model.
pub struct Resource<M: Model> {
    pub(crate) name: &'static str,
    label: &'static str,
    icon: &'static str,
    group: &'static str,
    query: Start<M>,
    columns: Vec<Column<M>>,
    pub(crate) fields: Vec<Field<M>>,
    /// The form input's name and field names, to check the fields against.
    input: Option<(&'static str, &'static [&'static str])>,
    pub(crate) places: Vec<Place>,
    pub(crate) form: Map<String, Value>,
    pub(crate) infolist_entries: Vec<Entry<M>>,
    pub(crate) infolist_places: Vec<Place>,
    pub(crate) infolist_opts: Map<String, Value>,
    actions: Vec<Action<M>>,
    pub(crate) headers: Vec<Action<()>>,
    bulk: Vec<Bulk<M>>,
    filters: Vec<Filter>,
    tabs: Vec<Tab<M>>,
    groups: Vec<GroupBy>,
    default_group: Option<(&'static str, &'static str)>,
    reorder: Option<Reorder<M>>,
    exportable: bool,
    import: Option<Import>,
    sort: &'static str,
    sizes: Vec<u64>,
    size: Option<u64>,
    table: Map<String, Value>,
    buttons: Vec<(&'static str, Button)>,
    viewable: bool,
    page_components: Vec<(&'static str, &'static str)>,
    resource_pages: Vec<ResourcePage<M>>,
    global: bool,
    delete: Option<Remove<M>>,
    may_delete: Option<RecordRule<M>>,
    auto_delete: OnceLock<AutoDelete<M>>,
    /// The file fields, known once the screen is checked, for the delete actions.
    kept: Arc<OnceLock<Vec<upload::Kept<M>>>>,
    count: Option<Count>,
    record_pages: Vec<crate::page::Page>,
    bound_pages: OnceLock<Arc<Vec<crate::page::Page>>>,
    create: Option<Create<M>>,
    update: Option<Update<M>>,
    can_create: Rule,
    /// Whether [`Resource::allow_create`] was given.
    create_rule: bool,
    /// False with `creatable(false)`.
    creatable: bool,
    can_update: RecordRule<M>,
    can_view: Rule,
    can_view_record: RecordRule<M>,
    pub(crate) relations: Vec<RelationManager<M>>,
    gate: OnceLock<Gate>,
}

impl<M: Model> Resource<M> {
    /// `name` is the resource's URL segment. `query` starts every read, so it also
    /// limits what users can reach: `|| Post::query().with(Post::user)`. To limit it by who is
    /// signed in, add [`Resource::query`].
    pub fn new(
        name: &'static str,
        label: &'static str,
        query: impl Fn() -> Builder<M> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name,
            label,
            icon: "",
            group: "",
            query: Arc::new(move |_: &Request| query()),
            columns: Vec::new(),
            fields: Vec::new(),
            input: None,
            places: Vec::new(),
            form: Map::new(),
            infolist_entries: Vec::new(),
            infolist_places: Vec::new(),
            infolist_opts: Map::new(),
            actions: Vec::new(),
            headers: Vec::new(),
            bulk: Vec::new(),
            filters: Vec::new(),
            tabs: Vec::new(),
            groups: Vec::new(),
            default_group: None,
            reorder: None,
            exportable: false,
            import: None,
            sort: "",
            sizes: Vec::new(),
            size: None,
            table: Map::new(),
            buttons: Vec::new(),
            viewable: false,
            page_components: Vec::new(),
            resource_pages: Vec::new(),
            global: false,
            delete: None,
            may_delete: None,
            auto_delete: OnceLock::new(),
            kept: Arc::default(),
            count: None,
            record_pages: Vec::new(),
            bound_pages: OnceLock::new(),
            create: None,
            update: None,
            can_create: Arc::new(|_| true),
            create_rule: false,
            creatable: true,
            can_update: Arc::new(|_, _| true),
            can_view: Arc::new(|_| true),
            can_view_record: Arc::new(|_, _| true),
            relations: Vec::new(),
            gate: OnceLock::new(),
        }
    }

    /// The table's columns, made with [`TextColumn::make`](crate::TextColumn::make) and the like
    /// or with [`text`] and the like.
    pub fn columns<C: Into<Column<M>>>(mut self, columns: impl IntoIterator<Item = C>) -> Self {
        self.columns = columns.into_iter().map(Into::into).collect();
        self
    }

    pub fn actions(mut self, actions: impl IntoIterator<Item = Action<M>>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }

    /// What users can do to several records at once.
    pub fn bulk_actions(mut self, actions: impl IntoIterator<Item = Bulk<M>>) -> Self {
        self.bulk = actions.into_iter().collect();
        self
    }

    /// Buttons above the table, next to New, such as an import. Make them with
    /// `Action::new` or `Action::ask` on `()`. Their permissions are `{screen}.action.{name}`,
    /// as for the actions of a row, so the names must differ from those.
    pub fn header_actions(mut self, actions: impl IntoIterator<Item = Action<()>>) -> Self {
        self.headers = actions.into_iter().collect();
        self
    }

    /// How users can narrow the table down.
    pub fn filters(mut self, filters: impl IntoIterator<Item = Filter>) -> Self {
        self.filters = filters.into_iter().collect();
        self
    }

    /// Preset view tabs shown above the table.
    pub fn tabs(mut self, tabs: impl IntoIterator<Item = Tab<M>>) -> Self {
        self.tabs = tabs.into_iter().collect();
        self
    }

    /// Requires clicking Apply before filter changes re-query the table.
    pub fn defer_filters(mut self) -> Self {
        self.table.insert("deferFilters".into(), true.into());
        self
    }

    /// Controls where filters render: `"popover"`, `"above"`, or `"modal"`.
    pub fn filters_layout(mut self, layout: &'static str) -> Self {
        self.table.insert("filtersLayout".into(), layout.into());
        self
    }

    /// Limits which records the visitor can reach at all: to list, find, edit and run actions on.
    /// It runs after the query of [`Resource::new`], with the request, so it can ask who is signed
    /// in:
    ///
    /// ```ignore
    /// Resource::new("my-posts", "My posts", Post::query).query(|request, q| {
    ///     let id = larakit::user_id(request).and_then(|id| id.parse::<i64>().ok());
    ///     q.filter(Post::user_id.eq(id.unwrap_or_default()))
    /// })
    /// ```
    ///
    /// Records left out don't count in totals or pages, unlike [`Resource::allow_view_record`].
    pub fn query(
        mut self,
        query: impl Fn(&Request, Builder<M>) -> Builder<M> + Send + Sync + 'static,
    ) -> Self {
        let start = self.query;
        self.query = Arc::new(move |request: &Request| query(request, start(request)));
        self
    }

    /// A sortable column, with `-` in front for descending.
    pub fn default_sort(mut self, key: &'static str) -> Self {
        self.sort = key;
        self
    }

    /// Lets users choose how many records a page has. It starts with the first.
    pub fn per_page(mut self, sizes: impl IntoIterator<Item = u64>) -> Self {
        self.sizes = sizes.into_iter().collect();
        self
    }

    /// How many records a page has at first.
    pub fn default_per_page(mut self, size: u64) -> Self {
        self.size = Some(size);
        self
    }

    /// The screen's picture in the menu.
    pub fn icon(mut self, name: &'static str) -> Self {
        self.icon = name;
        self
    }

    /// Puts the screen below a heading in the menu.
    pub fn group(mut self, heading: &'static str) -> Self {
        self.group = heading;
        self
    }

    /// Shows a number next to the screen in the menu, such as the posts that wait for review.
    /// The menu reads it when the panel opens and again on every new page. A 0 shows nothing.
    pub fn navigation_badge<F, Fut>(self, count: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<u64>> + Send + 'static,
    {
        self.navigation_badge_with_request(move |_| count())
    }

    /// Request-aware variant of [`Resource::navigation_badge`], passing `&Request` so the count
    /// can scope by user or active tenant.
    pub fn navigation_badge_with_request<F, Fut>(mut self, count: F) -> Self
    where
        F: Fn(&Request) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<u64>> + Send + 'static,
    {
        self.count = Some(Arc::new(move |request| Box::pin(count(request))));
        self
    }

    /// Shows the buttons of a row as icons only. A button without an icon keeps its text.
    pub fn icon_actions(mut self) -> Self {
        self.table.insert("iconActions".into(), true.into());
        self
    }

    /// Changes the View button of each row, such as its color or whether it is in the ⋮ menu.
    pub fn view_button(self, button: Button) -> Self {
        self.button("viewButton", button)
    }

    /// Changes the Edit button of each row, such as its color or whether it is in the ⋮ menu.
    pub fn edit_button(self, button: Button) -> Self {
        self.button("editButton", button)
    }

    fn button(mut self, key: &'static str, button: Button) -> Self {
        self.table.insert(
            key.into(),
            serde_json::to_value(&button).unwrap_or_default(),
        );
        self.buttons.retain(|(k, _)| *k != key);
        self.buttons.push((key, button));
        self
    }

    /// Writes out the filter and column buttons, which are icons otherwise.
    pub fn text_buttons(mut self) -> Self {
        self.table.insert("textButtons".into(), true.into());
        self
    }

    /// Gives every row a button that shows the record in its form, read only. Visitors
    /// who may change it can go on to edit it.
    pub fn viewable(mut self) -> Self {
        self.viewable = true;
        self
    }

    /// Draws the resource's own pages, `list`, `create`, `edit` and `view`, with the application's own React
    /// components, each with the data of its load:
    /// `.pages([ResourcePage::edit("orders/Edit").load(|order: Order| async move { ... })])`. Each page is given
    /// once; a later call replaces the pages of an earlier one.
    pub fn pages(mut self, pages: impl IntoIterator<Item = ResourcePage<M>>) -> Self {
        self.resource_pages = pages.into_iter().collect();
        self
    }

    /// Draws one of the resource's own pages, `list`, `create`, `edit` or `view`, with the application's own React
    /// component, such as `.page_component("edit", "orders/Edit")` for
    /// `resources/js/larakit/components/orders/Edit.tsx`. [`Resource::pages`] does the same, and gives the page
    /// data from the server.
    #[deprecated(
        since = "0.6.0",
        note = "use pages([ResourcePage::edit(...)]) and the like"
    )]
    pub fn page_component(mut self, page: &'static str, component: &'static str) -> Self {
        self.page_components.retain(|(p, _)| *p != page);
        self.page_components.push((page, component));
        self
    }

    /// The components that draw the resource's own pages, by page, of [`Resource::pages`] and
    /// [`Resource::page_component`].
    fn page_components(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = self.page_components.clone();
        out.extend(self.resource_pages.iter().map(|p| (p.page, p.component)));
        out
    }

    /// The page of [`Resource::pages`] that loads data, such as `edit`.
    pub(crate) fn loading_page(&self, page: &str) -> Option<&ResourcePage<M>> {
        self.resource_pages
            .iter()
            .find(|p| p.page == page && p.load.is_some())
    }

    /// Says what is wrong with the components that draw the resource's own pages.
    fn check_page_components(&self) -> Result<(), String> {
        let mut own = self.page_components();
        own.sort();
        for pair in own.windows(2) {
            if pair[0].0 == pair[1].0 {
                return Err(format!(
                    "larakit: {}: page {} is given twice",
                    self.name, pair[0].0
                ));
            }
        }
        for (page, component) in own {
            if !RESOURCE_PAGES.contains(&page) {
                return Err(format!(
                    "larakit: {}: there is no page {page:?} of a resource; there are {}",
                    self.name,
                    RESOURCE_PAGES.join(", ")
                ));
            }
            if component.is_empty() {
                return Err(format!(
                    "larakit: {}: page {page}: name its component",
                    self.name
                ));
            }
            crate::custom::check(&format!("{}: page {page}", self.name), component, None, "")?;
            if page == "create" && !self.creatable {
                return Err(format!(
                    "larakit: {}: page create: the resource is not creatable",
                    self.name
                ));
            }
            if page == "view" && !self.viewable {
                return Err(format!(
                    "larakit: {}: page view: the resource has no view page; make it viewable",
                    self.name
                ));
            }
        }
        for p in &self.resource_pages {
            p.check_load(self.name)?;
        }
        Ok(())
    }

    /// Lets the panel's search box find the screen's records, by its searchable columns. The
    /// first of them is the result's title, the others are below it.
    pub fn globally_searchable(mut self) -> Self {
        self.global = true;
        self
    }

    /// Gives every second row a background.
    pub fn striped(mut self) -> Self {
        self.table.insert("striped".into(), true.into());
        self
    }

    /// Loads the table again every so often. The smallest interval is one second.
    pub fn poll(mut self, every: std::time::Duration) -> Self {
        self.table
            .insert("poll".into(), every.as_secs().max(1).into());
        self
    }

    /// What an empty table says.
    pub fn empty(mut self, heading: &'static str, description: &'static str) -> Self {
        self.table.insert("empty".into(), heading.into());
        self.table
            .insert("emptyDescription".into(), description.into());
        self
    }

    fn sizes(&self) -> Vec<u64> {
        if self.sizes.is_empty() {
            return vec![self.size.unwrap_or(PAGE_SIZE)];
        }
        self.sizes.clone()
    }

    fn size(&self) -> u64 {
        self.size.unwrap_or_else(|| self.sizes()[0])
    }

    /// Sets the form. `In` is validated before `create` or `update` runs.
    /// Without a form the resource is read-only.
    pub fn form<In, C, CF, U, UF, I>(
        self,
        items: impl IntoIterator<Item = I>,
        create: C,
        update: U,
    ) -> Self
    where
        I: Into<Item<M>>,
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        C: Fn(In) -> CF + Send + Sync + 'static,
        CF: Future<Output = laravel::Result<M>> + Send + 'static,
        U: Fn(M, In) -> UF + Send + Sync + 'static,
        UF: Future<Output = laravel::Result<M>> + Send + 'static,
    {
        self.form_with_request(
            items,
            move |_, input| create(input),
            move |_, m, input| update(m, input),
        )
    }

    /// Request-aware variant of [`Resource::form`], passing `&Request` to both `create` and `update`.
    pub fn form_with_request<In, C, CF, U, UF, I>(
        mut self,
        items: impl IntoIterator<Item = I>,
        create: C,
        update: U,
    ) -> Self
    where
        I: Into<Item<M>>,
        In: DeserializeOwned + ValidatesRequest + Send + 'static,
        C: Fn(&Request, In) -> CF + Send + Sync + 'static,
        CF: Future<Output = laravel::Result<M>> + Send + 'static,
        U: Fn(&Request, M, In) -> UF + Send + Sync + 'static,
        UF: Future<Output = laravel::Result<M>> + Send + 'static,
    {
        self.fields.clear();
        self.input = crate::input::of::<In>();
        let items = items.into_iter().map(Into::into).collect();
        self.places = layout(items, &mut self.fields);
        let (create, update) = (Arc::new(create), Arc::new(update));
        let rich = crate::rich::rich_keys(&self.fields);
        let keys = rich.clone();
        let named = crate::labels::labels(&self.fields);
        let names = named.clone();
        self.create = Some(Arc::new(move |mut request| {
            let (create, names) = (create.clone(), names.clone());
            crate::rich::clean_rich_input(&mut request, &keys);
            Box::pin(async move {
                let (request, copy) = crate::permission::twice(request);
                let input = crate::labels::validated::<In>(&request, &names).await?;
                let make: Make<M> = Box::new(move || Box::pin(create(&copy, input)));
                Ok(make)
            })
        }));
        self.update = Some(Arc::new(move |mut request| {
            let (update, named) = (update.clone(), named.clone());
            crate::rich::clean_rich_input(&mut request, &rich);
            Box::pin(async move {
                let (request, copy) = crate::permission::twice(request);
                let input = crate::labels::validated::<In>(&request, &named).await?;
                let write: Write<M> = Box::new(move |model| Box::pin(update(&copy, model, input)));
                Ok(write)
            })
        }));
        self
    }

    /// Decides who may create. The default is everyone in the panel.
    pub fn allow_create(
        mut self,
        check: impl Fn(&Request) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.can_create = Arc::new(check);
        self.create_rule = true;
        self
    }

    /// `creatable(false)` makes a resource with a form edit its records but never create one: it
    /// has no New button, no create page and no create permission, and its create addresses are
    /// not found. The default is `true`.
    pub fn creatable(mut self, creatable: bool) -> Self {
        self.creatable = creatable;
        self
    }

    pub(crate) fn is_creatable(&self) -> bool {
        self.creatable
    }

    /// Decides who may update a record. The default is everyone in the panel.
    pub fn allow_update(
        mut self,
        check: impl Fn(&Request, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.can_update = Arc::new(check);
        self
    }

    /// Decides who may see the screen at all. The default is everyone in the panel.
    /// A visitor who may not is shown no menu entry, and every address of the screen refuses them.
    pub fn allow_view(mut self, check: impl Fn(&Request) -> bool + Send + Sync + 'static) -> Self {
        self.can_view = Arc::new(check);
        self
    }

    /// Decides who may see a record. The default is everyone who sees the screen.
    /// A record they may not see is left out of the table and is not found when opened.
    /// It runs page by page: to keep records out of counts and pages too, use [`Resource::query`].
    pub fn allow_view_record(
        mut self,
        check: impl Fn(&Request, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.can_view_record = Arc::new(check);
        self
    }

    /// Gives every row a View button that opens the record's infolist (or form if no infolist
    /// is configured). Automatically marks the resource as [`viewable`](Self::viewable).
    pub fn infolist<I: Into<InfolistItem<M>>>(
        mut self,
        items: impl IntoIterator<Item = I>,
    ) -> Self {
        self.infolist_entries.clear();
        let items = items.into_iter().map(Into::into).collect();
        self.infolist_places = layout_infolist(items, &mut self.infolist_entries);
        self.viewable = true;
        self
    }

    /// How many entries of the infolist sit next to each other (1 to 12).
    pub fn infolist_columns(mut self, n: u8) -> Self {
        self.infolist_opts.insert("columns".into(), n.into());
        self
    }

    /// Attaches child relation managers to this resource.
    pub fn relations(mut self, relations: impl IntoIterator<Item = RelationManager<M>>) -> Self {
        self.relations = relations.into_iter().collect();
        self
    }

    pub(crate) fn define_infolist(&self, request: &Request) -> Value {
        let mut infolist = self.infolist_opts.clone();
        infolist.insert(
            "entries".into(),
            Value::Array(
                self.infolist_entries
                    .iter()
                    .filter(|e| e.seen(request))
                    .map(|e| e.define(request))
                    .collect(),
            ),
        );
        infolist.insert("items".into(), Place::define_entries(&self.infolist_places));
        Value::Object(infolist)
    }

    /// Asks [`Panel::can`](crate::Panel::can) about one of the screen's permissions.
    pub(crate) fn allows(&self, request: &Request, permission: &str) -> bool {
        let name = format!("{}.{permission}", self.name);
        self.gate
            .get()
            .is_none_or(|gate| allows(gate, request, &name))
    }

    fn visible_to(&self, request: &Request) -> bool {
        self.allows(request, "view") && (self.can_view)(request)
    }

    /// Whether the visitor may make a record here: the screen has a form for it and they are allowed.
    pub(crate) fn can_create(&self, request: &Request) -> bool {
        self.create.is_some() && self.may_create(request)
    }

    fn may_create(&self, request: &Request) -> bool {
        self.create.is_some()
            && self.creatable
            && self.allows(request, "create")
            && (self.can_create)(request)
    }

    fn may_update(&self, request: &Request, m: &M) -> bool {
        self.update.is_some() && self.allows(request, "update") && (self.can_update)(request, m)
    }
}

/// A resource's own pages, which [`Resource::pages`] can give to the application's own component.
pub const RESOURCE_PAGES: [&str; 4] = ["list", "create", "edit", "view"];

/// A resource in a panel.
pub trait Screen: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn check(&self) -> Result<(), String>;
    /// Where each component type is used, such as `("column", "stars/stars")`.
    fn types(&self) -> Vec<(&'static str, &'static str)>;
    /// The names of the icons that the screen uses.
    fn icons(&self) -> Vec<&'static str>;
    fn define(&self, request: &Request) -> Value;
    /// The application's React components that the screen names, such as `OrderSection`.
    fn components(&self) -> Vec<String> {
        Vec::new()
    }
    /// The components that draw the screen's own pages, by page, such as `("edit", "orders/Edit")`.
    fn own_pages(&self) -> Vec<(&'static str, &'static str)> {
        Vec::new()
    }
    /// Whether the form has a roles field, which needs the Roles screen.
    fn roles_field(&self) -> bool {
        false
    }
    /// The heading the screen is under in the menu. It is `""` without one.
    fn menu_group(&self) -> &'static str {
        ""
    }
    /// Whether the visitor may see the screen at all.
    fn visible(&self, request: &Request) -> bool;
    /// Gives the screen the panel's permission check.
    fn bind(&self, gate: Gate);
    /// What the screen lets people do.
    fn permissions(&self) -> Vec<Permission>;
    fn routes(self: Arc<Self>, route: &mut Router, prefix: &str);
    /// Registers the screen's Inertia pages at their own addresses, such as `/admin/orders`.
    #[doc(hidden)]
    fn pages(
        self: Arc<Self>,
        route: &mut Router,
        prefix: &str,
        panel: crate::inertia_pages::Definition,
    ) {
        let _ = (route, prefix, panel);
    }
    /// Finds a few records for the panel's search. It is `None` when the screen is not searched.
    fn lookup<'a>(
        &'a self,
        request: &'a Request,
        text: &'a str,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<Option<Value>>> + Send + 'a>>;
    /// The number next to the screen in the menu. It is 0 without one.
    fn badge<'a>(
        &'a self,
        request: &'a Request,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<u64>> + Send + 'a>>;
}

impl<M: Model> Screen for Resource<M> {
    fn name(&self) -> &'static str {
        self.name
    }

    fn menu_group(&self) -> &'static str {
        self.group
    }

    fn roles_field(&self) -> bool {
        self.fields.iter().any(|f| f.roles)
    }

    fn check(&self) -> Result<(), String> {
        let _ = self.kept.set(self.kept());
        let _ = self.auto_delete();
        self.check_page_components()?;
        self.check_pages()?;
        for c in &self.columns {
            c.check()?;
            // The database counts a summary, so its column is the model's, or a joined one.
            if !c.summaries.is_empty()
                && !c.key.contains('.')
                && !M::META.columns.iter().any(|f| f.name == c.key)
            {
                return Err(format!(
                    "larakit: column {}: {} has no column {:?} to summarize",
                    c.key,
                    M::META.name,
                    c.key
                ));
            }
        }
        for f in &self.fields {
            f.choosing.check(f.key, f.kind)?;
        }
        self.check_form()?;
        if !self.creatable && self.create_rule {
            return Err(format!(
                "larakit: {}: it is not creatable, so allow_create has nothing to decide",
                self.name
            ));
        }
        if !self.creatable && self.import.is_some() {
            return Err(format!(
                "larakit: {}: it is not creatable, so it can't be importable",
                self.name
            ));
        }
        if !self.infolist_entries.is_empty() {
            check_infolist(
                self.name,
                &self.infolist_entries,
                &self.infolist_places,
                &self.infolist_opts,
            )?;
        }
        if self.viewable && self.fields.is_empty() && self.infolist_entries.is_empty() {
            return Err(format!(
                "larakit: {} is viewable, so it needs a form or an infolist",
                self.name
            ));
        }
        for (i, rel) in self.relations.iter().enumerate() {
            if !segment(rel.name())
                || self.relations[..i]
                    .iter()
                    .any(|other| other.name() == rel.name())
            {
                return Err(format!(
                    "larakit: relation {:?} of {} needs a unique name of lowercase letters, digits and dashes",
                    rel.name(),
                    self.name
                ));
            }
            rel.check()?;
        }
        if self.global && !self.columns.iter().any(|c| c.search.is_some()) {
            return Err(format!(
                "larakit: {} is globally searchable, so it needs a searchable column",
                self.name
            ));
        }
        for (i, f) in self.filters.iter().enumerate() {
            f.check()?;
            if self.filters[..i].iter().any(|b| b.field.key == f.field.key) {
                return Err(format!(
                    "larakit: {} has two filters named {}",
                    self.name, f.field.key
                ));
            }
        }
        if let Some(layout) = self.table.get("filtersLayout").and_then(Value::as_str)
            && !["popover", "above", "modal"].contains(&layout)
        {
            return Err(format!(
                "larakit: {}: filters_layout must be popover, above, or modal, not {layout:?}",
                self.name
            ));
        }
        let mut default_tabs = 0;
        for (i, t) in self.tabs.iter().enumerate() {
            t.check(self.name)?;
            if self.tabs[..i].iter().any(|b| b.name == t.name) {
                return Err(format!(
                    "larakit: {} has two tabs named {:?}",
                    self.name, t.name
                ));
            }
            if t.default {
                default_tabs += 1;
            }
        }
        if default_tabs > 1 {
            return Err(format!(
                "larakit: {}: only one tab can be the default",
                self.name
            ));
        }
        for (i, g) in self.groups.iter().enumerate() {
            g.check(self.name)?;
            if self.groups[..i].iter().any(|b| b.key == g.key) {
                return Err(format!(
                    "larakit: {} has two groups named {:?}",
                    self.name, g.key
                ));
            }
        }
        if let Some((key, dir)) = self.default_group {
            if !self.groups.iter().any(|g| g.key == key) {
                return Err(format!(
                    "larakit: {}: the default group {key:?} is not in groups",
                    self.name
                ));
            }
            if !["asc", "desc"].contains(&dir) {
                return Err(format!(
                    "larakit: {}: the default group direction must be asc or desc, not {dir:?}",
                    self.name
                ));
            }
        }
        if let Some(reorder) = &self.reorder
            && reorder.column.is_empty()
        {
            return Err(format!(
                "larakit: {}: reorderable needs a column name",
                self.name
            ));
        }
        if let Some(import) = &self.import {
            if import.columns.is_empty() {
                return Err(format!(
                    "larakit: {}: importable needs at least one column",
                    self.name
                ));
            }
            for (i, col) in import.columns.iter().enumerate() {
                col.check(self.name)?;
                if import.columns[..i].iter().any(|b| b.key == col.key) {
                    return Err(format!(
                        "larakit: {} has two import columns named {:?}",
                        self.name, col.key
                    ));
                }
            }
        }
        for (i, a) in self.bulk.iter().enumerate() {
            if a.name.is_empty() || self.bulk[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "larakit: bulk action {:?} of {} needs a unique name",
                    a.name, self.name
                ));
            }
            a.meta.check("bulk action")?;
        }
        for (i, a) in self.actions.iter().enumerate() {
            if a.name.is_empty() || self.actions[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "larakit: action {:?} of {} needs a unique name",
                    a.name, self.name
                ));
            }
            a.meta.check("action")?;
            if let Some(form) = &a.form {
                (form.check)()?;
            }
        }
        for (i, a) in self.headers.iter().enumerate() {
            let taken = self.headers[..i]
                .iter()
                .map(|b| b.name)
                .chain(self.actions.iter().map(|b| b.name));
            if a.name.is_empty() || taken.into_iter().any(|b| b == a.name) {
                return Err(format!(
                    "larakit: header action {:?} of {} needs a name that no other action has",
                    a.name, self.name
                ));
            }
            a.meta.check("header action")?;
            if let Some(form) = &a.form {
                (form.check)()?;
            }
        }
        for (key, b) in &self.buttons {
            let name = if *key == "viewButton" { "view" } else { "edit" };
            if !b.color.is_empty() && !TONES.contains(&b.color) {
                return Err(format!(
                    "larakit: the {name} button has no color {:?}",
                    b.color
                ));
            }
            if !b.variant.is_empty() && !BUTTON_VARIANTS.contains(&b.variant) {
                return Err(format!(
                    "larakit: the {name} button has no variant {:?}",
                    b.variant
                ));
            }
            if !b.size.is_empty() && !BUTTON_SIZES.contains(&b.size) {
                return Err(format!(
                    "larakit: the {name} button has no size {:?}",
                    b.size
                ));
            }
            if b.icon_only && b.no_icon {
                return Err(format!(
                    "larakit: the {name} button can't be both an icon only and have no icon"
                ));
            }
        }
        let sort = self.sort.trim_start_matches('-');
        let sortable = |c: &Column<M>| c.key == sort && c.sort.is_some();
        if !sort.is_empty() && !self.columns.iter().any(sortable) {
            return Err(format!(
                "larakit: {}: the default sort {sort:?} is not a sortable column",
                self.name
            ));
        }
        let sizes = self.sizes();
        if !sizes.iter().all(|n| (1..=MAX_PAGE_SIZE).contains(n)) {
            return Err(format!(
                "larakit: {}: a page has from 1 to {MAX_PAGE_SIZE} records",
                self.name
            ));
        }
        if !sizes.contains(&self.size()) {
            return Err(format!(
                "larakit: {}: per_page does not have {}",
                self.name,
                self.size()
            ));
        }
        for f in &self.fields {
            f.check_row_secrets()?;
        }
        crate::input::check(self.name, self.input, &self.fields)
    }

    fn types(&self) -> Vec<(&'static str, &'static str)> {
        let columns = self.columns.iter().map(|c| ("column", c.kind));
        columns
            .chain(self.fields.iter().flat_map(|f| {
                let new = f.choosing.creating.iter().flat_map(|c| c.fields.iter());
                let rep = f.repeater.iter().flat_map(|r| r.iter());
                std::iter::once(f.kind)
                    .chain(new.map(|f| f.kind))
                    .chain(rep.map(|f| f.kind))
                    .map(|kind| ("field", kind))
            }))
            .chain(
                self.actions
                    .iter()
                    .flat_map(|a| a.form.iter().flat_map(|f| f.kinds.iter()))
                    .map(|k| ("field", *k)),
            )
            .chain(
                self.headers
                    .iter()
                    .flat_map(|a| a.form.iter().flat_map(|f| f.kinds.iter()))
                    .map(|k| ("field", *k)),
            )
            .chain(self.record_pages.iter().flat_map(|p| p.types()))
            .chain(self.relations.iter().flat_map(|r| r.types()))
            .collect()
    }

    fn own_pages(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = self.page_components();
        out.sort_by_key(|(page, _)| RESOURCE_PAGES.iter().position(|p| p == page));
        out
    }

    fn components(&self) -> Vec<String> {
        let parts = self
            .columns
            .iter()
            .map(|c| c.custom.component)
            .chain(self.fields.iter().map(|f| f.custom.component))
            .chain(self.all_actions().map(|a| a.custom.component))
            .chain(self.all_bulk().map(|a| a.custom.component))
            .chain(self.headers.iter().map(|a| a.custom.component))
            .filter(|name| !name.is_empty())
            .map(str::to_owned);
        let mut out: Vec<String> = parts.chain(Place::components(&self.places)).collect();
        out.sort();
        out.dedup();
        out
    }

    fn icons(&self) -> Vec<&'static str> {
        let actions = self.all_actions().map(|a| a.icon);
        let bulk = self.all_bulk().map(|a| a.icon);
        let headers = self.headers.iter().map(|a| a.icon);
        let action_form_icons = self
            .actions
            .iter()
            .filter_map(|a| a.form.as_ref())
            .flat_map(|f| f.icons.iter().copied())
            .chain(
                self.headers
                    .iter()
                    .filter_map(|a| a.form.as_ref())
                    .flat_map(|f| f.icons.iter().copied()),
            );
        let field_icons = self.fields.iter().flat_map(Field::icons);
        let place_icons = Place::icons(&self.places);
        let column_icons = self.columns.iter().map(|c| c.look.icon);
        let editable_icons = self
            .columns
            .iter()
            .filter_map(|c| c.editable.as_ref())
            .flat_map(Editable::icons);
        let tab_icons = self.tabs.iter().map(|t| t.icon);
        let infolist_icons = self
            .infolist_entries
            .iter()
            .flat_map(Entry::icons)
            .chain(Place::icons(&self.infolist_places));
        actions
            .chain(bulk)
            .chain(headers)
            .chain(action_form_icons)
            .chain(field_icons)
            .chain(place_icons)
            .chain(column_icons)
            .chain(editable_icons)
            .chain(tab_icons)
            .chain(infolist_icons)
            .chain(self.buttons.iter().map(|(_, b)| b.icon))
            .chain([self.icon])
            .chain(self.record_pages.iter().flat_map(|p| p.icons()))
            .chain(self.relations.iter().flat_map(|r| r.icons()))
            .collect()
    }

    fn badge<'a>(
        &'a self,
        request: &'a Request,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<u64>> + Send + 'a>> {
        Box::pin(async move {
            match &self.count {
                Some(count) if self.visible(request) => count(request).await,
                _ => Ok(0),
            }
        })
    }

    fn lookup<'a>(
        &'a self,
        request: &'a Request,
        text: &'a str,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<Option<Value>>> + Send + 'a>> {
        Box::pin(self.lookup_records(request, text))
    }

    fn define(&self, request: &Request) -> Value {
        let words = crate::words::of(request);
        let mut table = self.table.clone();
        if let Some(reorder) = &self.reorder {
            table.insert("reorderable".into(), json!(reorder.column));
        }
        if self.exportable {
            table.insert("exportable".into(), json!(true));
        }
        if let Some(import) = &self.import {
            table.insert(
                "importable".into(),
                json!({
                    "columns": import.columns.iter().map(ImportColumn::define).collect::<Vec<_>>(),
                }),
            );
        }
        if let Some((key, dir)) = self.default_group {
            table.insert("defaultGroup".into(), json!(key));
            table.insert("defaultGroupDir".into(), json!(dir));
        }
        let mut v = json!({
            "name": self.name,
            "label": self.label,
            "icon": self.icon,
            "group": self.group,
            "canCreate": self.may_create(request),
            "view": self.viewable,
            "columns": self.columns.iter().map(|c| {
                let mut v = c.define(&words);
                v["sortable"] = c.sort.is_some().into();
                v["searchable"] = c.search.is_some().into();
                v
            }).collect::<Vec<_>>(),
            "fields": self.fields.iter().filter(|f| !f.form.nowhere(request)).map(|f| f.define(request)).collect::<Vec<_>>(),
            "form": self.define_form(),
            "actions": self.all_actions().map(|a| a.define(request)).collect::<Vec<_>>(),
            "headerActions": self.headers.iter()
                .filter(|a| self.allows(request, &format!("action.{}", a.name)) && a.allowed(request, &()))
                .map(|a| a.define(request)).collect::<Vec<_>>(),
            "bulk": self.all_bulk().map(|b| b.define(request)).collect::<Vec<_>>(),
            "filters": self.filters.iter().map(|f| {
                let mut v = f.field.define(request);
                if let Some(options) = v.get_mut("options").and_then(Value::as_array_mut) {
                    for o in options {
                        if let Some(label) = o.get("label").and_then(Value::as_str) {
                            o["label"] = crate::words::word(request, label).into();
                        }
                    }
                }
                v
            }).collect::<Vec<_>>(),
            "sort": self.sort,
            "perPage": self.size(),
            "perPages": self.sizes(),
            "table": table,
        });
        if self.global {
            v["globalSearch"] = true.into();
        }
        if !self.tabs.is_empty() {
            v["tabs"] = self.tabs.iter().map(Tab::define).collect();
        }
        if !self.groups.is_empty() {
            v["groups"] = self.groups.iter().map(GroupBy::define).collect();
        }
        if let Some((key, dir)) = self.default_group {
            v["defaultGroup"] = json!(key);
            v["defaultGroupDir"] = json!(dir);
        }
        if !self.infolist_entries.is_empty() {
            v["infolist"] = self.define_infolist(request);
        }
        let own = self.page_components();
        if !own.is_empty() {
            v["pageComponents"] = own
                .iter()
                .map(|(page, component)| ((*page).to_owned(), json!(component)))
                .collect::<Map<String, Value>>()
                .into();
        }
        if !self.relations.is_empty() {
            let rels: Vec<Value> = self
                .relations
                .iter()
                .filter(|r| r.visible(request))
                .map(|r| r.define(request))
                .collect();
            if !rels.is_empty() {
                v["relations"] = Value::Array(rels);
            }
        }
        if !self.record_pages.is_empty() {
            v["pages"] = self.define_pages(request);
        }
        if self.count.is_some() {
            v["badge"] = true.into();
        }
        v
    }

    fn visible(&self, request: &Request) -> bool {
        self.visible_to(request)
    }

    fn bind(&self, gate: Gate) {
        // A screen belongs to one panel, so the first check stays.
        let _ = self.auto_delete();
        self.bind_pages(gate.clone());
        for rel in &self.relations {
            rel.bind(gate.clone());
        }
        let _ = self.gate.set(gate);
    }

    fn permissions(&self) -> Vec<Permission> {
        let group = self.label;
        let mut list = vec![Permission::new(
            format!("{}.view", self.name),
            "View",
            group,
        )];
        if self.creatable && (self.create.is_some() || self.import.is_some()) {
            list.push(Permission::new(
                format!("{}.create", self.name),
                "Create",
                group,
            ));
        }
        if self.create.is_some() || self.has_editable() || self.reorder.is_some() {
            list.push(Permission::new(
                format!("{}.update", self.name),
                "Update",
                group,
            ));
        }
        let headers = self.headers.iter().map(|a| (a.name, a.label));
        for (name, label) in self.all_actions().map(|a| (a.name, a.label)).chain(headers) {
            list.push(Permission::new(
                format!("{}.action.{}", self.name, name),
                label,
                group,
            ));
        }
        for a in self.all_bulk() {
            let name = format!("{}.{}", self.name, self.bulk_permission(a.name));
            if !list.iter().any(|p| p.name == name) {
                list.push(Permission::new(name, a.label, group));
            }
        }
        for p in self.record_pages.iter() {
            list.extend(p.permissions_as(format!("{}.page.{}", self.name, p.name), group, p.label));
        }
        for rel in &self.relations {
            list.extend(rel.permissions());
        }
        list
    }

    fn routes(self: Arc<Self>, route: &mut Router, prefix: &str) {
        self.register_routes(route, prefix);
    }

    fn pages(
        self: Arc<Self>,
        route: &mut Router,
        prefix: &str,
        panel: crate::inertia_pages::Definition,
    ) {
        crate::inertia_pages::page_routes(self, route, prefix, panel);
    }
}
