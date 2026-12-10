//! Ask to check from the record menu (Sprint 12, slice 4).

use crate::support::{
    customer, member_in, notifications_of, page_notes, product, put_in_groups, supplier, two_companies,
};
use app::models::{AuditLog, Company, Note, NoteKind, NotificationKind, User};
use app::notes;
use app::records::{RecordType, Target};
use laravel::testing::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::{Value, json};

const URL: &str = "/alpha/check-requests";

/// Ana and Dana see products in Alpha (Inventory User); Ana also in Beta. Bo is in Beta only.
struct People {
    alpha: Company,
    ana: User,
    dana: User,
    bo: User,
}

async fn people() -> laravel::Result<People> {
    let s = two_companies().await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@check.test", &["inventory_user"]).await?;
    crate::support::join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@check.test", &["inventory_user"]).await?;
    let bo = member_in(&s.beta, "Bo Beta", "bo@check.test", &["inventory_user"]).await?;
    Ok(People {
        alpha: s.alpha,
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

#[laravel::test]
async fn asking_writes_one_check_request_note_and_one_notification(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = format!("/alpha/products/{}", bolt.id);

    app.post(URL)
        .acting_as(&p.dana)
        .from(&page)
        .json(ask("product", bolt.id, &p.ana, "  Please count the boxes.  "))
        .follow_redirects()
        .await
        .assert_ok()
        .assert_inertia()
        .component("products/Form")
        .flash("toast", "Asked Ana Reyes to check Hex bolt M8.");

    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes.len(), 1);
    let note = &notes[0];
    assert_eq!(note.kind, NoteKind::CheckRequest);
    assert_eq!(note.company_id, p.alpha.id);
    assert_eq!(note.body, "Please count the boxes.");
    assert_eq!(note.user_id, Some(p.dana.id));
    assert_eq!(note.mentions.0.len(), 1);
    assert_eq!(note.mentions.0[0].id, p.ana.id);
    assert_eq!(note.mentions.0[0].name, "Ana Reyes");

    let sent = notifications_of(&p.ana).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].kind, NotificationKind::CheckRequested);
    assert_eq!(sent[0].company_id, p.alpha.id);
    assert_eq!(sent[0].actor_id, Some(p.dana.id));
    assert_eq!(sent[0].record_id, bolt.id);
    assert_eq!(sent[0].data.0.message.as_deref(), Some("Please count the boxes."));
    assert!(notifications_of(&p.dana).await?.is_empty(), "the asker is not notified");

    // The timeline shows it in Alpha only, never in Beta's page of the shared product.
    let alpha_notes = page_notes(&app, &p.ana, page).await;
    assert_eq!(alpha_notes.len(), 1);
    assert_eq!(alpha_notes[0]["kind"], "check_request");
    assert!(
        page_notes(&app, &p.ana, format!("/beta/products/{}", bolt.id))
            .await
            .is_empty()
    );

    Ok(())
}

#[laravel::test]
async fn the_message_is_optional(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "user_id": p.ana.id }))
        .await
        .assert_redirect();

    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].body, "");
    assert_eq!(notifications_of(&p.ana).await?[0].data.0.message, None);

    Ok(())
}

#[laravel::test]
async fn asking_about_a_contact_needs_its_role_view_permission(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;
    let pipes = supplier(&p.alpha, "Pipes Supply").await?;
    let sam = member_in(&p.alpha, "Sam Sales", "sam@check.test", &["sales_own"]).await?;
    let sid = member_in(&p.alpha, "Sid Sales", "sid@check.test", &["sales_own"]).await?;

    app.post(URL)
        .acting_as(&sam)
        .json(ask("partner", acme.id, &sid, "Is the address right?"))
        .await
        .assert_redirect();
    assert_eq!(notes_on(RecordType::Partner, acme.id).await?.len(), 1);
    assert_eq!(notifications_of(&sid).await?.len(), 1);

    // Sam can't see a supplier-only contact.
    app.post(URL)
        .acting_as(&sam)
        .json(ask("partner", pipes.id, &sid, ""))
        .await
        .assert_forbidden();
    assert!(notes_on(RecordType::Partner, pipes.id).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn asking_needs_the_records_view_permission(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    // A member of Alpha in no group: no `products:view`.
    let nil = member_in(&p.alpha, "Nil Access", "nil@check.test", &[]).await?;

    app.post(URL)
        .acting_as(&nil)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await
        .assert_forbidden();
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn you_cannot_ask_yourself(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.dana, ""))
        .await
        .assert_invalid(&["user_id"]);
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_person_must_be_able_to_view_the_record_in_this_company(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let pipes = supplier(&p.alpha, "Pipes Supply").await?;
    let buyer = member_in(&p.alpha, "Pia Purchase", "pia@check.test", &["purchase_user"]).await?;
    let sam = member_in(&p.alpha, "Sam Sales", "sam@check.test", &["sales_own"]).await?;
    let stranger = User::factory().create().await?;

    // A member who can't view the supplier-only contact (no `suppliers:view`).
    app.post(URL)
        .acting_as(&buyer)
        .json(ask("partner", pipes.id, &sam, ""))
        .await
        .assert_invalid(&["user_id"]);
    // A Beta-only user, and someone in no company at all.
    for person in [&p.bo, &stranger] {
        app.post(URL)
            .acting_as(&p.dana)
            .json(ask("product", bolt.id, person, ""))
            .await
            .assert_invalid(&["user_id"]);
    }
    // Someone who doesn't exist.
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "user_id": 999_999 }))
        .await
        .assert_invalid(&["user_id"]);
    // Nobody chosen.
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id }))
        .await
        .assert_invalid(&["user_id"]);

    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());
    assert!(notes_on(RecordType::Partner, pipes.id).await?.is_empty());
    assert!(notifications_of(&p.bo).await?.is_empty());
    assert!(notifications_of(&sam).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_message_may_have_500_characters_not_501(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, &"a".repeat(501)))
        .await
        .assert_invalid(&["message"]);
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());

    // Characters, not UTF-16 units or bytes: 500 emoji fit.
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, &"🔩".repeat(500)))
        .await
        .assert_redirect();
    assert_eq!(notes_on(RecordType::Product, bolt.id).await?.len(), 1);

    Ok(())
}

#[laravel::test]
async fn errors_come_back_under_the_dialogs_own_form_name(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = format!("/alpha/products/{}", bolt.id);

    app.post(URL)
        .acting_as(&p.dana)
        .from(&page)
        .form([
            ("type", "product".to_owned()),
            ("id", bolt.id.to_string()),
            ("user_id", p.dana.id.to_string()),
            ("message", String::new()),
        ])
        .await
        .assert_invalid_in("check_request", &["user_id"]);
    app.post(URL)
        .acting_as(&p.dana)
        .from(&page)
        .form([
            ("type", "product".to_owned()),
            ("id", bolt.id.to_string()),
            ("message", String::new()),
        ])
        .await
        .assert_invalid_in("check_request", &["user_id"]);

    Ok(())
}

#[laravel::test]
async fn an_unknown_record_type_or_id_is_404(app: Application) -> laravel::Result<()> {
    let p = people().await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "invoice", "id": 1, "user_id": p.ana.id }))
        .await
        .assert_not_found();
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": 999_999, "user_id": p.ana.id }))
        .await
        .assert_not_found();

    Ok(())
}

#[laravel::test]
async fn another_companys_members_cannot_ask_from_it(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    // Bo is in Beta only: Alpha's route refuses him, whoever he names.
    let status = app
        .post(URL)
        .acting_as(&p.bo)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await
        .status()
        .as_u16();
    assert!(status == 403 || status == 404, "got {status}");
    // Asking from Beta names Beta's people: Dana is in Alpha only.
    app.post("/beta/check-requests")
        .acting_as(&p.ana)
        .json(ask("product", bolt.id, &p.dana, ""))
        .await
        .assert_invalid(&["user_id"]);
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_guest_cannot_ask(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await
        .assert_unauthorized();
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn the_31st_request_in_a_minute_gets_429(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    // Thirty records, so the repeat rule (one ask per person and record in 10 minutes) never refuses.
    let mut products = Vec::new();
    for n in 0..30 {
        products.push(product(&p.alpha, &format!("Bolt {n:02}"), &format!("B-{n:02}")).await?);
    }

    // A token bucket refills as time passes: hold the clock so 30 requests use it all.
    app.freeze_time();
    for item in &products {
        app.post(URL)
            .acting_as(&p.dana)
            .json(ask("product", item.id, &p.ana, ""))
            .await
            .assert_redirect();
    }
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await
        .assert_status(429);
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());
    assert_eq!(notifications_of(&p.ana).await?.len(), 30);
    // Notes have a bucket of their own.
    app.post("/alpha/notes")
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "Counted twice." }))
        .await
        .assert_redirect();
    // Another user has their own count.
    app.post(URL)
        .acting_as(&p.ana)
        .json(ask("product", bolt.id, &p.dana, ""))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn notes_fill_their_own_bucket_not_the_check_requests_one(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.freeze_time();
    for n in 0..30 {
        app.post("/alpha/notes")
            .acting_as(&p.dana)
            .json(json!({ "type": "product", "id": bolt.id, "body": format!("Note {n}") }))
            .await
            .assert_redirect();
    }
    app.post("/alpha/notes")
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "One more" }))
        .await
        .assert_status(429);
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn asking_writes_no_audit_entry(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = AuditLog::query().count().await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Please count."))
        .await
        .assert_redirect();

    assert_eq!(notes_on(RecordType::Product, bolt.id).await?.len(), 1);
    assert_eq!(AuditLog::query().count().await?, before);

    Ok(())
}

#[laravel::test]
async fn a_cross_site_post_without_a_token_is_refused(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .header("sec-fetch-site", "cross-site")
        .json(ask("product", bolt.id, &p.ana, "Forged."))
        .await
        .assert_status(419);
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn asking_the_same_person_about_the_same_record_again_waits_10_minutes(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let nut = product(&p.alpha, "Hex nut M8", "HN-M8").await?;
    let eve = member_in(&p.alpha, "Eve Stock", "eve@check.test", &["inventory_user"]).await?;

    app.freeze_time();
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Please count."))
        .await
        .assert_redirect();

    let refused = app
        .post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Again?"))
        .await;
    refused.assert_invalid(&["user_id"]);
    assert_eq!(
        refused.json()["errors"]["user_id"][0],
        "You already asked Ana Reyes to check this a few minutes ago."
    );
    // Another person, another record, or another asker is fine.
    for (asker, record, person) in [(&p.dana, &bolt, &eve), (&p.dana, &nut, &p.ana), (&eve, &bolt, &p.ana)] {
        app.post(URL)
            .acting_as(asker)
            .json(ask("product", record.id, person, ""))
            .await
            .assert_redirect();
    }
    // Asking from Beta is another company's timeline.
    app.post("/beta/check-requests")
        .acting_as(&p.ana)
        .json(ask("product", bolt.id, &p.bo, ""))
        .await
        .assert_redirect();

    app.travel(9.minutes());
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, ""))
        .await
        .assert_invalid(&["user_id"]);
    app.travel(2.minutes());
    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Still short?"))
        .await
        .assert_redirect();
    assert_eq!(
        notifications_of(&p.ana)
            .await?
            .iter()
            .filter(|sent| sent.record_id == bolt.id && sent.actor_id == Some(p.dana.id))
            .count(),
        2
    );

    Ok(())
}

/// The field and message a refused call failed with.
fn refusal<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    (field.clone(), messages[0].clone())
}

#[laravel::test]
async fn bidi_overrides_and_isolates_are_refused_in_notes_and_messages(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    let refused = "The text has a hidden text direction character that can't be saved.";

    for c in [
        '\u{202A}', '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
    ] {
        let text = format!("Count {c}stuo{c} boxes");
        assert_eq!(
            refusal(notes::post(&p.dana, &p.alpha, &bolt, &text, &[]).await),
            ("body".to_owned(), refused.to_owned()),
            "U+{:04X} in a note",
            c as u32
        );
        assert_eq!(
            refusal(notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, &text).await),
            ("message".to_owned(), refused.to_owned()),
            "U+{:04X} in a message",
            c as u32
        );
    }
    assert!(notes_on(RecordType::Product, bolt.id()).await?.is_empty());

    // The plain direction marks stay allowed (Arabic or Hebrew text needs them).
    notes::post(&p.dana, &p.alpha, &bolt, "Box \u{200F}12\u{200E} ok", &[]).await?;
    notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, "Box \u{200F}12\u{200E}").await?;
    assert_eq!(notes_on(RecordType::Product, bolt.id()).await?.len(), 2);

    Ok(())
}

#[laravel::test]
async fn a_bidi_override_over_http_is_a_field_error(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(ask("product", bolt.id, &p.ana, "Count \u{202E}stuo"))
        .await
        .assert_invalid(&["message"]);
    app.post("/alpha/notes")
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "Count \u{2066}it\u{2069}" }))
        .await
        .assert_invalid(&["body"]);
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());

    Ok(())
}
