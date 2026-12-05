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
pub fn file_upload<M, V: Into<Value>>(
    key: &'static str,
    label: &'static str,
    read: impl Fn(&M) -> V + Send + Sync + 'static,
) -> Field<M> {
    Field {
        roles: false,
        file: Some(FileSettings {
            accept: Vec::new(),
            max_size: 10240,
            image: false,
            disk: None,
            dir: None,
            keep: false,
        }),
        ..field("file", key, label, read)
    }
}

impl<M> Field<M> {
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
                let json = request
                    .header("content-type")
                    .and_then(|t| t.split(';').next())
                    .is_some_and(|t| {
                        let t = t.trim().to_ascii_lowercase();
                        t == "application/json" || t.ends_with("+json")
                    });
                if !json {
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
        let file = request.validate::<Upload>().await?.file;
        if file.size() > set.max_size * 1024 {
            let text = crate::words::say_with(
                &request,
                "server.fileTooBig",
                &[("size", set.max_size.to_string())],
            );
            return Err(invalid("file", &text));
        }
        let (kind, extension) = (
            file.content_type().unwrap_or(""),
            file.extension().unwrap_or(""),
        );
        let exactly = set.accept.iter().any(|k| k.eq_ignore_ascii_case(kind));
        if !set.accept.is_empty() && !accepts(&set.accept, kind, extension)
            || active(kind) && !exactly
        {
            return Err(invalid(
                "file",
                &crate::words::say(&request, "server.fileKind"),
            ));
        }
        let pending = file.store(self.dir_of(set));
        let stored = match set.disk {
            Some(disk) => pending.disk(disk).await?,
            None => pending.await?,
        };
        if let Ok(session) = request.session() {
            let mut list = uploaded(&request);
            list.push(stored.clone());
            let skip = list.len().saturating_sub(KEPT);
            session.put(UPLOADS, &list[skip..]);
        }
        let body = json!({ "value": stored, "name": file.client_name(), "size": file.size() });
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
        let disk = match set.disk {
            Some(name) => storage::disk(name)?,
            None => storage::default_disk()?,
        };
        let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let picture = ["png", "jpg", "jpeg", "gif", "webp"].contains(&extension.as_str());
        let response = match picture {
            true => disk
                .response(&path)?
                .into_response()
                .with_header("cache-control", "private, max-age=3600"),
            false => disk.download(&path)?.into_response(),
        };
        Ok(response
            .with_header("content-security-policy", POLICY)
            .with_header("x-content-type-options", "nosniff"))
    }
}
