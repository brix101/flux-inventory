//! Sprint 10 slice 1 (notes and notifications core), tried at its edges: the trigger against
//! every SQL path, one company's notes and viewers against another's, who may be mentioned, the
//! count and redaction as access changes, text and mention boundaries, the cleanup's boundary,
//! and the lazy count prop.

use crate::support::{
    assert_cannot_reach, customer, customer_and_supplier, join, member_in, notifications_of, page_notes, product,
    put_in_groups, supplier, two_companies,
};
use app::models::{Company, Note, Notification, NotificationData, NotificationKind, Partner, Product, User};
use app::records::{self, Target};
use app::{access, audit, notes, notifications};
use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::validation::{InvalidInput, invalid};
use serde_json::{Value, json};

fn refusal<T: std::fmt::Debug>(result: laravel::Result<T>) -> (String, String) {
    let error = result.expect_err("refused");
    let invalid = error
        .downcast_ref::<InvalidInput>()
        .unwrap_or_else(|| panic!("not a validation error: {error}"));
    let (field, messages) = invalid.errors().first().expect("an error");
    (field.clone(), messages[0].clone())
}

fn field_of<T: std::fmt::Debug>(result: laravel::Result<T>) -> String {
    refusal(result).0
}

fn names(users: &[User]) -> Vec<&str> {
    users.iter().map(|user| user.name.as_str()).collect()
}

fn viewers_url(code: &str, record_type: &str, id: i64) -> String {
    format!("/{code}/record-viewers?type={record_type}&id={id}")
}

/// Ana sees products in Alpha and Beta, Dana only in Alpha.
struct People {
    alpha: Company,
    beta: Company,
    ana: User,
    dana: User,
}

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

fn excerpt_data(text: &str) -> NotificationData {
    NotificationData {
        excerpt: Some(text.to_owned()),
        ..NotificationData::default()
    }
}

// --- The trigger --------------------------------------------------------------------------------

#[laravel::test]
async fn a_bulk_update_or_delete_of_notes_is_refused(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notes::post(&p.dana, &p.alpha, &bolt, "One.", &[]).await?;
    notes::post(&p.dana, &p.alpha, &bolt, "Two.", &[]).await?;

    let changed = db::transaction(async |_| db::query!("UPDATE notes SET id = id").update().await).await;
    assert!(changed.is_err(), "a no-op update of every note went through");
    let moved = db::transaction(async |_| {
        db::query!("UPDATE notes SET company_id = company_id + 0, record_id = record_id")
            .update()
            .await
    })
    .await;
    assert!(moved.is_err(), "notes were moved");
    let deleted = db::transaction(async |_| db::query!("DELETE FROM notes").delete().await).await;
    assert!(deleted.is_err(), "every note was deleted");

    assert_eq!(Note::query().count().await?, 2);

    Ok(())
}

#[laravel::test]
async fn truncating_notes_is_refused(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notes::post(&p.dana, &p.alpha, &bolt, "Keep me.", &[]).await?;

    let truncated = db::transaction(async |tx| tx.query("TRUNCATE notes").statement().await).await;

    assert!(truncated.is_err(), "TRUNCATE emptied the notes");
    assert_eq!(Note::query().count().await?, 1);

    Ok(())
}

#[laravel::test]
async fn a_company_with_notes_cannot_be_deleted_but_notifications_go_with_their_user(
    _app: Application,
) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notes::post(&p.dana, &p.alpha, &bolt, "Look, @Ana.", &[p.ana.id]).await?;
    let alpha_id = p.alpha.id;

    let deleted =
        db::transaction(async |_| db::query!("DELETE FROM companies WHERE id = {alpha_id}").delete().await).await;
    assert!(deleted.is_err(), "a company with notes was deleted");
    assert_eq!(Note::query().count().await?, 1);

    // A note doesn't hold its author or the people it mentions.
    let dana_id = p.dana.id;
    let ana_id = p.ana.id;
    let removed = db::transaction(async |_| {
        db::query!("DELETE FROM users WHERE id = {dana_id} OR id = {ana_id}")
            .delete()
            .await
    })
    .await;
    assert!(removed.is_ok(), "users with notes can't be deleted: {removed:?}");
    let note = Note::query().first().await?.expect("the note stays");
    assert_eq!(note.user_name, "Dana Lim");
    assert_eq!(
        Notification::query().count().await?,
        0,
        "a deleted user's notifications go"
    );

    Ok(())
}

// --- One company's notes and viewers --------------------------------------------------------------

#[laravel::test]
async fn betas_user_cannot_open_alphas_product_page_or_viewers(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;
    put_in_groups(
        &s.beta,
        &s.beta_user,
        &["inventory_manager", "sales_manager", "purchase_manager"],
    )
    .await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    notes::post(
        &s.alpha_user,
        &s.alpha,
        &Target::Product(bolt.clone()),
        "Alpha only.",
        &[],
    )
    .await?;

    assert_cannot_reach(&app, &s.beta_user, &format!("/alpha/products/{}", bolt.id)).await;
    assert_cannot_reach(&app, &s.beta_user, &format!("/alpha/contacts/{}", acme.id)).await;
    assert_cannot_reach(&app, &s.beta_user, &viewers_url("alpha", "partner", acme.id)).await;
    // In Beta the shared product shows, without Alpha's note, and Beta's viewers only.
    assert_eq!(
        page_notes(&app, &s.beta_user, format!("/beta/products/{}", bolt.id)).await,
        Vec::<Value>::new()
    );
    let response = app
        .get(viewers_url("beta", "product", bolt.id))
        .acting_as(&s.beta_user)
        .await;
    response.assert_ok();
    assert_eq!(response.json(), json!([{ "id": s.beta_user.id, "name": "Bea Member" }]));

    Ok(())
}

#[laravel::test]
async fn a_contacts_notes_never_show_on_the_product_with_the_same_id(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    put_in_groups(&p.alpha, &p.dana, &["purchase_user"]).await?;
    // Line up a product and a contact with one id.
    db::transaction(async |tx| {
        tx.query("select setval('products_id_seq', 9000000)")
            .statement()
            .await?;
        tx.query("select setval('partners_id_seq', 9000000)").statement().await
    })
    .await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let pipes = supplier(&p.alpha, "Pipe Works").await?;
    assert_eq!(bolt.id, pipes.id);
    notes::post(
        &p.dana,
        &p.alpha,
        &Target::Partner(pipes.clone()),
        "On the supplier.",
        &[],
    )
    .await?;

    assert_eq!(
        page_notes(&app, &p.dana, format!("/alpha/products/{}", bolt.id)).await,
        Vec::<Value>::new()
    );
    let on_contact = page_notes(&app, &p.dana, format!("/alpha/contacts/{}", pipes.id)).await;
    assert_eq!(on_contact.len(), 1);

    Ok(())
}

#[laravel::test]
async fn a_page_shows_the_200_newest_notes(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let record = Target::Product(bolt.clone());
    for n in 1..=201 {
        notes::post(&p.dana, &p.alpha, &record, &format!("Note {n}"), &[]).await?;
    }

    let shown = page_notes(&app, &p.dana, format!("/alpha/products/{}", bolt.id)).await;

    assert_eq!(shown.len(), 200);
    assert_eq!(shown[0]["body"], "Note 201");
    assert_eq!(shown[199]["body"], "Note 2");

    Ok(())
}

// --- Who may view: the endpoint ------------------------------------------------------------------

#[laravel::test]
async fn a_sales_own_user_sees_customers_and_products_but_not_suppliers(app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let sol = member_in(&s.alpha, "Sol Own", "sol@edges.test", &["sales_own"]).await?;
    let pia = member_in(&s.alpha, "Pia Purchase", "pia@edges.test", &["purchase_user"]).await?;
    let acme = customer(&s.alpha, "Acme Trading").await?;
    let pipes = supplier(&s.alpha, "Pipe Works").await?;
    let both = customer_and_supplier(&s.alpha, "Both Ways").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    let get = async |record_type: &str, id: i64| app.get(viewers_url("alpha", record_type, id)).acting_as(&sol).await;
    let response = get("partner", acme.id).await;
    response.assert_ok();
    assert_eq!(response.json(), json!([{ "id": sol.id, "name": "Sol Own" }]));
    get("partner", pipes.id).await.assert_forbidden();
    let response = get("partner", both.id).await;
    response.assert_ok();
    assert_eq!(
        response.json(),
        json!([{ "id": pia.id, "name": "Pia Purchase" }, { "id": sol.id, "name": "Sol Own" }]),
        "a contact with both roles shows to either side"
    );
    get("product", bolt.id).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn the_viewers_endpoint_answers_odd_input_with_404(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;

    for query in [
        "type=product&id=abc".to_owned(),
        "type=product&id=-1".to_owned(),
        "type=product&id=0".to_owned(),
        "type=product&id=99999999999999999999".to_owned(),
        "type=product&id=".to_owned(),
        format!("id={}", bolt.id),
        format!("type=&id={}", bolt.id),
        format!("type=PRODUCT&id={}", bolt.id),
        format!("type={}&id={}", "p".repeat(5_000), bolt.id),
    ] {
        let response = app
            .get(format!("/alpha/record-viewers?{query}"))
            .acting_as(&p.dana)
            .await;
        assert_eq!(response.status().as_u16(), 404, "?{query}");
    }

    Ok(())
}

#[laravel::test]
async fn a_super_admin_is_a_viewer_only_where_they_are_a_member(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let root = create!(User::factory().super_admin() { name: "Root Admin", email: "root@edges.test" }).await?;
    join(&p.alpha, &root).await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let record = Target::Product(bolt.clone());

    // A member with no groups still sees everything, so may be mentioned.
    assert_eq!(
        names(&records::viewers(&p.alpha, &record).await?),
        ["Ana Reyes", "Dana Lim", "Root Admin"]
    );
    assert_eq!(names(&records::viewers(&p.beta, &record).await?), ["Ana Reyes"]);
    notes::post(&p.dana, &p.alpha, &record, "Root, look.", &[root.id]).await?;
    assert_eq!(
        field_of(notes::post(&p.ana, &p.beta, &record, "Root, look.", &[root.id]).await),
        "mentions"
    );

    let response = app.get(viewers_url("alpha", "product", bolt.id)).acting_as(&root).await;
    response.assert_ok();

    Ok(())
}

// --- Who may be mentioned -------------------------------------------------------------------------

#[laravel::test]
async fn a_former_member_who_kept_their_groups_cannot_be_mentioned(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let fay = member_in(&p.alpha, "Fay Former", "fay@edges.test", &["inventory_user"]).await?;
    // She leaves Alpha; her group rows stay behind.
    p.alpha.users().detach(&fay).await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    assert_eq!(
        names(&records::viewers(&p.alpha, &bolt).await?),
        ["Ana Reyes", "Dana Lim"]
    );
    assert_eq!(
        field_of(notes::post(&p.dana, &p.alpha, &bolt, "Fay?", &[fay.id]).await),
        "mentions"
    );
    assert_eq!(
        field_of(notes::request_check(&p.dana, &p.alpha, &bolt, fay.id, "").await),
        "user_id"
    );
    assert_eq!(Notification::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn made_up_mention_ids_are_refused(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    for id in [0, -1, i64::MAX, i64::MIN] {
        assert_eq!(
            field_of(notes::post(&p.dana, &p.alpha, &bolt, "Hi.", &[id]).await),
            "mentions",
            "{id}"
        );
        assert_eq!(
            field_of(notes::request_check(&p.dana, &p.alpha, &bolt, id, "").await),
            "user_id",
            "{id}"
        );
    }
    assert_eq!(Note::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn duplicates_count_once_toward_the_20_mentions(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    let mut ids = vec![p.ana.id, p.dana.id];
    for n in 0..18 {
        let user = member_in(
            &p.alpha,
            &format!("Viewer {n:02}"),
            &format!("dup{n}@edges.test"),
            &["viewer"],
        )
        .await?;
        ids.push(user.id);
    }
    // 20 people, 40 ids.
    let doubled: Vec<i64> = ids.iter().chain(ids.iter()).copied().collect();

    let note = notes::post(&p.dana, &p.alpha, &bolt, "Everyone.", &doubled).await?;

    assert_eq!(note.mentions.0.len(), 20);
    assert_eq!(
        note.mentions.0.iter().map(|m| m.id).collect::<Vec<_>>(),
        ids,
        "kept in the order first given"
    );
    // The author is one of the 20 and gets nothing.
    assert_eq!(Notification::query().count().await?, 19);
    assert!(notifications_of(&p.dana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn one_bad_mention_refuses_the_whole_note(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let al = member_in(&p.alpha, "Al Admin", "al@edges.test", &[access::ADMINISTRATOR]).await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    // The good mention comes first.
    assert_eq!(
        field_of(notes::post(&p.dana, &p.alpha, &bolt, "Hi.", &[p.ana.id, al.id]).await),
        "mentions"
    );

    assert_eq!(Note::query().count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn notes_and_mentions_still_work_on_an_archived_product(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let mut bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    audit::transaction(async || {
        update!(bolt { active: false }).await?;
        Ok(())
    })
    .await?;
    let record = Target::Product(Product::find(bolt.id).await?.expect("the product"));

    notes::post(&p.dana, &p.alpha, &record, "Archived, but look.", &[p.ana.id]).await?;

    assert_eq!(notifications_of(&p.ana).await?.len(), 1);

    Ok(())
}

// --- The count and visibility ---------------------------------------------------------------------

async fn unread_prop(app: &Application, user: &User, url: &str) -> Value {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    page.prop("unreadNotifications").cloned().expect("an unread count")
}

#[laravel::test]
async fn the_count_on_pages_drops_a_company_left_or_deactivated(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bo = member_in(&p.beta, "Bo Beta", "bo@edges.test", &["inventory_user"]).await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notes::post(&p.dana, &p.alpha, &bolt, "From Alpha.", &[p.ana.id]).await?;
    notes::post(&bo, &p.beta, &bolt, "From Beta.", &[p.ana.id]).await?;
    notes::post(&bo, &p.beta, &bolt, "From Beta again.", &[p.ana.id]).await?;
    assert_eq!(unread_prop(&app, &p.ana, "/alpha/products").await, json!(3));

    let mut alpha = p.alpha.clone();
    audit::transaction(async || {
        update!(alpha { is_active: false }).await?;
        Ok(())
    })
    .await?;
    assert_eq!(unread_prop(&app, &p.ana, "/beta/products").await, json!(2));

    // Back on: the hidden ones count again.
    audit::transaction(async || {
        update!(alpha { is_active: true }).await?;
        Ok(())
    })
    .await?;
    assert_eq!(unread_prop(&app, &p.ana, "/beta/products").await, json!(3));

    p.beta.users().detach(&p.ana).await?;
    assert_eq!(unread_prop(&app, &p.ana, "/alpha/products").await, json!(1));

    Ok(())
}

#[laravel::test]
async fn a_guest_page_counts_zero(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notes::post(&p.dana, &p.alpha, &bolt, "Look.", &[p.ana.id]).await?;

    let page = app.get("/login").await;
    let page = page.assert_ok().assert_inertia();

    assert_eq!(page.prop("unreadNotifications").cloned(), Some(json!(0)));

    Ok(())
}

#[laravel::test]
async fn the_count_is_left_out_of_partial_reloads_that_dont_ask_for_it(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notes::post(&p.dana, &p.alpha, &bolt, "Look.", &[p.ana.id]).await?;
    let url = format!("/alpha/products/{}", bolt.id());

    let response = app.get(&url).acting_as(&p.ana).await;
    let page = response.assert_ok().assert_inertia();
    assert_eq!(page.prop("unreadNotifications").cloned(), Some(json!(1)));

    page.reload_only(&["product"]).await.missing("unreadNotifications");
    page.load_deferred_props().await.missing("unreadNotifications");
    page.reload_only(&["unreadNotifications"])
        .await
        .equals("unreadNotifications", 1);

    Ok(())
}

// --- Lines as their reader sees them --------------------------------------------------------------

async fn lines_of(user: &User) -> laravel::Result<Value> {
    let lines = notifications::lines(user, notifications::visible_to(user).get().await?).await?;
    Ok(serde_json::to_value(&lines)?)
}

#[laravel::test]
async fn a_line_hides_the_record_after_the_reader_loses_view(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    // Kim could see products; the notification arrives, then her group goes. Her permissions
    // load only after the change (one load per test).
    let kim = member_in(&p.alpha, "Kim Lost", "kim@edges.test", &["inventory_user"]).await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);
    notifications::send(
        Some(&p.dana),
        kim.id,
        &p.alpha,
        NotificationKind::Mentioned,
        &bolt,
        excerpt_data("Shelf 3 is short."),
    )
    .await?;
    let group = crate::support::group(&p.alpha, "inventory_user").await?;
    group.users().detach(&kim).await?;

    let lines = lines_of(&kim).await?;

    assert_eq!(lines[0]["label"], Value::Null);
    assert_eq!(lines[0]["data"], json!({}));
    assert!(!lines.to_string().contains("Shelf 3"));
    assert!(!lines.to_string().contains("Hex bolt"));

    Ok(())
}

#[laravel::test]
async fn a_line_is_checked_in_its_own_company_not_another(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    // Lee sees products in Beta only; the mention came from Alpha.
    let lee = member_in(&s.beta, "Lee Two", "lee@edges.test", &["inventory_user"]).await?;
    join(&s.alpha, &lee).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &["inventory_user"]).await?;
    let bolt = Target::Product(product(&s.alpha, "Hex bolt M8", "HB-M8").await?);
    for company in [&s.alpha, &s.beta] {
        notifications::send(
            Some(&dana),
            lee.id,
            company,
            NotificationKind::Mentioned,
            &bolt,
            excerpt_data("Hi."),
        )
        .await?;
    }

    let lines = lines_of(&lee).await?;

    let by_company: Vec<(Value, Value)> = lines
        .as_array()
        .unwrap()
        .iter()
        .map(|line| (line["company"]["code"].clone(), line["label"].clone()))
        .collect();
    assert!(by_company.contains(&(json!("alpha"), Value::Null)));
    assert!(by_company.contains(&(json!("beta"), json!("Hex bolt M8"))));

    Ok(())
}

#[laravel::test]
async fn a_contact_line_follows_its_roles(_app: Application) -> laravel::Result<()> {
    let s = two_companies().await?;
    let pia = member_in(&s.alpha, "Pia Purchase", "pia@edges.test", &["purchase_user"]).await?;
    let dana = member_in(&s.alpha, "Dana Lim", "dana@edges.test", &["inventory_user"]).await?;
    let both = Target::Partner(customer_and_supplier(&s.alpha, "Both Ways").await?);
    let gone = customer(&s.alpha, "Gone Trading").await?;
    let gone_id = gone.id;
    let gone = Target::Partner(gone);
    for record in [&both, &gone] {
        notifications::send(
            Some(&dana),
            pia.id,
            &s.alpha,
            NotificationKind::Mentioned,
            record,
            excerpt_data("Look."),
        )
        .await?;
    }
    db::query!("DELETE FROM partners WHERE id = {gone_id}").delete().await?;
    assert!(Partner::find(gone_id).await?.is_none());

    let lines = lines_of(&pia).await?;

    assert_eq!(lines[0]["label"], "Both Ways", "a supplier role is enough");
    assert_eq!(lines[1]["label"], Value::Null);
    assert_eq!(lines[1]["data"], json!({}));

    Ok(())
}

// --- Writes that fail -----------------------------------------------------------------------------

#[laravel::test]
async fn a_note_in_a_save_that_fails_later_leaves_nothing(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let saved: laravel::Result<()> = audit::transaction(async || {
        notes::post(&p.dana, &p.alpha, &bolt, "Look.", &[p.ana.id]).await?;
        notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, "Count it.").await?;
        invalid!(body => "Something else failed.");
    })
    .await;

    assert!(saved.is_err());
    assert_eq!(Note::query().count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

// --- Text -----------------------------------------------------------------------------------------

#[laravel::test]
async fn the_5000_limit_counts_characters_not_bytes_or_surrounding_space(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    // Four-byte characters.
    let note = notes::post(&p.dana, &p.alpha, &bolt, &"🔩".repeat(5_000), &[p.ana.id]).await?;
    assert_eq!(note.body.chars().count(), 5_000);
    assert_eq!(
        field_of(notes::post(&p.dana, &p.alpha, &bolt, &"🔩".repeat(5_001), &[]).await),
        "body"
    );
    // Space around the text is trimmed before counting.
    let padded = format!("\n\n   {}   \n", "a".repeat(5_000));
    assert_eq!(
        notes::post(&p.dana, &p.alpha, &bolt, &padded, &[]).await?.body.len(),
        5_000
    );
    // Line breaks inside count.
    let lines = format!("{}\n{}", "a".repeat(2_500), "b".repeat(2_500));
    assert_eq!(
        field_of(notes::post(&p.dana, &p.alpha, &bolt, &lines, &[]).await),
        "body"
    );

    // The excerpt cuts on a character, not inside one.
    let excerpt = notifications_of(&p.ana).await?[0].data.0.excerpt.clone().unwrap();
    assert_eq!(excerpt, format!("{}…", "🔩".repeat(notes::EXCERPT_CHARS)));
    assert_eq!(
        notes::excerpt(&"é".repeat(140)),
        "é".repeat(140),
        "no ellipsis at exactly 140"
    );
    assert_eq!(notes::excerpt("  \t\n "), "");

    Ok(())
}

#[laravel::test]
async fn whitespace_of_every_kind_is_an_empty_note(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    for body in ["", " ", "\t\r\n", "\u{00A0}\u{2003}\u{3000}"] {
        assert_eq!(
            refusal(notes::post(&p.dana, &p.alpha, &bolt, body, &[p.ana.id]).await),
            ("body".to_owned(), "Write a note.".to_owned()),
            "{body:?}"
        );
    }
    assert_eq!(Note::query().count().await?, 0);
    assert!(notifications_of(&p.ana).await?.is_empty());

    Ok(())
}

#[laravel::test]
async fn a_nul_character_is_a_body_error_not_a_database_error(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let result = notes::post(&p.dana, &p.alpha, &bolt, "Two\u{0}boxes", &[]).await;
    let error = result.expect_err("refused");
    assert!(
        error.downcast_ref::<InvalidInput>().is_some(),
        "a NUL in the text gave: {error}"
    );

    let result = notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, "Count\u{0}it").await;
    let error = result.expect_err("refused");
    assert!(error.downcast_ref::<InvalidInput>().is_some(), "message: {error}");

    Ok(())
}

#[laravel::test]
async fn a_check_requests_message_counts_characters_and_may_be_blank(app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = Target::Product(product(&p.alpha, "Hex bolt M8", "HB-M8").await?);

    let note = notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, &"ñ".repeat(500)).await?;
    assert_eq!(note.body.chars().count(), 500);
    assert_eq!(
        field_of(notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, &"ñ".repeat(501)).await),
        "message"
    );
    // Past the wait before asking Ana about the same record again.
    app.travel(11.minutes());
    let blank = notes::request_check(&p.dana, &p.alpha, &bolt, p.ana.id, " \n\t ").await?;
    assert_eq!(blank.body, "");

    let sent = notifications_of(&p.ana).await?;
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[1].data.0,
        NotificationData::default(),
        "a blank message isn't kept"
    );
    // The whole message, never cut to an excerpt.
    assert_eq!(sent[0].data.0.message.as_deref().map(|m| m.chars().count()), Some(500));

    Ok(())
}

// --- Cleanup --------------------------------------------------------------------------------------

#[laravel::test]
async fn the_cleanup_boundary_is_90_days(_app: Application) -> laravel::Result<()> {
    let p = people().await?;
    let bolt = product(&p.alpha, "Hex bolt M8", "HB-M8").await?;
    let sent = async |at: laravel::time::Timestamp| -> laravel::Result<Notification> {
        create!(Notification {
            user_id: p.ana.id,
            company_id: p.alpha.id,
            kind: NotificationKind::Mentioned,
            actor_id: Some(p.dana.id),
            actor_name: "Dana Lim",
            record_type: app::records::RecordType::Product,
            record_id: bolt.id,
            data: Json(NotificationData::default()),
            created_at: at,
        })
        .await
    };
    let now = laravel::now();
    let just_kept = sent(now.minus(90.days()).plus(5.minutes()).timestamp()).await?;
    let just_gone = sent(now.minus(90.days()).minus(5.minutes()).timestamp()).await?;
    let fresh = sent(now.timestamp()).await?;
    let note = notes::post(
        &p.dana,
        &p.alpha,
        &Target::Product(bolt.clone()),
        "Notes aren't pruned.",
        &[],
    )
    .await?;

    let deleted = notifications::prune().await?;

    assert_eq!(deleted, 1);
    let left: Vec<i64> = notifications_of(&p.ana).await?.into_iter().map(|n| n.id).collect();
    assert_eq!(left, [just_kept.id, fresh.id]);
    assert!(!left.contains(&just_gone.id));
    assert!(Note::find(note.id).await?.is_some());

    // Nothing left to prune: a second run deletes nothing.
    assert_eq!(notifications::prune().await?, 0);

    Ok(())
}
