//! Sprint 10's core: the notes table and its trigger, the record registry and its viewers,
//! `notes::post` and `notes::request_check`, `notifications::send`, the unread count, the
//! visible query, redaction and the 90-day cleanup.

use crate::support::{
    customer, member_in, notifications_of, page_notes, product, put_in_groups, supplier, two_companies,
};
use app::models::{Company, Note, NoteKind, Notification, NotificationData, NotificationKind, Product, User};
use app::records::{self, RecordType, Target};
use app::{audit, notes, notifications};
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::validation::{InvalidInput, invalid};
use serde_json::{Value, json};

/// The field and message a refused call failed with.
fn refusal<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    (field.clone(), messages[0].clone())
}

fn status<T: std::fmt::Debug>(result: laravel::Result<T>) -> u16 {
    result.expect_err("refused").status().as_u16()
}

fn names(users: &[User]) -> Vec<&str> {
    users.iter().map(|user| user.name.as_str()).collect()
}

/// Ana and Dana see products in Alpha (Inventory User); Ana also in Beta.
struct People {
    alpha: Company,
    beta: Company,
    ana: User,
    dana: User,
}

async fn people() -> laravel::Result<People> {
    let s = two_companies().await?;
    let ana = member_in(&s.alpha, "Ana Reyes", "ana@notes.test", &["inventory_user"]).await?;
    crate::support::join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@notes.test", &["inventory_user"]).await?;
    Ok(People {
        alpha: s.alpha,
        beta: s.beta,
        ana,
        dana,
    })
}

fn mentioned(excerpt: &str) -> NotificationData {
    NotificationData {
        excerpt: Some(excerpt.to_owned()),
        ..NotificationData::default()
    }
}

// --- The table ------------------------------------------------------------------------------

#[laravel::test]
async fn a_posted_note_cannot_be_changed_or_deleted_even_in_sql(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    let note = notes::post(&p.dana, &p.alpha, &bolt, "Two boxes short.", &[]).await?;
    let id = note.id;

    let changed = db::transaction(async |_| {
        db::query!("UPDATE notes SET body = 'Edited' WHERE id = {id}")
            .update()
            .await
    })
    .await;
    assert!(
        changed.is_err_and(|error| error.to_string().contains("can't be changed or deleted")),
        "a note was edited"
    );
    let deleted = db::transaction(async |_| db::query!("DELETE FROM notes WHERE id = {id}").delete().await).await;
    assert!(deleted.is_err(), "a note was deleted");

    let mut model = Note::find(id).await?.expect("still there");
    let saved = db::transaction(async |_| update!(model { body: "Edited" }).await).await;
    assert!(saved.is_err(), "a note was edited through the model");
    assert_eq!(Note::find(id).await?.expect("still there").body, "Two boxes short.");

    Ok(())
}

#[laravel::test]
async fn a_note_keeps_its_author_kind_and_trimmed_text(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let note = notes::post(&p.dana, &p.alpha, &bolt, "  First line\nSecond line  \n", &[]).await?;

    assert_eq!(note.company_id, p.alpha.id);
    assert_eq!(note.record_type, RecordType::Product);
    assert_eq!(note.record_id, bolt.id());
    assert_eq!(note.kind, NoteKind::Note);
    assert_eq!(note.body, "First line\nSecond line", "line breaks kept, ends trimmed");
    assert_eq!(note.user_id, Some(p.dana.id));
    assert_eq!(note.user_name, "Dana Lim");
    assert!(note.mentions.0.is_empty());

    Ok(())
}

#[laravel::test]
async fn notes_are_never_audited(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    let before = app::models::AuditLog::query().count().await?;

    notes::post(&p.dana, &p.alpha, &bolt, "Two boxes short.", &[p.ana.id]).await?;
    notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, "Please count.").await?;

    assert_eq!(app::models::AuditLog::query().count().await?, before);

    Ok(())
}

// --- One company's notes ------------------------------------------------------------------------

#[laravel::test]
async fn alphas_notes_never_show_in_betas_page_of_a_shared_product(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let record = Target::Product(bolt.clone());
    notes::post(&p.dana, &p.alpha, &record, "Alpha's note.", &[]).await?;
    notes::post(&p.ana, &p.beta, &record, "Beta's note.", &[]).await?;

    let alpha = page_notes(&app, &p.dana, format!("/alpha/products/{}", bolt.id)).await;
    let beta = page_notes(&app, &p.ana, format!("/beta/products/{}", bolt.id)).await;

    let bodies = |notes: &[Value]| -> Vec<String> {
        notes
            .iter()
            .map(|note| note["body"].as_str().unwrap_or_default().to_owned())
            .collect()
    };
    assert_eq!(bodies(&alpha), ["Alpha's note."]);
    assert_eq!(bodies(&beta), ["Beta's note."]);

    Ok(())
}

#[laravel::test]
async fn alphas_notes_never_show_in_betas_page_of_a_shared_contact(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let mia = s.alpha_user.clone();
    let bea = s.beta_user.clone();
    put_in_groups(&s.alpha, &mia, &["sales_manager"]).await?;
    put_in_groups(&s.beta, &bea, &["sales_manager"]).await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let record = Target::Partner(acme.clone());
    notes::post(&mia, &s.alpha, &record, "Alpha's note.", &[]).await?;

    let alpha = page_notes(&app, &mia, format!("/alpha/contacts/{}", acme.id)).await;
    let beta = page_notes(&app, &bea, format!("/beta/contacts/{}", acme.id)).await;

    assert_eq!(alpha.len(), 1);
    assert_eq!(alpha[0]["body"], "Alpha's note.");
    assert_eq!(alpha[0]["kind"], "note");
    assert_eq!(alpha[0]["userName"], "Mia Member");
    assert_eq!(beta, Vec::<Value>::new());

    Ok(())
}

#[laravel::test]
async fn the_page_lists_notes_newest_first_with_their_mentions(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let record = Target::Product(bolt.clone());
    notes::post(&p.dana, &p.alpha, &record, "First.", &[]).await?;
    notes::post(&p.dana, &p.alpha, &record, "Second, @Ana Reyes.", &[p.ana.id]).await?;
    notes::request_check(&p.dana, &p.alpha, &record, p.ana.id, "").await?;
    // Another product's notes stay on that product.
    let nut = Target::Product(product(&p.alpha, "Hex nut M8", "HN-M8").await?);
    notes::post(&p.dana, &p.alpha, &nut, "On the nut.", &[]).await?;

    let notes = page_notes(&app, &p.ana, format!("/alpha/products/{}", bolt.id)).await;

    let kinds: Vec<&str> = notes.iter().map(|note| note["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["check_request", "note", "note"]);
    assert_eq!(notes[0]["body"], "");
    assert_eq!(notes[0]["mentions"], json!([{ "id": p.ana.id, "name": "Ana Reyes" }]));
    assert_eq!(notes[1]["body"], "Second, @Ana Reyes.");
    assert_eq!(notes[1]["mentions"], json!([{ "id": p.ana.id, "name": "Ana Reyes" }]));
    assert_eq!(notes[2]["body"], "First.");
    assert!(notes[2]["createdAt"].is_string());

    Ok(())
}

// --- Who can view a record ----------------------------------------------------------------------

#[laravel::test]
async fn viewers_are_this_companys_members_who_can_view_the_product(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    // Only Administrator: a member without `products:view`.
    member_in(&p.alpha, "Al Admin", "al@notes.test", &[app::access::ADMINISTRATOR]).await?;
    // Sees products only in Beta.
    member_in(&p.beta, "Bo Beta", "bo@notes.test", &["inventory_user"]).await?;
    // Not a member anywhere.
    create!(User::factory() { name: "Nora None", email: "nora@notes.test" }).await?;
    let bolt = Target::Product(product(&p.beta, "Hex bolt M8", "HB-M8").await?);

    let alpha = records::viewers(&p.alpha, &bolt).await?;
    let beta = records::viewers(&p.beta, &bolt).await?;

    assert_eq!(names(&alpha), ["Ana Reyes", "Dana Lim"]);
    assert_eq!(names(&beta), ["Ana Reyes", "Bo Beta"]);

    Ok(())
}

#[laravel::test]
async fn viewers_of_a_supplier_only_contact_need_suppliers_view(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    member_in(&s.alpha, "Sal Sales", "sal@notes.test", &["sales_manager"]).await?;
    member_in(&s.alpha, "Pia Purchase", "pia@notes.test", &["purchase_user"]).await?;
    let pipes = Target::Partner(supplier(&s.alpha, "Pipe Works").await?);
    let acme = Target::Partner(customer(&s.alpha, "Acme Trading").await?);

    assert_eq!(names(&records::viewers(&s.alpha, &pipes).await?), ["Pia Purchase"]);
    assert_eq!(names(&records::viewers(&s.alpha, &acme).await?), ["Sal Sales"]);

    Ok(())
}

#[laravel::test]
async fn the_registry_finds_records_by_type_key_and_id(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;

    let found = Target::find_or_404("product", bolt.id).await?;
    assert_eq!(
        (found.record_type(), found.id(), found.label()),
        (RecordType::Product, bolt.id, "Hex bolt M8")
    );
    assert_eq!(found.url(&s.beta), format!("/beta/products/{}", bolt.id));
    let found = Target::find_or_404("partner", acme.id).await?;
    assert_eq!(found.label(), "Acme Trading");
    assert_eq!(found.url(&s.alpha), format!("/alpha/contacts/{}", acme.id));

    assert_eq!(status(Target::find_or_404("invoice", bolt.id).await), 404);
    assert_eq!(
        status(Target::find_or_404("product", acme.id + bolt.id + 1000).await),
        404
    );
    assert_eq!(status(Target::find_or_404("Product", bolt.id).await), 404);

    Ok(())
}

// --- The record viewers endpoint -----------------------------------------------------------------

fn viewers_url(code: &str, record_type: &str, id: i64) -> String {
    format!("/{code}/record-viewers?type={record_type}&id={id}")
}

#[laravel::test]
async fn the_viewers_endpoint_lists_this_companys_viewers(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    member_in(&p.alpha, "Al Admin", "al@notes.test", &[app::access::ADMINISTRATOR]).await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    let response = app
        .get(viewers_url("alpha", "product", bolt.id))
        .acting_as(&p.dana)
        .await;
    response.assert_ok().assert_header("cache-control", "private, no-store");
    assert_eq!(
        response.json(),
        json!([{ "id": p.ana.id, "name": "Ana Reyes" }, { "id": p.dana.id, "name": "Dana Lim" }])
    );

    // Beta's members who see products: only Ana.
    let response = app.get(viewers_url("beta", "product", bolt.id)).acting_as(&p.ana).await;
    response.assert_ok();
    assert_eq!(response.json(), json!([{ "id": p.ana.id, "name": "Ana Reyes" }]));

    Ok(())
}

#[laravel::test]
async fn the_viewers_endpoint_refuses_unknown_records_and_users_who_cannot_view(
    app: Application,
) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sal = member_in(&s.alpha, "Sal Sales", "sal@notes.test", &["sales_manager"]).await?;
    let pia = member_in(&s.alpha, "Pia Purchase", "pia@notes.test", &["purchase_user"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let pipes = supplier(&s.alpha, "Pipe Works").await?;

    app.get(viewers_url("alpha", "partner", pipes.id))
        .acting_as(&sal)
        .await
        .assert_forbidden();
    app.get(viewers_url("alpha", "partner", pipes.id))
        .acting_as(&pia)
        .await
        .assert_ok();
    app.get(viewers_url("alpha", "invoice", bolt.id))
        .acting_as(&pia)
        .await
        .assert_not_found();
    app.get(viewers_url("alpha", "product", bolt.id + pipes.id + 1000))
        .acting_as(&pia)
        .await
        .assert_not_found();
    app.get("/alpha/record-viewers")
        .acting_as(&pia)
        .await
        .assert_not_found();
    // Without `products:view` (Mia has no groups).
    app.get(viewers_url("alpha", "product", bolt.id))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();

    Ok(())
}

#[laravel::test]
async fn the_viewers_endpoint_is_closed_to_other_companies_and_guests(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.beta, &s.beta_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    crate::support::assert_cannot_reach(&app, &s.beta_user, &viewers_url("alpha", "product", bolt.id)).await;
    app.get(viewers_url("alpha", "product", bolt.id))
        .header("sec-fetch-dest", "empty")
        .await
        .assert_unauthorized();

    Ok(())
}

// --- Posting: mentions and limits -----------------------------------------------------------------

#[laravel::test]
async fn a_mention_notifies_each_person_once_and_never_the_author(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let note = notes::post(
        &p.dana,
        &p.alpha,
        &bolt,
        "Can you check the shelf?",
        &[p.ana.id, p.dana.id, p.ana.id],
    )
    .await?;

    assert_eq!(
        serde_json::to_value(&note.mentions.0)?,
        json!([{ "id": p.ana.id, "name": "Ana Reyes" }, { "id": p.dana.id, "name": "Dana Lim" }])
    );
    let ana = notifications_of(&p.ana).await?;
    assert_eq!(ana.len(), 1, "one notification for a person mentioned twice");
    let sent = &ana[0];
    assert_eq!(sent.company_id, p.alpha.id);
    assert_eq!(sent.kind, NotificationKind::Mentioned);
    assert_eq!((sent.actor_id, sent.actor_name.as_str()), (Some(p.dana.id), "Dana Lim"));
    assert_eq!((sent.record_type, sent.record_id), (RecordType::Product, bolt.id()));
    assert_eq!(sent.data.0, mentioned("Can you check the shelf?"));
    assert!(sent.read_at.is_none());
    assert!(
        notifications_of(&p.dana).await?.is_empty(),
        "a self-mention notifies nobody"
    );

    Ok(())
}

#[laravel::test]
async fn only_this_companys_members_who_can_view_may_be_mentioned(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let al = member_in(&p.alpha, "Al Admin", "al@notes.test", &[app::access::ADMINISTRATOR]).await?;
    let bo = member_in(&p.beta, "Bo Beta", "bo@notes.test", &["inventory_user"]).await?;
    let nora = create!(User::factory() { name: "Nora None", email: "nora@notes.test" }).await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    for (who, id) in [
        ("a member who can't view", al.id),
        ("a Beta-only user", bo.id),
        ("a non-member", nora.id),
    ] {
        let (field, message) = refusal(notes::post(&p.dana, &p.alpha, &bolt, "Look.", &[p.ana.id, id]).await);
        assert_eq!(field, "mentions", "{who}");
        assert_eq!(
            message, "You can only mention people who can see this product in Alpha.",
            "{who}"
        );
    }
    assert_eq!(Note::query().count().await?, 0);
    assert_eq!(
        Notification::query().count().await?,
        0,
        "a refused note notifies nobody"
    );

    Ok(())
}

#[laravel::test]
async fn a_note_mentions_at_most_20_people(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    let mut viewers = vec![p.ana.id];
    for n in 0..19 {
        let user = member_in(
            &p.alpha,
            &format!("Viewer {n:02}"),
            &format!("v{n}@notes.test"),
            &["viewer"],
        )
        .await?;
        viewers.push(user.id);
    }

    let note = notes::post(&p.dana, &p.alpha, &bolt, "Everyone, look.", &viewers).await?;
    assert_eq!(note.mentions.0.len(), 20);
    assert_eq!(Notification::query().count().await?, 20);

    viewers.push(p.dana.id);
    assert_eq!(
        refusal(notes::post(&p.dana, &p.alpha, &bolt, "Everyone, look.", &viewers).await),
        (
            "mentions".to_owned(),
            "A note may mention at most 20 people.".to_owned()
        )
    );

    Ok(())
}

#[laravel::test]
async fn a_note_needs_text_up_to_5000_characters(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    assert_eq!(
        refusal(notes::post(&p.dana, &p.alpha, &bolt, " \n ", &[]).await),
        ("body".to_owned(), "Write a note.".to_owned())
    );
    let too_long = "é".repeat(5_001);
    assert_eq!(
        refusal(notes::post(&p.dana, &p.alpha, &bolt, &too_long, &[]).await),
        (
            "body".to_owned(),
            "A note may have at most 5,000 characters.".to_owned()
        )
    );
    let longest = "é".repeat(5_000);
    let note = notes::post(&p.dana, &p.alpha, &bolt, &longest, &[p.ana.id]).await?;
    assert_eq!(note.body.chars().count(), 5_000);

    // The notification keeps the start, on one line.
    let excerpt = notifications_of(&p.ana).await?[0].data.0.excerpt.clone().unwrap();
    assert_eq!(excerpt, format!("{}…", "é".repeat(notes::EXCERPT_CHARS)));
    assert_eq!(notes::excerpt("Two\n\nlines  here"), "Two lines here");

    Ok(())
}

#[laravel::test]
async fn posting_needs_the_records_view_permission(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sal = member_in(&s.alpha, "Sal Sales", "sal@notes.test", &["sales_manager"]).await?;
    let pipes = Target::Partner(supplier(&s.alpha, "Pipe Works").await?);
    let bolt = Target::Product(product(&s.alpha, "Hex bolt M8", "HB-M8").await?);

    assert_eq!(status(notes::post(&sal, &s.alpha, &pipes, "Hello.", &[]).await), 403);
    assert_eq!(
        status(notes::post(&s.alpha_user, &s.alpha, &bolt, "Hello.", &[]).await),
        403
    );
    assert_eq!(Note::query().count().await?, 0);

    Ok(())
}

// --- Ask to check -------------------------------------------------------------------------------

#[laravel::test]
async fn ask_to_check_writes_one_note_and_one_notification(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let note = notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, "  Please count the shelf. ").await?;

    assert_eq!(note.kind, NoteKind::CheckRequest);
    assert_eq!(note.body, "Please count the shelf.");
    assert_eq!(
        serde_json::to_value(&note.mentions.0)?,
        json!([{ "id": p.ana.id, "name": "Ana Reyes" }])
    );
    let sent = notifications_of(&p.ana).await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].kind, NotificationKind::CheckRequested);
    assert_eq!(sent[0].data.0.message.as_deref(), Some("Please count the shelf."));
    assert_eq!(sent[0].data.0.excerpt, None);

    // The message is optional.
    notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, "").await?;
    assert_eq!(notifications_of(&p.ana).await?[1].data.0, NotificationData::default());

    Ok(())
}

#[laravel::test]
async fn ask_to_check_names_someone_else_who_can_view(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let pia = member_in(&s.alpha, "Pia Purchase", "pia@notes.test", &["purchase_user"]).await?;
    let sal = member_in(&s.alpha, "Sal Sales", "sal@notes.test", &["sales_manager"]).await?;
    let bo = member_in(&s.beta, "Bo Beta", "bo@notes.test", &["purchase_manager"]).await?;
    let pipes = Target::Partner(supplier(&s.alpha, "Pipe Works").await?);

    let refused = |result| refusal::<Note>(result);
    assert_eq!(
        refused(notes::request_check(&pia, &s.alpha, &pipes, pia.id, "").await),
        ("user_id".to_owned(), "Choose someone other than yourself.".to_owned())
    );
    for (who, id) in [("a member who can't view", sal.id), ("a Beta-only user", bo.id)] {
        assert_eq!(
            refused(notes::request_check(&pia, &s.alpha, &pipes, id, "").await),
            (
                "user_id".to_owned(),
                "Choose someone who can see this contact in Alpha.".to_owned()
            ),
            "{who}"
        );
    }
    let (field, _) = refused(notes::request_check(&pia, &s.alpha, &pipes, sal.id, &"x".repeat(501)).await);
    assert_eq!(field, "message");
    assert_eq!(
        status(notes::request_check(&sal, &s.alpha, &pipes, pia.id, "").await),
        403
    );
    assert_eq!(Note::query().count().await?, 0);
    assert_eq!(Notification::query().count().await?, 0);

    Ok(())
}

// --- Sending inside the save ----------------------------------------------------------------------

#[laravel::test]
async fn a_save_that_fails_after_send_leaves_no_notification(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let saved: laravel::Result<()> = audit::transaction(async || {
        notifications::send(
            Some(&p.dana),
            p.ana.id,
            &p.alpha,
            NotificationKind::Mentioned,
            &bolt,
            mentioned("Hi"),
        )
        .await?;
        invalid!(body => "Something else failed.");
    })
    .await;

    assert!(saved.is_err());
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

// --- The unread count -------------------------------------------------------------------------------

async fn unread_prop(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    page.prop("unreadNotifications").cloned().expect("an unread count")
}

#[laravel::test]
async fn the_count_covers_every_company_the_user_still_belongs_to(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    let bo = member_in(&p.beta, "Bo Beta", "bo@notes.test", &["inventory_user"]).await?;
    notes::post(&p.dana, &p.alpha, &bolt, "From Alpha.", &[p.ana.id]).await?;
    notes::post(&bo, &p.beta, &bolt, "From Beta.", &[p.ana.id]).await?;

    assert_eq!(notifications::unread_count(&p.ana).await?, 2);
    assert_eq!(unread_prop(&app, &p.ana, "/alpha/products").await, json!(2));
    assert_eq!(unread_prop(&app, &p.ana, "/beta/products").await, json!(2));
    assert_eq!(unread_prop(&app, &p.dana, "/alpha/products").await, json!(0));

    // A read one no longer counts.
    let mut first = notifications_of(&p.ana).await?.remove(0);
    update!(first {
        read_at: Some(laravel::now().timestamp())
    })
    .await?;
    assert_eq!(notifications::unread_count(&p.ana).await?, 1);

    Ok(())
}

#[laravel::test]
async fn leaving_or_deactivating_a_company_hides_its_notifications(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    let bo = member_in(&p.beta, "Bo Beta", "bo@notes.test", &["inventory_user"]).await?;
    notes::post(&p.dana, &p.alpha, &bolt, "From Alpha.", &[p.ana.id]).await?;
    notes::post(&bo, &p.beta, &bolt, "From Beta.", &[p.ana.id]).await?;
    let visible = async |user: &User| -> laravel::Result<Vec<i64>> {
        Ok(notifications::visible_to(user)
            .order_by(Notification::id)
            .get()
            .await?
            .into_iter()
            .map(|n| n.company_id)
            .collect())
    };
    assert_eq!(visible(&p.ana).await?, [p.alpha.id, p.beta.id]);

    let mut beta = p.beta.clone();
    audit::transaction(async || {
        update!(beta { is_active: false }).await?;
        Ok(())
    })
    .await?;
    assert_eq!(visible(&p.ana).await?, [p.alpha.id]);
    assert_eq!(notifications::unread_count(&p.ana).await?, 1);

    p.alpha.users().detach(&p.ana).await?;
    assert_eq!(visible(&p.ana).await?, Vec::<i64>::new());
    assert_eq!(notifications::unread_count(&p.ana).await?, 0);
    assert_eq!(notifications_of(&p.ana).await?.len(), 2, "hidden, not deleted");

    // Never another user's.
    assert_eq!(visible(&p.dana).await?, Vec::<i64>::new());

    Ok(())
}

// --- Lines as their reader sees them --------------------------------------------------------------

#[laravel::test]
async fn a_line_shows_the_record_and_excerpt_to_someone_who_can_view_it(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notes::post(&p.dana, &p.alpha, &bolt, "Two boxes short.", &[p.ana.id]).await?;

    let lines = notifications::lines(&p.ana, notifications::visible_to(&p.ana).get().await?).await?;

    let line = serde_json::to_value(&lines)?;
    assert_eq!(
        line[0]["company"],
        json!({ "id": p.alpha.id, "name": "Alpha", "code": "alpha", "currency": "PHP" })
    );
    assert_eq!(line[0]["kind"], "mentioned");
    assert_eq!(line[0]["actorName"], "Dana Lim");
    assert_eq!(line[0]["recordType"], "product");
    assert_eq!(line[0]["label"], "Hex bolt M8");
    assert_eq!(line[0]["data"], json!({ "excerpt": "Two boxes short." }));
    assert_eq!(line[0]["readAt"], Value::Null);

    Ok(())
}

#[laravel::test]
async fn a_line_drops_the_name_and_text_when_the_reader_can_no_longer_view(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Mia lost `products:view` (she has no groups); Pia never had `customers:view`.
    let pia = member_in(&s.alpha, "Pia Purchase", "pia@notes.test", &["purchase_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@notes.test", &["inventory_user"]).await?;
    let bolt = Target::Product(product(&s.alpha, "Hex bolt M8", "HB-M8").await?);
    let acme = Target::Partner(customer(&s.alpha, "Acme Trading").await?);
    notifications::send(
        Some(&dana),
        s.alpha_user.id,
        &s.alpha,
        NotificationKind::Mentioned,
        &bolt,
        mentioned("Secret."),
    )
    .await?;
    let asked = NotificationData {
        message: Some("Check their terms.".to_owned()),
        ..NotificationData::default()
    };
    notifications::send(
        Some(&dana),
        pia.id,
        &s.alpha,
        NotificationKind::CheckRequested,
        &acme,
        asked,
    )
    .await?;

    let mia = notifications::lines(&s.alpha_user, notifications::visible_to(&s.alpha_user).get().await?).await?;
    let pia = notifications::lines(&pia, notifications::visible_to(&pia).get().await?).await?;

    let mia = serde_json::to_value(&mia)?;
    assert_eq!(mia[0]["label"], Value::Null);
    assert_eq!(mia[0]["data"], json!({}));
    assert_eq!(mia[0]["recordType"], "product");
    assert_eq!(mia[0]["actorName"], "Dana Lim");
    let pia = serde_json::to_value(&pia)?;
    assert_eq!(pia[0]["label"], Value::Null);
    assert_eq!(pia[0]["data"], json!({}));
    assert_eq!(pia[0]["recordType"], "partner");

    Ok(())
}

#[laravel::test]
async fn a_line_for_a_record_that_is_gone_has_no_name(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let gone = Target::Product(Product::factory().create().await?);
    let id = gone.id();
    notifications::send(
        Some(&p.dana),
        p.ana.id,
        &p.alpha,
        NotificationKind::Mentioned,
        &gone,
        mentioned("Hi"),
    )
    .await?;
    db::query!("DELETE FROM products WHERE id = {id}").delete().await?;

    let lines = notifications::lines(&p.ana, notifications::visible_to(&p.ana).get().await?).await?;

    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].label, None);
    assert_eq!(lines[0].data, NotificationData::default());

    Ok(())
}

// --- Cleanup ------------------------------------------------------------------------------------

#[laravel::test]
async fn the_cleanup_deletes_notifications_older_than_90_days(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let sent = async |days_ago: i64, read: bool| -> laravel::Result<Notification> {
        let at = laravel::now().minus(days_ago.days()).timestamp();
        create!(Notification {
            user_id: p.ana.id,
            company_id: p.alpha.id,
            kind: NotificationKind::Mentioned,
            actor_id: Some(p.dana.id),
            actor_name: "Dana Lim",
            record_type: RecordType::Product,
            record_id: bolt.id,
            data: Json(NotificationData::default()),
            read_at: read.then_some(at),
            created_at: at,
        })
        .await
    };
    let old_read = sent(91, true).await?;
    let old_unread = sent(91, false).await?;
    let recent = sent(89, false).await?;

    app::console::prune_notifications().await?;

    let left: Vec<i64> = notifications_of(&p.ana).await?.into_iter().map(|n| n.id).collect();
    assert_eq!(left, [recent.id]);
    assert!(!left.contains(&old_read.id) && !left.contains(&old_unread.id));

    Ok(())
}

// --- Routes still to come -----------------------------------------------------------------------

/// The sprint's later slices replace these 404s; each removes its routes from this list.
#[laravel::test]
async fn the_routes_of_later_slices_are_404_until_they_land(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notes::post(&p.dana, &p.alpha, &bolt, "Look.", &[p.ana.id]).await?;
    let id = notifications_of(&p.ana).await?[0].id;

    for url in [
        "/alpha/notifications".to_owned(),
        "/alpha/notifications/count".to_owned(),
        "/alpha/notifications/latest".to_owned(),
        format!("/alpha/notifications/{id}"),
    ] {
        app.get(&url).acting_as(&p.ana).await.assert_not_found();
    }
    for url in [
        "/alpha/notes".to_owned(),
        "/alpha/check-requests".to_owned(),
        "/alpha/notifications/read-all".to_owned(),
        format!("/alpha/notifications/{id}/read"),
    ] {
        app.post(&url).acting_as(&p.ana).await.assert_not_found();
    }

    Ok(())
}

// --- Fix round 1 --------------------------------------------------------------------------------

#[laravel::test]
async fn zero_width_characters_alone_are_an_empty_note_or_message(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    for body in ["\u{200B}", " \u{200C}\u{200D} ", "\u{2060}\n\u{FEFF}"] {
        assert_eq!(
            refusal(notes::post(&p.dana, &p.alpha, &bolt, body, &[]).await),
            ("body".to_owned(), "Write a note.".to_owned()),
            "{body:?}"
        );
    }
    // Text with a zero-width character inside is kept as typed.
    let note = notes::post(&p.dana, &p.alpha, &bolt, "Two\u{200B}boxes", &[]).await?;
    assert_eq!(note.body, "Two\u{200B}boxes");

    // A check request's message made only of them counts as no message.
    let note = notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, "\u{200B} \u{FEFF}").await?;
    assert_eq!(note.body, "");
    assert_eq!(notifications_of(&p.ana).await?[0].data.0, NotificationData::default());

    Ok(())
}

#[laravel::test]
async fn a_nul_character_is_refused_on_its_field(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let (field, message) = refusal(notes::post(&p.dana, &p.alpha, &bolt, "Two\u{0}boxes", &[p.ana.id]).await);
    assert_eq!(field, "body");
    assert!(message.contains("can't be saved"), "{message}");
    let (field, _) = refusal(notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, "Count\u{0}it").await);
    assert_eq!(field, "message");
    assert_eq!(Note::query().count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_notification_without_an_actor_comes_from_the_system(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let sent = notifications::send(
        None,
        p.ana.id,
        &p.alpha,
        NotificationKind::Mentioned,
        &bolt,
        NotificationData::default(),
    )
    .await?;
    assert_eq!((sent.actor_id, sent.actor_name.as_str()), (None, "System"));

    let lines = notifications::lines(&p.ana, notifications::visible_to(&p.ana).get().await?).await?;
    assert_eq!(lines[0].actor_name, "System");
    assert_eq!(lines[0].label.as_deref(), Some("Hex bolt M8"));

    Ok(())
}

#[laravel::test]
async fn the_database_refuses_an_unknown_notification_kind(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    let sent = notifications::send(
        Some(&p.dana),
        p.ana.id,
        &p.alpha,
        NotificationKind::Mentioned,
        &bolt,
        NotificationData::default(),
    )
    .await?;
    let id = sent.id;

    let changed = db::transaction(async |_| {
        db::query!("UPDATE notifications SET kind = 'approved' WHERE id = {id}")
            .update()
            .await
    })
    .await;
    assert!(
        changed.is_err_and(|error| error.to_string().contains("notifications_kind_check")),
        "an unknown kind was stored"
    );

    Ok(())
}

/// The endpoint's bulk check must agree with `Target::can_view` member by member.
async fn assert_viewers_match_can_view(company: &Company, targets: &[Target]) -> laravel::Result<()> {
    let members = company
        .users()
        .query()
        .order_by(User::name)
        .order_by(User::id)
        .get()
        .await?;
    for target in targets {
        let mut expected = Vec::new();
        for member in &members {
            if target.can_view(member, company).await? {
                expected.push(member.id);
            }
        }
        let bulk: Vec<i64> = records::viewers(company, target).await?.iter().map(|u| u.id).collect();
        assert_eq!(bulk, expected, "{} in {}", target.label(), company.name);
    }
    Ok(())
}

#[laravel::test]
async fn bulk_viewers_agree_with_can_view_on_the_seeded_companies(app: Application) -> laravel::Result<()> {
    let _disk = laravel::storage::fake("local")?;
    app.seed(app::seeders::database).await;

    let mut targets: Vec<Target> = Product::query()
        .order_by(Product::id)
        .limit(5)
        .get()
        .await?
        .into_iter()
        .map(Target::Product)
        .collect();
    targets.extend(
        app::models::Partner::query()
            .get()
            .await?
            .into_iter()
            .map(Target::Partner),
    );
    assert!(
        targets
            .iter()
            .any(|t| matches!(t, Target::Partner(p) if !p.is_customer))
    );
    assert!(
        targets
            .iter()
            .any(|t| matches!(t, Target::Partner(p) if !p.is_supplier))
    );
    for company in Company::query().get().await? {
        assert_viewers_match_can_view(&company, &targets).await?;
    }

    Ok(())
}

#[laravel::test]
async fn bulk_viewers_follow_overrides_implied_groups_and_super_admins(_app: Application) -> laravel::Result<()> {
    use app::models::PermissionOverride;

    let s = two_companies().await?;
    // Inventory Manager implies Inventory User, which gives `products:view`.
    member_in(&s.alpha, "Ivy Manager", "ivy@notes.test", &["inventory_manager"]).await?;
    // Denied `products:view` by an override, though a group gives it.
    let den = member_in(&s.alpha, "Den Denied", "den@notes.test", &["inventory_user"]).await?;
    // Given `suppliers:view` by an override, with no groups.
    let gil = member_in(&s.alpha, "Gil Granted", "gil@notes.test", &[]).await?;
    // A super admin who is a member with no groups, and one who isn't a member.
    let root = create!(User::factory().super_admin() { name: "Root Member", email: "root@notes.test" }).await?;
    crate::support::join(&s.alpha, &root).await?;
    create!(User::factory().super_admin() { name: "Sky Outsider", email: "sky@notes.test" }).await?;
    // Overrides in Beta don't count in Alpha.
    crate::support::join(&s.beta, &gil).await?;
    for (company, user, permission, granted) in [
        (&s.alpha, &den, "products:view", false),
        (&s.alpha, &gil, "suppliers:view", true),
        (&s.beta, &gil, "products:view", true),
    ] {
        create!(PermissionOverride {
            company_id: company.id,
            user_id: user.id,
            permission: permission,
            granted: granted,
        })
        .await?;
    }
    let bolt = Target::Product(product(&s.alpha, "Hex bolt M8", "HB-M8").await?);
    let pipes = Target::Partner(supplier(&s.alpha, "Pipe Works").await?);
    let acme = Target::Partner(customer(&s.alpha, "Acme Trading").await?);

    assert_eq!(
        names(&records::viewers(&s.alpha, &bolt).await?),
        ["Ivy Manager", "Root Member"]
    );
    assert_eq!(
        names(&records::viewers(&s.alpha, &pipes).await?),
        ["Gil Granted", "Root Member"]
    );
    assert_eq!(names(&records::viewers(&s.alpha, &acme).await?), ["Root Member"]);
    assert_viewers_match_can_view(&s.alpha, &[bolt, pipes, acme]).await?;

    Ok(())
}

#[laravel::test]
async fn the_viewers_endpoint_allows_60_requests_a_minute(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let url = viewers_url("alpha", "product", bolt.id);

    // A token bucket refills as time passes: hold the clock so 60 requests use it all.
    app.freeze_time();
    for _ in 0..60 {
        app.get(&url).acting_as(&p.dana).await.assert_ok();
    }
    app.get(&url).acting_as(&p.dana).await.assert_status(429);
    // Another user has their own count.
    app.get(&url).acting_as(&p.ana).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn a_product_or_contact_with_notes_in_any_company_cannot_be_deleted(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = customer(&p.alpha, "Acme Trading").await?;
    let bare = product(&p.alpha, "Hex nut M8", "HN-M8").await?;
    let bea = member_in(&p.beta, "Bo Beta", "bo@notes.test", &["sales_manager"]).await?;
    notes::post(&p.dana, &p.alpha, &Target::Product(bolt.clone()), "Look.", &[]).await?;
    // Only Beta has a note on the contact.
    notes::post(&bea, &p.beta, &Target::Partner(acme.clone()), "Look.", &[]).await?;

    let deleted = db::transaction(async |_| bolt.clone().delete().await).await;
    assert!(
        deleted.is_err_and(|error| error.to_string().contains("this product has notes")),
        "a product with notes was deleted"
    );
    let id = acme.id;
    let deleted = db::transaction(async |_| db::query!("DELETE FROM partners WHERE id = {id}").delete().await).await;
    assert!(
        deleted.is_err_and(|error| error.to_string().contains("this contact has notes")),
        "a contact with notes was deleted"
    );
    assert!(Product::find(bolt.id).await?.is_some());
    assert!(app::models::Partner::find(acme.id).await?.is_some());

    // Without notes nothing stops it at this level.
    let id = bare.id;
    db::query!("DELETE FROM products WHERE id = {id}").delete().await?;
    assert!(Product::find(bare.id).await?.is_none());

    // Archive stays available.
    let mut archived = bolt.clone();
    audit::transaction(async || {
        update!(archived { active: false }).await?;
        Ok(())
    })
    .await?;
    assert!(!Product::find(bolt.id).await?.expect("still there").active);

    Ok(())
}
