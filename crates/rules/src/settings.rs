//! The settings of a post, for the form that edits them and for the service that gets them.

use serde::Serialize;
use serde_json::{Map, Value};
#[cfg(target_arch = "wasm32")]
use tsify::Tsify;

use crate::check::{Checker, Post, is_empty};
use crate::rules::{Check, Setting};

/// A field of the settings, as it is for this post.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(target_arch = "wasm32", derive(Tsify))]
pub struct Field {
    /// The same as in [`crate::Problem::setting`], such as `subreddit.0.value.title`.
    pub path: String,
    /// See [`Setting::label`].
    pub label: &'static str,
    pub check: Check,
    /// The setting means something now. What is not used is not sent.
    pub used: bool,
    pub required: bool,
}

/// The form of Piggy cannot choose these: files from the library of Postiz, and music.
const NOT_OFFERED: [&str; 7] = [
    "audio",
    "location",
    "main_image",
    "music",
    "paid_partnership",
    "text_format_preset_id",
    "thumbnail",
];

/// Whether the user can see and change a setting, by its name in the catalog or in the schema of Postiz.
pub fn is_offered(name: &str) -> bool {
    !NOT_OFFERED.contains(&name)
}

/// The settings that the catalog has for this platform. A list has fields for the items that it has now.
pub fn form(post: &Post) -> Vec<Field> {
    let checker = Checker::new(post);
    let fields = checker.fields().into_iter();
    let fields = fields.map(|(setting, field, context)| Field {
        path: field.path,
        label: setting.label,
        check: setting.check,
        used: checker.applies(&setting.used, context),
        required: checker.applies(&setting.required, context),
    });
    fields.collect()
}

/// The settings that the service should get: without the ones that are blank or that mean nothing
/// now. Two posts that differ only in those are the same post.
pub fn clean(post: &Post) -> Value {
    let mut post = post.clone();
    loop {
        let settings = clean_once(&post);
        // A setting can depend on one that is gone now.
        if settings == post.settings {
            return settings;
        }
        post.settings = settings;
    }
}

fn clean_once(post: &Post) -> Value {
    let checker = Checker::new(post);
    let fields = checker.fields().into_iter();
    let known: Vec<Known> = fields
        .map(|(setting, field, context)| Known {
            path: field.path,
            setting,
            used: checker.applies(&setting.used, context),
            required: checker.applies(&setting.required, context),
        })
        .collect();
    let settings = post.settings.as_object();
    let cleaned = settings.map(|settings| clean_object(settings, "", &known));
    Value::Object(cleaned.unwrap_or_default())
}

struct Known {
    path: String,
    setting: &'static Setting,
    used: bool,
    required: bool,
}

fn clean_object(object: &Map<String, Value>, path: &str, known: &[Known]) -> Map<String, Value> {
    let fields = object.iter().filter_map(|(name, value)| {
        let path = join(path, name);
        let known_field = known.iter().find(|field| field.path == path);
        if known_field.is_some_and(|field| !field.used) {
            return None;
        }
        let blank_means_something =
            known_field.is_some_and(|field| field.required && field.setting.can_be_blank());
        let value = clean_value(value, &path, known);
        let blank = is_empty(&value) || value.as_object().is_some_and(Map::is_empty);
        let keep = !blank || (blank_means_something && value.is_string());
        keep.then(|| (name.clone(), value))
    });
    fields.collect()
}

fn clean_value(value: &Value, path: &str, known: &[Known]) -> Value {
    let picked = known
        .iter()
        .any(|field| field.path == path && matches!(field.setting.check, Check::Object([_, ..])));
    match value {
        // It stays as the service gave it.
        _ if picked => value.clone(),
        Value::Object(object) => clean_object(object, path, known).into(),
        // An item that is blank stays, because it is a mistake that the user has to see.
        Value::Array(items) => {
            let items = items.iter().enumerate();
            items
                .map(|(index, item)| clean_value(item, &join(path, &index.to_string()), known))
                .collect()
        }
        _ => value.clone(),
    }
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_owned()
    } else {
        format!("{path}.{name}")
    }
}
