mod support;

use app::http::handlers::reader_api::wire::item_id;
use laravel::testing::prelude::*;
use support::{
    READ, READING_LIST, ReaderRequest, State, action_token, assert_ok_body, item_ids, item_refs, library, long_id,
    sign_in, state,
};

fn bare_hex_id(id: i64) -> String {
    format!("{id:016x}")
}

#[laravel::test]
async fn item_contents_reads_the_decimal_ids_that_item_ids_lists(app: Application) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let listed = app
        .get(format!("/reader/api/0/stream/items/ids?output=json&s={READING_LIST}"))
        .reader(&auth)
        .await;
    let body: String = item_refs(&listed).iter().map(|id| format!("&i={id}")).collect();

    let response = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&auth)
        .form_body(format!("output=json{body}"))
        .await;

    response.assert_ok();
    let newest_first: Vec<String> = lib.items.iter().rev().map(|item| long_id(item.id)).collect();
    assert_eq!(item_ids(&response.json()["items"]), newest_first);

    Ok(())
}

#[laravel::test]
async fn item_contents_reads_bare_hex_ids_and_skips_signed_or_zero_led_decimals(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let [one, two, _, four, _] = &lib.items[..] else {
        unreachable!()
    };

    let response = app
        .post("/reader/api/0/stream/items/contents")
        .reader(&auth)
        .form_body(format!(
            "i={one}&i={two}&i=%2B{four}&i=0{four}",
            one = bare_hex_id(one.id),
            two = bare_hex_id(two.id),
            four = four.id,
        ))
        .await;

    response.assert_ok();
    assert_eq!(item_ids(&response.json()["items"]), [long_id(two.id), long_id(one.id)]);

    Ok(())
}

#[laravel::test]
async fn edit_tag_marks_decimal_and_bare_hex_ids_and_skips_signed_or_zero_led_decimals(
    app: Application,
) -> laravel::Result<()> {
    let lib = library().await;
    let auth = sign_in(&app, &lib.alice).await;
    let t = action_token(&app, &auth).await;
    let [one, two, _, four, _] = &lib.items[..] else {
        unreachable!()
    };

    let response = app
        .post("/reader/api/0/edit-tag")
        .reader(&auth)
        .form_body(format!(
            "T={t}&i={one}&i={two}&i=%2B{four}&i=0{four}&a={READ}",
            one = one.id,
            two = bare_hex_id(two.id),
            four = four.id,
        ))
        .await;

    assert_ok_body(&response);
    let read = Some(State {
        is_read: true,
        is_starred: false,
    });
    assert_eq!(state(&lib.alice, one).await, read);
    assert_eq!(state(&lib.alice, two).await, read);
    assert_eq!(state(&lib.alice, four).await, None);

    Ok(())
}

#[test]
fn item_ids_parse_from_each_form_to_positive_ids_only() {
    for (raw, expected) in [
        ("tag:google.com,2005:reader/item/000000000000002a", Some(42)),
        ("tag:google.com,2005:reader/item/2a", Some(42)),
        ("42", Some(42)),
        ("000000000000002a", Some(42)),
        ("0000000000000042", Some(0x42)),
        ("0", None),
        ("0000000000000000", None),
        ("tag:google.com,2005:reader/item/0", None),
        ("042", None),
        ("2a", None),
        ("-42", None),
        ("+42", None),
        ("+00000000000002a", None),
        ("tag:google.com,2005:reader/item/+2a", None),
        ("tag:google.com,2005:reader/item/-2a", None),
        ("ffffffffffffffff", None),
        ("9223372036854775808", None),
        ("", None),
        ("tag:google.com,2005:reader/item/", None),
        ("not-an-id", None),
    ] {
        assert_eq!(item_id(raw), expected, "{raw:?}");
    }
}
