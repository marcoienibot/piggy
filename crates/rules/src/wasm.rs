//! What the browser sees. Input that does not match the types throws an error.

use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;

use crate::{CATALOG, Field, Post, Report, Rules, Service};

#[derive(serde::Serialize, Tsify)]
pub struct Catalog(&'static [Rules]);

#[derive(serde::Serialize, Tsify)]
pub struct Form(Vec<Field>);

#[derive(serde::Serialize, Tsify)]
#[tsify(hashmap_as_object)]
pub struct Settings(#[tsify(type = "Record<string, unknown>")] serde_json::Value);

/// Counts the text of a post and finds everything that is wrong with it.
#[wasm_bindgen]
pub fn check(post: Ts<Post>) -> Result<Ts<Report>, JsError> {
    Ok(crate::check(&post.to_rust()?).into_ts()?)
}

/// The settings that the catalog has for the platform of a post, with what applies to it now.
#[wasm_bindgen]
pub fn form(post: Ts<Post>) -> Result<Ts<Form>, JsError> {
    Ok(Form(crate::form(&post.to_rust()?)).into_ts()?)
}

/// Whether the form has the setting with this name.
#[wasm_bindgen(js_name = isOffered)]
pub fn is_offered(name: &str) -> bool {
    crate::is_offered(name)
}

/// The settings of a post without the ones that are blank or that mean nothing now.
#[wasm_bindgen]
pub fn clean(post: Ts<Post>) -> Result<Ts<Settings>, JsError> {
    Ok(Settings(crate::clean(&post.to_rust()?)).into_ts()?)
}

/// The rules of a platform, by any name that the service uses for it.
#[wasm_bindgen]
pub fn find(service: Ts<Service>, platform: &str) -> Result<Option<Ts<Rules>>, JsError> {
    let rules = crate::find(service.to_rust()?, platform);
    Ok(rules.map(Tsify::into_ts).transpose()?)
}

/// Every platform that Buffer, Postiz and Piggy itself can publish to, with its rules.
#[wasm_bindgen]
pub fn catalog() -> Result<Ts<Catalog>, JsError> {
    Ok(Catalog(CATALOG).into_ts()?)
}
