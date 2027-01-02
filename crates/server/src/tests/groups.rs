//! Groups of channels.

use super::{
    sync::{Browser, id, with_id},
    *,
};

/// `change` has the fields that change.
fn save_group(group: &str, mut change: Value) -> Value {
    change["type"] = "save_group".into();
    change["group"] = group.into();
    with_id(change)
}

fn add_group(group: &str, mut data: Value) -> Value {
    data["is_new"] = true.into();
    save_group(group, data)
}

fn delete_group(group: &str) -> Value {
    with_id(json!({ "type": "delete_group", "group": group }))
}

fn sorted<const N: usize>(ids: [&String; N]) -> Vec<&String> {
    let mut ids = ids.to_vec();
    ids.sort();
    ids
}

#[tokio::test]
async fn two_browsers_change_different_channels_of_a_group() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let (group, gone) = (id(), id());
    let x = laptop.add_manual("x", "Bakery").await;
    let linkedin = laptop.add_manual("linkedin", "Bakery").await;
    let instagram = laptop.add_manual("instagram", "Bakery").await;
    let new = json!({ "name": " Bakery ", "add": [x, gone, x] });
    let (error, row) = laptop.push(add_group(&group, new)).await;
    assert_eq!(error, Value::Null);
    // It does not matter whether the server knows a channel. After a backup, the user may have to connect it again.
    let data = json!({ "name": "Bakery", "channels": sorted([&x, &gone]) });
    assert_eq!(
        row,
        json!({ "entity": "group", "id": group, "seq": 4, "data": data })
    );

    // Neither of them has seen the change of the other one.
    let change = json!({ "name": "The Bakery", "add": [linkedin] });
    laptop.push(save_group(&group, change)).await;
    let change = json!({ "add": [instagram], "remove": [gone] });
    phone.push(save_group(&group, change)).await;
    let data = json!({ "name": "The Bakery", "channels": sorted([&x, &linkedin, &instagram]) });
    assert_eq!(phone.rows("group").await, [(group.clone(), data.clone())]);

    // A channel that is removed stays in there, because it has the same id when it is back.
    let path = format!("/api/channels/{x}");
    let response = laptop.send(Method::DELETE, &path, Body::empty()).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(phone.rows("group").await, [(group.clone(), data)]);
    assert_eq!(laptop.add_manual("x", "bakery").await, x);

    let channels = phone.rows("channel").await;
    assert_eq!(phone.push(delete_group(&group)).await.0, Value::Null);
    assert_eq!(laptop.rows("group").await, []);
    assert_eq!(laptop.rows("channel").await, channels);
    // It would come back without the rest.
    for change in [json!({ "add": [x] }), json!({ "name": "Bread" })] {
        let (error, row) = laptop.push(save_group(&group, change)).await;
        assert_eq!(error, "This group was removed on another device.");
        assert_eq!(row["data"], Value::Null);
    }
    // An undo has everything.
    let again = json!({ "name": "Bakery", "add": [x] });
    assert_eq!(laptop.push(add_group(&group, again)).await.0, Value::Null);
    let data = json!({ "name": "Bakery", "channels": [x] });
    assert_eq!(phone.rows("group").await, [(group, data)]);
}

#[tokio::test]
async fn a_name_can_only_mean_one_group() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let (cafe, private) = (id(), id());
    let add = async |group: &str, name| {
        let request = add_group(group, json!({ "name": name }));
        browser.push(request).await.0
    };
    let save = async |group: &str, name: &str| {
        let request = save_group(group, json!({ "name": name }));
        browser.push(request).await.0
    };
    assert_eq!(add(&cafe, "Café").await, Value::Null);
    assert_eq!(add(&private, "Private").await, Value::Null);
    let taken = "There is already a group called “CAFÉ”.";
    assert_eq!(save(&private, " CAFÉ").await, taken);
    assert_eq!(add(&id(), "CAFÉ").await, taken);
    // It is still the same group.
    assert_eq!(save(&cafe, "CAFÉ").await, Value::Null);

    for name in ["", "  ", "My\naccounts", &"a".repeat(101)] {
        assert_eq!(
            save(&private, name).await,
            "A group needs a name with at most 100 characters, in one line."
        );
    }
    assert_eq!(save(&private, &"é".repeat(100)).await, Value::Null);
    let (error, _) = browser.push(add_group(&id(), json!({}))).await;
    assert!(error.as_str().unwrap().starts_with("A group needs a name"));
    assert_eq!(browser.rows("group").await.len(), 2);
}
