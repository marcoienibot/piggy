//! Which settings an agent can choose: the ones that the user sees in the form.
//!
//! Piggy gives a service the settings as they are, and some of them say what is in a post. So an agent
//! cannot set one that the user would not notice.

use piggy_rules::{Check, Rules, Setting, find, is_offered};
use serde_json::{Map, Value};

use crate::channel::Channel;

/// Returns what the agent should know, if something is wrong.
pub fn check(channel: &Channel, settings: &Map<String, Value>) -> Result<(), String> {
    let known = find(channel.service, &channel.platform).map_or(&[][..], |rules| rules.settings);
    for (name, value) in settings {
        // It goes away, or it is what the user chose the last time.
        if value.is_null() || channel.defaults.get(name) == Some(value) {
            continue;
        }
        if !is_offered(name) {
            return Err(unknown(name));
        }
        let property = property(channel, name);
        match property.filter(|_| !known.iter().any(|setting| starts_with(setting.path, name))) {
            Some(property) => check_property(name, value, property)?,
            None => check_known(known, name, value)?,
        }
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
        properties.retain(|name, _| name != TYPE && is_offered(name));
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

/// Checks what only Postiz knows, and what the form shows by its type.
fn check_property(name: &str, value: &Value, property: &Value) -> Result<(), String> {
    let kind = property["type"].as_str().unwrap_or_default();
    let is_right = match (property["enum"].as_array(), kind) {
        (Some(values), _) => values.contains(value),
        (None, "boolean") => value.is_boolean(),
        (None, "number" | "integer") => value.is_number(),
        (None, "string") => value.is_string(),
        (None, "array") if property["items"]["type"] == "string" => value
            .as_array()
            .is_some_and(|items| items.iter().all(Value::is_string)),
        _ => return Err(unknown(name)),
    };
    if is_right {
        Ok(())
    } else {
        Err(format!(
            "The setting `{name}` does not fit `settings_schema`. Call get_channel_rules."
        ))
    }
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
        check(channel, settings.as_object().unwrap())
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
                json!({ "tags": [{ "value": "1", "label": "Bread" }] }),
            ),
            (
                Postiz,
                "reddit",
                json!({ "subreddit": [{ "value": {
                "subreddit": "/r/bread", "title": "A loaf", "type": "self", "is_flair_required": true,
                "flair": { "id": "1", "name": "Rye" },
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
        channel.schema = Some(json!({ "properties": {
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
        assert_eq!(
            names.collect::<Vec<_>>(),
            ["loud", "mood", "picture", "words"]
        );

        // What the user chose the last time, and what goes away.
        channel.defaults = good.as_object().unwrap().clone();
        channel.defaults.insert("other".into(), json!([1]));
        assert_eq!(
            try_out(&channel, &json!({ "other": [1], "picture": null })),
            Ok(())
        );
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
