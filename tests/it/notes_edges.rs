//! Edge cases for posting notes from the History panel (Sprint 10, slice 2): odd input, what the
//! pages send, archived and hidden records, and what a note leaves out of the history.

use crate::support::{
    customer, entries, join, manager_of, member_in, notifications_of, page_history, page_notes, product, put_in_groups,
    supplier, two_companies,
};
use app::models::{Company, Group, Note, User, Warehouse};
use app::records::RecordType;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const URL: &str = "/alpha/notes";

struct People {
    alpha: Company,
    beta: Company,
    ana: User,
    dana: User,
}

/// Ana and Dana see products in Alpha (Inventory User); Ana also in Beta.
async fn people() -> laravel::Result<People> {
    let s = two_companies().await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@edges.test", &["inventory_user"]).await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &["inventory_user"]).await?;
    Ok(People {
        alpha: s.alpha,
        beta: s.beta,
        ana,
        dana,
    })
}

async fn notes_on(record_type: RecordType, id: i64) -> laravel::Result<Vec<Note>> {
    Note::query()
        .filter(Note::record_type.eq(record_type) & Note::record_id.eq(id))
        .order_by(Note::id)
        .get()
        .await
}

fn assert_refused_without_server_error(status: u16, what: &str) {
    assert!(matches!(status, 404 | 422), "{what}: expected 404 or 422, got {status}");
}

// --- Odd input ----------------------------------------------------------------------------------

#[laravel::test]
async fn wrong_types_and_tampered_ids_are_refused_without_a_server_error(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let id = bolt.id;

    let bodies = [
        json!({ "type": "product", "id": id, "body": "x", "mentions": ["abc"] }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": "5" }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": [null] }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": [1.5] }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": [1e30] }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": [-1] }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": [0] }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": [i64::MAX] }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": [i64::MIN] }),
        json!({ "type": "product", "id": id, "body": "x", "mentions": [{ "id": p.ana.id }] }),
        json!({ "type": "product", "id": "abc", "body": "x" }),
        json!({ "type": "product", "id": -1, "body": "x" }),
        json!({ "type": "product", "id": 0, "body": "x" }),
        json!({ "type": "product", "id": i64::MAX, "body": "x" }),
        json!({ "type": "product", "id": 1e30, "body": "x" }),
        json!({ "type": "product", "id": null, "body": "x" }),
        json!({ "type": 5, "id": id, "body": "x" }),
        json!({ "type": ["product"], "id": id, "body": "x" }),
        json!({ "type": "", "id": id, "body": "x" }),
        json!({ "type": "p".repeat(51), "id": id, "body": "x" }),
        json!({ "type": "product", "id": id, "body": 123 }),
        json!({ "type": "product", "id": id, "body": ["x"] }),
        json!({ "type": "product", "id": id, "body": { "text": "x" } }),
        json!({ "type": "audit_log", "id": id, "body": "x" }),
        json!({ "type": "notification", "id": id, "body": "x" }),
        json!({ "type": "../product", "id": id, "body": "x" }),
        json!([1, 2, 3]),
    ];
    for body in bodies {
        let what = body.to_string();
        let response = app.post(URL).acting_as(&p.dana).json(body).await;
        assert_refused_without_server_error(response.status().as_u16(), &what);
    }

    assert_eq!(Note::query().count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn odd_form_posts_are_refused_without_a_server_error(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let page = format!("/alpha/products/{}", bolt.id);

    let forms: [Vec<(&str, String)>; 4] = [
        vec![
            ("type", "product".to_owned()),
            ("id", "abc".to_owned()),
            ("body", "x".to_owned()),
        ],
        vec![
            ("type", "product".to_owned()),
            ("id", bolt.id.to_string()),
            ("body", "x".to_owned()),
            ("mentions[]", "abc".to_owned()),
        ],
        vec![
            ("type", "product".to_owned()),
            ("id", bolt.id.to_string()),
            ("body", "x".to_owned()),
            ("mentions[]", String::new()),
        ],
        vec![
            ("type", "product".to_owned()),
            ("id", bolt.id.to_string()),
            ("body", "x".to_owned()),
            ("mentions", p.ana.id.to_string()),
        ],
    ];
    for form in forms {
        let what = format!("{form:?}");
        let response = app.post(URL).acting_as(&p.dana).from(&page).form(form).await;
        let status = response.status().as_u16();
        assert!(
            matches!(status, 302 | 303 | 404 | 422),
            "{what}: expected a refusal, got {status}"
        );
    }
    assert_eq!(Note::query().count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

/// The text is kept exactly as typed between its first and last visible character: markup, links
/// with other schemes, tabs, carriage returns and zero-width characters inside it. The page sends
/// it back as plain text; React decides what to show.
#[laravel::test]
async fn markup_and_odd_characters_are_kept_as_plain_text(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let body = "<script>alert(1)</script> <a href=\"javascript:alert(1)\">x</a>\r\n\tjavascript:alert(1) &amp; \u{200B}é\u{301} 😀 {{ x }} ${x}";

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": format!("\n  {body}\t \n") }))
        .await
        .assert_redirect();

    let shown = page_notes(&app, &p.dana, format!("/alpha/products/{}", bolt.id)).await;
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0]["body"], body);
    assert_eq!(notes_on(RecordType::Product, bolt.id).await?[0].body, body);

    Ok(())
}

/// What the server counts and treats as blank, which the note box's counter must match
/// (`noteLength`, `isBlankNote` in `lib/notes.ts`): a leading U+FEFF counts as a character, and
/// U+0085 (next line) alone is an empty note.
#[laravel::test]
async fn the_server_counts_a_byte_order_mark_and_trims_next_line(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": format!("\u{FEFF}{}", "a".repeat(5_000)) }))
        .await
        .assert_invalid(&["body"]);
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "\u{85}" }))
        .await
        .assert_invalid(&["body"]);
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": format!("\u{85}{}", "a".repeat(5_000)) }))
        .await
        .assert_redirect();
    assert_eq!(notes_on(RecordType::Product, bolt.id).await?.len(), 1);

    Ok(())
}

// --- Mentions -----------------------------------------------------------------------------------

/// The server trusts the ids, not the text: an id of a viewer not written in the note still
/// mentions them (the box only sends people still named). Recorded so a change is deliberate.
#[laravel::test]
async fn a_mention_id_not_named_in_the_text_still_notifies(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "No names here", "mentions": [p.ana.id] }))
        .await
        .assert_redirect();

    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes[0].mentions.0.len(), 1);
    assert_eq!(notifications_of(&p.ana).await?.len(), 1);

    Ok(())
}

/// A mention keeps the name the person had when the note was posted; a later rename doesn't
/// change the note.
#[laravel::test]
async fn a_mention_keeps_the_name_at_posting(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "@Ana Reyes look", "mentions": [p.ana.id] }))
        .await
        .assert_redirect();
    let mut ana = p.ana.clone();
    laravel::model::update!(ana { name: "Ana Santos" }).await?;

    let shown = page_notes(&app, &p.dana, format!("/alpha/products/{}", bolt.id)).await;
    assert_eq!(shown[0]["mentions"], json!([{ "id": p.ana.id, "name": "Ana Reyes" }]));
    assert_eq!(shown[0]["userName"], "Dana Lim");

    Ok(())
}

/// The author's name is copied too: a renamed author's old notes keep the old name.
#[laravel::test]
async fn a_note_keeps_its_authors_name_at_posting(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "Mine" }))
        .await
        .assert_redirect();
    let mut dana = p.dana.clone();
    laravel::model::update!(dana { name: "Dana Cruz" }).await?;

    let shown = page_notes(&app, &p.ana, format!("/alpha/products/{}", bolt.id)).await;
    assert_eq!(shown[0]["userName"], "Dana Lim");

    Ok(())
}

/// A super admin who is a member is a viewer and can be mentioned; one who isn't a member can't,
/// though they could open the page.
#[laravel::test]
async fn a_super_admin_can_be_mentioned_only_as_a_member(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let root = create!(User::factory() { name: "Root Admin", email: "root@edges.test", is_super_admin: true }).await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "@Root Admin", "mentions": [root.id] }))
        .await
        .assert_invalid(&["mentions"]);
    assert!(notifications_of(&root).await?.is_empty());

    join(&p.alpha, &root).await?;
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "@Root Admin", "mentions": [root.id] }))
        .await
        .assert_redirect();
    assert_eq!(notifications_of(&root).await?.len(), 1);

    Ok(())
}

/// Ana is in Alpha and Beta: posting from Beta, she can mention Beta's viewers but not Dana
/// (Alpha only), and the notification is Beta's.
#[laravel::test]
async fn a_note_from_beta_mentions_only_betas_viewers(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let bo = member_in(&p.beta, "Bo Beta", "bo@edges.test", &["inventory_user"]).await?;

    app.post("/beta/notes")
        .acting_as(&p.ana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "@Dana Lim", "mentions": [p.dana.id] }))
        .await
        .assert_invalid(&["mentions"]);
    assert!(notifications_of(&p.dana).await?.is_empty());

    app.post("/beta/notes")
        .acting_as(&p.ana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "@Bo Beta", "mentions": [bo.id] }))
        .await
        .assert_redirect();
    let sent = notifications_of(&bo).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].company_id, p.beta.id);
    let notes = notes_on(RecordType::Product, bolt.id).await?;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].company_id, p.beta.id);

    Ok(())
}

/// A note refused for its length writes nothing and notifies nobody, even with valid mentions.
#[laravel::test]
async fn a_refused_note_notifies_nobody(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "a".repeat(5_001), "mentions": [p.ana.id] }))
        .await
        .assert_invalid(&["body"]);
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "  ", "mentions": [p.ana.id] }))
        .await
        .assert_invalid(&["body"]);

    assert_eq!(Note::query().count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

// --- Records ------------------------------------------------------------------------------------

#[laravel::test]
async fn notes_can_be_posted_on_archived_and_hidden_here_records(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let boss = manager_of(&p.alpha, "Ada Admin", "ada@edges.test").await?;
    put_in_groups(&p.alpha, &boss, &["sales_manager", "purchase_manager"]).await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let nut = product(&p.alpha, "Hex nut M8", "HN-M8").await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;

    app.post(format!("/alpha/products/{}/archive", bolt.id))
        .acting_as(&boss)
        .await
        .assert_redirect();
    app.post(format!("/alpha/products/{}/company-archive", nut.id))
        .acting_as(&boss)
        .await
        .assert_redirect();
    app.post(format!("/alpha/contacts/{}/archive", acme.id))
        .acting_as(&boss)
        .await
        .assert_redirect();

    for (record_type, id, page) in [
        ("product", bolt.id, format!("/alpha/products/{}", bolt.id)),
        ("product", nut.id, format!("/alpha/products/{}", nut.id)),
        ("partner", acme.id, format!("/alpha/contacts/{}", acme.id)),
    ] {
        app.post(URL)
            .acting_as(&boss)
            .json(json!({ "type": record_type, "id": id, "body": "Still here" }))
            .await
            .assert_redirect();
        let shown = page_notes(&app, &boss, page).await;
        assert_eq!(shown.len(), 1, "{record_type} {id}");
    }

    Ok(())
}

/// A customer-and-supplier contact is viewable through either role: sales may post on it.
#[laravel::test]
async fn a_contact_with_a_role_you_can_view_takes_notes(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sal = member_in(&p.alpha, "Sal Sales", "sal@edges.test", &["sales_manager"]).await?;
    let both = crate::support::customer_and_supplier(&p.alpha, "Both Ways").await?;
    let pipes = supplier(&p.alpha, "Pipe Works").await?;

    app.post(URL)
        .acting_as(&sal)
        .json(json!({ "type": "partner", "id": both.id, "body": "Hello" }))
        .await
        .assert_redirect();
    app.post(URL)
        .acting_as(&sal)
        .json(json!({ "type": "partner", "id": pipes.id, "body": "Hello" }))
        .await
        .assert_forbidden();

    assert_eq!(notes_on(RecordType::Partner, both.id).await?.len(), 1);
    assert!(notes_on(RecordType::Partner, pipes.id).await?.is_empty());

    Ok(())
}

/// A note is not a change: the record's history and audit trail stay as they were.
#[laravel::test]
async fn a_note_writes_no_history_entry(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = entries("product", bolt.id).await?.len();
    let history_before = page_history(&app, &p.dana, format!("/alpha/products/{}", bolt.id)).await;

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "@Ana Reyes look", "mentions": [p.ana.id] }))
        .await
        .assert_redirect();

    assert_eq!(entries("product", bolt.id).await?.len(), before);
    let history_after = page_history(&app, &p.dana, format!("/alpha/products/{}", bolt.id)).await;
    assert_eq!(history_after, history_before);

    Ok(())
}

// --- Pages --------------------------------------------------------------------------------------

/// Notes load after the page, with the history, on product and contact pages.
#[laravel::test]
async fn record_pages_defer_notes_with_the_history(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let sal = member_in(
        &p.alpha,
        "Sal Sales",
        "sal@edges.test",
        &["sales_manager", "inventory_user"],
    )
    .await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;

    for url in [
        format!("/alpha/products/{}", bolt.id),
        format!("/alpha/contacts/{}", acme.id),
    ] {
        let page = app.get(&url).acting_as(&sal).await.assert_ok().assert_inertia();
        let page = page
            .missing("notes")
            .missing("history")
            .deferred("default", &["history", "notes"]);
        page.load_deferred_props().await.has_count("notes", 0).has("history");
    }

    Ok(())
}

/// The create and Duplicate pages have no record yet: no `notes` prop, deferred or not.
#[laravel::test]
async fn create_and_duplicate_pages_have_no_notes(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let boss = manager_of(&p.alpha, "Ada Admin", "ada@edges.test").await?;
    put_in_groups(&p.alpha, &boss, &["sales_manager"]).await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    app.post(URL)
        .acting_as(&boss)
        .json(json!({ "type": "product", "id": bolt.id, "body": "On the original" }))
        .await
        .assert_redirect();

    for url in [
        "/alpha/products/create".to_owned(),
        format!("/alpha/products/create?from={}", bolt.id),
        "/alpha/contacts/create".to_owned(),
    ] {
        let page = app.get(&url).acting_as(&boss).await.assert_ok().assert_inertia();
        page.missing("notes").load_deferred_props().await.missing("notes");
    }

    Ok(())
}

/// Pages with a History panel but no notes still load their history, and never a `notes` prop.
#[laravel::test]
async fn other_record_pages_have_history_without_notes(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let boss = manager_of(&p.alpha, "Ada Admin", "ada@edges.test").await?;
    let group = Group::query()
        .filter(Group::company_id.eq(p.alpha.id))
        .first()
        .await?
        .expect("a default group");
    let warehouse = Warehouse::query()
        .filter(Warehouse::company_id.eq(p.alpha.id))
        .first()
        .await?
        .expect("the main warehouse");

    for url in [
        format!("/alpha/settings/groups/{}", group.id),
        format!("/alpha/settings/users/{}", p.dana.id),
        format!("/alpha/warehouses/{}", warehouse.id),
    ] {
        let page = app.get(&url).acting_as(&boss).await;
        assert_eq!(page.status().as_u16(), 200, "{url}");
        let page = page.assert_inertia();
        page.missing("notes")
            .load_deferred_props()
            .await
            .has("history")
            .missing("notes");
    }

    Ok(())
}

/// Beta's member never gets Alpha's notes, even when reloading only `notes` on a shared product.
#[laravel::test]
async fn reloading_only_notes_in_beta_never_brings_alphas(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bo = member_in(&p.beta, "Bo Beta", "bo@edges.test", &["inventory_user"]).await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "Alpha secret" }))
        .await
        .assert_redirect();

    let page = app
        .get(format!("/beta/products/{}", bolt.id))
        .acting_as(&bo)
        .await
        .assert_ok()
        .assert_inertia();
    page.reload_only(&["notes"]).await.has_count("notes", 0);

    // And Bo can't open Alpha's page to read them.
    crate::support::assert_cannot_reach(&app, &bo, &format!("/alpha/products/{}", bolt.id)).await;

    Ok(())
}

/// Created-at values of notes and changes come in one format the browser can compare.
#[laravel::test]
async fn notes_and_changes_send_comparable_timestamps(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let boss = manager_of(&p.alpha, "Ada Admin", "ada@edges.test").await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    crate::support::save_product(&app, &boss, "alpha", &bolt, json!({ "name": "Hex bolt M8 zinc" })).await?;
    app.post(URL)
        .acting_as(&boss)
        .json(json!({ "type": "product", "id": bolt.id, "body": "After the rename" }))
        .await
        .assert_redirect();

    let page = app
        .get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&boss)
        .await
        .assert_ok()
        .assert_inertia()
        .load_deferred_props()
        .await;
    let note_time = page
        .prop("notes.0.createdAt")
        .and_then(Value::as_str)
        .expect("note time")
        .to_owned();
    let change_time = page
        .prop("history.0.createdAt")
        .and_then(Value::as_str)
        .expect("change time")
        .to_owned();
    for time in [&note_time, &change_time] {
        assert!(
            time.len() >= 20 && time.as_bytes()[10] == b'T' && time.ends_with('Z'),
            "not an ISO 8601 UTC time: {time}"
        );
    }
    assert!(
        note_time >= change_time,
        "the note came after: {note_time} < {change_time}"
    );

    Ok(())
}

/// Bidi overrides and isolates could make a note read differently from what was written; the
/// plain direction marks stay allowed.
#[laravel::test]
async fn bidi_overrides_are_refused_and_direction_marks_kept(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    for body in ["pay \u{202E}0001", "\u{2066}x\u{2069}", "a\u{202A}b"] {
        app.post(URL)
            .acting_as(&p.dana)
            .json(json!({ "type": "product", "id": bolt.id, "body": body, "mentions": [p.ana.id] }))
            .await
            .assert_invalid(&["body"]);
    }
    assert!(notes_on(RecordType::Product, bolt.id).await?.is_empty());
    assert!(notifications_of(&p.ana).await?.is_empty());

    app.post(URL)
        .acting_as(&p.dana)
        .json(json!({ "type": "product", "id": bolt.id, "body": "שלום\u{200E} 12" }))
        .await
        .assert_redirect();
    assert_eq!(notes_on(RecordType::Product, bolt.id).await?[0].body, "שלום\u{200E} 12");

    Ok(())
}
