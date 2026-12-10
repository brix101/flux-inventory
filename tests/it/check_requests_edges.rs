//! Ask to check, the edges (Sprint 12, slice 4): isolation, contacts by role, archived and
//! hidden records, people who left, odd messages and bodies, form posts and the throttle.

use crate::support::{
    contact_manager_of, customer, customer_and_supplier, entries, join, manager_of, member_in, notifications_of,
    page_notes, product, put_in_groups, supplier, two_companies,
};
use app::models::{Company, Note, NoteKind, User};
use app::records::RecordType;
use laravel::model::{create, update};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const URL: &str = "/alpha/check-requests";

/// Ana and Dana view products in Alpha; Ana is also in Beta. Bo is in Beta only.
struct People {
    alpha: Company,
    beta: Company,
    ana: User,
    dana: User,
    bo: User,
}

async fn people() -> laravel::Result<People> {
    let s = two_companies().await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@edges.test", &["inventory_user"]).await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &["inventory_user"]).await?;
    let bo = member_in(&s.beta, "Bo Beta", "bo@edges.test", &["inventory_user"]).await?;
    Ok(People {
        alpha: s.alpha,
        beta: s.beta,
        ana,
        dana,
        bo,
    })
}

fn ask(record_type: &str, id: i64, person: &User, message: &str) -> Value {
    json!({ "type": record_type, "id": id, "user_id": person.id, "message": message })
}

async fn notes_on(record_type: RecordType, id: i64) -> laravel::Result<Vec<Note>> {
    Note::query()
        .filter(Note::record_type.eq(record_type) & Note::record_id.eq(id))
        .order_by(Note::id)
        .get()
        .await
}

async fn note_count() -> laravel::Result<usize> {
    Ok(Note::query().get().await?.len())
}

fn status_of(response: &TestResponse) -> u16 {
    response.status().as_u16()
}

// --- Isolation ------------------------------------------------------------------------------------

#[laravel::test]
async fn a_request_in_alpha_never_shows_in_beta(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    // Owned by Beta, asked about in Alpha: still Alpha's note.
    let bolt = product(&p.beta, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Count it."))
        .await
        .assert_redirect();

    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].company_id, p.alpha.id);
    assert_eq!(notifications_of(&p.ana).await?[0].company_id, p.alpha.id);

    // Not in Beta's timeline, for Ana (member of both) nor for Bo (Beta only).
    assert!(
        page_notes(&app, &p.ana, format!("/beta/products/{}", bolt.id))
            .await
            .is_empty()
    );
    assert!(
        page_notes(&app, &p.bo, format!("/beta/products/{}", bolt.id))
            .await
            .is_empty()
    );
    assert_eq!(
        page_notes(&app, &p.ana, format!("/alpha/products/{}", bolt.id))
            .await
            .len(),
        1
    );
    let _ = p.beta;

    Ok(())
}

#[laravel::test]
async fn an_alpha_only_member_cannot_post_to_beta(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    // Dana is in Alpha only; asking Bo (who can view it in Beta) from Beta's URL is refused.
    let response = app
        .post("/beta/check-requests")
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.bo, ""))
        .await;
    let status = status_of(&response);
    assert!(status == 403 || status == 404, "got {status}");
    assert_eq!(note_count().await?, 0);
    assert!(notifications_of(&p.bo).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn asking_writes_no_audit_entry(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = entries("product", bolt.id).await?.len();

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Count it."))
        .await
        .assert_redirect();

    assert_eq!(entries("product", bolt.id).await?.len(), before);

    Ok(())
}

// --- Contacts by role -----------------------------------------------------------------------------

#[laravel::test]
async fn a_customer_and_supplier_contact_is_asked_about_by_either_role(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let both = customer_and_supplier(&p.alpha, "Both Ways Co").await?;
    let sam = member_in(&p.alpha, "Sam Sales", "sam@edges.test", &["sales_own"]).await?;
    let pia = member_in(&p.alpha, "Pia Purchase", "pia@edges.test", &["purchase_user"]).await?;

    // Sam sees it as a customer, Pia as a supplier: each may ask the other.
    app.post(URL)
        .acting_as(&sam)
        .json(ask("partner", both.id, &pia, "Check the bank details."))
        .await
        .assert_redirect();
    app.post(URL)
        .acting_as(&pia)
        .json(ask("partner", both.id, &sam, ""))
        .await
        .assert_redirect();

    let notes = notes_on(RecordType::Partner, both.id).await?;
    assert_eq!(notes.len(), 2);
    assert!(notes.iter().all(|note| note.kind == NoteKind::CheckRequest));
    assert_eq!(notifications_of(&pia).await?.len(), 1);
    assert_eq!(notifications_of(&sam).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_sales_own_user_cannot_be_asked_about_a_supplier_nor_a_buyer_about_a_customer(
    app: Application,
) -> laravel::Result<()> {
    let p = people().await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;
    let pipes = supplier(&p.alpha, "Pipes Supply").await?;
    let sam = member_in(&p.alpha, "Sam Sales", "sam@edges.test", &["sales_own"]).await?;
    let pia = member_in(&p.alpha, "Pia Purchase", "pia@edges.test", &["purchase_user"]).await?;
    let boss = contact_manager_of(&p.alpha, "Cy Contacts", "cy@edges.test").await?;

    // The manager sees both, but neither person can see the other role's contact.
    app.post(URL)
        .acting_as(&boss)
        .json(ask("partner", pipes.id, &sam, ""))
        .await
        .assert_invalid(&["user_id"]);
    app.post(URL)
        .acting_as(&boss)
        .json(ask("partner", acme.id, &pia, ""))
        .await
        .assert_invalid(&["user_id"]);
    // Pia can't see the customer-only contact at all.
    app.post(URL)
        .acting_as(&pia)
        .json(ask("partner", acme.id, &boss, ""))
        .await
        .assert_forbidden();

    assert_eq!(note_count().await?, 0);
    assert!(notifications_of(&sam).await?.is_empty());
    assert!(notifications_of(&pia).await?.is_empty());
    assert!(notifications_of(&boss).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_forbidden_asker_gets_403_before_any_field_error(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let nil = member_in(&p.alpha, "Nil Access", "nil@edges.test", &[]).await?;

    // Asking yourself with a too-long message still says "forbidden", not which field is wrong.
    app.post(URL)
        .acting_as(&nil)
        .json(ask("product", bolt.id, &nil, &"a".repeat(600)))
        .await
        .assert_forbidden();
    assert_eq!(note_count().await?, 0);

    Ok(())
}

// --- Archived and hidden records ------------------------------------------------------------------

#[laravel::test]
async fn an_archived_or_hidden_product_can_still_be_asked_about(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let archived = product(&p.alpha, "Old bolt", "OB-1").await?;
    let hidden = product(&p.alpha, "Hidden bolt", "HB-2").await?;
    let manager = manager_of(&p.alpha, "Max Manager", "max@edges.test").await?;

    app.post(format!("/alpha/products/{}/archive", archived.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    app.post(format!("/alpha/products/{}/company-archive", hidden.id))
        .acting_as(&manager)
        .json(json!({}))
        .await
        .assert_redirect();
    assert!(!app::models::Product::find(archived.id).await?.expect("kept").active);

    // Their pages still open, so a viewer may still ask someone to look.
    for bolt in [&archived, &hidden] {
        app.post(URL)
            .acting_as(&p.dana)
            .json(ask("product", bolt.id, &p.ana, ""))
            .await
            .assert_redirect();
    }
    assert_eq!(notifications_of(&p.ana).await?.len(), 2);

    Ok(())
}

#[laravel::test]
async fn a_hidden_contact_can_still_be_asked_about(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;
    let boss = contact_manager_of(&p.alpha, "Cy Contacts", "cy@edges.test").await?;
    let sam = member_in(&p.alpha, "Sam Sales", "sam@edges.test", &["sales_own"]).await?;

    app.post(format!("/alpha/contacts/{}/company-archive", acme.id))
        .acting_as(&boss)
        .json(json!({}))
        .await
        .assert_redirect();

    app.post(URL)
        .acting_as(&boss)
        .json(ask("partner", acme.id, &sam, ""))
        .await
        .assert_redirect();
    assert_eq!(notifications_of(&sam).await?.len(), 1);

    Ok(())
}

// --- People who left, inactive companies, super admins ------------------------------------------

#[laravel::test]
async fn someone_who_left_the_company_cannot_be_asked(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    p.alpha.users().detach(&p.ana).await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await
        .assert_invalid(&["user_id"]);
    assert_eq!(note_count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn someone_who_left_cannot_ask_anymore(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    p.alpha.users().detach(&p.dana).await?;

    let response = app
        .post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await;
    let status = status_of(&response);
    assert!(status == 403 || status == 404, "got {status}");
    assert_eq!(note_count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn nobody_can_ask_in_an_inactive_company(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let mut alpha = p.alpha.clone();
    app::audit::transaction(async || {
        update!(alpha { is_active: false }).await?;
        Ok(())
    })
    .await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await
        .assert_not_found();
    assert_eq!(note_count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_super_admin_who_is_not_a_member_cannot_be_asked(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let root = create!(User::factory().super_admin() { name: "Root Admin", email: "root@edges.test" }).await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &root, ""))
        .await
        .assert_invalid(&["user_id"]);

    // A super admin who is a member, in no group, can be asked.
    join(&p.alpha, &root).await?;
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &root, ""))
        .await
        .assert_redirect();
    assert_eq!(notifications_of(&root).await?.len(), 1);

    Ok(())
}

// --- Messages -------------------------------------------------------------------------------------

#[laravel::test]
async fn a_nul_in_the_message_is_a_field_error(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Count\u{0}it"))
        .await
        .assert_invalid(&["message"]);
    assert_eq!(note_count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    // A message of only a NUL reaches the handler as an empty one (the framework's input
    // trimming drops it): saved as a request with no message, never a NUL in the database.
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "\u{0}"))
        .await
        .assert_redirect();
    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].body, "");

    Ok(())
}

#[laravel::test]
async fn a_blank_message_is_saved_as_no_message(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, " \n\t\u{200B}\u{FEFF} "))
        .await
        .assert_redirect();
    // Past the wait before asking the same person about the same record again.
    app.travel(11.minutes());
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "user_id": p.ana.id, "message": null }))
        .await
        .assert_redirect();

    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes.len(), 2);
    assert!(notes.iter().all(|note| note.body.is_empty()));
    assert!(
        notifications_of(&p.ana)
            .await?
            .iter()
            .all(|sent| sent.data.0.message.is_none())
    );

    Ok(())
}

#[laravel::test]
async fn the_500_limit_counts_characters_after_trimming(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    // 501 two-byte characters: refused.
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, &"é".repeat(501)))
        .await
        .assert_invalid(&["message"]);
    // 501 four-byte characters (1,002 UTF-16 units): refused.
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, &"𝄞".repeat(501)))
        .await
        .assert_invalid(&["message"]);
    assert_eq!(note_count().await?, 0);

    // 500 multibyte characters inside spaces and line breaks: fits, kept exactly.
    let message = "日".repeat(500);
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, &format!("  \n{message}\n  ")))
        .await
        .assert_redirect();
    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].body, message);
    assert_eq!(
        notifications_of(&p.ana).await?[0].data.0.message.as_deref(),
        Some(message.as_str())
    );

    Ok(())
}

#[laravel::test]
async fn a_message_is_plain_text_kept_as_written(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let message = "<b>Look</b> <script>alert(1)</script>\nline two @Dana";

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, message))
        .await
        .assert_redirect();

    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes[0].body, message);
    // A typed "@Dana" is not a mention: only the person asked is.
    assert_eq!(notes[0].mentions.0.len(), 1);
    assert_eq!(notes[0].mentions.0[0].id, p.ana.id);
    assert!(notifications_of(&p.dana).await?.is_empty());

    Ok(())
}

// --- Malformed bodies -----------------------------------------------------------------------------

#[laravel::test]
async fn missing_or_mistyped_fields_are_field_errors(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let ana = p.ana.id;
    let id = bolt.id;

    let cases: [(Value, &str); 10] = [
        (json!({ "id": id, "user_id": ana }), "type"),
        (json!({ "type": "", "id": id, "user_id": ana }), "type"),
        (json!({ "type": 7, "id": id, "user_id": ana }), "type"),
        (json!({ "type": "product", "user_id": ana }), "id"),
        (json!({ "type": "product", "id": "abc", "user_id": ana }), "id"),
        (json!({ "type": "product", "id": 1e30, "user_id": ana }), "id"),
        (json!({ "type": "product", "id": 1.5, "user_id": ana }), "id"),
        (json!({ "type": "product", "id": id, "user_id": "ana" }), "user_id"),
        (json!({ "type": "product", "id": id, "user_id": null }), "user_id"),
        (
            json!({ "type": "product", "id": id, "user_id": ana, "message": 12 }),
            "message",
        ),
    ];
    for (body, field) in cases {
        let response = app.post(URL).acting_as(&p.dana).json(body.clone()).await;
        assert_eq!(status_of(&response), 422, "{body}");
        response.assert_invalid(&[field]);
    }
    assert_eq!(note_count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    // Numbers sent as strings are read as numbers (the framework's lenient input), like a form post.
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": id.to_string(), "user_id": ana.to_string() }))
        .await
        .assert_redirect();
    assert_eq!(notes_on(RecordType::Product, id).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn odd_types_and_ids_are_404_never_500(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let ana = p.ana.id;

    for (record_type, id) in [
        ("Product", 1),
        ("products", 1),
        ("product ", 1),
        ("note", 1),
        ("user", ana),
        ("company", p.alpha.id),
        ("product", 0),
        ("product", -1),
        ("product", i64::MAX),
        ("partner", i64::MIN),
    ] {
        app.post(URL)
            .acting_as(&p.dana)
            .json(json!({ "type": record_type, "id": id, "user_id": ana }))
            .await
            .assert_not_found();
    }
    assert_eq!(note_count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn huge_or_negative_user_ids_are_field_errors(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    for user_id in [0, -1, i64::MAX, i64::MIN] {
        app.post(URL)
            .acting_as(&p.dana)
            .json(json!({ "type": "product", "id": bolt.id, "user_id": user_id }))
            .await
            .assert_invalid(&["user_id"]);
    }
    assert_eq!(note_count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_broken_or_non_object_body_is_refused_without_a_server_error(app: Application) -> laravel::Result<()> {
    let p = people().await?;

    for body in [r#"{"type": "product", "id": "#, "[]", "null", "\"product\"", ""] {
        let response = app
            .post(URL)
            .acting_as(&p.dana)
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .body(body)
            .await;
        let status = status_of(&response);
        assert!((400..500).contains(&status), "{body:?} gave {status}");
    }
    assert_eq!(note_count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn several_people_in_one_request_is_not_possible(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    let response = app
        .post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "user_id": [p.ana.id, p.dana.id] }))
        .await;
    assert_eq!(status_of(&response), 422);
    assert_eq!(note_count().await?, 0);

    Ok(())
}

// --- Form posts, the error bag and the record page ------------------------------------------------

#[laravel::test]
async fn a_form_post_goes_back_to_the_record_page_with_the_toast(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;
    let sam = member_in(&p.alpha, "Sam Sales", "sam@edges.test", &["sales_own"]).await?;
    let sid = member_in(&p.alpha, "Sid Sales", "sid@edges.test", &["sales_own"]).await?;
    let page = format!("/alpha/contacts/{}", acme.id);

    let response = app
        .post(URL)
        .acting_as(&sam)
        .from(&page)
        .form([
            ("type", "partner".to_owned()),
            ("id", acme.id.to_string()),
            ("user_id", sid.id.to_string()),
            ("message", "Is the address right?".to_owned()),
        ])
        .await;
    response.assert_redirect_to(&page);

    app.travel(11.minutes());
    app.post(URL)
        .acting_as(&sam)
        .from(&page)
        .form([
            ("type", "partner".to_owned()),
            ("id", acme.id.to_string()),
            ("user_id", sid.id.to_string()),
            ("message", String::new()),
        ])
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .component("contacts/Form")
        .flash("toast", "Asked Sid Sales to check Acme Trading.");

    let notes = notes_on(RecordType::Partner, acme.id).await?;
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].body, "Is the address right?");
    assert_eq!(notes[1].body, "");

    Ok(())
}

#[laravel::test]
async fn message_errors_come_back_under_the_dialogs_form_name(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = format!("/alpha/products/{}", bolt.id);

    app.post(URL)
        .acting_as(&p.dana)
        .from(&page)
        .form([
            ("type", "product".to_owned()),
            ("id", bolt.id.to_string()),
            ("user_id", p.ana.id.to_string()),
            ("message", "x".repeat(501)),
        ])
        .await
        .assert_invalid_in("check_request", &["message"]);
    // A string id from a form post is read as a number; a word is a field error in the bag.
    app.post(URL)
        .acting_as(&p.dana)
        .from(&page)
        .form([
            ("type", "product".to_owned()),
            ("id", "abc".to_owned()),
            ("user_id", p.ana.id.to_string()),
        ])
        .await
        .assert_invalid_in("check_request", &["id"]);
    assert_eq!(note_count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn the_create_and_duplicate_pages_have_no_record_for_the_menu(app: Application) -> laravel::Result<()> {
    // The "⋯" menu (and its Ask to check) renders only with a saved `product` / `partner` prop.
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let manager = manager_of(&p.alpha, "Max Manager", "max@edges.test").await?;
    let boss = contact_manager_of(&p.alpha, "Cy Contacts", "cy@edges.test").await?;

    for url in [
        "/alpha/products/create".to_owned(),
        format!("/alpha/products/create?from={}", bolt.id),
    ] {
        let response = app.get(url.clone()).acting_as(&manager).await;
        let page = response.assert_ok().assert_inertia();
        assert_eq!(page.prop("product"), Some(&Value::Null), "{url}");
    }
    let response = app.get("/alpha/contacts/create").acting_as(&boss).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("partner"), Some(&Value::Null));

    // A saved record's page has it.
    let response = app
        .get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&manager)
        .await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("product").and_then(|p| p.get("id")), Some(&json!(bolt.id)));

    Ok(())
}

// --- Throttle -------------------------------------------------------------------------------------

#[laravel::test]
async fn the_limit_is_per_user_across_companies_and_apart_from_notes(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let eve = member_in(&p.beta, "Eve Beta", "eve@edges.test", &["inventory_user"]).await?;

    app.freeze_time();
    // 30 notes don't use up Ask to check.
    for _ in 0..30 {
        app.post("/alpha/notes")
            .acting_as(&p.ana)
            .json(json!({ "type": "product", "id": bolt.id, "body": "Counted." }))
            .await
            .assert_redirect();
    }
    // Each about another record: the same person can't be asked about one record twice in 10 minutes.
    let mut records = Vec::with_capacity(30);
    for n in 0..30 {
        records.push(product(&p.alpha, &format!("Bolt {n:02}"), &format!("B-{n:02}")).await?);
    }
    for record in &records {
        app.post(URL)
            .acting_as(&p.ana)
            .json(ask("product", record.id, &p.dana, ""))
            .await
            .assert_redirect();
    }
    // The 31st in Beta counts against the same limit, and writes nothing.
    app.post("/beta/check-requests")
        .acting_as(&p.ana)
        .json(ask("product", bolt.id, &eve, ""))
        .await
        .assert_status(429);
    assert!(notifications_of(&eve).await?.is_empty());
    assert_eq!(
        Note::query()
            .get()
            .await?
            .iter()
            .filter(|note| note.kind == NoteKind::CheckRequest)
            .count(),
        30
    );
    assert_eq!(notifications_of(&p.dana).await?.len(), 30);
    // Someone else is unaffected.
    app.post("/beta/check-requests")
        .acting_as(&p.bo)
        .json(ask("product", bolt.id, &eve, ""))
        .await
        .assert_redirect();

    Ok(())
}

// --- The picker and the server agree --------------------------------------------------------------

#[laravel::test]
async fn everyone_the_picker_offers_can_be_asked_and_overrides_count(app: Application) -> laravel::Result<()> {
    use app::models::PermissionOverride;

    let p = people().await?;
    let pipes = supplier(&p.alpha, "Pipes Supply").await?;
    let boss = contact_manager_of(&p.alpha, "Cy Contacts", "cy@edges.test").await?;
    // Given `suppliers:view` by an override, with no groups; denied it by an override in a group
    // that gives it.
    let gil = member_in(&p.alpha, "Gil Granted", "gil@edges.test", &[]).await?;
    let den = member_in(&p.alpha, "Den Denied", "den@edges.test", &["purchase_user"]).await?;
    for (user, granted) in [(&gil, true), (&den, false)] {
        create!(PermissionOverride {
            company_id: p.alpha.id,
            user_id: user.id,
            permission: "suppliers:view",
            granted: granted,
        })
        .await?;
    }

    let response = app
        .get(format!("/alpha/record-viewers?type=partner&id={}", pipes.id))
        .acting_as(&boss)
        .await;
    let offered: Vec<i64> = response
        .assert_ok()
        .json()
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|viewer| viewer["id"].as_i64())
        .filter(|id| *id != boss.id)
        .collect();
    assert!(offered.contains(&gil.id));
    assert!(!offered.contains(&den.id));

    for id in &offered {
        app.post(URL)
            .acting_as(&boss)
            .json(json!({ "type": "partner", "id": pipes.id, "user_id": id }))
            .await
            .assert_redirect();
    }
    app.post(URL)
        .acting_as(&boss)
        .json(json!({ "type": "partner", "id": pipes.id, "user_id": den.id }))
        .await
        .assert_invalid(&["user_id"]);
    assert_eq!(notes_on(RecordType::Partner, pipes.id).await?.len(), offered.len());
    assert!(notifications_of(&den).await?.is_empty());

    Ok(())
}

// --- Asking the same person again -----------------------------------------------------------------

#[laravel::test]
async fn only_a_saved_ask_starts_the_wait_and_it_ends_at_exactly_10_minutes(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;
    let boss = contact_manager_of(&p.alpha, "Cy Contacts", "cy@edges.test").await?;
    let sam = member_in(&p.alpha, "Sam Sales", "sam@edges.test", &["sales_own"]).await?;
    app.freeze_time();

    // A plain note mentioning Ana is not an ask, and a refused ask (message too long) saves
    // nothing: neither starts the wait.
    app.post("/alpha/notes")
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "@Ana Reyes look", "mentions": [p.ana.id] }))
        .await
        .assert_redirect();
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, &"x".repeat(501)))
        .await
        .assert_invalid(&["message"]);
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Please count."))
        .await
        .assert_redirect();

    // The rule holds for contacts too.
    app.post(URL)
        .acting_as(&boss)
        .json(ask("partner", acme.id, &sam, ""))
        .await
        .assert_redirect();
    app.post(URL)
        .acting_as(&boss)
        .json(ask("partner", acme.id, &sam, ""))
        .await
        .assert_invalid(&["user_id"]);

    // Exactly 10 minutes later the wait is over.
    app.travel(10.minutes());
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Still short?"))
        .await
        .assert_redirect();

    let asks = notes_on(RecordType::Product, bolt.id)
        .await?
        .into_iter()
        .filter(|note| note.kind == NoteKind::CheckRequest)
        .count();
    assert_eq!(asks, 2);
    assert_eq!(notes_on(RecordType::Partner, acme.id).await?.len(), 1);

    Ok(())
}
