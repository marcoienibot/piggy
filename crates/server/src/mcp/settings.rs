//! Which settings an agent can choose: the ones that the user sees in the form.
//!
//! Piggy gives a service the settings as they are, and some of them say what is in a post. So an agent
//! cannot set one that the user would not notice.

use piggy_rules::{Check, Rules, Setting, find, is_offered};
use serde_json::{Map, Value};

use crate::channel::Channel;

/// Returns what the agent should know, if something is wrong. `seen` is what the draft had.
pub fn check(
    channel: &Channel,
    seen: Option<&Map<String, Value>>,
    settings: &Map<String, Value>,
) -> Result<(), String> {
    let known = find(channel.service, &channel.platform).map_or(&[][..], |rules| rules.settings);
    let chosen: Vec<_> = [Some(&channel.defaults), seen]
        .into_iter()
        .flatten()
        .collect();
    for (name, value) in settings {
        let before = chosen.iter().filter_map(|settings| settings.get(name));
        let before: Vec<&Value> = before.collect();
        // It goes away, or it is what the user chose the last time.
        if value.is_null() || before.contains(&value) {
            continue;
        }
        // The same goes for single items, such as one of several communities.
        let mut value = value.clone();
        if let Some(items) = value.as_array_mut() {
            let known: Vec<_> = before.iter().filter_map(|one| one.as_array()).collect();
            items.retain(|item| !known.iter().any(|items| items.contains(item)));
        }
        let value = &value;
        if !is_offered(name) {
            return Err(unknown(name));
        }
        let property = property(channel, name);
        match property.filter(|_| !known.iter().any(|setting| starts_with(setting.path, name))) {
            Some(property) => check_property(name, value, property)?,
            None => check_known(known, name, value)?,
        }
        // Postiz has a list of the tags for some platforms, and agents cannot see it.
        let has_tags = channel
            .tools
            .iter()
            .any(|tool| tool.name.starts_with("tags"));
        check_names(name, value, &chosen, has_tags)?;
    }
    Ok(())
}

/// The rules of a platform, without the settings that agents cannot choose.
pub fn rules_for(channel: &Channel) -> Option<Value> {
    let rules: &Rules = find(channel.service, &channel.platform)?;
    let mut rules = serde_json::to_value(rules).expect("rules can be written as JSON");
    if let Some(settings) = rules["settings"].as_array_mut() {
        settings.retain(|setting| setting["path"].as_str().is_none_or(is_offered));
    }
    Some(rules)
}

/// The schema of Postiz, without the settings that agents cannot choose.
pub fn schema_for(channel: &Channel) -> Option<Value> {
    let mut schema = channel.schema.clone()?;
    if let Some(properties) = schema["properties"].as_object_mut() {
        let known =
            find(channel.service, &channel.platform).map_or(&[][..], |rules| rules.settings);
        properties.retain(|name, property| {
            let is_known = known.iter().any(|setting| starts_with(setting.path, name));
            name != TYPE && is_offered(name) && (is_known || fits(property, &Value::Null).is_some())
        });
        let properties = properties.clone();
        if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
            required.retain(|name| {
                name.as_str()
                    .is_some_and(|name| properties.contains_key(name))
            });
        }
    }
    Some(schema)
}

/// Piggy adds it.
const TYPE: &str = "__type";

/// What Postiz says about a setting.
fn property<'a>(channel: &'a Channel, name: &str) -> Option<&'a Value> {
    let property = channel.schema.as_ref()?.get("properties")?.get(name);
    property.filter(|_| name != TYPE)
}

/// Goes through a value along the paths of the catalog.
fn check_known(known: &[Setting], path: &str, value: &Value) -> Result<(), String> {
    let setting = known.iter().find(|setting| setting.path == path);
    let check = setting.map(|setting| &setting.check);
    if let Some(expected) = check.and_then(|check| check.wrong_type(value)) {
        return Err(format!("The setting `{path}` must be {expected}."));
    }
    let has = |rest: &str| {
        let start = format!("{path}{rest}");
        known.iter().any(|setting| setting.path.starts_with(&start))
    };
    match (check, value) {
        // The user picks it as a whole.
        (Some(Check::Object(names @ [_, ..])), Value::Object(fields)) => {
            let is_strange = |(name, value): &(&String, &Value)| {
                !names.contains(&name.as_str()) || value.is_object() || value.is_array()
            };
            match fields.iter().find(is_strange) {
                Some((name, _)) => Err(unknown(&format!("{path}.{name}"))),
                None => Ok(()),
            }
        }
        (_, Value::Object(fields)) if has(".") => fields
            .iter()
            .try_for_each(|(name, value)| check_known(known, &format!("{path}.{name}"), value)),
        (_, Value::Array(items)) if has("[]") => items
            .iter()
            .try_for_each(|item| check_known(known, &format!("{path}[]"), item)),
        (Some(_), value) if !value.is_object() && !value.is_array() => Ok(()),
        _ => Err(unknown(path)),
    }
}

/// What the form shows of something that the user picked, and what the service goes by.
const NAMES: [(&str, &str); 3] = [("label", "value"), ("name", "id"), ("subreddit", "id")];

/// Refuses a name for something else. The user would not notice it. `chosen` has settings with names that
/// are right. Tags without a list are their own names.
fn check_names(
    path: &str,
    value: &Value,
    chosen: &[&Map<String, Value>],
    has_tags: bool,
) -> Result<(), String> {
    match value {
        Value::Array(items) => items
            .iter()
            .try_for_each(|item| check_names(&format!("{path}[]"), item, chosen, has_tags)),
        Value::Object(fields) => {
            for (name, id) in NAMES {
                let pair = fields.get(name).zip(fields.get(id));
                let is_tag = name == "label";
                let is_new = pair.is_some_and(|(shown, used)| {
                    (shown != used || (is_tag && has_tags))
                        && !chosen
                            .iter()
                            .any(|settings| has_name(settings, (name, shown), (id, used)))
                });
                if is_new {
                    return Err(format!(
                        "Piggy shows the user the `{name}` of `{path}`, and not that it stands for this `{id}`. Take both from `last_settings` or from the draft, or let the user choose it in Piggy.{}",
                        if is_tag && !has_tags {
                            " For a new one, use the same text for both."
                        } else {
                            ""
                        }
                    ));
                }
            }
            fields.iter().try_for_each(|(name, value)| {
                check_names(&format!("{path}.{name}"), value, chosen, has_tags)
            })
        }
        _ => Ok(()),
    }
}

/// Whether both are somewhere in there together.
fn has_name(fields: &Map<String, Value>, name: (&str, &Value), id: (&str, &Value)) -> bool {
    let has = |(field, value): (&str, &Value)| fields.get(field) == Some(value);
    let mut inside = fields.values().flat_map(|value| match value {
        Value::Array(items) => items.iter().collect(),
        value => vec![value],
    });
    (has(name) && has(id))
        || inside.any(|value| {
            value
                .as_object()
                .is_some_and(|fields| has_name(fields, name, id))
        })
}

/// Checks what only Postiz knows.
fn check_property(name: &str, value: &Value, property: &Value) -> Result<(), String> {
    match fits(property, value) {
        Some(true) => Ok(()),
        Some(false) => Err(format!(
            "The setting `{name}` does not fit `settings_schema`. Call get_channel_rules."
        )),
        None => Err(unknown(name)),
    }
}

/// `None` if the form does not show settings of this type.
fn fits(property: &Value, value: &Value) -> Option<bool> {
    let kind = property["type"].as_str().unwrap_or_default();
    Some(match (property["enum"].as_array(), kind) {
        (Some(values), _) => values.contains(value),
        (None, "boolean") => value.is_boolean(),
        (None, "number" | "integer") => value.is_number(),
        (None, "string") => value.is_string(),
        (None, "array") if property["items"]["type"] == "string" => value
            .as_array()
            .is_some_and(|items| items.iter().all(Value::is_string)),
        _ => return None,
    })
}

/// Whether the path is about the setting with this name.
fn starts_with(path: &str, name: &str) -> bool {
    path.strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}

fn unknown(path: &str) -> String {
    format!(
        "Piggy does not show the user a setting `{path}` for this channel, so you cannot choose it. get_channel_rules has all settings."
    )
}

#[cfg(test)]
mod tests {
    use piggy_rules::{CATALOG, Service};
    use serde_json::json;

    use super::*;

    fn channel(service: Service, platform: &str) -> Channel {
        let channel = json!({
            "service": service, "platform": platform, "name": "Acme", "state": "ready",
            "reminders": "never", "default_reminder": false, "tools": [], "defaults": {},
        });
        serde_json::from_value(channel).unwrap()
    }

    fn try_out(channel: &Channel, settings: &Value) -> Result<(), String> {
        check(channel, None, settings.as_object().unwrap())
    }

    #[test]
    fn an_agent_can_choose_what_the_user_sees() {
        use Service::{Buffer, Postiz};
        for (service, platform, settings) in [
            (Buffer, "linkedin", json!({ "firstComment": "Food" })),
            (
                Buffer,
                "instagram",
                json!({ "type": "reel", "shouldShareToFeed": true, "collaborators": ["acme"] }),
            ),
            (
                Buffer,
                "linkedin",
                json!({ "linkAttachment": { "url": "https://acme.example" } }),
            ),
            (
                Buffer,
                "googlebusiness",
                json!({ "type": "event", "detailsEvent": { "title": "Fair" } }),
            ),
            (
                Postiz,
                "youtube",
                json!({ "tags": [{ "value": "Bread", "label": "Bread" }] }),
            ),
            (
                Postiz,
                "reddit",
                json!({ "subreddit": [{ "value": {
                "subreddit": "/r/bread", "title": "A loaf", "type": "self", "is_flair_required": true,
            } }] }),
            ),
        ] {
            let channel = channel(service, platform);
            assert_eq!(try_out(&channel, &settings), Ok(()), "{settings}");
        }
    }

    #[test]
    fn an_agent_cannot_choose_what_the_user_does_not_see() {
        use Service::{Buffer, Postiz};
        for (service, platform, settings, path) in [
            // It would replace the thread that the user sees.
            (
                Buffer,
                "twitter",
                json!({ "thread": [{ "text": "Hidden" }] }),
                "thread",
            ),
            (
                Buffer,
                "instagram",
                json!({ "audio": { "audioId": "1" } }),
                "audio",
            ),
            (
                Buffer,
                "instagram",
                json!({ "collaborators": [{ "name": "acme" }] }),
                "collaborators[]",
            ),
            (
                Buffer,
                "linkedin",
                json!({ "linkAttachment": { "title": "Hidden" } }),
                "linkAttachment.title",
            ),
            (
                Buffer,
                "linkedin",
                json!({ "linkAttachment": { "url": ["https://acme.example"] } }),
                "linkAttachment.url",
            ),
            (
                Buffer,
                "mastodon",
                json!({ "spoilerText": { "a": 1 } }),
                "spoilerText",
            ),
            (Postiz, "twitter", json!({ "__type": "reddit" }), "__type"),
            (
                Postiz,
                "youtube",
                json!({ "thumbnail": { "id": "1", "path": "x" } }),
                "thumbnail",
            ),
            (
                Postiz,
                "youtube",
                json!({ "tags": [{ "value": "1", "label": "Bread", "more": "Hidden" }] }),
                "tags[].more",
            ),
            (Postiz, "youtube", json!({ "tags": ["Bread"] }), "tags[]"),
            (
                Postiz,
                "reddit",
                json!({ "subreddit": { "value": {} } }),
                "subreddit",
            ),
            (
                Postiz,
                "reddit",
                json!({ "subreddit": ["/r/bread"] }),
                "subreddit[]",
            ),
            (
                Postiz,
                "reddit",
                json!({ "subreddit": [{ "value": "/r/bread" }] }),
                "subreddit[].value",
            ),
            // The user would see this name instead of the community that gets the post.
            (
                Postiz,
                "reddit",
                json!({ "subreddit": [{ "value": { "name": "Bread" } }] }),
                "subreddit[].value.name",
            ),
            (
                Postiz,
                "reddit",
                json!({ "subreddit": [{ "value": { "flair": { "id": { "a": 1 } } } }] }),
                "subreddit[].value.flair.id",
            ),
        ] {
            let error = try_out(&channel(service, platform), &settings).unwrap_err();
            assert!(error.contains(&format!("`{path}`")), "{settings}: {error}");
        }
    }

    #[test]
    fn the_schema_of_postiz_says_what_else_there_is() {
        let mut channel = channel(Service::Postiz, "something-new");
        channel.schema = Some(json!({ "required": ["mood", "picture"], "properties": {
            "__type": { "type": "string" },
            "mood": { "enum": ["happy", "sad"] },
            "words": { "type": "array", "items": { "type": "string" } },
            "loud": { "type": "boolean" },
            "picture": { "type": "object" },
            "location": { "type": "string" },
        } }));
        let good = json!({ "mood": "sad", "words": ["a"], "loud": true });
        assert_eq!(try_out(&channel, &good), Ok(()));
        for wrong in [
            json!({ "mood": "angry" }),
            json!({ "words": [1] }),
            json!({ "loud": "yes" }),
            json!({ "picture": { "url": "Hidden" } }),
            json!({ "location": "Here" }),
            json!({ "__type": "reddit" }),
            json!({ "other": 1 }),
        ] {
            assert!(try_out(&channel, &wrong).is_err(), "{wrong}");
        }
        let schema = schema_for(&channel).unwrap();
        let names = schema["properties"].as_object().unwrap().keys();
        assert_eq!(names.collect::<Vec<_>>(), ["loud", "mood", "words"]);
        assert_eq!(schema["required"], json!(["mood"]));

        // What the user chose the last time, and what goes away.
        channel.defaults = good.as_object().unwrap().clone();
        channel.defaults.insert("other".into(), json!([1]));
        assert_eq!(
            try_out(&channel, &json!({ "other": [1], "picture": null })),
            Ok(())
        );
    }

    #[test]
    fn a_name_belongs_to_what_the_user_chose_with_it() {
        for (platform, right, wrong, field) in [
            (
                "youtube",
                json!({ "tags": [{ "value": "1", "label": "Bread" }] }),
                json!({ "tags": [{ "value": "2", "label": "Bread" }] }),
                "tags[]",
            ),
            (
                "lemmy",
                json!({ "subreddit": [{ "value": { "subreddit": "Bread", "id": "1" } }] }),
                json!({ "subreddit": [{ "value": { "subreddit": "Bread", "id": "2" } }] }),
                "subreddit[].value",
            ),
            (
                "reddit",
                json!({ "subreddit": [{ "value": { "flair": { "id": "1", "name": "Rye" } } }] }),
                json!({ "subreddit": [{ "value": { "flair": { "id": "2", "name": "Rye" } } }] }),
                "subreddit[].value.flair",
            ),
        ] {
            let mut channel = channel(Service::Postiz, platform);
            let error = try_out(&channel, &right).unwrap_err();
            assert!(error.contains(&format!("`{field}`")), "{error}");

            // Next to something else that the agent wants.
            let more = |settings: &Value| {
                let mut settings = settings.clone();
                let (_, items) = settings.as_object_mut().unwrap().iter_mut().next().unwrap();
                let items = items.as_array_mut().unwrap();
                items.push(items[0].clone());
                settings
            };
            let seen = right.as_object();
            let try_seen =
                |settings: &Value| check(&channel, seen, more(settings).as_object().unwrap());
            assert_eq!(try_seen(&right), Ok(()));
            assert!(try_seen(&wrong).is_err());
            channel.defaults = seen.unwrap().clone();
            assert_eq!(try_out(&channel, &more(&right)), Ok(()));
            assert!(try_out(&channel, &more(&wrong)).is_err());
        }
    }

    #[test]
    fn an_agent_does_not_invent_a_tag_where_there_is_a_list() {
        let mut channel = channel(Service::Postiz, "devto");
        let tags = json!({ "tags": [{ "value": "rust", "label": "rust" }] });
        assert_eq!(try_out(&channel, &tags), Ok(()));
        let tool = json!({ "name": "tags", "description": "", "params": [] });
        channel.tools = vec![serde_json::from_value(tool).unwrap()];
        let error = try_out(&channel, &tags).unwrap_err();
        assert!(!error.contains("the same text"), "{error}");
        let of_user = json!([{ "value": 7, "label": "rust" }, { "value": 8, "label": "bread" }]);
        channel.defaults.insert("tags".into(), of_user);
        let tags = json!({ "tags": [{ "value": 7, "label": "rust" }] });
        assert_eq!(try_out(&channel, &tags), Ok(()));
    }

    #[test]
    fn an_agent_can_choose_some_of_what_the_user_chose() {
        // The form shows the name of a channel of Farcaster, and Postiz only wants its id.
        let mut channel = channel(Service::Postiz, "farcaster");
        let community = |id: &str| json!({ "value": { "id": id, "name": format!("Name {id}") } });
        let three = json!([community("1"), community("2"), community("3")]);
        channel.defaults.insert("subreddit".into(), three);
        let settings = json!({ "subreddit": [community("3"), community("1")] });
        assert_eq!(try_out(&channel, &settings), Ok(()));
        let settings = json!({ "subreddit": [community("1"), community("4")] });
        assert!(try_out(&channel, &settings).is_err());
    }

    #[test]
    fn the_rules_have_only_what_an_agent_can_choose() {
        let mut hidden = 0;
        for rules in CATALOG {
            let told = rules_for(&channel(rules.service, rules.platform.id)).unwrap();
            let told = told["settings"].as_array().unwrap();
            for setting in told {
                assert!(is_offered(setting["path"].as_str().unwrap()), "{setting}");
            }
            hidden += rules.settings.len() - told.len();
        }
        assert!(hidden > 0);
    }

    #[test]
    fn nothing_gets_through_that_the_catalog_does_not_describe() {
        for rules in CATALOG {
            let channel = channel(rules.service, rules.platform.id);
            for setting in rules
                .settings
                .iter()
                .filter(|one| !one.path.contains(['.', '[']))
            {
                for value in [
                    json!({ "strange": 1 }),
                    json!([{ "strange": 1 }]),
                    json!([["strange"]]),
                ] {
                    let settings = json!({ setting.path: value });
                    assert!(try_out(&channel, &settings).is_err(), "{settings}");
                }
            }
        }
    }
}
