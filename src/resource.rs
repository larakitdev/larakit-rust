use std::future::Future;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, OnceLock};

use laravel::db::{self, Builder, Condition, Decode, Driver, IntoExpr, Order};
use laravel::http::{IntoResponse, Json, Request, Response};
use laravel::model::{Column as ModelColumn, Model};
use laravel::routing::{Params, Router};
use laravel::validation::{InvalidInput, ValidatesRequest};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::action::{Action, BoxFuture, Bulk, execute};
pub(crate) use crate::choice::select;
use crate::choice::{ASKED, Choice, Choosing, Remote, SHOWN};
use crate::column::{Look, TONES, cells};
use crate::filter::Filter;
use crate::form::{CREATE, EDIT, Form, Item, Place, guard, layout};
use crate::permission::{Gate, Permission, allows, twice};
use crate::rich::{clean_rich_input, rich_keys};

mod record;
mod upload;
pub use record::record;
pub(crate) use upload::FileSettings;
pub use upload::file_upload;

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
];
const PAGE_SIZE: u64 = 25;
const MAX_PAGE_SIZE: u64 = 500;
/// How many records a request may name.
const BULK_NAMED: usize = 500;
/// How many records a bulk action gets at once.
const BULK_LIMIT: usize = 5000;

pub(crate) type Read<M> = Arc<dyn Fn(&M) -> Value + Send + Sync>;
type Rule = Arc<dyn Fn(&Request) -> bool + Send + Sync>;
type RecordRule<M> = Arc<dyn Fn(&Request, &M) -> bool + Send + Sync>;

/// Changes a row's View or Edit button. Fields left empty keep what it has.
#[derive(Clone, Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Button {
    #[serde(skip_serializing_if = "str::is_empty")]
    pub label: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub icon: &'static str,
    /// The color of the icon and text: gray, primary, info, success, warning or danger.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub color: &'static str,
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
    icon_only: bool,
    icon: &str,
) -> Result<(), String> {
    if !color.is_empty() && !TONES.contains(&color) {
        return Err(format!("larakit: {kind} {name:?} has no color {color:?}"));
    }
    if icon_only && icon.is_empty() {
        return Err(format!(
            "larakit: {kind} {name:?} shows only its icon, so it needs one"
        ));
    }
    Ok(())
}

pub(crate) fn define_action<M: 'static>(a: &Action<M>, request: &Request) -> Value {
    let mut v = json!({ "name": a.name, "label": crate::words::word(request, a.label), "confirm": crate::words::word(request, a.confirm), "danger": a.danger, "icon": a.icon });
    if !a.color.is_empty() {
        v["color"] = a.color.into();
    }
    if a.icon_only {
        v["iconOnly"] = true.into();
    }
    if !a.place.is_empty() {
        v["place"] = a.place.into();
    }
    if let Some((define, _, _)) = &a.form {
        v["form"] = define(request);
    }
    v
}
type Start<M> = Arc<dyn Fn(&Request) -> Builder<M> + Send + Sync>;
type Remove<M> = Arc<dyn Fn(M) -> crate::action::BoxFuture<laravel::Result<()>> + Send + Sync>;
type Sort = Arc<dyn Fn(bool) -> Order + Send + Sync>;
type Search = Arc<dyn Fn(&str) -> Condition + Send + Sync>;
type Make<M> = Box<dyn FnOnce() -> BoxFuture<laravel::Result<M>> + Send>;
type Create<M> = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Make<M>>> + Send + Sync>;
type Write<M> = Box<dyn FnOnce(M) -> BoxFuture<laravel::Result<M>> + Send>;
type Update<M> = Arc<dyn Fn(Request) -> BoxFuture<laravel::Result<Write<M>>> + Send + Sync>;

const FOLD: [(&str, &str); 9] = [
    ("I", "i"),
    ("İ", "i"),
    ("ı", "i"),
    ("Ç", "ç"),
    ("Ğ", "ğ"),
    ("Ö", "ö"),
    ("Ş", "ş"),
    ("Ü", "ü"),
    // The combining dot that some systems leave behind when they lower İ.
    ("\u{307}", ""),
];

/// The condition that a text column contains `text`, ignoring case.
///
/// SQLite, and PostgreSQL in some locales, ignore case only for English letters, so the Turkish
/// ones are replaced by hand. The four kinds of i become one, because which of them belong
/// together depends on the language.
pub fn contains<M: Model>(column: ModelColumn<M, String>, text: &str) -> Condition {
    let connection = match M::META.connection {
        Some(name) => db::connection(name),
        None => db::default_connection(),
    };
    let Ok(connection) = connection else {
        // The query itself reports the missing connection.
        return column.contains(text);
    };
    let driver = connection.driver();
    let quote = match driver {
        Driver::MySql => "`",
        _ => "\"",
    };
    let mut sql = M::META
        .table
        .split('.')
        .chain([column.name()])
        .map(|part| format!("{quote}{}{quote}", part.replace(quote, &quote.repeat(2))))
        .collect::<Vec<_>>()
        .join(".");
    let column = sql.clone();
    let mut text = text.to_owned();
    for (from, to) in FOLD {
        text = text.replace(from, to);
    }
    // Only letters that occur in the text matter, so the others cost nothing.
    let mut letters = Vec::new();
    for (from, to) in FOLD {
        // The combining dot follows an i.
        let letter = if to.is_empty() {
            'i'
        } else {
            to.chars().next().unwrap_or('i')
        };
        if text.contains(letter) {
            sql = format!("replace({sql}, '{from}', '{to}')");
            letters.push(letter);
        }
    }
    let exact = db::raw!(db::sqlx::AssertSqlSafe(sql))
        .into_expr()
        .contains(&text);
    if driver != Driver::Postgres || letters.is_empty() {
        return exact;
    }
    // A column inside replace(...) can't use an index. So on PostgreSQL the condition starts with
    // an ilike on the column itself, which a pg_trgm index answers. The letters that fold are
    // wildcards there, so it lets through a few rows too many, and the folded match keeps the
    // right ones.
    let mut rough = String::from("%");
    for character in text.chars() {
        if letters.contains(&character) {
            rough.push('%');
            continue;
        }
        if matches!(character, '\\' | '%' | '_') {
            rough.push('\\');
        }
        rough.push(character);
    }
    rough.push('%');
    db::raw!(db::sqlx::AssertSqlSafe(column))
        .into_expr()
        .like(rough)
        & exact
}

/// One table column.
pub struct Column<M> {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) kind: &'static str,
    pub(crate) props: Option<Value>,
    pub(crate) read: Read<M>,
    pub(crate) look: Look<M>,
    sort: Option<Sort>,
    search: Option<Search>,
}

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
        props: None,
        read: Arc::new(move |m| read(m).into()),
        look: Look::default(),
        sort: None,
        search: None,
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

impl<M> Column<M> {
    /// Sets what the component gets besides the value. `props` is a JSON object.
    pub fn props(mut self, props: Value) -> Self {
        self.props = Some(props);
        self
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
    pub fn searchable(mut self, column: ModelColumn<M, String>) -> Self {
        self.search = Some(Arc::new(move |text| contains(column, text)));
        self
    }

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
    pub(crate) props: Option<Value>,
    pub(crate) form: Form,
    pub(crate) read: Read<M>,
    pub(crate) file: Option<FileSettings>,
    /// A roles field, whose value is kept with the roles, not in the model.
    pub(crate) roles: bool,
}

pub(crate) fn field<M, V: Into<Value>>(
    kind: &'static str,
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        roles: false,
        key,
        label,
        kind,
        choosing: Choosing::default(),
        start: None,
        props: None,
        form: Form::default(),
        read: Arc::new(move |m| read(m).into()),
        file: None,
    }
}

pub fn text_input<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("text", key, label, read)
}

pub fn textarea<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("textarea", key, label, read)
}

/// A rich prose editor that sends sanitized HTML.
pub fn rich_editor<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("rich", key, label, read)
}

/// Edits a value with a plugin's component. `kind` is `plugin/name`.
pub fn custom_field<M, V: Into<Value>>(
    kind: &'static str,
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field(kind, key, label, read)
}

impl<M> Field<M> {
    /// Sets what the component gets besides the value. `props` is a JSON object.
    pub fn props(mut self, props: Value) -> Self {
        self.props = Some(props);
        self
    }

    pub(crate) fn define(&self, request: &Request) -> Value {
        let mut v = json!({ "key": self.key, "label": self.label, "type": self.kind });
        if !self.choosing.options.is_empty() {
            v["options"] = self.choosing.options.iter().map(Choice::define).collect();
        }
        if self.roles {
            let choices = request.extension::<crate::rolesfield::RoleChoices>();
            v["options"] = json!(choices.map(|c| c.0.clone()).unwrap_or_default());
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
        if let Some(props) = &self.props {
            v["props"] = props.clone();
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
    pub(crate) places: Vec<Place>,
    pub(crate) form: Map<String, Value>,
    actions: Vec<Action<M>>,
    headers: Vec<Action<()>>,
    bulk: Vec<Bulk<M>>,
    filters: Vec<Filter>,
    sort: &'static str,
    sizes: Vec<u64>,
    size: Option<u64>,
    table: Map<String, Value>,
    buttons: Vec<(&'static str, Button)>,
    viewable: bool,
    global: bool,
    delete: Option<Remove<M>>,
    may_delete: Arc<std::sync::RwLock<Option<RecordRule<M>>>>,
    /// The file fields, known once the screen is checked, for the delete actions.
    kept: Arc<OnceLock<Vec<upload::Kept<M>>>>,
    count: Option<Count>,
    record_pages: Vec<crate::page::Page>,
    bound_pages: OnceLock<Arc<Vec<crate::page::Page>>>,
    create: Option<Create<M>>,
    update: Option<Update<M>>,
    can_create: Rule,
    can_update: RecordRule<M>,
    can_view: Rule,
    can_view_record: RecordRule<M>,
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
            places: Vec::new(),
            form: Map::new(),
            actions: Vec::new(),
            headers: Vec::new(),
            bulk: Vec::new(),
            filters: Vec::new(),
            sort: "",
            sizes: Vec::new(),
            size: None,
            table: Map::new(),
            buttons: Vec::new(),
            viewable: false,
            global: false,
            delete: None,
            may_delete: Arc::default(),
            kept: Arc::default(),
            count: None,
            record_pages: Vec::new(),
            bound_pages: OnceLock::new(),
            create: None,
            update: None,
            can_create: Arc::new(|_| true),
            can_update: Arc::new(|_, _| true),
            can_view: Arc::new(|_| true),
            can_view_record: Arc::new(|_, _| true),
            gate: OnceLock::new(),
        }
    }

    pub fn columns(mut self, columns: impl IntoIterator<Item = Column<M>>) -> Self {
        self.columns = columns.into_iter().collect();
        self
    }

    pub fn actions(mut self, actions: impl IntoIterator<Item = Action<M>>) -> Self {
        self.actions = actions.into_iter().collect();
        self.place_delete()
    }

    /// What users can do to several records at once.
    pub fn bulk_actions(mut self, actions: impl IntoIterator<Item = Bulk<M>>) -> Self {
        self.bulk = actions.into_iter().collect();
        self.place_delete()
    }

    /// Buttons above the table, next to New, such as an import. Make them with
    /// `Action::new` or `Action::ask` on `()`. Their permissions are `{screen}.action.{name}`,
    /// as for the actions of a row, so the names must differ from those.
    pub fn header_actions(mut self, actions: impl IntoIterator<Item = Action<()>>) -> Self {
        self.headers = actions.into_iter().collect();
        self
    }

    /// Gives every row a Delete button and the table a bulk Delete, which ask first.
    /// `delete` removes one record, such as `Post::delete`, or a function of yours that also
    /// removes its links. [`Resource::allow_delete`] decides which records may go.
    /// The permission is `{screen}.action.delete`.
    pub fn deletable<F, Fut>(mut self, delete: F) -> Self
    where
        F: Fn(M) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = laravel::Result<()>> + Send + 'static,
    {
        self.delete = Some(Arc::new(move |m| Box::pin(delete(m))));
        self.place_delete()
    }

    /// Decides whether a record may be deleted. The default allows it.
    pub fn allow_delete(
        self,
        check: impl Fn(&Request, &M) -> bool + Send + Sync + 'static,
    ) -> Self {
        *self.may_delete.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(check));
        self
    }

    /// Puts the delete actions after the others, unless the screen has its own.
    fn place_delete(mut self) -> Self {
        self.actions.retain(|a| !a.auto);
        self.bulk.retain(|a| !a.auto);
        let Some(delete) = self.delete.clone() else {
            return self;
        };
        let rule = self.may_delete.clone();
        let allow = move |r: &Request, m: &M| {
            let rule = rule.read().unwrap_or_else(|e| e.into_inner());
            rule.as_ref().is_none_or(|check| check(r, m))
        };
        if !self.actions.iter().any(|a| a.name == "delete") {
            let one = delete.clone();
            let kept = self.kept.clone();
            let mut a = Action::new("delete", "Delete", move |m: M| {
                let one = one.clone();
                let kept = kept.clone();
                async move {
                    connection::<M>()?
                        .transaction(async |_| {
                            let had = upload::stored(kept.get().map_or(&[], |k| k), &m);
                            one(m).await?;
                            upload::let_go(had, Vec::new()).await
                        })
                        .await?;
                    Ok("Deleted.".to_string())
                }
            })
            .confirm("Delete this record? This can't be undone.")
            .danger()
            .icon("trash")
            .authorize(allow.clone());
            a.auto = true;
            self.actions.push(a);
        }
        if !self.bulk.iter().any(|a| a.name == "delete") {
            let many = delete.clone();
            let kept = self.kept.clone();
            let mut a = Bulk::new("delete", "Delete", move |items: Vec<M>| {
                let many = many.clone();
                let kept = kept.clone();
                async move {
                    let done = items.len();
                    for m in items {
                        let had = upload::stored(kept.get().map_or(&[], |k| k), &m);
                        many(m).await?;
                        upload::let_go(had, Vec::new()).await?;
                    }
                    Ok(format!("{done} deleted."))
                }
            })
            .confirm("Delete the chosen records? This can't be undone.")
            .danger()
            .icon("trash")
            .authorize(allow);
            a.auto = true;
            self.bulk.push(a);
        }
        self
    }

    /// How users can narrow the table down.
    pub fn filters(mut self, filters: impl IntoIterator<Item = Filter>) -> Self {
        self.filters = filters.into_iter().collect();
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
    pub fn navigation_badge<F, Fut>(mut self, count: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<u64>> + Send + 'static,
    {
        self.count = Some(Arc::new(move || Box::pin(count())));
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
        mut self,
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
        self.fields.clear();
        let items = items.into_iter().map(Into::into).collect();
        self.places = layout(items, &mut self.fields);
        let (create, update) = (Arc::new(create), Arc::new(update));
        let rich = rich_keys(&self.fields);
        let keys = rich.clone();
        self.create = Some(Arc::new(move |mut request| {
            let create = create.clone();
            clean_rich_input(&mut request, &keys);
            Box::pin(async move {
                let input = request.validate::<In>().await?;
                let make: Make<M> = Box::new(move || Box::pin(create(input)));
                Ok(make)
            })
        }));
        self.update = Some(Arc::new(move |mut request| {
            let update = update.clone();
            clean_rich_input(&mut request, &rich);
            Box::pin(async move {
                let input = request.validate::<In>().await?;
                let write: Write<M> = Box::new(move |model| Box::pin(update(model, input)));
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
        self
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

    /// Asks [`Panel::can`](crate::Panel::can) about one of the screen's permissions.
    fn allows(&self, request: &Request, permission: &str) -> bool {
        let name = format!("{}.{permission}", self.name);
        self.gate
            .get()
            .is_none_or(|gate| allows(gate, request, &name))
    }

    fn visible_to(&self, request: &Request) -> bool {
        self.allows(request, "view") && (self.can_view)(request)
    }

    fn may_create(&self, request: &Request) -> bool {
        self.create.is_some() && self.allows(request, "create") && (self.can_create)(request)
    }

    fn may_update(&self, request: &Request, m: &M) -> bool {
        self.update.is_some() && self.allows(request, "update") && (self.can_update)(request, m)
    }

    /// The permission of a bulk action, after the screen's name. One that has a single action
    /// of the same name, such as delete, shares its permission.
    fn bulk_permission(&self, name: &str) -> String {
        match self.actions.iter().any(|a| a.name == name) {
            true => format!("action.{name}"),
            false => format!("bulk.{name}"),
        }
    }

    /// Refuses a visitor who may not see the screen.
    fn seen(&self, request: &Request) -> laravel::Result<()> {
        match self.visible_to(request) {
            true => Ok(()),
            false => Err(laravel::abort(403)),
        }
    }

    /// Reads the record of the address, as long as the visitor may see it.
    pub(crate) async fn found(&self, request: &Request, key: &str) -> laravel::Result<M> {
        let m = self.find(request, key, false).await?;
        if !(self.can_view_record)(request, &m) {
            return Err(laravel::abort(404));
        }
        Ok(m)
    }

    fn can(&self, request: &Request, m: &M) -> Value {
        let names: Vec<_> = self
            .actions
            .iter()
            .filter(|a| self.allows(request, &format!("action.{}", a.name)))
            .filter(|a| a.allowed(request, m))
            .map(|a| a.name)
            .collect();
        let bulk: Vec<_> = self
            .bulk
            .iter()
            .filter(|a| self.allows(request, &self.bulk_permission(a.name)))
            .filter(|a| a.allowed(request, m))
            .map(|a| a.name)
            .collect();
        json!({ "update": self.may_update(request, m), "actions": names, "bulk": bulk })
    }

    /// Reads the form values that this visitor sees, and a version that changes with them.
    fn state(&self, request: &Request, m: &M, roles: &Value) -> (String, Value) {
        let values: Map<String, Value> = self
            .fields
            .iter()
            .filter(|f| f.form.seen(EDIT, request) && !f.form.secret())
            .map(|f| {
                (
                    f.key.into(),
                    if f.roles { roles.clone() } else { f.value(m) },
                )
            })
            .collect();
        let values = Value::Object(values);
        let mut hash = DefaultHasher::new();
        values.to_string().hash(&mut hash);
        (format!("{:016x}", hash.finish()), values)
    }

    /// The roles of a record, for a roles field. Without one, nothing is read.
    async fn roles_of(&self, m: &M) -> laravel::Result<Value> {
        if !self.fields.iter().any(|f| f.roles) {
            return Ok(Value::Null);
        }
        crate::rolesfield::value(&M::META.key.get(m).to_string()).await
    }

    /// What the form sent for a roles field, if it has one and sent it.
    fn sent_roles(
        &self,
        request: &Request,
    ) -> laravel::Result<Option<(&'static str, Vec<String>)>> {
        let Some(field) = self.fields.iter().find(|f| f.roles) else {
            return Ok(None);
        };
        let body = request.json::<Value>().unwrap_or(Value::Null);
        Ok(crate::rolesfield::sent(request, &body, field.key)?.map(|sent| (field.key, sent)))
    }

    async fn find(&self, request: &Request, key: &str, lock: bool) -> laravel::Result<M> {
        // A key that can't be read as the model's key type matches no record.
        let key = key_of::<M>(key).ok_or_else(|| laravel::abort(404))?;
        let query = (self.query)(request);
        let query = if lock { query.lock_for_update() } else { query };
        query.find_or_fail(key).await
    }

    /// Limits `q` to what the request's search and filters ask for.
    fn narrow(&self, request: &Request, mut q: Builder<M>) -> laravel::Result<Builder<M>> {
        let mut names: Vec<String> = pairs(request).map(|(key, _)| key).collect();
        names.sort();
        names.dedup();
        for key in names {
            let Some(name) = key.strip_prefix("filter.") else {
                continue;
            };
            let Some(filter) = self.filters.iter().find(|f| f.field.key == name) else {
                return Err(InvalidInput::new()
                    .with(key, crate::words::say(request, "server.noFilter"))
                    .into());
            };
            if let Some(condition) = filter.read(request, all(request, &key))? {
                q = q.filter(condition);
            }
        }
        let Some(text) = all(request, "search").into_iter().find(|t| !t.is_empty()) else {
            return Ok(q);
        };
        if text.chars().count() > 100 {
            return Err(InvalidInput::new()
                .with("search", crate::words::say(request, "server.searchTooLong"))
                .into());
        }
        let found = self.columns.iter().filter_map(|c| c.search.as_ref());
        Ok(q.filter(db::any(found.map(|s| s(&text)))))
    }

    /// Runs an action on several records: all of it happens or nothing.
    async fn run_bulk(&self, name: &str, request: Request) -> laravel::Result<Value> {
        let Some(action) = self.bulk.iter().find(|a| a.name == name) else {
            return Err(laravel::abort(404));
        };
        if !self.allows(&request, &self.bulk_permission(name)) {
            return Err(laravel::abort(403));
        }
        let wrong = |text: &str| Err(InvalidInput::new().with("ids", text).into());
        let chosen: Chosen = request.validate().await?;
        let (ids, every) = (
            chosen.ids.unwrap_or_default(),
            chosen.all.unwrap_or_default(),
        );
        if !every && ids.is_empty() {
            return wrong(&crate::words::say(&request, "server.chooseRecord"));
        }
        if ids.len() > BULK_NAMED {
            return wrong(&crate::words::say(&request, "server.chooseAtMost"));
        }
        let q = if every {
            self.narrow(&request, (self.query)(&request))?
        } else {
            let keys: Vec<M::Key> = ids.iter().filter_map(|id| key_of::<M>(id)).collect();
            (self.query)(&request).filter(M::META.key.is_in(keys))
        };
        // The lock keeps others from changing the records in between.
        let q = q
            .order_by(M::META.key.asc())
            .lock_for_update()
            .limit(BULK_LIMIT as u64 + 1);
        connection::<M>()?
            .transaction(async |tx| {
                lock_sqlite::<M>(tx).await?;
                let items = q.get().await?;
                if items.is_empty() {
                    return Err(laravel::abort(404));
                }
                if items.len() > BULK_LIMIT {
                    return wrong(&crate::words::say(&request, "server.tooManyRecords"));
                }
                // Records the visitor may not see are left out as if they were not there.
                let items: Vec<M> = items
                    .into_iter()
                    .filter(|m| (self.can_view_record)(&request, m))
                    .collect();
                if items.is_empty() {
                    return Err(laravel::abort(404));
                }
                let found = items.len();
                let items: Vec<M> = items
                    .into_iter()
                    .filter(|m| action.allowed(&request, m))
                    .collect();
                if items.is_empty() {
                    return Err(laravel::abort(403));
                }
                let done = items.len();
                let message = action.run(items).await?;
                Ok(json!({ "message": crate::words::word(&request, &message), "done": done, "skipped": found - done }))
            })
            .await
    }

    /// The choices of a filter that asks the server.
    async fn filter_choices(&self, name: &str, request: &Request) -> laravel::Result<Value> {
        let filter = self.filters.iter().find(|f| f.field.key == name);
        match filter.and_then(Filter::remote) {
            Some(remote) => answer(remote, request).await,
            None => Err(laravel::abort(404)),
        }
    }

    async fn index(&self, request: &Request) -> laravel::Result<Value> {
        let list: List = request.query().await?;
        let size = match all(request, "perPage").into_iter().next() {
            Some(text) if !text.is_empty() => self
                .sizes()
                .into_iter()
                .find(|n| n.to_string() == text)
                .ok_or_else(|| {
                    InvalidInput::new()
                        .with("perPage", crate::words::say(request, "server.notSize"))
                })?,
            _ => self.size(),
        };
        let mut q = self.narrow(request, (self.query)(request))?;
        let sort = list.sort.as_deref().filter(|s| !s.is_empty());
        let mut backwards = false;
        if let Some(sort) = sort.or(Some(self.sort).filter(|s| !s.is_empty())) {
            let (key, desc) = sort.strip_prefix('-').map_or((sort, false), |k| (k, true));
            backwards = desc;
            match self
                .columns
                .iter()
                .find(|c| c.key == key)
                .and_then(|c| c.sort.as_ref())
            {
                Some(order) => q = q.order_by(order(desc)),
                None => {
                    return Err(InvalidInput::new()
                        .with("sort", crate::words::say(request, "server.notSortable"))
                        .into());
                }
            }
        }
        // The key makes the order, and so the pages, stable. It goes the same way, so one index
        // serves both.
        let key = match backwards {
            true => M::META.key.desc(),
            false => M::META.key.asc(),
        };
        let page = q.order_by(key).paginate(size).await?;
        let rows: Vec<Value> = page
            .items()
            .iter()
            .filter(|m| (self.can_view_record)(request, m))
            .map(|m| {
                let cells = cells(&self.columns, m);
                json!({ "id": M::META.key.get(m).to_string(), "cells": cells, "can": self.can(request, m) })
            })
            .collect();
        Ok(
            json!({ "data": rows, "total": page.total(), "page": page.current_page(), "lastPage": page.last_page() }),
        )
    }

    async fn show(&self, request: &Request, key: &str) -> laravel::Result<Value> {
        let m = self.found(request, key).await?;
        let roles = self.roles_of(&m).await?;
        let (version, values) = self.state(request, &m, &roles);
        // The cells show it as the table does, such as on a view page.
        let cells = cells(&self.columns, &m);
        Ok(
            json!({ "id": M::META.key.get(&m).to_string(), "version": version, "values": values, "cells": cells, "can": self.can(request, &m) }),
        )
    }

    /// The choices of a select that asks the server.
    async fn choose(&self, name: &str, request: &Request) -> laravel::Result<Value> {
        let Some(field) = self.fields.iter().find(|f| f.key == name) else {
            return Err(laravel::abort(404));
        };
        let Some(remote) = field.choosing.remote.as_ref() else {
            return Err(laravel::abort(404));
        };
        // The options are for those who fill in the form. Someone who only looks gets the labels
        // of what a record they may see already has, and nothing else.
        let fills = self.may_create(request) && field.form.open(CREATE, request)
            || self.update.is_some()
                && self.allows(request, "update")
                && field.form.open(EDIT, request);
        if !fills && !self.holds(field, request).await {
            return Err(laravel::abort(403));
        }
        answer(remote, request).await
    }

    /// Whether every value asked for is one that the record of `record` has in this field, and
    /// the visitor may see that record and the field.
    async fn holds(&self, field: &Field<M>, request: &Request) -> bool {
        let asked = all(request, "value");
        let Some(record) = all(request, "record").into_iter().next() else {
            return false;
        };
        if asked.is_empty() || !field.form.seen(EDIT, request) {
            return false;
        }
        let Ok(m) = self.found(request, &record).await else {
            return false;
        };
        let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        let has: Vec<String> = match field.value(&m) {
            Value::Array(list) => list.iter().map(text).collect(),
            Value::Null => Vec::new(),
            v => vec![text(&v)],
        };
        asked.iter().all(|v| has.contains(v))
    }

    /// Adds an option to a select.
    async fn add_choice(&self, name: &str, request: Request) -> laravel::Result<Response> {
        let Some(field) = self.fields.iter().find(|f| f.key == name) else {
            return Err(laravel::abort(404));
        };
        let Some(new) = field.choosing.creating.as_ref() else {
            return Err(laravel::abort(404));
        };
        let open = field.form.open(CREATE, &request) || field.form.open(EDIT, &request);
        // Adding an option writes a record, so it needs a form that this visitor may send.
        let writes =
            self.may_create(&request) || self.update.is_some() && self.allows(&request, "update");
        let allowed = writes && open && new.allowed(&request);
        let Some(save) = new.save.as_ref().filter(|_| allowed) else {
            return Err(laravel::abort(403));
        };
        let choice = save(request).await?;
        Ok(Json(json!({ "option": choice.define() }))
            .into_response()
            .with_status(201))
    }

    async fn store(&self, mut request: Request) -> laravel::Result<Response> {
        let Some(create) = self.create.as_ref().filter(|_| self.may_create(&request)) else {
            return Err(laravel::abort(403));
        };
        self.check_files(&request, None)?;
        let fields = self.guarded(CREATE, &request);
        let starts = fields
            .iter()
            .filter_map(|f| Some((f.key.into(), f.start.clone()?)))
            .collect();
        let all = self.fields.iter().map(|f| f.key).collect();
        guard(
            &mut request,
            fields.iter().map(|f| f.key).collect(),
            starts,
            all,
        )?;
        let sent = self.sent_roles(&request)?;
        let (request, visitor) = twice(request);
        let make = create(request).await?;
        // The record and what it links to are written together or not at all.
        let m = connection::<M>()?
            .transaction(async |_| {
                let m = make().await?;
                if let Some((key, sent)) = &sent {
                    let user = M::META.key.get(&m).to_string();
                    crate::rolesfield::save(&visitor, key, &user, sent).await?;
                }
                Ok(m)
            })
            .await?;
        Ok(Json(json!({ "id": M::META.key.get(&m).to_string() }))
            .into_response()
            .with_status(201))
    }

    async fn edit(&self, key: &str, mut request: Request) -> laravel::Result<Response> {
        let m = self.found(&request, key).await?;
        let Some(update) = self
            .update
            .as_ref()
            .filter(|_| self.may_update(&request, &m))
        else {
            return Err(laravel::abort(403));
        };
        let Some(had) = request
            .header("x-larakit-version")
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
        else {
            return Err(laravel::abort(428));
        };
        self.check_files(&request, Some(&m))?;
        let fields = self.guarded(EDIT, &request);
        let held = |m: &M, roles: &Value| -> Map<String, Value> {
            let own = fields.iter().filter(|f| !f.form.secret());
            own.map(|f| {
                (
                    f.key.into(),
                    if f.roles { roles.clone() } else { f.value(m) },
                )
            })
            .collect()
        };
        let before = held(&m, &self.roles_of(&m).await?);
        let keys = fields.iter().map(|f| f.key).collect();
        let all = self.fields.iter().map(|f| f.key).collect();
        guard(&mut request, keys, before.clone(), all)?;
        let sent = self.sent_roles(&request)?;
        // The rules are asked again inside the lock, with a copy, as the update takes the request.
        let (request, visitor) = twice(request);
        // Validation reads the body, so it must not run while the row is locked.
        let write = update(request).await?;
        let connection = connection::<M>()?;
        let kept = self.kept();
        // The lock keeps other writers out between the check and the write.
        connection
            .transaction(async |tx| {
                lock_sqlite::<M>(tx).await?;
                let m = self.find(&visitor, key, true).await?;
                if !(self.can_view_record)(&visitor, &m) {
                    return Err(laravel::abort(404));
                }
                if !self.may_update(&visitor, &m) {
                    return Err(laravel::abort(403));
                }
                let roles = self.roles_of(&m).await?;
                let (now, values) = self.state(&visitor, &m, &roles);
                // The kept values are written back, so they must still be the same.
                if now != had || held(&m, &roles) != before {
                    let body = json!({ "message": crate::words::say(&visitor, "server.changed"), "version": now, "values": values });
                    return Ok(Json(body).into_response().with_status(409));
                }
                let had = upload::stored(&kept, &m);
                let m = write(m).await?;
                if let Some((key, sent)) = &sent {
                    let user = M::META.key.get(&m).to_string();
                    crate::rolesfield::save(&visitor, key, &user, sent).await?;
                }
                // Files the record let go of are deleted once the change is saved.
                upload::let_go(had, upload::stored(&kept, &m)).await?;
                Ok(Json(json!({ "id": M::META.key.get(&m).to_string() })).into_response())
            })
            .await
    }
}

fn pairs(request: &Request) -> impl Iterator<Item = (String, String)> {
    let query = request.uri().query().unwrap_or("").to_owned();
    let pairs: Vec<_> = form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    pairs.into_iter()
}

/// Every value of a name. It may come many times, which a query struct can't say.
pub(crate) fn all(request: &Request, name: &str) -> Vec<String> {
    pairs(request)
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value)
        .collect()
}

/// Reads a text as a key. One that can't be read matches no record.
fn key_of<M: Model>(text: &str) -> Option<M::Key> {
    serde_json::from_value(json!(text))
        .or_else(|_| serde_json::from_str(text))
        .ok()
}

/// Gives the choices that a select asks for.
async fn answer(remote: &Remote, request: &Request) -> laravel::Result<Value> {
    let values = all(request, "value");
    if values.len() > ASKED {
        return Err(InvalidInput::new()
            .with("value", crate::words::say(request, "server.tooManyValues"))
            .into());
    }
    let asked = !values.is_empty();
    let mut list = if asked {
        (remote.find)(values).await?
    } else {
        let text = all(request, "search")
            .into_iter()
            .next()
            .unwrap_or_default();
        (remote.search)(text.trim().to_owned()).await?
    };
    let more = !asked && list.len() > SHOWN;
    if more {
        list.truncate(SHOWN);
    }
    let options: Vec<Value> = list.iter().map(Choice::define).collect();
    Ok(json!({ "options": options, "more": more }))
}

/// SQLite has no row locks. A write that changes nothing takes its only lock now.
async fn lock_sqlite<M: Model>(tx: &mut db::AnyTransaction<'_>) -> laravel::Result<()> {
    if tx.driver() == Driver::Sqlite {
        let key = M::META.key.name();
        let sql = format!(
            "update \"{}\" set \"{key}\" = \"{key}\" where 1 = 0",
            M::META.table
        );
        tx.query(db::sqlx::AssertSqlSafe(sql)).statement().await?;
    }
    Ok(())
}

#[laravel::input]
#[validate(anyone)]
struct Chosen {
    ids: Option<Vec<String>>,
    /// Every record that the search and filters of the address find.
    all: Option<bool>,
}

fn connection<M: Model>() -> laravel::Result<db::AnyConnection> {
    Ok(match M::META.connection {
        Some(name) => db::connection(name)?,
        None => db::default_connection()?,
    })
}

#[laravel::query]
struct List {
    sort: Option<String>,
}

/// A resource in a panel.
pub trait Screen: Send + Sync + 'static {
    fn name(&self) -> &'static str;
    fn check(&self) -> Result<(), String>;
    /// Where each component type is used, such as `("column", "stars/stars")`.
    fn types(&self) -> Vec<(&'static str, &'static str)>;
    /// The names of the icons that the screen uses.
    fn icons(&self) -> Vec<&'static str>;
    fn define(&self, request: &Request) -> Value;
    /// Whether the form has a roles field, which needs the Roles screen.
    fn roles_field(&self) -> bool {
        false
    }
    /// Whether the visitor may see the screen at all.
    fn visible(&self, request: &Request) -> bool;
    /// Gives the screen the panel's permission check.
    fn bind(&self, gate: Gate);
    /// What the screen lets people do.
    fn permissions(&self) -> Vec<Permission>;
    fn routes(self: Arc<Self>, route: &mut Router, prefix: &str);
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

/// Counts what the menu shows next to a screen.
type Count = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<u64>> + Send>> + Send + Sync,
>;

/// How many records of a screen the panel's search shows.
const FOUND: u64 = 5;

impl<M: Model> Screen for Resource<M> {
    fn name(&self) -> &'static str {
        self.name
    }

    fn check(&self) -> Result<(), String> {
        let _ = self.kept.set(self.kept());
        self.check_pages()?;
        for c in &self.columns {
            c.check()?;
        }
        for f in &self.fields {
            f.choosing.check(f.key, f.kind)?;
        }
        self.check_form()?;
        if self.viewable && self.fields.is_empty() {
            return Err(format!(
                "larakit: {} is viewable, so it needs a form",
                self.name
            ));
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
        for (i, a) in self.bulk.iter().enumerate() {
            if a.name.is_empty() || self.bulk[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "larakit: bulk action {:?} of {} needs a unique name",
                    a.name, self.name
                ));
            }
            looks("bulk action", a.name, a.color, a.icon_only, a.icon)?;
        }
        for a in &self.actions {
            looks("action", a.name, a.color, a.icon_only, a.icon)?;
        }
        for a in &self.headers {
            looks("header action", a.name, a.color, a.icon_only, a.icon)?;
        }
        for (key, b) in &self.buttons {
            let name = if *key == "viewButton" { "view" } else { "edit" };
            if !b.color.is_empty() && !TONES.contains(&b.color) {
                return Err(format!(
                    "larakit: the {name} button has no color {:?}",
                    b.color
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
        for (i, a) in self.actions.iter().enumerate() {
            if a.name.is_empty() || self.actions[..i].iter().any(|b| b.name == a.name) {
                return Err(format!(
                    "larakit: action {:?} of {} needs a unique name",
                    a.name, self.name
                ));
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
        }
        Ok(())
    }

    fn roles_field(&self) -> bool {
        self.fields.iter().any(|f| f.roles)
    }

    fn types(&self) -> Vec<(&'static str, &'static str)> {
        let columns = self.columns.iter().map(|c| ("column", c.kind));
        columns
            .chain(self.fields.iter().flat_map(|f| {
                let new = f.choosing.creating.iter().flat_map(|c| c.fields.iter());
                std::iter::once(f.kind)
                    .chain(new.map(|f| f.kind))
                    .map(|kind| ("field", kind))
            }))
            .chain(
                self.actions
                    .iter()
                    .flat_map(|a| a.form.iter().flat_map(|f| f.1.iter()))
                    .map(|k| ("field", *k)),
            )
            .chain(
                self.headers
                    .iter()
                    .flat_map(|a| a.form.iter().flat_map(|f| f.1.iter()))
                    .map(|k| ("field", *k)),
            )
            .chain(self.record_pages.iter().flat_map(|p| p.types()))
            .collect()
    }

    fn icons(&self) -> Vec<&'static str> {
        let actions = self.actions.iter().map(|a| a.icon);
        let bulk = self.bulk.iter().map(|a| a.icon);
        let headers = self.headers.iter().map(|a| a.icon);
        actions
            .chain(bulk)
            .chain(headers)
            .chain(self.buttons.iter().map(|(_, b)| b.icon))
            .chain([self.icon])
            .chain(self.record_pages.iter().flat_map(|p| p.icons()))
            .collect()
    }

    fn badge<'a>(
        &'a self,
        request: &'a Request,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<u64>> + Send + 'a>> {
        Box::pin(async move {
            match &self.count {
                Some(count) if self.visible(request) => count().await,
                _ => Ok(0),
            }
        })
    }

    fn lookup<'a>(
        &'a self,
        request: &'a Request,
        text: &'a str,
    ) -> std::pin::Pin<Box<dyn Future<Output = laravel::Result<Option<Value>>> + Send + 'a>> {
        Box::pin(async move {
            if !self.global || !self.visible(request) {
                return Ok(None);
            }
            let searched: Vec<&Column<M>> =
                self.columns.iter().filter(|c| c.search.is_some()).collect();
            let found = searched.iter().filter_map(|c| c.search.as_ref());
            let items = (self.query)(request)
                .filter(db::any(found.map(|s| s(text))))
                .order_by(M::META.key.desc())
                .limit(FOUND)
                .get()
                .await?;
            let results: Vec<Value> = items
                .iter()
                .filter(|m| (self.can_view_record)(request, m))
                .map(|m| {
                    let shown = cells(&self.columns, m);
                    let mut said: Vec<String> = searched
                        .iter()
                        .filter_map(|c| match &shown[c.key] {
                            Value::Null => None,
                            Value::String(s) if s.is_empty() => None,
                            Value::String(s) => Some(s.clone()),
                            other => Some(other.to_string()),
                        })
                        .collect();
                    let key = M::META.key.get(m).to_string();
                    if said.is_empty() {
                        said.push(format!("#{key}"));
                    }
                    let title = said.remove(0);
                    json!({ "id": key, "title": title, "details": said })
                })
                .collect();
            Ok(Some(
                json!({ "screen": self.name, "label": self.label, "results": results }),
            ))
        })
    }

    fn define(&self, request: &Request) -> Value {
        let mut v = json!({
            "name": self.name,
            "label": self.label,
            "icon": self.icon,
            "group": self.group,
            "canCreate": self.may_create(request),
            "view": self.viewable,
            "columns": self.columns.iter().map(|c| {
                let mut v = c.define();
                v["sortable"] = c.sort.is_some().into();
                v["searchable"] = c.search.is_some().into();
                v
            }).collect::<Vec<_>>(),
            "fields": self.fields.iter().filter(|f| !f.form.nowhere(request)).map(|f| f.define(request)).collect::<Vec<_>>(),
            "form": self.define_form(),
            "actions": self.actions.iter().map(|a| define_action(a, request)).collect::<Vec<_>>(),
            "headerActions": self.headers.iter()
                .filter(|a| self.allows(request, &format!("action.{}", a.name)) && a.allowed(request, &()))
                .map(|a| define_action(a, request)).collect::<Vec<_>>(),
            "bulk": self.bulk.iter().map(|a| {
                let mut v = json!({ "name": a.name, "label": crate::words::word(request, a.label), "confirm": crate::words::word(request, a.confirm), "danger": a.danger, "icon": a.icon });
                if !a.color.is_empty() {
                    v["color"] = a.color.into();
                }
                if a.icon_only {
                    v["iconOnly"] = true.into();
                }
                v
            }).collect::<Vec<_>>(),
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
            "table": self.table,
        });
        if self.global {
            v["globalSearch"] = true.into();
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
        self.bind_pages(gate.clone());
        let _ = self.gate.set(gate);
    }

    fn permissions(&self) -> Vec<Permission> {
        let group = self.label;
        let mut list = vec![Permission::new(
            format!("{}.view", self.name),
            "View",
            group,
        )];
        if self.create.is_some() {
            list.push(Permission::new(
                format!("{}.create", self.name),
                "Create",
                group,
            ));
            list.push(Permission::new(
                format!("{}.update", self.name),
                "Update",
                group,
            ));
        }
        let headers = self.headers.iter().map(|a| (a.name, a.label));
        for (name, label) in self
            .actions
            .iter()
            .map(|a| (a.name, a.label))
            .chain(headers)
        {
            list.push(Permission::new(
                format!("{}.action.{}", self.name, name),
                label,
                group,
            ));
        }
        for a in &self.bulk {
            let name = format!("{}.{}", self.name, self.bulk_permission(a.name));
            if !list.iter().any(|p| p.name == name) {
                list.push(Permission::new(name, a.label, group));
            }
        }
        for p in self.record_pages.iter() {
            list.extend(p.permissions_as(format!("{}.page.{}", self.name, p.name), group, p.label));
        }
        list
    }

    fn routes(self: Arc<Self>, route: &mut Router, prefix: &str) {
        let base = format!("{prefix}/api/{}", self.name);
        if !self.record_pages.is_empty() {
            self.route_pages(route, &base);
        }
        let s = self.clone();
        route.get(&base, move |request: Request| {
            let s = s.clone();
            async move {
                s.seen(&request)?;
                s.index(&request).await.map(Json)
            }
        });
        let s = self.clone();
        route.get(
            &format!("{base}/filters/{{filter}}"),
            move |Params(filter): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    s.filter_choices(&filter, &request).await.map(Json)
                }
            },
        );
        let s = self.clone();
        route.post(
            &format!("{base}/bulk/{{action}}"),
            move |Params(action): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    s.run_bulk(&action, request).await.map(Json)
                }
            },
        );
        let s = self.clone();
        route.post(
            &format!("{base}/actions/{{action}}"),
            move |Params(action): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    let exists = s.headers.iter().any(|a| a.name == action);
                    if exists && !s.allows(&request, &format!("action.{action}")) {
                        return Err(laravel::abort(403));
                    }
                    let words = crate::words::of(&request);
                    execute(&s.headers, &action, request, ())
                        .await
                        .map(|message| Json(json!({ "message": words.word(&message) })))
                }
            },
        );
        let s = self.clone();
        route.get(
            &format!("{base}/options/{{field}}"),
            move |Params(field): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    s.choose(&field, &request).await.map(Json)
                }
            },
        );
        let s = self.clone();
        route.post(
            &format!("{base}/options/{{field}}"),
            move |Params(field): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    s.add_choice(&field, request).await
                }
            },
        );
        let s = self.clone();
        route.post(
            &format!("{base}/uploads/{{field}}"),
            move |Params(field): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    s.upload(&field, request).await
                }
            },
        );
        let s = self.clone();
        route.get(
            &format!("{base}/files/{{field}}"),
            move |Params(field): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    s.file(&field, &request).await
                }
            },
        );
        let s = self.clone();
        route.post(&base, move |request: Request| {
            let s = s.clone();
            async move {
                s.seen(&request)?;
                s.store(request).await
            }
        });
        let s = self.clone();
        route.get(
            &format!("{base}/{{id}}"),
            move |Params(id): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    s.show(&request, &id).await.map(Json)
                }
            },
        );
        let s = self.clone();
        route.put(
            &format!("{base}/{{id}}"),
            move |Params(id): Params<String>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    s.edit(&id, request).await
                }
            },
        );
        let s = self;
        route.post(
            &format!("{base}/{{id}}/actions/{{action}}"),
            move |Params((id, action)): Params<(String, String)>, request: Request| {
                let s = s.clone();
                async move {
                    s.seen(&request)?;
                    let model = s.found(&request, &id).await?;
                    let exists = s.actions.iter().any(|a| a.name == action);
                    if exists && !s.allows(&request, &format!("action.{action}")) {
                        return Err(laravel::abort(403));
                    }
                    let words = crate::words::of(&request);
                    execute(&s.actions, &action, request, model)
                        .await
                        .map(|message| Json(json!({ "message": words.word(&message) })))
                }
            },
        );
    }
}
