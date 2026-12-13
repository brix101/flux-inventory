use app::models::{CompanyProduct, Product, ProductType, User};
use app::seeders;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::prelude::*;
use serde_json::Value;

#[laravel::test]
async fn the_dev_seeder_fills_the_catalog(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    app.seed(seeders::database).await;

    let products = Product::query().get().await?;
    assert!(products.len() > 100, "got {} products", products.len());
    assert!(products.iter().any(|p| p.product_type == ProductType::Service));
    assert!(products.iter().any(|p| !p.active), "a few archived products");
    assert!(products.iter().any(|p| p.barcode.is_some()));
    assert!(products.iter().any(|p| p.category_id.is_none()));

    let settings = CompanyProduct::query().get().await?;
    let decimals = |value: &laravel::numeric::Decimal| value.normalized().fractional_digit_count();
    assert!(
        products
            .iter()
            .filter_map(|p| p.sale_price.as_ref())
            .chain(settings.iter().filter_map(|row| row.sale_price.as_ref()))
            .any(|price| decimals(price) >= 3),
        "some prices use more than 2 decimals"
    );
    assert!(settings.iter().any(|row| !row.active), "a few products hidden in Beta");

    let ana = User::query()
        .filter(User::email.eq("ana@flux.test"))
        .first_or_fail()
        .await?;
    let page = app
        .get("/alpha/products")
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_inertia();
    let rows = page.prop("products.data").and_then(Value::as_array).map_or(0, Vec::len);
    assert_eq!(rows, 50, "the first page is full");

    Ok(())
}

/// Fixed lists, no faker: every seed gives the same catalog, fast, with no audit entries, and
/// Alpha's and Beta's lists differ the way the plan asks.
#[laravel::test]
async fn the_dev_seeder_gives_the_same_fixed_catalog_quickly(app: Application) -> laravel::Result<()> {
    use app::models::{AuditLog, Company, SupplierPrice, Unit};
    use app::numbering;
    use laravel::numeric::Decimal;

    let _disk = storage::fake("local")?;
    // The SKUs carry the company's local year (`P{yy}`).
    app.travel_to("2026-06-01T00:00:00Z".parse::<laravel::time::Timestamp>().unwrap());
    let started = std::time::Instant::now();
    app.seed(seeders::database).await;
    let took = started.elapsed();
    // The seed now writes about 765 stock moves through the engine (some 4,000 statements), and
    // this is a debug build.
    assert!(took.as_secs() < 15, "seeding took {took:?}");

    // Fixed names, SKUs and prices.
    let bolt = Product::query()
        .filter(Product::name.eq("Hex bolt M8"))
        .first_or_fail()
        .await?;
    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    let beta = Company::query()
        .filter(Company::code.eq("beta"))
        .first_or_fail()
        .await?;
    let bolt_alpha = CompanyProduct::for_company(alpha.id, bolt.id)
        .await?
        .expect("Alpha keeps its cost");
    assert_eq!(
        bolt.price_used(Some(&bolt_alpha), &alpha.currency)
            .map(|(price, _)| price.normalized()),
        Some("5.75".parse::<Decimal>()?)
    );

    // Automatic SKUs in creation order, from the companies' shared default series, and the
    // counter carries on after them.
    let products = Product::query().order_by(Product::id).get().await?;
    let skus: Vec<&str> = products.iter().map(|p| p.sku.as_str()).collect();
    let expected: Vec<String> = (1..=products.len()).map(|n| format!("P26{n:05}")).collect();
    assert_eq!(skus, expected);
    assert_eq!(bolt.sku, expected[1], "the second product");
    for company in [&alpha, &beta] {
        assert_eq!(
            numbering::peek_sku(company).await?,
            format!("P26{:05}", products.len() + 1)
        );
    }

    // Supplier codes: the supplier's initials and the family's part code ("ACM-FAS-BLT-002").
    let codes: Vec<String> = SupplierPrice::query()
        .get()
        .await?
        .into_iter()
        .filter_map(|price| price.supplier_code)
        .collect();
    assert!(!codes.is_empty());
    let part_code = |code: &str| {
        let parts: Vec<&str> = code.split('-').collect();
        parts.len() == 4
            && parts[..3]
                .iter()
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
            && parts[3].len() == 3
            && parts[3].chars().all(|c| c.is_ascii_digit())
    };
    assert!(codes.iter().all(|code| part_code(code)), "{codes:?}");
    assert!(codes.iter().any(|code| code.ends_with("-FAS-BLT-001")), "{codes:?}");
    assert!(
        (120..=200).contains(&products.len()),
        "about 150 products, got {}",
        products.len()
    );
    // Owned by Alpha and by Beta; a shared price, in the owner's currency, on most.
    let owned_by = |company: &Company| products.iter().filter(|p| p.owner_company_id == company.id).count();
    assert!(owned_by(&alpha) > 0 && owned_by(&beta) > 0);
    assert_eq!(owned_by(&alpha) + owned_by(&beta), products.len());
    let shared = products.iter().filter(|p| p.sale_price.is_some()).count();
    assert!(shared * 4 > products.len() * 3, "shared prices on most, got {shared}");
    assert!(
        products
            .iter()
            .all(|p| p.sale_price.is_some() == (p.price_currency.as_deref() == Some(alpha.currency.as_str())))
    );

    let archived = products.iter().filter(|p| !p.active).count();
    assert!((3..=15).contains(&archived), "a few archived, got {archived}");
    assert!(products.iter().any(|p| p.product_type == ProductType::Stocked));
    assert!(products.iter().filter(|p| p.barcode.is_some()).count() >= 30);

    // A pack unit and a weight unit, in use.
    for name in ["Box of 100", "kg"] {
        let unit = Unit::query().filter(Unit::name.eq(name)).first_or_fail().await?;
        assert!(
            products
                .iter()
                .any(|p| p.stock_unit_id == unit.id || p.purchase_unit_id == unit.id),
            "{name} is used"
        );
    }

    // Hidden in Beta only; reorder levels in Alpha only; at most 4 decimals on money.
    let settings = CompanyProduct::query().get().await?;
    assert!(
        settings
            .iter()
            .filter(|row| !row.active)
            .all(|row| row.company_id == beta.id)
    );
    assert!(settings.iter().any(|row| !row.active));
    assert!(
        settings
            .iter()
            .any(|row| row.company_id == beta.id && row.sale_price.is_some()),
        "a few Beta prices of its own"
    );
    let with_level = settings.iter().filter(|row| row.reorder_level.is_some());
    assert!(with_level.clone().count() > 0);
    assert!(with_level.clone().all(|row| row.company_id == alpha.id));
    for row in &settings {
        let places = |value: &Decimal| value.normalized().fractional_digit_count();
        assert!(places(&row.average_cost) <= 4);
        assert!(row.sale_price.as_ref().is_none_or(|price| places(price) <= 4));
        assert!(row.sale_price.as_ref().is_none_or(|price| *price >= Decimal::from(0)));
    }
    assert!(
        products
            .iter()
            .filter_map(|p| p.sale_price.as_ref())
            .any(|price| price.normalized().fractional_digit_count() == 2),
        "some prices use 2 decimals"
    );

    // Seeding writes no history of its own: the catalog, users and settings log nothing. The
    // entries are the default groups' permissions, which `access::create_default_groups` logs for
    // every new company (9 groups in each of Alpha and Beta), as "System", and the receiving
    // engine's own `po.received` and `po.closed` entries on the seeded POs (Sprint 15), by their
    // receiver.
    let logs = AuditLog::query().get().await?;
    let (groups, others): (Vec<&AuditLog>, Vec<&AuditLog>) = logs.iter().partition(|log| log.record_type == "group");
    assert!(
        groups
            .iter()
            .all(|log| log.event == "group.changed" && log.user_id.is_none())
    );
    assert_eq!(groups.len(), 18);
    assert!(
        others.iter().all(|log| log.record_type == "purchase_order"
            && ["po.received", "po.closed"].contains(&log.event.as_str())
            && log.user_id.is_some()),
        "unexpected entries: {:?}",
        others
            .iter()
            .map(|log| (&log.record_type, &log.event, &log.record_label))
            .collect::<Vec<_>>()
    );
    let receipts = app::models::Receipt::query().count().await?;
    assert_eq!(
        others.iter().filter(|log| log.event == "po.received").count() as u64,
        receipts
    );
    assert_eq!(others.iter().filter(|log| log.event == "po.closed").count(), 1);
    assert!(logs.iter().all(|log| log.owner_company_id.is_none()));

    // Ben sees Beta's own list and opens a product Ana's company priced.
    let ben = User::query()
        .filter(User::email.eq("ben@flux.test"))
        .first_or_fail()
        .await?;
    let ana = User::query()
        .filter(User::email.eq("ana@flux.test"))
        .first_or_fail()
        .await?;
    let alpha_page = app
        .get("/alpha/products")
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_inertia();
    let alpha_rows = alpha_page.prop("products.data").cloned().expect("rows");
    let beta_page = app
        .get("/beta/products")
        .acting_as(&ben)
        .await
        .assert_ok()
        .assert_inertia();
    let beta_rows = beta_page.prop("products.data").cloned().expect("rows");
    assert_ne!(alpha_rows, beta_rows, "the lists differ");
    app.get(format!("/beta/products/{}", bolt.id))
        .acting_as(&ben)
        .await
        .assert_ok()
        .assert_inertia()
        .component("products/Form");

    Ok(())
}

/// About 20 products get a picture, written as the optimizer writes an upload's (both sizes, no
/// original); the others show the placeholder. Reseeding clears the old folders first.
#[laravel::test]
async fn the_dev_seeder_gives_about_20_products_an_image(app: Application) -> laravel::Result<()> {
    use app::models::ImageSize;

    let disk = storage::fake("local")?;
    storage::put("products/999999/stale/96.webp", "left from an earlier seed").await?;
    app.seed(seeders::database).await;

    let products = Product::query().get().await?;
    let with_image: Vec<&Product> = products.iter().filter(|p| p.image_version.is_some()).collect();
    assert!(
        (15..=25).contains(&with_image.len()),
        "about 20 images, got {}",
        with_image.len()
    );
    assert!(products.iter().all(|p| p.image_pending_version.is_none()));
    for product in &with_image {
        let folder = Product::image_folder(product.id, product.image_version.as_deref().unwrap());
        for size in ImageSize::ALL {
            disk.assert_exists(&format!("{folder}/{}", size.file_name())).await;
        }
    }
    let files: Vec<String> = storage::all_files("products")?.try_collect().await?;
    assert_eq!(
        files.len(),
        with_image.len() * 2,
        "two sizes each, no originals: {files:?}"
    );
    disk.assert_missing("products/999999/stale/96.webp").await;

    // Seeding writes no image history.
    let logs = app::models::AuditLog::query()
        .filter(app::models::AuditLog::record_type.eq("product"))
        .count()
        .await?;
    assert_eq!(logs, 0);

    Ok(())
}

/// The seeded stock goes through the engine, so the ledger, the levels and the costs agree: every
/// level is the sum of its moves, every average cost and on-hand total is the last move's, and
/// the seeded moves write no history (the 18 group entries and the POs' receiving entries above).
#[laravel::test]
async fn the_dev_seeder_stocks_most_products_through_the_engine(app: Application) -> laravel::Result<()> {
    use app::models::{AdjustmentReason, AuditLog, Company, Location, MoveKind, StockLevel, StockMove, Warehouse};
    use laravel::numeric::Decimal;
    use std::collections::{BTreeMap, BTreeSet};

    let _disk = storage::fake("local")?;
    app.seed(seeders::database).await;

    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    let beta = Company::query()
        .filter(Company::code.eq("beta"))
        .first_or_fail()
        .await?;

    // Warehouses and locations.
    let warehouses = |company: &Company| {
        let company_id = company.id;
        async move {
            let mut codes: Vec<(String, String)> = Warehouse::query()
                .filter(Warehouse::company_id.eq(company_id))
                .get()
                .await?
                .into_iter()
                .map(|warehouse| (warehouse.code, warehouse.name))
                .collect();
            codes.sort();
            let mut names: Vec<String> = Location::full_names(company_id).await?.into_values().collect();
            names.sort();
            Ok::<_, laravel::Error>((codes, names))
        }
    };
    let pair = |code: &str, name: &str| (code.to_owned(), name.to_owned());
    assert_eq!(
        warehouses(&alpha).await?,
        (
            vec![pair("WH", "Main warehouse")],
            vec![
                "WH/Returns".into(),
                "WH/Shelf A".into(),
                "WH/Shelf B".into(),
                "WH/Stock".into()
            ]
        )
    );
    assert_eq!(
        warehouses(&beta).await?,
        (
            vec![pair("NW", "North"), pair("WH", "Main warehouse")],
            vec!["NW/Stock".into(), "WH/Stock".into()]
        )
    );

    // Every level equals the sum of its moves, and every move's ends have a level.
    let moves = StockMove::query().order_by(StockMove::id).get().await?;
    let mut sums: BTreeMap<(i64, i64), Decimal> = BTreeMap::new();
    for line in &moves {
        if let Some(to) = line.to_location_id {
            *sums.entry((to, line.product_id)).or_default() += &line.quantity;
        }
        if let Some(from) = line.from_location_id {
            *sums.entry((from, line.product_id)).or_default() -= &line.quantity;
        }
    }
    let levels = StockLevel::query().get().await?;
    assert_eq!(levels.len(), sums.len(), "one level per location and product moved");
    for level in &levels {
        let sum = sums
            .get(&(level.location_id, level.product_id))
            .cloned()
            .unwrap_or_default();
        assert_eq!(
            level.quantity.normalized(),
            sum.normalized(),
            "level of product {} at location {}",
            level.product_id,
            level.location_id
        );
        assert!(level.reserved.is_zero());
    }

    // Each company's average cost is its last move's, and its total on hand the last move's
    // quantity after.
    let mut last: BTreeMap<(i64, i64), &StockMove> = BTreeMap::new();
    for line in &moves {
        last.insert((line.company_id, line.product_id), line);
    }
    let mut on_hand: BTreeMap<(i64, i64), Decimal> = BTreeMap::new();
    for level in &levels {
        *on_hand.entry((level.company_id, level.product_id)).or_default() += &level.quantity;
    }
    for (&(company_id, product_id), line) in &last {
        let settings = CompanyProduct::for_company(company_id, product_id)
            .await?
            .expect("a moved product has settings");
        assert_eq!(
            settings.average_cost.normalized(),
            line.average_cost_after.normalized(),
            "average cost of product {product_id} in company {company_id}"
        );
        assert_eq!(
            line.quantity_after.normalized(),
            on_hand[&(company_id, product_id)].normalized(),
            "on hand of product {product_id} in company {company_id}"
        );
    }

    // About 80% of the Stocked products have stock in each company; the rest are at 0.
    let stocked: Vec<Product> = Product::query()
        .filter(Product::product_type.eq(ProductType::Stocked))
        .get()
        .await?;
    for company in [&alpha, &beta] {
        let moved = stocked
            .iter()
            .filter(|product| last.contains_key(&(company.id, product.id)))
            .count();
        let share = moved * 100 / stocked.len();
        assert!((70..=90).contains(&share), "{share}% stocked in {}", company.code);
        assert!(
            stocked
                .iter()
                .any(|product| !on_hand.contains_key(&(company.id, product.id)))
        );
    }
    let services: BTreeSet<i64> = Product::query()
        .filter(Product::product_type.eq(ProductType::Service))
        .get()
        .await?
        .into_iter()
        .map(|product| product.id)
        .collect();
    assert!(moves.iter().all(|line| !services.contains(&line.product_id)));

    // Exactly one of Alpha's products sits below its reorder level.
    let below: Vec<i64> = CompanyProduct::query()
        .filter(CompanyProduct::company_id.eq(alpha.id))
        .get()
        .await?
        .into_iter()
        .filter(|row| {
            row.reorder_level.as_ref().is_some_and(|level| {
                let here = on_hand.get(&(alpha.id, row.product_id)).cloned().unwrap_or_default();
                here < *level
            })
        })
        .map(|row| row.product_id)
        .collect();
    assert_eq!(below.len(), 1, "one product below its reorder level: {below:?}");

    // Receipts at several costs, adjustments for Damaged and Stock count, transfers in both.
    let mut costs: BTreeMap<(i64, i64), BTreeSet<String>> = BTreeMap::new();
    for line in moves.iter().filter(|line| line.kind == MoveKind::Receipt) {
        costs
            .entry((line.company_id, line.product_id))
            .or_default()
            .insert(line.unit_cost.normalized().to_string());
    }
    assert!(costs.values().filter(|set| set.len() >= 3).count() > 10);
    assert!(
        costs.values().all(|set| set.len() >= 2),
        "every stocked product got 2+ costs"
    );
    for company in [&alpha, &beta] {
        let of = |kind: MoveKind| {
            moves
                .iter()
                .filter(move |line| line.company_id == company.id && line.kind == kind)
        };
        assert!(of(MoveKind::Transfer).count() > 10);
        for reason in [AdjustmentReason::Damaged, AdjustmentReason::StockCount] {
            assert!(of(MoveKind::Adjustment).any(|line| line.reason == Some(reason)));
        }
    }
    // Manual seeded moves have no user and no source; receipt moves (Sprint 15's receiving
    // examples) come from a receipt and name its receiver.
    assert!(
        moves
            .iter()
            .filter(|line| line.source_type.is_none())
            .all(|line| line.user_id.is_none() && line.source_id.is_none())
    );
    let from_receipts: Vec<&StockMove> = moves.iter().filter(|line| line.source_type.is_some()).collect();
    assert!(!from_receipts.is_empty());
    assert!(
        from_receipts
            .iter()
            .all(|line| line.source_type.as_deref() == Some("receipt")
                && line.source_id.is_some()
                && line.user_id.is_some()
                && line.kind == MoveKind::Receipt)
    );

    // No history for the seeded stock: only the groups' entries and the POs' receiving entries.
    let logs = AuditLog::query().get().await?;
    assert_eq!(logs.iter().filter(|log| log.record_type == "group").count(), 18);
    assert!(
        logs.iter()
            .all(|log| log.record_type == "group" || log.record_type == "purchase_order")
    );

    Ok(())
}

/// About 40 shared contacts with fixed names: suppliers, customers and a few both, owned by Alpha
/// and Beta, most with an email, a few with a description, two archived; terms on most in Alpha and some in Beta,
/// one hidden in Beta, notes on a few. Seeding them writes no history.
#[laravel::test]
async fn the_dev_seeder_adds_shared_contacts(app: Application) -> laravel::Result<()> {
    use app::models::{AuditLog, Company, CompanyPartner, Partner};

    let _disk = storage::fake("local")?;
    app.seed(seeders::database).await;

    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    let beta = Company::query()
        .filter(Company::code.eq("beta"))
        .first_or_fail()
        .await?;

    let contacts = Partner::query().get().await?;
    assert_eq!(contacts.len(), 40);
    let count = |test: &dyn Fn(&Partner) -> bool| contacts.iter().filter(|p| test(p)).count();
    assert_eq!(count(&|p| p.is_supplier && !p.is_customer), 16, "suppliers");
    assert_eq!(count(&|p| p.is_customer && !p.is_supplier), 20, "customers");
    assert_eq!(count(&|p| p.is_customer && p.is_supplier), 4, "both");
    assert_eq!(count(&|p| !p.active), 2, "archived");
    let owned_by_alpha = count(&|p| p.owner_company_id == alpha.id);
    let owned_by_beta = count(&|p| p.owner_company_id == beta.id);
    assert_eq!(owned_by_alpha + owned_by_beta, 40);
    assert!(owned_by_alpha > owned_by_beta && owned_by_beta >= 10);
    assert_eq!(count(&|p| p.description.is_some()), 3, "descriptions on a few");
    assert!(count(&|p| p.email.is_some()) >= 30, "emails on most");
    assert!(
        contacts
            .iter()
            .filter_map(|p| p.email.as_deref())
            .all(|email| email == email.to_lowercase())
    );
    assert!(count(&|p| p.address.as_deref().is_some_and(|a| a.contains('\n'))) >= 5);
    let acme = contacts
        .iter()
        .find(|p| p.name == "Acme Builders")
        .expect("a fixed name");
    assert!(acme.email.is_some());

    let settings = CompanyPartner::query().get().await?;
    let of = |company: &Company| {
        settings
            .iter()
            .filter(|row| row.company_id == company.id)
            .collect::<Vec<_>>()
    };
    let with_terms = |rows: &[&CompanyPartner]| {
        rows.iter()
            .filter(|row| row.customer_payment_days.is_some() || row.supplier_payment_days.is_some())
            .count()
    };
    assert!(with_terms(&of(&alpha)) >= 25, "terms on most in Alpha");
    let beta_terms = with_terms(&of(&beta));
    assert!((5..25).contains(&beta_terms), "terms on some in Beta, got {beta_terms}");
    assert!(of(&alpha).iter().all(|row| row.active));
    assert_eq!(
        of(&beta).iter().filter(|row| !row.active).count(),
        1,
        "one hidden in Beta"
    );
    let notes = settings.iter().filter(|row| row.notes.is_some()).count();
    assert!((2..=8).contains(&notes), "notes on a few, got {notes}");

    let logs = AuditLog::query()
        .filter(AuditLog::record_type.is_in(vec!["partner", "partner_settings"]))
        .count()
        .await?;
    assert_eq!(logs, 0);

    // Every seeded email is on a reserved `.test` domain, so nothing can ever be sent to a real
    // mailbox.
    for email in contacts.iter().filter_map(|p| p.email.as_deref()) {
        assert!(email.ends_with(".test"), "{email} is not a .test address");
    }

    // The archived and hidden ones, by name.
    let mut archived: Vec<&str> = contacts.iter().filter(|p| !p.active).map(|p| p.name.as_str()).collect();
    archived.sort();
    assert_eq!(archived, ["Northern Electrical Supply", "Oasis Water Refilling"]);
    let hidden_in = async |company: &Company| -> laravel::Result<Vec<String>> {
        let mut names: Vec<String> = Partner::query()
            .filter(Partner::hidden_in(company.id))
            .get()
            .await?
            .into_iter()
            .map(|p| p.name)
            .collect();
        names.sort();
        Ok(names)
    };
    assert_eq!(hidden_in(&beta).await?, ["Harbor Aggregates"]);
    assert!(hidden_in(&alpha).await?.is_empty());

    // Every seeded email is unique by the same key the index uses, and each one passes the
    // duplicate check against everyone else.
    for contact in &contacts {
        assert!(
            Partner::find_duplicate(contact.email.as_deref(), Some(contact.id))
                .await?
                .is_none(),
            "{} clashes",
            contact.name
        );
    }

    Ok(())
}

/// A few notes on Alpha's products, one by Dana mentioning Ana, whose bell shows it unread.
#[laravel::test]
async fn the_dev_seeder_adds_notes_and_anas_notification(app: Application) -> laravel::Result<()> {
    use app::models::{Company, Note, NoteKind, Notification, NotificationKind};
    use app::notifications;

    let _disk = storage::fake("local")?;
    app.seed(seeders::database).await;

    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    let notes = Note::query().order_by(Note::id).get().await?;
    assert!(notes.len() >= 3, "got {} notes", notes.len());
    assert!(
        notes
            .iter()
            .all(|note| note.company_id == alpha.id && note.kind == NoteKind::Note)
    );
    let ana = User::query()
        .filter(User::email.eq("ana@flux.test"))
        .first_or_fail()
        .await?;
    assert!(notes.iter().any(|note| note.mentions.0.iter().any(|m| m.id == ana.id)));

    let sent = Notification::query()
        .filter(Notification::kind.eq(NotificationKind::Mentioned))
        .get()
        .await?;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].user_id, ana.id);
    assert_eq!(sent[0].actor_name, "Dana Lim");
    // The mention and the PO waiting for her approval (the approval states, Sprint 14).
    assert_eq!(notifications::unread_count(&ana).await?, 2);

    let bolt = Product::query()
        .filter(Product::name.eq("Hex bolt M8"))
        .first_or_fail()
        .await?;
    let page = app
        .get(format!("/alpha/products/{}", bolt.id))
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_inertia();
    let page = page.load_deferred_props().await;
    // Dana's and Carl's notes, and Dana's shelf photo (Sprint 16), newest first.
    let shown = page
        .prop("notes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(shown.len(), 3);
    assert_eq!(shown[0]["attachments"][0]["name"], "shelf-count.jpg");
    assert_eq!(shown[0]["attachments"][0]["kind"], "image");
    assert!(
        shown[1..]
            .iter()
            .all(|note| note["attachments"] == Value::Array(vec![]))
    );

    Ok(())
}

/// Sprint 15's receiving examples: Alpha's 2% tolerance, four Alpha receipts and one Beta
/// receipt, and Alpha's receiving POs partially received, received, received by No backorder
/// (closed) and approved and late.
#[laravel::test]
async fn the_dev_seeder_adds_the_receiving_examples(app: Application) -> laravel::Result<()> {
    use app::models::{Company, PoState, PurchaseOrder, Receipt};
    use laravel::numeric::Decimal;

    let _disk = storage::fake("local")?;
    app.seed(seeders::database).await;

    let alpha = Company::query()
        .filter(Company::code.eq("alpha"))
        .first_or_fail()
        .await?;
    let beta = Company::query()
        .filter(Company::code.eq("beta"))
        .first_or_fail()
        .await?;
    assert_eq!(alpha.receipt_tolerance.to_string(), "2.00");
    assert_eq!(beta.receipt_tolerance, Decimal::default());

    let receipts = |company_id: i64| async move {
        Receipt::query()
            .filter(Receipt::company_id.eq(company_id))
            .count()
            .await
    };
    assert_eq!(receipts(alpha.id).await?, 4);
    assert_eq!(receipts(beta.id).await?, 1);

    // Alpha's POs after the six approval examples, in creation order.
    let orders = PurchaseOrder::query()
        .filter(PurchaseOrder::company_id.eq(alpha.id))
        .order_by(PurchaseOrder::id)
        .get()
        .await?;
    let receiving = &orders[6..];
    let states: Vec<(PoState, bool)> = receiving
        .iter()
        .map(|order| (order.state, order.closed_at.is_some()))
        .collect();
    assert_eq!(
        states,
        vec![
            (PoState::PartiallyReceived, false),
            (PoState::Received, false),
            (PoState::Received, true),
            (PoState::Approved, false),
        ]
    );
    let today = app::numbering::company_today(&alpha);
    let late = &receiving[3];
    assert!(
        app::purchasing::is_late(late.state, late.expected_date, today),
        "{} expected {:?}",
        late.number,
        late.expected_date
    );
    assert!(
        receiving[..3]
            .iter()
            .all(|order| order.closed_at.is_none() || order.closed_by.is_some())
    );
    Ok(())
}
