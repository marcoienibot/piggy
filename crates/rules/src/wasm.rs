//! What the browser sees. Input that does not match the types throws an error.

use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::*;

use crate::{Account, CATALOG, Field, Person, Post, Report, Rules, Service, Written};

#[derive(serde::Serialize, Tsify)]
pub struct Catalog(&'static [Rules]);

#[derive(serde::Serialize, Tsify)]
pub struct Form(Vec<Field>);

#[derive(serde::Deserialize, Tsify)]
pub struct Accounts(Vec<Account>);

#[derive(serde::Serialize, Tsify)]
pub struct Groups(Vec<Vec<usize>>);

#[derive(serde::Serialize, Tsify)]
#[tsify(hashmap_as_object)]
pub struct Settings(#[tsify(type = "Record<string, unknown>")] serde_json::Value);

#[derive(serde::Deserialize, Tsify)]
pub struct People(Vec<Person>);

#[derive(serde::Serialize, Tsify)]
pub struct Network {
    /// Of the texts that the address book has for it.
    id: String,
    /// `undefined` if the catalog does not have it.
    name: Option<&'static str>,
    /// What tags somebody there, for example. `undefined` if a text cannot do that.
    example_tag: Option<&'static str>,
}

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

/// The groups of channels that seem to publish to the same account in different ways, by their places in the list.
#[wasm_bindgen(js_name = sameAccounts)]
pub fn same_accounts(channels: Ts<Accounts>) -> Result<Ts<Groups>, JsError> {
    Ok(Groups(crate::same_accounts(&channels.to_rust()?.0)).into_ts()?)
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

/// Puts what the address book has for a platform in the place of each name in a text.
#[wasm_bindgen(js_name = writeOut)]
pub fn write_out(text: &str, platform: &str, people: Ts<People>) -> Result<Ts<Written>, JsError> {
    Ok(crate::write_out(text, platform, &people.to_rust()?.0).into_ts()?)
}

/// Whether somebody in the address book can be called this.
#[wasm_bindgen(js_name = isName)]
pub fn is_name(text: &str) -> bool {
    crate::is_name(text)
}

/// The network of a platform, which is the same for every service.
#[wasm_bindgen]
pub fn network(platform: &str) -> Result<Ts<Network>, JsError> {
    let id = crate::network(platform);
    let mut known = CATALOG.iter().map(|rules| rules.platform);
    let network = Network {
        id: id.into(),
        name: known.find(|known| known.id == id).map(|known| known.name),
        example_tag: crate::example_tag(id),
    };
    Ok(network.into_ts()?)
}
