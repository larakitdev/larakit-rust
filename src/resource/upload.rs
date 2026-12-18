//! File fields: uploads before the form is saved, and the files a record has.

use laravel::http::{IntoResponse, Json, Request, Response, UploadedFile};
use laravel::model::Model;
use laravel::storage;
use laravel::validation::InvalidInput;
use serde_json::{Map, Value, json};

use super::{Field, Resource, all, field};
use crate::form::{CREATE, EDIT};

/// Where the session keeps the paths that this visitor uploaded, so that a form can only point
/// at those or at files the record already has.
const UPLOADS: &str = "larakit.uploads";
const KEPT: usize = 50;
const POLICY: &str = "sandbox; default-src 'none'";

/// How a file field works. The UI reads it as `file`.
#[derive(Clone)]
pub(crate) struct FileSettings {
    accept: Vec<&'static str>,
    max_size: u64,
    image: bool,
    disk: Option<&'static str>,
    dir: Option<&'static str>,
    keep: bool,
}

/// Where a record keeps the files of one field, to delete the ones it lets go of.
pub(crate) struct Kept<M> {
    disk: Option<&'static str>,
    dir: String,
    read: super::Read<M>,
}

/// The files of a record's fields, as (disk, path), that Larakit may delete: only those in the
/// field's own folder.
pub(crate) fn stored<M>(kept: &[Kept<M>], m: &M) -> Vec<(Option<&'static str>, String)> {
    let mut list = Vec::new();
    for k in kept {
        for path in paths(&(k.read)(m)) {
            if path.starts_with(&k.dir) && !path.contains("..") {
                list.push((k.disk, path));
            }
        }
    }
    list
}

/// Deletes the files a record held and holds no more, once the transaction commits. A file
/// that can't be deleted stays: the change itself is saved.
pub(crate) async fn let_go(
    had: Vec<(Option<&'static str>, String)>,
    now: Vec<(Option<&'static str>, String)>,
) -> laravel::Result<()> {
    let gone: Vec<_> = had.into_iter().filter(|h| !now.contains(h)).collect();
    if gone.is_empty() {
        return Ok(());
    }
    laravel::db::after_commit(move || async move {
        for (disk, path) in gone {
            let disk = match disk {
                Some(name) => storage::disk(name),
                None => storage::default_disk(),
            };
            if let Ok(disk) = disk {
                let _ = disk.delete(&path).await;
            }
        }
        Ok(())
    })
    .await
}

/// Uploads a file to a storage disk. The model keeps its path, or a list of paths with
/// [`Field::multiple`]. Files are stored under random names in the screen's name, or in
/// [`Field::directory`], on the default disk or [`Field::disk`].
///
/// Deprecated from 0.6.0 and gone in 0.7.0: use [`FileUpload`](crate::FileUpload).
pub fn file_upload<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    field("file", key, label, read).with_files()
}

impl<M> Field<M> {
    /// Gives a field of the kind `file` the settings of an upload.
    pub(crate) fn with_files(mut self) -> Self {
        self.file = Some(FileSettings {
            accept: Vec::new(),
            max_size: 10240,
            image: false,
            disk: None,
            dir: None,
            keep: false,
        });
        self
    }

    fn files(mut self, change: impl FnOnce(&mut FileSettings)) -> Self {
        match self.file.as_mut() {
            Some(s) => change(s),
            None => panic!("larakit: field {} is not a file_upload", self.key),
        }
        self
    }

    /// Where the files go, such as `"avatars"`.
    pub fn directory(self, dir: &'static str) -> Self {
        self.files(|s| s.dir = Some(dir.trim_matches('/')))
    }

    /// Keeps the old file when the record gets a new one or is deleted. By default Larakit
    /// deletes it, once the change is saved.
    pub fn keep_files(self) -> Self {
        self.files(|s| s.keep = true)
    }

    /// The storage disk of the files, such as `"public"`. The default disk is the default.
    pub fn disk(self, name: &'static str) -> Self {
        self.files(|s| s.disk = Some(name))
    }

    /// Limits the files to kinds, detected from their contents: `"pdf"`, `"application/pdf"` or
    /// `"image/*"`.
    pub fn accept(self, kinds: impl IntoIterator<Item = &'static str>) -> Self {
        self.files(|s| s.accept.extend(kinds))
    }

    /// Accepts JPEG, PNG, GIF and WebP pictures, and shows them.
    pub fn image(self) -> Self {
        self.files(|s| {
            s.image = true;
            s.accept = vec!["image/jpeg", "image/png", "image/gif", "image/webp"];
        })
    }

    /// The largest file in kilobytes. The default is 10240, 10 MB.
    pub fn max_size(self, kb: u64) -> Self {
        self.files(|s| s.max_size = kb)
    }

    pub(crate) fn define_file(&self, v: &mut Value) -> bool {
        let Some(s) = &self.file else {
            return false;
        };
        let mut file = json!({ "maxSize": s.max_size });
        if !s.accept.is_empty() {
            file["accept"] = json!(s.accept);
        }
        if self.choosing.multiple {
            file["multiple"] = json!(true);
        }
        if self.choosing.max_items > 0 {
            file["maxFiles"] = json!(self.choosing.max_items);
        }
        if s.image {
            file["image"] = json!(true);
        }
        v["file"] = file;
        true
    }
}

impl<M: Model> Resource<M> {
    /// Whether a file is the visitor's to see: one they uploaded and may use in a form, or one
    /// that a record they may see has in a field they see.
    async fn may_fetch(&self, f: &Field<M>, path: &str, request: &Request) -> bool {
        let open = f.form.open(CREATE, request) || f.form.open(EDIT, request);
        if open && uploaded(request).iter().any(|p| p == path) {
            return true;
        }
        let Some(record) = all(request, "record").into_iter().next() else {
            return false;
        };
        if !f.form.seen(EDIT, request) {
            return false;
        }
        match self.found(request, &record).await {
            Ok(m) => paths(&f.value(&m)).iter().any(|p| p == path),
            Err(_) => false,
        }
    }
}

/// Reads the value of a file field as a list.
fn paths(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) if !s.is_empty() => vec![s.clone()],
        Value::Array(list) => list
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

fn uploaded(request: &Request) -> Vec<String> {
    request
        .session()
        .ok()
        .and_then(|s| s.get::<Vec<String>>(UPLOADS))
        .unwrap_or_default()
}

fn invalid(key: &str, text: &str) -> laravel::Error {
    InvalidInput::new().with(key, text).into()
}

/// The kinds of file that a browser runs, such as a page or an SVG with a script. They are
/// taken only when the field names that kind exactly, never through "image/*".
fn active(kind: &str) -> bool {
    matches!(
        kind.to_ascii_lowercase().as_str(),
        "text/html"
            | "image/svg+xml"
            | "application/xhtml+xml"
            | "text/xml"
            | "application/xml"
            | "text/javascript"
            | "application/javascript"
    )
}

/// The kind and extension of a file, from its contents. Plain text has no signature in its bytes, so a file the
/// framework can't name is looked at here: UTF-8 with no NUL byte is text, the same kinds the Go package detects.
fn detect(file: &UploadedFile) -> (String, String) {
    if let (Some(kind), Some(extension)) = (file.content_type(), file.extension()) {
        return (kind.to_owned(), extension.to_owned());
    }
    let bytes = std::fs::read(file.path()).unwrap_or_default();
    let (kind, extension) = text_kind(&bytes, file.client_extension().unwrap_or(""));
    (kind.to_owned(), extension.to_owned())
}

/// What a file of text is: JSON when it parses as an object or array, CSV or TSV when it is named so, otherwise
/// `text/plain`. Anything that isn't text is nothing.
fn text_kind(bytes: &[u8], named: &str) -> (&'static str, &'static str) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return ("", "");
    };
    if text.trim().is_empty() || text.contains('\0') {
        return ("", "");
    }
    let start = text.trim_start();
    // Markup is a kind a browser runs: named so, it is taken only by a field that names it exactly.
    if start.starts_with('<') {
        let lower = start.to_ascii_lowercase();
        return if lower.contains("<svg") {
            ("image/svg+xml", "svg")
        } else if lower.starts_with("<?xml") && !lower.contains("<html") {
            ("text/xml", "xml")
        } else {
            ("text/html", "html")
        };
    }
    if (start.starts_with('{') || start.starts_with('['))
        && serde_json::from_str::<Value>(text).is_ok()
    {
        return ("application/json", "json");
    }
    match named.to_ascii_lowercase().as_str() {
        "csv" => ("text/csv", "csv"),
        "tsv" => ("text/tab-separated-values", "tsv"),
        _ => ("text/plain", "txt"),
    }
}

fn accepts(kinds: &[&str], detected: &str, extension: &str) -> bool {
    kinds.iter().any(|want| {
        if let Some(family) = want.strip_suffix("/*") {
            return detected.starts_with(&format!("{family}/"));
        }
        if want.contains('/') {
            return want.eq_ignore_ascii_case(detected);
        }
        let want = want.trim_start_matches('.').to_ascii_lowercase();
        want == extension
            || want == "jpeg" && extension == "jpg"
            || want == "jpg" && extension == "jpeg"
    })
}

#[derive(serde::Deserialize, laravel::validation::Validate)]
#[validate(anyone)]
struct Upload {
    #[validate(required)]
    file: UploadedFile,
}

impl<M: Model> Resource<M> {
    fn dir_of(&self, s: &FileSettings) -> &'static str {
        s.dir.unwrap_or(self.name)
    }

    /// The file fields whose old files are deleted.
    pub(crate) fn kept(&self) -> Vec<Kept<M>> {
        let files = self
            .fields
            .iter()
            .filter_map(|f| Some((f, f.file.as_ref()?)));
        files
            .filter(|(_, s)| !s.keep)
            .map(|(f, s)| Kept {
                disk: s.disk,
                dir: format!("{}/", self.dir_of(s)),
                read: f.read.clone(),
            })
            .collect()
    }

    /// Refuses a form that points at a file that this visitor did not upload and the record does
    /// not have, so nobody can attach somebody else's file by its path.
    pub(crate) fn check_files(&self, request: &Request, had: Option<&M>) -> laravel::Result<()> {
        let mut sent: Option<Map<String, Value>> = None;
        for f in self.fields.iter().filter(|f| f.file.is_some()) {
            if sent.is_none() {
                if !crate::form::is_json(request) {
                    return Err(laravel::abort(415));
                }
                let body = request.content().map(|b| b.as_ref()).unwrap_or_default();
                sent = Some(serde_json::from_slice(body).unwrap_or_default());
            }
            let value = sent
                .as_ref()
                .and_then(|m| m.get(f.key))
                .unwrap_or(&Value::Null);
            if !matches!(value, Value::Null | Value::String(_) | Value::Array(_)) {
                return Err(invalid(
                    f.key,
                    &crate::words::say(request, "server.notFile"),
                ));
            }
            let list = paths(value);
            let max = f.choosing.max_items;
            if !f.choosing.multiple && list.len() > 1 || max > 0 && list.len() > max {
                return Err(invalid(
                    f.key,
                    &crate::words::say(request, "server.tooManyFiles"),
                ));
            }
            let had = had.map(|m| paths(&f.value(m))).unwrap_or_default();
            let mine = uploaded(request);
            if list.iter().any(|p| !had.contains(p) && !mine.contains(p)) {
                return Err(invalid(
                    f.key,
                    &crate::words::say(request, "server.uploadAgain"),
                ));
            }
        }
        Ok(())
    }

    /// Stores a file for a form that is not saved yet.
    pub(crate) async fn upload(&self, name: &str, request: Request) -> laravel::Result<Response> {
        let open = |f: &&Field<M>| f.form.open(CREATE, &request) || f.form.open(EDIT, &request);
        let Some(f) = self
            .fields
            .iter()
            .find(|f| f.key == name && f.file.is_some())
            .filter(open)
        else {
            return Err(laravel::abort(404));
        };
        let set = f.file.as_ref().expect("a file field");
        let writes =
            self.may_create(&request) || self.update.is_some() && self.allows(&request, "update");
        if !writes {
            return Err(laravel::abort(403));
        }
        let body = store_file(&request, set, self.dir_of(set)).await?;
        let stored = body["value"].as_str().unwrap_or_default().to_owned();
        if let Ok(session) = request.session() {
            let mut list = uploaded(&request);
            list.push(stored);
            let skip = list.len().saturating_sub(KEPT);
            session.put(UPLOADS, &list[skip..]);
        }
        Ok(Json(body).into_response().with_status(201))
    }

    /// Sends a stored file of a record the visitor may see, or one they uploaded themselves.
    /// Only pictures are shown in the browser; everything else is downloaded, so an uploaded
    /// page can't run on the panel's site.
    pub(crate) async fn file(&self, name: &str, request: &Request) -> laravel::Result<Response> {
        let Some(f) = self
            .fields
            .iter()
            .find(|f| f.key == name && f.file.is_some())
        else {
            return Err(laravel::abort(404));
        };
        let set = f.file.as_ref().expect("a file field");
        let path = all(request, "path").into_iter().next().unwrap_or_default();
        let inside = path
            .strip_prefix(self.dir_of(set))
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|rest| !rest.is_empty());
        let clean = !path.contains("..") && !path.contains("//") && !path.contains('\\');
        if !inside || !clean || !self.may_fetch(f, &path, request).await {
            return Err(laravel::abort(404));
        }
        send_file(set, &path)
    }
}

/// Checks the request's file against a file field's size and kinds and stores it in `dir`:
/// `{value, name, size}`.
async fn store_file(request: &Request, set: &FileSettings, dir: &str) -> laravel::Result<Value> {
    let file = request.validate::<Upload>().await?.file;
    if file.size() > set.max_size * 1024 {
        let text = crate::words::say_with(
            request,
            "server.fileTooBig",
            &[("size", set.max_size.to_string())],
        );
        return Err(invalid("file", &text));
    }
    let (kind, extension) = detect(&file);
    let (kind, extension) = (kind.as_str(), extension.as_str());
    let exactly = set.accept.iter().any(|k| k.eq_ignore_ascii_case(kind));
    if !set.accept.is_empty() && !accepts(&set.accept, kind, extension) || active(kind) && !exactly
    {
        return Err(invalid(
            "file",
            &crate::words::say(request, "server.fileKind"),
        ));
    }
    let pending = file.store(dir);
    let stored = match set.disk {
        Some(disk) => pending.disk(disk).await?,
        None => pending.await?,
    };
    Ok(json!({ "value": stored, "name": file.client_name(), "size": file.size() }))
}

/// Sends a stored file. Only pictures are shown in the browser; everything else is downloaded,
/// so an uploaded page can't run on the panel's site.
fn send_file(set: &FileSettings, path: &str) -> laravel::Result<Response> {
    let disk = match set.disk {
        Some(name) => storage::disk(name)?,
        None => storage::default_disk()?,
    };
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let picture = ["png", "jpg", "jpeg", "gif", "webp"].contains(&extension.as_str());
    let response = match picture {
        true => disk
            .response(path)?
            .into_response()
            .with_header("cache-control", "private, max-age=3600"),
        false => disk.download(path)?.into_response(),
    };
    Ok(response
        .with_header("content-security-policy", POLICY)
        .with_header("x-content-type-options", "nosniff"))
}

/// Where the session keeps the files that this visitor uploaded for the forms of actions. Each
/// one is kept with the action's address and the field, so a form only takes back a file uploaded
/// for that very field of that very action: through its address, with that field's kinds and
/// size checked.
const ACTION_UPLOADS: &str = "larakit.actionUploads";

/// An action's address is where it runs, such as `/admin/api/orders/7/actions/ship`. The files of
/// its form go to that address followed by `/uploads/{field}`, and are read back from
/// `/files/{field}?path=`.
fn action_address(request: &Request) -> String {
    let at = request.uri().path();
    let field = request
        .current_route()
        .and_then(|route| route.param("field"))
        .unwrap_or_default();
    if !field.is_empty() {
        for end in ["/uploads/", "/files/"] {
            if let Some(rest) = at.strip_suffix(&format!("{end}{field}")) {
                return rest.to_owned();
            }
        }
    }
    at.to_owned()
}

/// How a file is remembered: the action's address, the field and the stored path.
fn action_upload(address: &str, field: &str, path: &str) -> String {
    serde_json::to_string(&[address, field, path]).unwrap_or_default()
}

fn action_uploaded(request: &Request) -> Vec<String> {
    request
        .session()
        .ok()
        .and_then(|s| s.get::<Vec<String>>(ACTION_UPLOADS))
        .unwrap_or_default()
}

/// The field of an action's form that the address names, at `uploads/{field}` or `files/{field}`.
pub(crate) fn action_field(request: &Request) -> Option<String> {
    request
        .current_route()
        .and_then(|route| route.param("field"))
        .map(str::to_owned)
}

/// Answers the upload and the file addresses of an action's form, once the action is known to be
/// one the visitor may run: `POST` stores a file for a field of its form, `GET` sends one back
/// that this visitor uploaded for it.
pub(crate) async fn action_files(
    action: &str,
    fields: &[Field<()>],
    field: &str,
    request: &Request,
) -> laravel::Result<Response> {
    let Some((f, set)) = fields
        .iter()
        .find(|f| f.key == field)
        .and_then(|f| Some((f, f.file.as_ref()?)))
    else {
        return Err(laravel::abort(404));
    };
    let address = action_address(request);
    if request.method() == laravel::http::Method::GET {
        let path = all(request, "path").into_iter().next().unwrap_or_default();
        let clean = !path.is_empty()
            && !path.contains("..")
            && !path.contains("//")
            && !path.contains('\\')
            && !path.starts_with('/');
        let mine = action_uploaded(request).contains(&action_upload(&address, f.key, &path));
        if !clean || !mine {
            return Err(laravel::abort(404));
        }
        return send_file(set, &path);
    }
    let dir = match set.dir {
        Some(dir) => dir.to_owned(),
        None => format!("actions/{action}"),
    };
    let body = store_file(request, set, &dir).await?;
    if let Ok(session) = request.session() {
        let mut list = action_uploaded(request);
        let stored = body["value"].as_str().unwrap_or_default();
        list.push(action_upload(&address, f.key, stored));
        let skip = list.len().saturating_sub(KEPT);
        session.put(ACTION_UPLOADS, &list[skip..]);
    }
    Ok(Json(body).into_response().with_status(201))
}

/// Refuses an action's form whose file fields point at anything but files that this visitor
/// uploaded for those fields of this action. A file forgotten since, such as one of an older
/// session, must be uploaded again.
pub(crate) fn check_action_files(request: &Request, fields: &[Field<()>]) -> laravel::Result<()> {
    let mut sent: Option<Map<String, Value>> = None;
    let address = action_address(request);
    for f in fields.iter().filter(|f| f.file.is_some()) {
        if sent.is_none() {
            if !crate::form::is_json(request) {
                return Err(laravel::abort(415));
            }
            let body = request.content().map(|b| b.as_ref()).unwrap_or_default();
            sent = Some(serde_json::from_slice(body).unwrap_or_default());
        }
        let value = sent
            .as_ref()
            .and_then(|m| m.get(f.key))
            .unwrap_or(&Value::Null);
        let say = |key: &str| invalid(f.key, &crate::words::say(request, key));
        if !matches!(value, Value::Null | Value::String(_) | Value::Array(_)) {
            return Err(say("server.notFile"));
        }
        let list = paths(value);
        let max = f.choosing.max_items;
        if !f.choosing.multiple && list.len() > 1 || max > 0 && list.len() > max {
            return Err(say("server.tooManyFiles"));
        }
        let mine = action_uploaded(request);
        if list
            .iter()
            .any(|p| !mine.contains(&action_upload(&address, f.key, p)))
        {
            return Err(say("server.uploadAgain"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{accepts, text_kind};

    #[test]
    fn text_files_have_a_kind() {
        assert_eq!(text_kind(b"just text", "txt"), ("text/plain", "txt"));
        assert_eq!(text_kind(b"just text", "md"), ("text/plain", "txt"));
        assert_eq!(text_kind(b"a,b\n1,2\n", "CSV"), ("text/csv", "csv"));
        assert_eq!(
            text_kind(b" {\"a\": 1}", "txt"),
            ("application/json", "json")
        );
        assert_eq!(text_kind(b"{not json", "json"), ("text/plain", "txt"));
        assert_eq!(text_kind(b"a\0b", "txt"), ("", ""));
        assert_eq!(text_kind(&[0xff, 0xfe, 0x00], "txt"), ("", ""));
        assert_eq!(text_kind(b"", "txt"), ("", ""));
        // Markup is never plain text.
        assert_eq!(
            text_kind(b"<script>alert(1)</script>", "txt"),
            ("text/html", "html")
        );
        assert_eq!(
            text_kind(b"<?xml version=\"1.0\"?><svg/>", "txt"),
            ("image/svg+xml", "svg")
        );
        assert_eq!(
            text_kind(b"<?xml version=\"1.0\"?><a/>", "txt"),
            ("text/xml", "xml")
        );
        assert!(super::active(text_kind(b"<p>hi</p>", "txt").0));
        // A text file is taken by a field that accepts txt, and not by one for pictures.
        assert!(accepts(&["txt"], "text/plain", "txt"));
        assert!(accepts(&["text/*"], "text/plain", "txt"));
        assert!(!accepts(&["image/*", "png"], "text/plain", "txt"));
    }
}
