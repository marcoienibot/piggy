use super::{
    sync::{Browser, with_id},
    *,
};

const ROW: &str = "00000000-0000-0000-0000-000000000001";

fn change(add: Value, remove: Value) -> Value {
    with_id(json!({ "type": "save_posting_times", "add": add, "remove": remove }))
}

#[tokio::test]
async fn two_devices_change_the_posting_times_without_losing_any() {
    let server = Server::new();
    let laptop = Browser::first(&server).await;
    let phone = Browser::sign_in(&server).await;
    let (error, row) = laptop
        .push(with_id(
            json!({ "type": "save_posting_times", "add": { "09:00": [1, 2, 3] } }),
        ))
        .await;
    assert_eq!(error, Value::Null);
    let data = json!({ "times": { "09:00": [1, 2, 3] } });
    assert_eq!(
        row,
        json!({ "entity": "posting_times", "id": ROW, "seq": 1, "data": data })
    );

    // Neither of them has seen the change of the other one.
    laptop
        .push(change(json!({ "18:30": [6] }), json!({ "09:00": [1] })))
        .await;
    let (_, row) = phone
        .push(change(json!({ "09:00": [7] }), json!({ "09:00": [1, 2] })))
        .await;
    assert_eq!(
        row["data"],
        json!({ "times": { "09:00": [3, 7], "18:30": [6] } })
    );
    assert_eq!(laptop.pull(0, false).await.0, [row]);

    let (_, row) = phone
        .push(change(json!({}), json!({ "09:00": [3, 7], "12:00": [1] })))
        .await;
    assert_eq!(row["data"], json!({ "times": { "18:30": [6] } }));
}

#[tokio::test]
async fn posting_times_that_do_not_exist_are_refused() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    browser
        .push(change(json!({ "00:00": [1], "23:59": [7] }), json!({})))
        .await;
    for (time, days) in [
        ("24:00", json!([1])),
        ("09:60", json!([1])),
        ("9:00", json!([1])),
        ("+9:00", json!([1])),
        ("09:00:00", json!([1])),
        ("0é:00", json!([1])),
        ("", json!([1])),
        ("09:00", json!([0])),
        ("09:00", json!([1, 8])),
    ] {
        for refused in [
            change(json!({ "08:00": [1], time: days }), json!({})),
            change(json!({ "08:00": [1] }), json!({ time: days })),
        ] {
            let (error, row) = browser.push(refused).await;
            assert!(
                error.as_str().unwrap().contains("00:00 to 23:59"),
                "{time} {error}"
            );
            assert_eq!(
                row["data"],
                json!({ "times": { "00:00": [1], "23:59": [7] } })
            );
        }
    }
}

#[tokio::test]
async fn there_is_a_limit_for_posting_times() {
    let server = Server::new();
    let browser = Browser::first(&server).await;
    let times = |count: usize| -> Value {
        let times = (0..count).map(|minute| (format!("10:{minute:02}"), json!([1])));
        Value::Object(times.collect())
    };
    let (error, _) = browser.push(change(times(50), json!({}))).await;
    assert_eq!(error, Value::Null);
    let (error, row) = browser
        .push(change(json!({ "09:00": [1] }), json!({})))
        .await;
    assert!(error.as_str().unwrap().contains("at most 50"), "{error}");
    assert_eq!(row["data"], json!({ "times": times(50) }));
    // One goes, and another one comes.
    let (error, _) = browser
        .push(change(json!({ "09:00": [1] }), json!({ "10:00": [1] })))
        .await;
    assert_eq!(error, Value::Null);
}
