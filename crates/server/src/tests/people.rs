//! The address book, and what it makes of the posts that go out.

use super::{
    bluesky::CAFE,
    direct::Setup,
    mastodon::OTHER_KEY,
    publishing::{later, publish},
    sync::{Browser, id, with_id},
    *,
};

pub fn add_person(person: &str, mut data: Value) -> Value {
    data["is_new"] = true.into();
    save_person(person, data)
}

/// `change` has the fields that change.
fn save_person(person: &str, mut change: Value) -> Value {
    change["type"] = "save_person".into();
    change["person"] = person.into();
    with_id(change)
}

fn delete_person(person: &str) -> Value {
    with_id(json!({ "type": "delete_person", "person": person }))
}

#[tokio::test]
async fn two_browsers_change_different_things_about_somebody() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let alice = id();
    let new = json!({ "name": "Alice", "texts": { "x": " @alice ", "linkedin": "Alice R." } });
    let (error, row) = laptop.push(add_person(&alice, new)).await;
    assert_eq!(error, Value::Null);
    let data = json!({ "name": "Alice", "texts": { "x": "@alice", "linkedin": "Alice R." } });
    assert_eq!(
        row,
        json!({ "entity": "person", "id": alice, "seq": 1, "data": data })
    );

    // Neither of them has seen the change of the other one.
    laptop
        .push(save_person(&alice, json!({ "name": "Alice Rossi" })))
        .await;
    let texts = json!({ "x": "@rossi", "linkedin": null, "bluesky": " ", "threads": "@alice" });
    phone
        .push(save_person(&alice, json!({ "texts": texts })))
        .await;
    let data = json!({ "name": "Alice Rossi", "texts": { "x": "@rossi", "threads": "@alice" } });
    assert_eq!(phone.rows("person").await, [(alice.clone(), data)]);

    assert_eq!(phone.push(delete_person(&alice)).await.0, Value::Null);
    assert_eq!(laptop.rows("person").await, []);
    // They would come back without the rest.
    for change in [
        json!({ "texts": { "x": "@alice" } }),
        json!({ "name": "Al" }),
    ] {
        let (error, row) = laptop.push(save_person(&alice, change)).await;
        assert_eq!(
            error,
            "This person was removed from the address book on another device."
        );
        assert_eq!(row["data"], Value::Null);
    }
    // An undo has everything.
    let again = json!({ "name": "Alice", "texts": {} });
    assert_eq!(
        laptop.push(add_person(&alice, again.clone())).await.0,
        Value::Null
    );
    assert_eq!(phone.rows("person").await, [(alice, again)]);
}

#[tokio::test]
async fn a_text_can_only_mean_one_person() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (zoe, bob) = (id(), id());
    let add = async |person: &str, name| {
        let request = add_person(person, json!({ "name": name }));
        browser.push(request).await.0
    };
    let save = async |person: &str, change| browser.push(save_person(person, change)).await.0;
    assert_eq!(add(&zoe, "Zoë").await, Value::Null);
    assert_eq!(add(&bob, "Bob").await, Value::Null);
    let taken = "There is already somebody called “ZOË” in your address book.";
    assert_eq!(save(&bob, json!({ "name": "ZOË" })).await, taken);
    assert_eq!(add(&id(), "ZOË").await, taken);
    // It is still the same person.
    assert_eq!(save(&zoe, json!({ "name": "ZOË" })).await, Value::Null);
    let names = async || {
        let rows = browser.rows("person").await.into_iter();
        let names = rows.map(|(_, data)| data["name"].as_str().unwrap().to_owned());
        names.collect::<Vec<_>>()
    };
    assert_eq!(names().await, ["Bob", "ZOË"]);

    for name in ["", " Bob", "{Bob}", "a=b", "@bob"] {
        let error = save(&bob, json!({ "name": name })).await;
        assert!(
            error.as_str().unwrap().starts_with("A name starts"),
            "{name}"
        );
    }
    let long = "a".repeat(201);
    let texts = [
        json!({ "x": long }),
        json!({ "x": "@bob\n@alice" }),
        json!({ "a".repeat(101): "@bob" }),
    ];
    for texts in texts {
        let error = save(&bob, json!({ "name": "Bo", "texts": texts })).await;
        let error = error.as_str().unwrap();
        assert!(error.contains("at most 200 characters"), "{error}");
    }
    assert_eq!(names().await, ["Bob", "ZOË"]);
}

#[tokio::test]
async fn every_network_gets_its_own_handle() {
    let setup = Setup::bluesky().await;
    let browser = setup.browser();
    let mastodon = browser.connect_mastodon(&setup.fake, OTHER_KEY).await;
    let texts = json!({ "bluesky": "@cafe.example.com", "mastodon": "@cafe@example.social" });
    let cafe = json!({ "name": "The Café", "texts": texts });
    browser.push(add_person(&id(), cafe)).await;

    let post = browser
        .draft("Thanks, @{the café}!", &[&setup.channel, &mastodon])
        .await;
    let sent = [
        (&setup.channel, "Thanks, @cafe.example.com!"),
        (&mastodon, "Thanks, @cafe@example.social!"),
    ];
    for (channel, text) in sent {
        let request = publish(&post, text, None, &[channel]);
        assert_eq!(browser.push(request).await.0, Value::Null);
        let delivery = browser.wait(&post, channel, "published").await;
        assert_eq!(delivery["content"]["segments"][0]["text"], text);
    }
    let service = setup.fake.service();
    assert_eq!(service.mastodon.texts(), [sent[1].1]);
    let posts = service.bluesky.posts();
    let [post] = posts[..] else {
        panic!("{posts:?}");
    };
    assert_eq!(post["text"], sent[0].1);
    assert_eq!(
        post["facets"],
        json!([{
            "index": { "byteStart": 8, "byteEnd": 25 },
            "features": [{ "$type": "app.bsky.richtext.facet#mention", "did": CAFE }],
        }])
    );
}

#[tokio::test]
async fn a_handle_that_the_user_did_not_see_does_not_go_out() {
    let setup = Setup::bluesky().await;
    let browser = setup.browser();
    let alice = id();
    let handle = |handle: &str| json!({ "name": "Alice", "texts": { "bluesky": handle } });
    browser
        .push(add_person(&alice, handle("@old.example.com")))
        .await;
    let post = browser.draft("Hi @{Alice}", &[&setup.channel]).await;
    // Another device changed it in the meantime.
    browser
        .push(save_person(&alice, handle("@new.example.com")))
        .await;
    let ask = async |text: &str, at| {
        browser
            .push(publish(&post, text, at, &[&setup.channel]))
            .await;
        browser.delivery(&post, &setup.channel).await.unwrap()
    };
    let old = ask("Hi @old.example.com", None).await;
    assert_eq!(old["state"], "failed");
    let changed =
        "This post was changed on another device. Look at it again before you publish it.";
    assert_eq!(old["error"], changed);
    // An old version of the web app does not write out names.
    assert_eq!(ask("Hi @{Alice}", None).await["error"], changed);

    // What was scheduled stays as it was.
    assert_eq!(
        ask("Hi @new.example.com", later()).await["state"],
        "pending"
    );
    browser.push(delete_person(&alice)).await;
    let delivery = browser.delivery(&post, &setup.channel).await.unwrap();
    assert_eq!(
        delivery["content"]["segments"][0]["text"],
        "Hi @new.example.com"
    );
    browser.unschedule(&post, &setup.channel).await;

    // Now nobody has this name, and it could be code.
    assert!(setup.fake.service().bluesky.posts().is_empty());
    ask("Hi @{Alice}", None).await;
    browser.wait(&post, &setup.channel, "published").await;
    let service = setup.fake.service();
    assert_eq!(service.bluesky.posts()[0]["text"], "Hi @{Alice}");
}

#[tokio::test]
async fn a_delivery_keeps_what_the_user_wrote() {
    let setup = Setup::bluesky().await;
    let browser = setup.browser();
    let alice = json!({ "name": "Alice", "texts": { "bluesky": "@cafe.example.com" } });
    browser.push(add_person(&id(), alice)).await;
    let post = browser.draft("Hi @{alice}", &[&setup.channel]).await;
    let mut request = publish(&post, "Hi @cafe.example.com", later(), &[&setup.channel]);
    let written = json!(["Hi @{alice}"]);
    request["deliveries"][0]["texts_with_names"] = written.clone();
    browser.push(request).await;
    let [(id, known)] = &browser.rows("delivery").await[..] else {
        panic!("There is one delivery.");
    };
    assert_eq!(known["texts_with_names"], written);

    // A browser brings it back, and it can be from a version that did not know this.
    for texts in [Some(&written), None] {
        setup.server.sql("DELETE FROM mutation RETURNING 1").await;
        setup.server.sql("DELETE FROM delivery RETURNING 1").await;
        let mut lost = known.clone();
        match texts {
            Some(texts) => lost["texts_with_names"] = texts.clone(),
            None => drop(lost.as_object_mut().unwrap().remove("texts_with_names")),
        }
        browser.restore(id, lost, 0).await;
        let restored = browser.delivery(&post, &setup.channel).await.unwrap();
        assert_eq!(restored["texts_with_names"], json!(texts));
    }
}
