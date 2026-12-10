//! Posting notes with mentions from the record page (Sprint 10, slice 2).

use crate::support::{
    customer, member_in, notifications_of, page_notes, product, put_in_groups, supplier, two_companies,
};
use app::models::{Company, Note, NoteKind, NotificationKind, User};
use app::records::RecordType;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const URL: &str = "/alpha/notes";

/// Ana and Dana see products in Alpha (Inventory User); Ana also in Beta. Bo is in Beta only, Nia
/// belongs to no company, and Mia is an Alpha member without any group.
struct People {
    alpha: Company,
    beta: Company,
    ana: User,
    dana: User,
    bo: User,
    mia: User,
}

async fn people() -> laravel::Result<People> {
    let s = two_companies().await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@notes.test", &["inventory_user"]).await?;
    crate::support::join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@notes.test", &["inventory_user"]).await?;
    let bo = member_in(&s.beta, "Bo Beta", "bo@notes.test", &["inventory_user"]).await?;
    Ok(People {
        alpha: s.alpha,
        beta: s.beta,
        ana,
        dana,
        bo,
        mia: s.alpha_user,
    })
}

fn note(record_type: &str, id: i64, body: &str, mentions: &[&User]) -> Value {
    let ids: Vec<i64> = mentions.iter().map(|user| user.id).collect();
    json!({ "type": record_type, "id": id, "body": body, "mentions": ids })
}

async fn notes_on(record_type: RecordType, id: i64) -> laravel::Result<Vec<Note>> {
    Note::query()
        .filter(Note::record_type.eq(record_type) & Note::record_id.eq(id))
        .order_by(Note::id)
        .get()
        .await
}

// --- Posting ------------------------------------------------------------------------------------

#[laravel::test]
async fn a_note_with_a_mention_shows_in_the_timeline_and_notifies_once(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = format!("/alpha/products/{}", bolt.id);

    app.post(URL)
        .acting_as(&p.dana)
        .from(&page)
        .json(note(
            "product",
            bolt.id,
            "  @Ana Reyes two boxes short.\nCheck the shelf.  ",
            &[&p.ana],
        ))
        .await
        .assert_redirect_to(&page);

    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].kind, NoteKind::Note);
    assert_eq!(notes[0].company_id, p.alpha.id);
    assert_eq!(notes[0].body, "@Ana Reyes two boxes short.\nCheck the shelf.");
    assert_eq!(notes[0].user_id, Some(p.dana.id));
    assert_eq!(notes[0].mentions.0.len(), 1);
    assert_eq!(notes[0].mentions.0[0].id, p.ana.id);
    assert_eq!(notes[0].mentions.0[0].name, "Ana Reyes");

    let sent = notifications_of(&p.ana).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].kind, NotificationKind::Mentioned);
    assert_eq!(sent[0].company_id, p.alpha.id);
    assert_eq!(sent[0].actor_id, Some(p.dana.id));
    assert_eq!(sent[0].record_id, bolt.id);
    assert!(notifications_of(&p.dana).await?.is_empty());

    let shown = page_notes(&app, &p.ana, page).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["body"], "@Ana Reyes two boxes short.\nCheck the shelf.");
    assert_eq!(shown[0]["userName"], "Dana Lim");
    assert_eq!(shown[0]["mentions"], json!([{ "id": p.ana.id, "name": "Ana Reyes" }]));

    Ok(())
}

/// After posting, the box reloads only `notes` (`only: ['notes']`): that reload brings the new note
/// and leaves the rest of the page (the form being edited, the history) as it is.
#[laravel::test]
async fn reloading_only_the_notes_brings_the_new_note(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = app
        .get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&p.dana)
        .await
        .assert_ok()
        .assert_inertia();

    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, "Two boxes short.", &[]))
        .await
        .assert_redirect();

    page.reload_only(&["notes"])
        .await
        .has_count("notes", 1)
        .equals("notes.0.body", "Two boxes short.")
        .missing("product")
        .missing("history");

    Ok(())
}

#[laravel::test]
async fn notes_show_newest_first(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    for body in ["First", "Second"] {
        app.post(URL)
            .acting_as(&p.dana)
            .json(note("product", bolt.id, body, &[]))
            .await
            .assert_redirect();
    }

    let shown = page_notes(&app, &p.dana, format!("/alpha/products/{}", bolt.id)).await;
    let bodies: Vec<&str> = shown.iter().map(|n| n["body"].as_str().unwrap_or_default()).collect();
    assert_eq!(bodies, ["Second", "First"]);

    Ok(())
}

#[laravel::test]
async fn a_note_on_a_contact_shows_on_the_contact_page(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sal = member_in(&p.alpha, "Sal Sales", "sal@notes.test", &["sales_manager"]).await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;

    app.post(URL)
        .acting_as(&sal)
        .json(note("partner", acme.id, "Called about the invoice.", &[]))
        .await
        .assert_redirect();

    let shown = page_notes(&app, &sal, format!("/alpha/contacts/{}", acme.id)).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["body"], "Called about the invoice.");

    Ok(())
}

#[laravel::test]
async fn a_mention_listed_twice_notifies_once_and_a_self_mention_not_at_all(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(note(
            "product",
            bolt.id,
            "@Ana Reyes @Ana Reyes @Dana Lim look",
            &[&p.ana, &p.ana, &p.dana],
        ))
        .await
        .assert_redirect();

    assert_eq!(notifications_of(&p.ana).await?.len(), 1);
    assert!(
        notifications_of(&p.dana).await?.is_empty(),
        "no notification for yourself"
    );
    let notes = notes_on(RecordType::Product, bolt.id).await?;
    let mentioned: Vec<i64> = notes[0].mentions.0.iter().map(|mention| mention.id).collect();
    assert_eq!(
        mentioned,
        [p.ana.id, p.dana.id],
        "the note keeps who it names, once each"
    );

    Ok(())
}

#[laravel::test]
async fn a_note_without_mentions_notifies_nobody(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "Plain note @Ana Reyes" }))
        .await
        .assert_redirect();

    assert_eq!(notes_on(RecordType::Product, bolt.id).await?.len(), 1);
    assert!(
        notifications_of(&p.ana).await?.is_empty(),
        "typing a name is not a mention: only the ids sent are"
    );

    Ok(())
}

// --- Refusals -----------------------------------------------------------------------------------

#[laravel::test]
async fn posting_needs_the_records_view_permission(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let pipes = supplier(&p.alpha, "Pipe Works").await?;
    let sal = member_in(&p.alpha, "Sal Sales", "sal@notes.test", &["sales_manager"]).await?;
    let pia = member_in(&p.alpha, "Pia Purchase", "pia@notes.test", &["purchase_user"]).await?;

    // Mia has no groups: no `products:view`.
    app.post(URL)
        .acting_as(&p.mia)
        .json(note("product", bolt.id, "Hello", &[]))
        .await
        .assert_forbidden();
    // A supplier-only contact without `suppliers:view` (sales sees customers only).
    app.post(URL)
        .acting_as(&sal)
        .json(note("partner", pipes.id, "Hello", &[]))
        .await
        .assert_forbidden();
    assert!(notes_on(RecordType::Partner, pipes.id).await?.is_empty());

    // Allowed with it.
    app.post(URL)
        .acting_as(&pia)
        .json(note("partner", pipes.id, "Hello", &[]))
        .await
        .assert_redirect();
    assert_eq!(notes_on(RecordType::Partner, pipes.id).await?.len(), 1);
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn an_unknown_record_type_or_id_is_not_found(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    for body in [
        note("invoice", bolt.id, "Hello", &[]),
        note("product", bolt.id + 1000, "Hello", &[]),
        note("partner", bolt.id + 1000, "Hello", &[]),
        note("Product", bolt.id, "Hello", &[]),
    ] {
        app.post(URL).acting_as(&p.dana).json(body).await.assert_not_found();
    }
    assert_eq!(Note::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn missing_fields_are_validation_errors(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "body": "Hello" }))
        .await
        .assert_invalid(&["type", "id"]);
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": " \n\u{200B} " }))
        .await
        .assert_invalid(&["body"]);
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id }))
        .await
        .assert_invalid(&["body"]);
    assert_eq!(Note::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn a_browser_post_gets_its_errors_in_the_note_form(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = format!("/alpha/products/{}", bolt.id);

    app.post(URL)
        .acting_as(&p.dana)
        .from(&page)
        .form([
            ("type", "product".to_owned()),
            ("id", bolt.id.to_string()),
            ("body", "   ".to_owned()),
        ])
        .await
        .assert_invalid_in("note", &["body"]);
    app.post(URL)
        .acting_as(&p.dana)
        .from(&page)
        .form([
            ("type", "product".to_owned()),
            ("id", bolt.id.to_string()),
            ("body", "Look".to_owned()),
            ("mentions[]", p.bo.id.to_string()),
        ])
        .await
        .assert_invalid_in("note", &["mentions"]);

    Ok(())
}

#[laravel::test]
async fn only_this_companys_members_who_can_view_may_be_mentioned(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let pipes = supplier(&p.alpha, "Pipe Works").await?;
    let pia = member_in(&p.alpha, "Pia Purchase", "pia@notes.test", &["purchase_user"]).await?;
    let sal = member_in(&p.alpha, "Sal Sales", "sal@notes.test", &["sales_manager"]).await?;
    let nia = laravel::model::create!(User::factory() { name: "Nia Nobody", email: "nia@notes.test" }).await?;

    // Mia is an Alpha member without `products:view`, Bo is in Beta only, Nia in no company.
    for person in [&p.mia, &p.bo, &nia] {
        app.post(URL)
            .acting_as(&p.dana)
            .json(note("product", bolt.id, "Look", &[person]))
            .await
            .assert_invalid(&["mentions"]);
    }
    // An id that is nobody at all.
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "Look", "mentions": [999_999] }))
        .await
        .assert_invalid(&["mentions"]);
    // Sal (sales) can't see a supplier-only contact, so Pia can't mention him on it.
    app.post(URL)
        .acting_as(&pia)
        .json(note("partner", pipes.id, "Look", &[&sal]))
        .await
        .assert_invalid(&["mentions"]);

    assert_eq!(Note::query().count().await?, 0);
    for person in [&p.mia, &p.bo, &nia, &sal] {
        assert!(notifications_of(person).await?.is_empty());
    }

    Ok(())
}

#[laravel::test]
async fn at_most_twenty_people_may_be_mentioned(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let mut people = Vec::new();
    for n in 0..21 {
        let email = format!("viewer{n}@notes.test");
        people.push(member_in(&p.alpha, &format!("Viewer {n:02}"), &email, &["inventory_user"]).await?);
    }

    let twenty_one: Vec<&User> = people.iter().collect();
    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, "Everyone look", &twenty_one))
        .await
        .assert_invalid(&["mentions"]);
    // A list far too long is refused before anything is looked up.
    let many: Vec<i64> = (1..=500).collect();
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "Look", "mentions": many }))
        .await
        .assert_invalid(&["mentions"]);
    assert_eq!(Note::query().count().await?, 0);

    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, "Everyone look", &twenty_one[..20]))
        .await
        .assert_redirect();
    assert_eq!(notes_on(RecordType::Product, bolt.id).await?[0].mentions.0.len(), 20);

    Ok(())
}

#[laravel::test]
async fn a_note_may_have_five_thousand_characters_counted_as_characters(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    // 5,000 emoji: 20,000 bytes and 10,000 UTF-16 units, but 5,000 characters.
    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, &"😀".repeat(5_000), &[]))
        .await
        .assert_redirect();
    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, &"a".repeat(5_000), &[]))
        .await
        .assert_redirect();
    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, &"a".repeat(5_001), &[]))
        .await
        .assert_invalid(&["body"]);

    assert_eq!(notes_on(RecordType::Product, bolt.id).await?.len(), 2);

    Ok(())
}

#[laravel::test]
async fn a_note_cannot_be_edited_or_deleted_over_http(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, "Two boxes short.", &[]))
        .await
        .assert_redirect();
    let id = notes_on(RecordType::Product, bolt.id).await?[0].id;
    let url = format!("/alpha/notes/{id}");

    let edited = app.put(&url).acting_as(&p.dana).json(json!({ "body": "Edited" })).await;
    assert!(matches!(edited.status().as_u16(), 404 | 405), "a note was edited");
    let deleted = app.delete(&url).acting_as(&p.dana).await;
    assert!(matches!(deleted.status().as_u16(), 404 | 405), "a note was deleted");

    assert_eq!(Note::find(id).await?.expect("still there").body, "Two boxes short.");

    Ok(())
}

// --- Companies ----------------------------------------------------------------------------------

#[laravel::test]
async fn alphas_notes_never_show_in_betas_page_of_a_shared_record(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;
    put_in_groups(&p.alpha, &p.ana, &["sales_manager"]).await?;
    put_in_groups(&p.beta, &p.ana, &["sales_manager"]).await?;

    app.post(URL)
        .acting_as(&p.ana)
        .json(note("product", bolt.id, "Alpha only", &[]))
        .await
        .assert_redirect();
    app.post(URL)
        .acting_as(&p.ana)
        .json(note("partner", acme.id, "Alpha only", &[]))
        .await
        .assert_redirect();

    assert_eq!(
        page_notes(&app, &p.ana, format!("/alpha/products/{}", bolt.id))
            .await
            .len(),
        1
    );
    assert!(
        page_notes(&app, &p.ana, format!("/beta/products/{}", bolt.id))
            .await
            .is_empty()
    );
    assert!(
        page_notes(&app, &p.ana, format!("/beta/contacts/{}", acme.id))
            .await
            .is_empty()
    );

    // Posted from Beta, it is Beta's note and stays out of Alpha's page.
    app.post("/beta/notes")
        .acting_as(&p.ana)
        .json(note("product", bolt.id, "Beta only", &[]))
        .await
        .assert_redirect();
    let alpha = page_notes(&app, &p.ana, format!("/alpha/products/{}", bolt.id)).await;
    assert_eq!(alpha.len(), 1);
    assert_eq!(alpha[0]["body"], "Alpha only");
    let beta = page_notes(&app, &p.ana, format!("/beta/products/{}", bolt.id)).await;
    assert_eq!(beta.len(), 1);
    assert_eq!(beta[0]["body"], "Beta only");

    Ok(())
}

#[laravel::test]
async fn betas_notes_cannot_be_posted_from_outside_beta(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.beta, "Hex bolt M8", "HB-M8").await?;

    // Dana is in Alpha only: Beta's URL is closed to her, whatever the record.
    let response = app
        .post("/beta/notes")
        .acting_as(&p.dana)
        .json(note("product", bolt.id, "From Alpha", &[]))
        .await;
    assert!(
        matches!(response.status().as_u16(), 403 | 404),
        "expected 403 or 404, got {}",
        response.status()
    );
    // Bo is in Beta only: Alpha's URL is closed to him, and he can't mention into Beta from it.
    let response = app
        .post(URL)
        .acting_as(&p.bo)
        .json(note("product", bolt.id, "From Beta", &[]))
        .await;
    assert!(matches!(response.status().as_u16(), 403 | 404));
    // Posting in Alpha never makes a Beta note, so Beta's people can't be mentioned from there.
    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, "Look", &[&p.bo]))
        .await
        .assert_invalid(&["mentions"]);

    assert_eq!(Note::query().count().await?, 0);
    assert!(notifications_of(&p.bo).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_guest_cannot_post(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .json(note("product", bolt.id, "Hello", &[]))
        .await
        .assert_status(401);
    assert_eq!(Note::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn the_thirty_first_note_in_a_minute_is_refused(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.freeze_time();
    for n in 0..30 {
        app.post(URL)
            .acting_as(&p.dana)
            .json(note("product", bolt.id, &format!("Note {n}"), &[]))
            .await
            .assert_redirect();
    }
    app.post(URL)
        .acting_as(&p.dana)
        .json(note("product", bolt.id, "One too many", &[]))
        .await
        .assert_status(429);
    assert_eq!(notes_on(RecordType::Product, bolt.id).await?.len(), 30);
    // Another user has their own count.
    app.post(URL)
        .acting_as(&p.ana)
        .json(note("product", bolt.id, "Mine", &[]))
        .await
        .assert_redirect();

    Ok(())
}

#[laravel::test]
async fn a_nul_in_the_note_is_a_field_error(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    for body in ["Count\u{0}it", "\u{0}"] {
        let response = app
            .post(URL)
            .acting_as(&p.dana)
            .json(note("product", bolt.id, body, &[]))
            .await;
        assert_eq!(response.status().as_u16(), 422, "{body:?}: {}", response.text());
        response.assert_invalid(&["body"]);
    }
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());

    Ok(())
}
