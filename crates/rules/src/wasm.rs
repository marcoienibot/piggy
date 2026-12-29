//! What the browser sees. Input that does not match the types throws an error.

use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;

use crate::{CATALOG, Post, Report, Rules, Service};

#[derive(serde::Serialize, Tsify)]
pub struct Catalog(&'static [Rules]);

/// Counts the text of a post and finds everything that is wrong with it.
#[wasm_bindgen]
pub fn check(post: Ts<Post>) -> Result<Ts<Report>, JsError> {
    Ok(crate::check(&post.to_rust()?).into_ts()?)
}

/// The rules of a platform, by any name that the service uses for it.
#[wasm_bindgen]
pub fn find(service: Ts<Service>, platform: &str) -> Result<Option<Ts<Rules>>, JsError> {
    let rules = crate::find(service.to_rust()?, platform);
    Ok(rules.map(Tsify::into_ts).transpose()?)
}

/// Every platform that Buffer and Postiz can publish to, with its rules.
#[wasm_bindgen]
pub fn catalog() -> Result<Ts<Catalog>, JsError> {
    Ok(Catalog(CATALOG).into_ts()?)
}
