use std::collections::BTreeMap;

use app::access::Permission;
use app::models::{
    Attachment, AttachmentKind, AttachmentStatus, AuditLog, Company, CompanyPartner, CompanyUser, Group, GroupUser,
    Location, Note, Notification, Partner, PoState, Product, PurchaseOrder, PurchaseOrderLine, Requisition,
    RequisitionLine, RequisitionState, StockMove, SupplierPrice, Unit, User, Warehouse,
};
use app::models::{Pricelist, PricelistItem, PricelistItemKind};
use app::stock::{self, NewMove};
use app::{access, audit, numbering, purchasing};
use laravel::db::Json;
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

pub struct TwoCompanies {
    pub alpha: Company,
    pub beta: Company,
    pub alpha_user: User,
    pub beta_user: User,
}

/// Two companies with one member each, the base for every company-isolation test...
///
/// The members get fixed names: the factory's random ones (Aaron, Zelda, Dana, Reyes, ...) would
/// sort before "Ada Admin", after "Zed Zamora" or match a test's search on some runs.
pub async fn two_companies() -> laravel::Result<TwoCompanies> {
    let alpha = create!(Company::factory() { name: "Alpha", code: "alpha" }).await?;
    let beta = create!(Company::factory() { name: "Beta", code: "beta" }).await?;
    let alpha_user = create!(User::factory() { name: "Mia Member", email: "mia@member.test" }).await?;
    let beta_user = create!(User::factory() { name: "Bea Member", email: "bea@member.test" }).await?;

    alpha
        .users()
        .attach((&alpha_user, joined!(CompanyUser { is_default: true })))
        .await?;
    beta.users()
        .attach((&beta_user, joined!(CompanyUser { is_default: true })))
        .await?;
    access::create_default_groups(&alpha).await?;
    access::create_default_groups(&beta).await?;
    stock::create_main_warehouse(&alpha).await?;
    stock::create_main_warehouse(&beta).await?;

    Ok(TwoCompanies {
        alpha,
        beta,
        alpha_user,
        beta_user,
    })
}

/// Fails unless `user` gets a 403 or 404 for `url`: another company's data must never load...
pub async fn assert_cannot_reach(app: &Application, user: &User, url: &str) {
    let response = app.get(url).acting_as(user).await;
    let status = response.status().as_u16();

    assert!(
        status == 403 || status == 404,
        "expected 403 or 404 for {url}, got {status}"
    );
}

/// The company's default group with this key, such as `sales_manager`.
pub async fn group(company: &Company, key: &str) -> laravel::Result<Group> {
    Group::query()
        .filter(Group::company_id.eq(company.id) & Group::key.eq(key))
        .first_or_fail()
        .await
}

/// Adds `user` to the company's default groups with these keys.
pub async fn put_in_groups(company: &Company, user: &User, keys: &[&str]) -> laravel::Result<()> {
    for key in keys {
        group(company, key)
            .await?
            .users()
            .attach((user, joined!(GroupUser { company_id: company.id })))
            .await?;
    }
    Ok(())
}

/// Gives (`true`) or takes away (`false`) these permissions from `user` in `company`, as overrides.
pub async fn override_access(company: &Company, user: &User, overrides: &[(Permission, bool)]) -> laravel::Result<()> {
    let overrides: BTreeMap<Permission, bool> = overrides.iter().copied().collect();
    audit::transaction(async || access::set_overrides(company, user, &overrides).await).await
}

/// Makes `user` a member of `company` (not their default) with no groups yet.
pub async fn join(company: &Company, user: &User) -> laravel::Result<()> {
    company
        .users()
        .attach((user, joined!(CompanyUser { is_default: false })))
        .await
}

/// A stocked product counted in pcs, owned by `owner`, with a fixed name and SKU so tests can
/// assert on them.
pub async fn product(owner: &Company, name: &str, sku: &str) -> laravel::Result<Product> {
    create!(Product::factory() { name: name, sku: sku, owner_company: owner }).await
}

/// A contact owned by `owner` that is only a customer, with a fixed name so tests can assert on
/// it, and no email.
pub async fn customer(owner: &Company, name: &str) -> laravel::Result<Partner> {
    create!(Partner::factory().customer() { name: name, owner_company: owner }).await
}

/// A contact owned by `owner` that is only a supplier.
pub async fn supplier(owner: &Company, name: &str) -> laravel::Result<Partner> {
    create!(Partner::factory().supplier() { name: name, owner_company: owner }).await
}

/// A contact owned by `owner` that is both a customer and a supplier.
pub async fn customer_and_supplier(owner: &Company, name: &str) -> laravel::Result<Partner> {
    create!(Partner::factory().both() { name: name, owner_company: owner }).await
}

/// Sets the company's payment terms for the contact, in days (`None` = due at once), through the
/// model as the settings handler saves them: creating the company's row on its first change.
pub async fn set_terms(
    company: &Company,
    partner: &Partner,
    customer_days: Option<i32>,
    supplier_days: Option<i32>,
) -> laravel::Result<CompanyPartner> {
    audit::transaction(
        async || match CompanyPartner::locked_for(company.id, partner.id).await?.1 {
            Some(mut row) => {
                update!(row {
                    customer_payment_days: customer_days,
                    supplier_payment_days: supplier_days,
                })
                .await?;
                Ok(row)
            }
            None => {
                create!(CompanyPartner {
                    company_id: company.id,
                    partner_id: partner.id,
                    customer_payment_days: customer_days,
                    supplier_payment_days: supplier_days,
                })
                .await
            }
        },
    )
    .await
}

/// A member of `company` who manages the catalog and product settings there and reads its Audit
/// log (Inventory Manager and Administrator).
pub async fn manager_of(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, &["inventory_manager", access::ADMINISTRATOR]).await?;
    Ok(user)
}

/// A new member of `company` in these default groups. Permissions load once per test, so each
/// permission case gets its own user.
pub async fn member_in(company: &Company, name: &str, email: &str, groups: &[&str]) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    put_in_groups(company, &user, groups).await?;
    Ok(user)
}

/// Two companies whose members manage customers and shared contacts in their own company.
pub async fn sales_managers() -> laravel::Result<TwoCompanies> {
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["sales_manager"]).await?;
    put_in_groups(&s.beta, &s.beta_user, &["sales_manager"]).await?;
    Ok(s)
}

/// The contact form for a customer, every optional field empty.
pub fn contact_form(name: &str) -> Value {
    json!({
        "name": name,
        "email": null,
        "phone": null,
        "address": null,
        "description": null,
        "is_customer": true,
        "is_supplier": false,
    })
}

/// `form` with `changes` on top.
pub fn with_changes(mut form: Value, changes: Value) -> Value {
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

/// The contact form as the page fills it for `partner`, with `changes` on top.
pub fn contact_edit_form(partner: &Partner, changes: Value) -> Value {
    with_changes(
        json!({
            "name": partner.name,
            "email": partner.email,
            "phone": partner.phone,
            "address": partner.address,
            "description": partner.description,
            "is_customer": partner.is_customer,
            "is_supplier": partner.is_supplier,
            "owner_company_id": partner.owner_company_id,
        }),
        changes,
    )
}

/// A member of `company` who sees every contact there and reads its Audit log, where contact
/// entries show only to who may see the contact (Sales Manager, Purchase Manager and
/// Administrator).
pub async fn contact_manager_of(company: &Company, name: &str, email: &str) -> laravel::Result<User> {
    let user = create!(User::factory() { name: name, email: email }).await?;
    join(company, &user).await?;
    put_in_groups(
        company,
        &user,
        &["sales_manager", "purchase_manager", access::ADMINISTRATOR],
    )
    .await?;
    Ok(user)
}

/// A third company, Gamma (code `gamma`), with its default groups, its main warehouse and no
/// members yet.
pub async fn gamma() -> laravel::Result<Company> {
    let gamma = create!(Company::factory() { name: "Gamma", code: "gamma" }).await?;
    access::create_default_groups(&gamma).await?;
    stock::create_main_warehouse(&gamma).await?;
    Ok(gamma)
}

/// The company's main warehouse, "Main warehouse" (`WH`).
pub async fn main_warehouse(company: &Company) -> laravel::Result<Warehouse> {
    Warehouse::query()
        .filter(Warehouse::company_id.eq(company.id) & Warehouse::code.eq(Warehouse::MAIN_CODE))
        .first_or_fail()
        .await
}

/// The company's main location, "WH/Stock".
pub async fn main_location(company: &Company) -> laravel::Result<Location> {
    Location::main_of(company.id).await
}

/// A new active location named `name` in the company's `warehouse` ("WH/Shelf A").
pub async fn location(company: &Company, warehouse: &Warehouse, name: &str) -> laravel::Result<Location> {
    audit::transaction(async || {
        create!(Location {
            company_id: company.id,
            warehouse_id: warehouse.id,
            name: name,
        })
        .await
    })
    .await
}

/// Receives `quantity` of the product into `location` at `unit_cost` per stock unit, through the
/// stock engine: `receive(&s.alpha, &bolt, &stock, "10", "12.50")`.
pub async fn receive(
    company: &Company,
    product: &Product,
    location: &Location,
    quantity: &str,
    unit_cost: &str,
) -> laravel::Result<StockMove> {
    let quantity = quantity.parse().expect("a quantity");
    let unit_cost = unit_cost.parse().expect("a unit cost");
    let moves = stock::apply(
        company,
        vec![NewMove::receipt(product.id, location.id, quantity, Some(unit_cost))],
    )
    .await?;
    Ok(moves.into_iter().next().expect("one move"))
}

/// Switches the company to another currency.
pub async fn use_currency(company: &Company, currency: &str) -> laravel::Result<()> {
    let mut company = company.clone();
    app::audit::transaction(async || {
        update!(company { currency: currency }).await?;
        Ok(())
    })
    .await
}

/// Every audit entry of a record, oldest first.
pub async fn entries(record_type: &str, record_id: i64) -> laravel::Result<Vec<AuditLog>> {
    AuditLog::query()
        .filter(AuditLog::record_type.eq(record_type) & AuditLog::record_id.eq(record_id))
        .order_by(AuditLog::id)
        .get()
        .await
}

/// A record page's History as `user` sees it, loaded the way the page loads it (deferred).
pub async fn page_history(app: &Application, user: &User, url: String) -> Vec<Value> {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("history")
        .and_then(Value::as_array)
        .cloned()
        .expect("a history list")
}

/// A record page's notes as `user` sees them, loaded the way the page loads them (deferred).
pub async fn page_notes(app: &Application, user: &User, url: String) -> Vec<Value> {
    let page = app.get(url).acting_as(user).await.assert_ok().assert_inertia();
    let page = page.load_deferred_props().await;
    page.prop("notes")
        .and_then(Value::as_array)
        .cloned()
        .expect("a notes list")
}

/// Every notification written for `user`, in any company, read or not, oldest first.
pub async fn notifications_of(user: &User) -> laravel::Result<Vec<Notification>> {
    Notification::query()
        .filter(Notification::user_id.eq(user.id))
        .order_by(Notification::id)
        .get()
        .await
}

/// The product form as the page fills it for `product`, with `changes` on top.
pub fn edit_form(product: &Product, changes: Value) -> Value {
    let mut form = json!({
        "name": product.name,
        "sku": product.sku,
        "barcode": product.barcode,
        "category_id": product.category_id,
        "product_type": product.product_type,
        "unit_category_id": product.unit_category_id,
        "stock_unit_id": product.stock_unit_id,
        "purchase_unit_id": product.purchase_unit_id,
        "description": product.description,
        "sale_price": product.sale_price.as_ref().map(|price| price.with_scale(4).to_string()),
    });
    for (key, value) in changes.as_object().expect("an object") {
        form[key] = value.clone();
    }
    form
}

/// Saves the product form with `changes` as `user` in the company with this code, and returns
/// the product as stored.
pub async fn save_product(
    app: &Application,
    user: &User,
    code: &str,
    product: &Product,
    changes: Value,
) -> laravel::Result<Product> {
    app.put(format!("/{code}/products/{}", product.id))
        .acting_as(user)
        .json(edit_form(product, changes))
        .await
        .assert_redirect();
    Product::find_or_fail(product.id).await
}

/// Sets the company's own sale price for the product (`null` clears it), as `user`.
pub async fn set_price_here(app: &Application, user: &User, code: &str, product: &Product, price: Value) {
    app.put(format!("/{code}/products/{}/settings", product.id))
        .acting_as(user)
        .json(json!({ "average_cost": null, "sale_price": price, "reorder_level": null, "purchase_unit_id": null }))
        .await
        .assert_redirect();
}

/// The first sheet of an `.xlsx` file, row by row (the header row first), as calamine reads it.
pub fn read_sheet(bytes: &[u8]) -> Vec<Vec<calamine::Data>> {
    use calamine::Reader;

    let mut book: calamine::Xlsx<_> =
        calamine::open_workbook_from_rs(std::io::Cursor::new(bytes.to_vec())).expect("an xlsx file");
    let range = book.worksheet_range_at(0).expect("a sheet").expect("a readable sheet");
    range.rows().map(<[calamine::Data]>::to_vec).collect()
}

/// The number format of one cell of the first sheet, such as `#,##0.0000` for `"G2"`, read from
/// the file's XML (calamine reads values, not formats).
pub fn cell_format(bytes: &[u8], cell: &str) -> String {
    let sheet = zip_entry(bytes, "xl/worksheets/sheet1.xml");
    let start = sheet
        .find(&format!("<c r=\"{cell}\""))
        .unwrap_or_else(|| panic!("no cell {cell}"));
    let tag = &sheet[start..start + sheet[start..].find('>').expect("a cell tag")];
    let style: usize = attribute(tag, "s").map_or(0, |s| s.parse().expect("a style index"));

    let styles = zip_entry(bytes, "xl/styles.xml");
    let xfs = &styles[styles.find("<cellXfs").expect("cell styles")..];
    let (at, _) = xfs.match_indices("<xf ").nth(style).expect("the cell's style");
    let xf = &xfs[at..at + xfs[at..].find('>').expect("a style tag")];
    let id = attribute(xf, "numFmtId").unwrap_or("0");

    // Excel's built-in formats that rust_xlsxwriter picks instead of writing them out.
    match id {
        "0" => "General".to_owned(),
        "3" => "#,##0".to_owned(),
        "4" => "#,##0.00".to_owned(),
        _ => {
            let custom = format!("<numFmt numFmtId=\"{id}\"");
            let start = styles.find(&custom).expect("a custom number format");
            let tag = &styles[start..start + styles[start..].find('>').expect("a format tag")];
            attribute(tag, "formatCode").expect("a format code").to_owned()
        }
    }
}

/// The text of one file inside an `.xlsx` (zip) archive, e.g. `xl/worksheets/sheet1.xml`.
pub fn zip_entry(bytes: &[u8], name: &str) -> String {
    use std::io::Read;

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a zip file");
    let mut text = String::new();
    archive
        .by_name(name)
        .expect("the entry")
        .read_to_string(&mut text)
        .expect("text");
    text
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let start = tag.find(&key)? + key.len();
    Some(&tag[start..start + tag[start..].find('"')?])
}

/// A supplier price owned by `owner` for `supplier` and `product`, in the product's purchase unit,
/// with no code, minimum or lead time: `supplier_price(&s.alpha, &acme, &bolt, "12.5", "PHP")`.
/// Change the rest with `update!` inside `audit::transaction`.
pub async fn supplier_price(
    owner: &Company,
    supplier: &Partner,
    product: &Product,
    price: &str,
    currency: &str,
) -> laravel::Result<SupplierPrice> {
    let price: Decimal = price.parse().expect("a price");
    audit::transaction(async || {
        create!(SupplierPrice {
            supplier_id: supplier.id,
            product_id: product.id,
            unit_category_id: product.unit_category_id,
            owner_company_id: owner.id,
            unit_id: product.purchase_unit_id,
            price: price.clone(),
            currency: currency,
        })
        .await
    })
    .await
}

/// One line of [`purchase_order`]: `quantity` of the product at `unit_price` per unit, in the
/// product's purchase unit unless [`PoLine::in_unit`] says otherwise.
pub struct PoLine<'a> {
    pub product: &'a Product,
    pub quantity: &'a str,
    pub unit_price: &'a str,
    pub unit_id: Option<i64>,
}

pub fn po_line<'a>(product: &'a Product, quantity: &'a str, unit_price: &'a str) -> PoLine<'a> {
    PoLine {
        product,
        quantity,
        unit_price,
        unit_id: None,
    }
}

impl PoLine<'_> {
    pub fn in_unit(mut self, unit_id: i64) -> Self {
        self.unit_id = Some(unit_id);
        self
    }
}

/// A draft purchase order in `company` from `supplier`, created by `creator`, numbered by
/// `numbering::next` and totalled by `purchasing::totals`, as the PO page will save one.
pub async fn purchase_order(
    company: &Company,
    supplier: &Partner,
    creator: &User,
    lines: Vec<PoLine<'_>>,
) -> laravel::Result<PurchaseOrder> {
    let parsed: Vec<(Decimal, Decimal)> = lines
        .iter()
        .map(|line| {
            (
                line.quantity.parse().expect("a quantity"),
                line.unit_price.parse().expect("a unit price"),
            )
        })
        .collect();
    let totals = purchasing::totals(parsed.iter().map(|(quantity, price)| (quantity, price)));
    audit::transaction(async || {
        let number = numbering::next(company, PurchaseOrder::NUMBER_CODE).await?;
        let order = create!(PurchaseOrder {
            company_id: company.id,
            number: number,
            supplier_id: supplier.id,
            untaxed_total: totals.untaxed_total.clone(),
            total: totals.total.clone(),
            created_by: Some(creator.id),
        })
        .await?;
        for (position, ((line, (quantity, unit_price)), line_total)) in
            lines.iter().zip(&parsed).zip(&totals.lines).enumerate()
        {
            let unit = Unit::find_or_fail(line.unit_id.unwrap_or(line.product.purchase_unit_id)).await?;
            create!(PurchaseOrderLine {
                company_id: company.id,
                purchase_order_id: order.id,
                position: i32::try_from(position).expect("a position"),
                product_id: line.product.id,
                unit_category_id: line.product.unit_category_id,
                description: line.product.name.clone(),
                quantity: quantity.clone(),
                unit_id: unit.id,
                unit_factor: unit.factor.clone(),
                unit_price: unit_price.clone(),
                line_untaxed: line_total.clone(),
                line_total: line_total.clone(),
            })
            .await?;
        }
        Ok(order)
    })
    .await
}

/// Moves the PO to `state` as the later slices will, stamping what the state needs: approved
/// (and received) ones get `approved_at` now, a cancelled one `cancelled_at`.
pub async fn set_po_state(order: &PurchaseOrder, state: PoState) -> laravel::Result<PurchaseOrder> {
    let mut order = order.clone();
    let now = laravel::now().timestamp();
    let approved_at = if PoState::APPROVED.contains(&state) {
        Some(order.approved_at.unwrap_or(now))
    } else {
        order.approved_at
    };
    let cancelled_at = (state == PoState::Cancelled).then_some(now);
    audit::transaction(async || {
        update!(order {
            state: state,
            approved_at: approved_at,
            cancelled_at: cancelled_at,
        })
        .await?;
        Ok(())
    })
    .await?;
    Ok(order)
}

/// Gives the company's default group with this key a PO approval limit (`None`: no limit).
pub async fn set_approval_limit(company: &Company, key: &str, limit: Option<&str>) -> laravel::Result<Group> {
    let mut group = group(company, key).await?;
    let limit: Option<Decimal> = limit.map(|limit| limit.parse().expect("a limit"));
    audit::transaction(async || {
        update!(group {
            po_approval_limit: limit.clone()
        })
        .await?;
        Ok(())
    })
    .await?;
    Ok(group)
}

/// An approved purchase order in `company` from `supplier`, created by `creator` like
/// [`purchase_order`] and moved to approved with [`set_po_state`]: what receiving starts from
/// (Sprint 15). Its lines in order come from [`po_lines`].
pub async fn approved_po(
    company: &Company,
    supplier: &Partner,
    creator: &User,
    lines: Vec<PoLine<'_>>,
) -> laravel::Result<PurchaseOrder> {
    let order = purchase_order(company, supplier, creator, lines).await?;
    set_po_state(&order, PoState::Approved).await
}

/// The PO's lines, in their page order.
pub async fn po_lines(order: &PurchaseOrder) -> laravel::Result<Vec<PurchaseOrderLine>> {
    PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
        .order_by(PurchaseOrderLine::position)
        .get()
        .await
}

/// Receives `quantities` against the company's PO through the receiving engine, as a freshly
/// opened Receive page would, one per PO line in page order ("" or "0" skips a line), into the
/// company's main location: `receive_po(&s.alpha, &order, &["6", ""])`.
pub async fn receive_po(
    company: &Company,
    order: &PurchaseOrder,
    quantities: &[&str],
) -> laravel::Result<app::models::Receipt> {
    let all = po_lines(order).await?;
    let seen = all
        .iter()
        .map(|line| (line.id, line.received_quantity.clone()))
        .collect();
    let lines = all
        .iter()
        .zip(quantities)
        .filter(|(_, quantity)| !quantity.is_empty())
        .map(|(line, quantity)| (line.id, quantity.parse().expect("a quantity")))
        .collect();
    let input = app::receiving::ReceiveInput {
        location_id: main_location(company).await?.id,
        supplier_reference: None,
        notes: None,
        lines,
    };
    app::receiving::receive_from_page(company, order.id, input, &seen).await
}

/// A real JPEG of this size: a smooth gradient, so it stays small (a few KB for 800×600).
pub fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, 90])
    }));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Jpeg).expect("a JPEG");
    bytes.into_inner()
}

/// A minimal one-page PDF that content sniffing reads as `application/pdf`.
pub fn pdf() -> Vec<u8> {
    b"%PDF-1.4\n\
      1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
      2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n\
      3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >> endobj\n\
      trailer << /Root 1 0 R >>\n\
      %%EOF\n"
        .to_vec()
}

/// An attachment row on the note's record, in the note's company, uploaded by its author: its kind,
/// content type and extension come from the bytes' signature (JPEG, PNG, WebP or PDF), its size
/// from their length; ready. No files are written: [`put_original`] adds them.
pub async fn attach(note: &Note, name: &str, bytes: &[u8]) -> laravel::Result<Attachment> {
    let (kind, content_type, extension) = if bytes.starts_with(b"%PDF") {
        (AttachmentKind::Pdf, "application/pdf", "pdf")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        (AttachmentKind::Image, "image/jpeg", "jpg")
    } else if bytes.starts_with(b"\x89PNG") {
        (AttachmentKind::Image, "image/png", "png")
    } else if bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        (AttachmentKind::Image, "image/webp", "webp")
    } else {
        panic!("attach takes a JPEG, PNG, WebP or PDF");
    };
    create!(Attachment {
        company_id: note.company_id,
        record_type: note.record_type,
        record_id: note.record_id,
        note_id: note.id,
        original_name: name,
        kind: kind,
        content_type: content_type,
        extension: extension,
        size: bytes.len() as i64,
        folder: laravel::str::uuid(),
        status: AttachmentStatus::Ready,
        uploaded_by: note.user_id,
        uploaded_at: laravel::now().timestamp(),
    })
    .await
}

/// Writes the attachment's original on the default disk. Fake the disk first
/// (`let _disk = storage::fake("local")?;`), or it lands in the real `storage/`.
pub async fn put_original(attachment: &Attachment, bytes: &[u8]) -> laravel::Result<()> {
    laravel::storage::put(&attachment.original_path(), bytes.to_vec()).await
}

/// One line of [`requisition`]: `quantity` of the product in its purchase unit, unless
/// [`ReqLine::in_unit`] says otherwise, with no supplier or note unless given.
pub struct ReqLine<'a> {
    pub product: &'a Product,
    pub quantity: &'a str,
    pub unit_id: Option<i64>,
    pub supplier: Option<&'a Partner>,
    pub note: Option<&'a str>,
}

pub fn req_line<'a>(product: &'a Product, quantity: &'a str) -> ReqLine<'a> {
    ReqLine {
        product,
        quantity,
        unit_id: None,
        supplier: None,
        note: None,
    }
}

impl<'a> ReqLine<'a> {
    pub fn in_unit(mut self, unit_id: i64) -> Self {
        self.unit_id = Some(unit_id);
        self
    }

    pub fn from(mut self, supplier: &'a Partner) -> Self {
        self.supplier = Some(supplier);
        self
    }

    pub fn with_note(mut self, note: &'a str) -> Self {
        self.note = Some(note);
        self
    }
}

/// A draft requisition in `company`, created by `creator` (its first editor) and numbered by
/// `numbering::next(company, "REQ")`, as the requisition page will save one:
/// `requisition(&s.alpha, &s.alpha_user, vec![req_line(&bolt, "5").from(&acme)])`.
pub async fn requisition(company: &Company, creator: &User, lines: Vec<ReqLine<'_>>) -> laravel::Result<Requisition> {
    audit::transaction(async || {
        let number = numbering::next(company, Requisition::NUMBER_CODE).await?;
        let requisition = create!(Requisition {
            company_id: company.id,
            number: number,
            created_by: Some(creator.id),
            editor_ids: Json(vec![creator.id]),
        })
        .await?;
        for (position, line) in lines.iter().enumerate() {
            create!(RequisitionLine {
                company_id: company.id,
                requisition_id: requisition.id,
                position: i32::try_from(position).expect("a position"),
                product_id: line.product.id,
                unit_category_id: line.product.unit_category_id,
                quantity: line.quantity.parse::<Decimal>().expect("a quantity"),
                unit_id: line.unit_id.unwrap_or(line.product.purchase_unit_id),
                supplier_id: line.supplier.map(|supplier| supplier.id),
                note: line.note,
            })
            .await?;
        }
        Ok(requisition)
    })
    .await
}

/// An approved requisition in `company`, created like [`requisition`] and moved to approved
/// straight on the row (no approval request; its editors emptied, as approving does): what
/// Create purchase orders starts from.
pub async fn approved_requisition(
    company: &Company,
    creator: &User,
    lines: Vec<ReqLine<'_>>,
) -> laravel::Result<Requisition> {
    let mut requisition = requisition(company, creator, lines).await?;
    audit::transaction(async || {
        update!(requisition {
            state: RequisitionState::Approved,
            approved_at: Some(laravel::now().timestamp()),
            editor_ids: Json(Vec::new()),
        })
        .await
    })
    .await?;
    Ok(requisition)
}

/// One rule of [`pricelist`]: for `product`, or All products with `None`, from quantity 0 with no
/// dates. Give it a price with [`Rule::fixed`] or [`Rule::discount`] (without one it is a 0%
/// discount): `rule(Some(&bolt)).fixed("9.5").min("100")`, `rule(None).discount("10")`.
pub struct Rule<'a> {
    pub product: Option<&'a Product>,
    pub min_quantity: &'a str,
    pub kind: PricelistItemKind,
    pub value: &'a str,
    pub valid_from: Option<&'a str>,
    pub valid_to: Option<&'a str>,
}

pub fn rule(product: Option<&Product>) -> Rule<'_> {
    Rule {
        product,
        min_quantity: "0",
        kind: PricelistItemKind::Discount,
        value: "0",
        valid_from: None,
        valid_to: None,
    }
}

impl<'a> Rule<'a> {
    /// A fixed price per stock unit, in the pricelist's currency.
    pub fn fixed(mut self, price: &'a str) -> Self {
        self.kind = PricelistItemKind::Fixed;
        self.value = price;
        self
    }

    /// A percentage off the price used in the company.
    pub fn discount(mut self, percent: &'a str) -> Self {
        self.kind = PricelistItemKind::Discount;
        self.value = percent;
        self
    }

    /// The minimum quantity, in the product's stock unit.
    pub fn min(mut self, quantity: &'a str) -> Self {
        self.min_quantity = quantity;
        self
    }

    /// Valid from this day (`2026-06-01`), inclusive.
    pub fn from(mut self, day: &'a str) -> Self {
        self.valid_from = Some(day);
        self
    }

    /// Valid until this day, inclusive.
    pub fn to(mut self, day: &'a str) -> Self {
        self.valid_to = Some(day);
        self
    }
}

/// An active pricelist named "Wholesale", owned by `owner`, in `currency`, with these rules in
/// order: `pricelist(&s.alpha, "PHP", vec![rule(None).discount("10")])`. Change the rest with
/// `update!` inside `audit::transaction`.
pub async fn pricelist(owner: &Company, currency: &str, rules: Vec<Rule<'_>>) -> laravel::Result<Pricelist> {
    let day = |text: Option<&str>| text.map(|text| text.parse::<Date>().expect("a date"));
    audit::transaction(async || {
        let pricelist = create!(Pricelist {
            name: "Wholesale",
            currency: currency,
            owner_company_id: owner.id,
        })
        .await?;
        for (position, rule) in rules.iter().enumerate() {
            let value = rule.value.parse::<Decimal>().expect("a price or discount");
            let fixed = rule.kind == PricelistItemKind::Fixed;
            create!(PricelistItem {
                pricelist_id: pricelist.id,
                product_id: rule.product.map(|product| product.id),
                min_quantity: rule.min_quantity.parse::<Decimal>().expect("a quantity"),
                kind: rule.kind,
                fixed_price: fixed.then(|| value.clone()),
                discount: (!fixed).then(|| value.clone()),
                valid_from: day(rule.valid_from),
                valid_to: day(rule.valid_to),
                position: i32::try_from(position).expect("a position"),
            })
            .await?;
        }
        Ok(pricelist)
    })
    .await
}

/// Gives the customer `pricelist` in `company` (`None` takes it away), through the model as the
/// contact's settings will save it: creating the company's row on its first change.
pub async fn set_customer_pricelist(
    company: &Company,
    customer: &Partner,
    pricelist: Option<&Pricelist>,
) -> laravel::Result<CompanyPartner> {
    let pricelist_id = pricelist.map(|pricelist| pricelist.id);
    audit::transaction(
        async || match CompanyPartner::locked_for(company.id, customer.id).await?.1 {
            Some(mut row) => {
                update!(row {
                    pricelist_id: pricelist_id
                })
                .await?;
                Ok(row)
            }
            None => {
                create!(CompanyPartner {
                    company_id: company.id,
                    partner_id: customer.id,
                    pricelist_id: pricelist_id,
                })
                .await
            }
        },
    )
    .await
}

/// An active tax of `company`, not a default: `tax(&s.alpha, "VAT 12%", "12", false)`; `included`
/// means the price already holds it. Change the rest with `update!` inside `audit::transaction`.
pub async fn tax(company: &Company, name: &str, rate: &str, included: bool) -> laravel::Result<app::models::Tax> {
    let rate: Decimal = rate.parse().expect("a rate");
    audit::transaction(async || {
        create!(app::models::Tax {
            company_id: company.id,
            name: name,
            rate: rate.clone(),
            included_in_price: included,
        })
        .await
    })
    .await
}
