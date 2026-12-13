use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;

use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use laravel::config::app::Environment;
use laravel::db::{Json, seeder};
use laravel::model::{create, joined, update};
use laravel::numeric::Decimal;
use laravel::stream::{self, StreamExt, TryStreamExt};
use laravel::{storage, task};

use crate::access::{self, ADMINISTRATOR, Permission};
use crate::approvals::{self, Approvable};
use crate::models::{
    AdjustmentReason, Approval, ApprovalState, Category, Company, CompanyPartner, CompanyProduct, CompanyUser, Group,
    GroupPermission, GroupUser, ImageSize, Location, NotificationData, NotificationKind, Partner, PoState, Product,
    ProductType, PurchaseOrder, PurchaseOrderLine, StockLevel, SupplierPrice, Unit, UnitCategory, User, Warehouse,
};
use crate::money::round_half_up;
use crate::purchasing;
use crate::records::{RecordType, Target};
use crate::stock::{self, NewMove};
use crate::{attachments, audit, images, notes, notifications, numbering};

#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    let admin = create!(User::factory() {
        name: "Flux Admin",
        email: "admin@flux.test",
        is_super_admin: true,
    })
    .await?;
    let ana = create!(User::factory() {
        name: "Ana Reyes",
        email: "ana@flux.test",
    })
    .await?;
    let ben = create!(User::factory() {
        name: "Ben Cruz",
        email: "ben@flux.test",
    })
    .await?;
    let carl = create!(User::factory() {
        name: "Carl Santos",
        email: "carl@flux.test",
    })
    .await?;
    let dana = create!(User::factory() {
        name: "Dana Lim",
        email: "dana@flux.test",
    })
    .await?;

    let alpha = create!(Company::factory() { name: "Alpha Trading", code: "alpha" }).await?;
    let beta = create!(Company::factory() { name: "Beta Supply", code: "beta" }).await?;

    alpha
        .users()
        .attach([
            (&admin, joined!(CompanyUser { is_default: true })),
            (&ana, joined!(CompanyUser { is_default: true })),
            (&carl, joined!(CompanyUser { is_default: true })),
            (&dana, joined!(CompanyUser { is_default: true })),
        ])
        .await?;
    beta.users()
        .attach([
            (&ana, joined!(CompanyUser { is_default: false })),
            (&ben, joined!(CompanyUser { is_default: true })),
            (&dana, joined!(CompanyUser { is_default: false })),
        ])
        .await?;

    access::create_default_groups(&alpha).await?;
    access::create_default_groups(&beta).await?;
    let alpha_stock = stock::create_main_warehouse(&alpha).await?;
    let beta_stock = stock::create_main_warehouse(&beta).await?;

    put_in_groups(
        &alpha,
        &ana,
        &[ADMINISTRATOR, "sales_manager", "inventory_user", "purchase_manager"],
    )
    .await?;
    put_in_groups(&beta, &ana, &["sales_own", "inventory_user"]).await?;
    put_in_groups(&beta, &ben, &[ADMINISTRATOR, "inventory_manager", "purchase_manager"]).await?;
    put_in_groups(&alpha, &carl, &["sales_all", "inventory_user"]).await?;
    put_in_groups(&alpha, &dana, &["inventory_manager", "purchase_user"]).await?;
    put_in_groups(&beta, &dana, &["sales_manager", "inventory_user"]).await?;
    users_approve_up_to(&alpha, "50000").await?;

    let part_codes = catalog(&alpha, &beta).await?;
    let alpha_settings: HashMap<i64, CompanyProduct> = CompanyProduct::query()
        .filter(CompanyProduct::company_id.eq(alpha.id))
        .get()
        .await?
        .into_iter()
        .map(|settings| (settings.product_id, settings))
        .collect();
    stock_alpha(&alpha, &alpha_stock, &alpha_settings).await?;
    stock_beta(&beta, &beta_stock, &alpha_settings).await?;
    contacts(&alpha, &beta).await?;
    supplier_prices(&alpha, &beta, &alpha_settings, &part_codes).await?;
    let alpha_orders = draft_purchase_orders(&alpha, &dana, 6).await?;
    approval_states(&alpha, &ana, &dana, &alpha_orders).await?;
    draft_purchase_orders(&beta, &ben, 3).await?;
    receiving_examples(&alpha, &beta, (&ana, &dana), (&ben, &admin)).await?;
    notes(&alpha, &ana, &carl, &dana).await?;
    // It first empties `products/` on the default disk, which holds real uploads anywhere but a
    // developer's machine or the test suite.
    if matches!(laravel::config().app.env, Environment::Local | Environment::Testing) {
        product_images().await?;
        attachments(&alpha, &dana).await?;
    }

    Ok(())
}

async fn put_in_groups(company: &Company, user: &User, keys: &[&str]) -> laravel::Result<()> {
    for key in keys {
        let group = Group::query()
            .filter(Group::company_id.eq(company.id) & Group::key.eq(*key))
            .first_or_fail()
            .await?;
        group
            .users()
            .attach((user, joined!(GroupUser { company_id: company.id })))
            .await?;
    }
    Ok(())
}

/// The categories: top level, then its children.
const CATEGORIES: &[(&str, &[&str])] = &[
    ("Hardware", &["Fasteners", "Hand tools", "Locks & hinges"]),
    ("Electrical", &["Wire & cable", "Switches & outlets", "Lighting"]),
    ("Paint", &["Interior", "Exterior", "Supplies"]),
    (
        "Building materials",
        &["Cement", "Aggregates", "Steel", "Wood & boards"],
    ),
    ("Plumbing", &["Pipes & fittings", "Fixtures"]),
    ("Services", &["Delivery", "Labour"]),
];

/// Units beyond the four reference units: (category, name, factor to the reference unit).
const UNITS: &[(i64, &str, &str)] = &[
    (UnitCategory::COUNT, "Box of 100", "100"),
    (UnitCategory::COUNT, "Box of 12", "12"),
    (UnitCategory::WEIGHT, "Sack 50 kg", "50"),
    (UnitCategory::WEIGHT, "g", "0.001"),
    (UnitCategory::VOLUME, "Gallon", "3.785"),
    (UnitCategory::LENGTH, "Roll 150 m", "150"),
];

/// A family of products: one per variant ("Hex bolt M8"), all priced from `price` up by `step`.
/// Products take automatic SKUs; `code` only builds the suppliers' part codes ("ACM-FAS-BLT-002").
struct Family {
    category: Option<&'static str>,
    code: &'static str,
    name: &'static str,
    variants: &'static [&'static str],
    unit: &'static str,
    purchase_unit: &'static str,
    price: &'static str,
    step: &'static str,
    service: bool,
}

const fn stocked(
    category: &'static str,
    code: &'static str,
    name: &'static str,
    variants: &'static [&'static str],
    units: (&'static str, &'static str),
    price: &'static str,
    step: &'static str,
) -> Family {
    Family {
        category: Some(category),
        code,
        name,
        variants,
        unit: units.0,
        purchase_unit: units.1,
        price,
        step,
        service: false,
    }
}

const fn service(
    category: &'static str,
    code: &'static str,
    name: &'static str,
    variants: &'static [&'static str],
    price: &'static str,
) -> Family {
    Family {
        category: Some(category),
        code,
        name,
        variants,
        unit: "pcs",
        purchase_unit: "pcs",
        price,
        step: "0",
        service: true,
    }
}

const PCS: (&str, &str) = ("pcs", "pcs");
const BOX_100: (&str, &str) = ("pcs", "Box of 100");
const BOX_12: (&str, &str) = ("pcs", "Box of 12");
const KG: (&str, &str) = ("kg", "kg");
const SACK: (&str, &str) = ("kg", "Sack 50 kg");
const LITRE: (&str, &str) = ("L", "Gallon");
const METRE: (&str, &str) = ("m", "Roll 150 m");

const FAMILIES: &[Family] = &[
    stocked(
        "Fasteners",
        "FAS-BLT",
        "Hex bolt",
        &["M6", "M8", "M10", "M12", "M16"],
        BOX_100,
        "4.25",
        "1.50",
    ),
    stocked(
        "Fasteners",
        "FAS-NUT",
        "Hex nut",
        &["M6", "M8", "M10", "M12", "M16"],
        BOX_100,
        "1.1250",
        "0.4500",
    ),
    stocked(
        "Fasteners",
        "FAS-WSH",
        "Flat washer",
        &["M6", "M8", "M10", "M12"],
        BOX_100,
        "0.6575",
        "0.2500",
    ),
    stocked(
        "Fasteners",
        "FAS-WSC",
        "Wood screw",
        &["1 in", "1.5 in", "2 in", "2.5 in", "3 in"],
        BOX_100,
        "0.85",
        "0.15",
    ),
    stocked(
        "Fasteners",
        "FAS-CNL",
        "Concrete nail",
        &["1 in", "2 in", "3 in", "4 in"],
        KG,
        "98.50",
        "4.00",
    ),
    stocked(
        "Fasteners",
        "FAS-CWN",
        "Common wire nail",
        &["1 in", "2 in", "3 in", "4 in"],
        KG,
        "78.75",
        "3.25",
    ),
    stocked(
        "Hand tools",
        "TLS-HAM",
        "Claw hammer",
        &["16 oz", "20 oz"],
        PCS,
        "385.00",
        "60.00",
    ),
    stocked(
        "Hand tools",
        "TLS-SDS",
        "Screwdriver set",
        &["6-piece", "12-piece"],
        PCS,
        "249.00",
        "180.00",
    ),
    stocked(
        "Hand tools",
        "TLS-TPM",
        "Tape measure",
        &["5 m", "7.5 m", "10 m"],
        PCS,
        "135.00",
        "45.00",
    ),
    stocked("Hand tools", "TLS-HSW", "Hacksaw", &["12 in"], PCS, "295.00", "0"),
    stocked(
        "Hand tools",
        "TLS-PLR",
        "Pliers",
        &["combination 8 in", "long nose 6 in", "side cutting 7 in"],
        PCS,
        "220.00",
        "15.00",
    ),
    stocked(
        "Hand tools",
        "TLS-WRN",
        "Adjustable wrench",
        &["8 in", "10 in", "12 in"],
        PCS,
        "310.00",
        "85.00",
    ),
    stocked(
        "Locks & hinges",
        "LCK-PAD",
        "Padlock",
        &["30 mm", "40 mm", "50 mm"],
        PCS,
        "165.00",
        "55.00",
    ),
    stocked(
        "Locks & hinges",
        "LCK-HNG",
        "Butt hinge",
        &["3 in", "4 in"],
        BOX_12,
        "48.50",
        "12.25",
    ),
    stocked(
        "Locks & hinges",
        "LCK-KNB",
        "Door knob",
        &["entrance", "passage", "privacy"],
        PCS,
        "450.00",
        "-60.00",
    ),
    stocked(
        "Wire & cable",
        "ELC-THN",
        "THHN wire",
        &["2.0 mm²", "3.5 mm²", "5.5 mm²", "8.0 mm²"],
        METRE,
        "18.4500",
        "9.7250",
    ),
    stocked(
        "Wire & cable",
        "ELC-DPX",
        "Duplex wire",
        &["#14", "#12"],
        METRE,
        "32.75",
        "11.50",
    ),
    stocked("Wire & cable", "ELC-SPK", "Speaker wire", &["#18"], METRE, "14.25", "0"),
    stocked(
        "Switches & outlets",
        "ELC-SW1",
        "Single switch",
        &[],
        BOX_12,
        "89.00",
        "0",
    ),
    stocked(
        "Switches & outlets",
        "ELC-SW2",
        "Two-gang switch",
        &[],
        BOX_12,
        "129.00",
        "0",
    ),
    stocked(
        "Switches & outlets",
        "ELC-SW3",
        "Three-gang switch",
        &[],
        BOX_12,
        "165.00",
        "0",
    ),
    stocked(
        "Switches & outlets",
        "ELC-DOU",
        "Duplex outlet",
        &[],
        BOX_12,
        "95.00",
        "0",
    ),
    stocked(
        "Switches & outlets",
        "ELC-WPO",
        "Weatherproof outlet",
        &[],
        BOX_12,
        "245.00",
        "0",
    ),
    stocked(
        "Switches & outlets",
        "ELC-SOC",
        "Switch and outlet combo",
        &[],
        BOX_12,
        "155.00",
        "0",
    ),
    stocked(
        "Switches & outlets",
        "ELC-UBX",
        "Utility box",
        &[],
        BOX_12,
        "28.50",
        "0",
    ),
    stocked(
        "Switches & outlets",
        "ELC-JBX",
        "Junction box",
        &[],
        BOX_12,
        "32.25",
        "0",
    ),
    stocked(
        "Lighting",
        "LGT-BLB",
        "LED bulb",
        &["7 W", "9 W", "12 W", "15 W"],
        BOX_12,
        "115.00",
        "25.00",
    ),
    stocked("Lighting", "LGT-TUB", "LED tube T8", &["18 W"], PCS, "235.00", "0"),
    stocked(
        "Lighting",
        "LGT-DWN",
        "LED downlight",
        &["4 in", "6 in"],
        PCS,
        "320.00",
        "110.00",
    ),
    stocked(
        "Lighting",
        "LGT-FLD",
        "LED flood light",
        &["50 W", "100 W"],
        PCS,
        "1150.00",
        "850.00",
    ),
    stocked(
        "Interior",
        "PNT-LTX",
        "Latex paint",
        &["white", "ivory", "beige", "sky blue", "mint green"],
        LITRE,
        "245.5000",
        "3.2500",
    ),
    stocked(
        "Interior",
        "PNT-FWE",
        "Flat wall enamel",
        &["white", "gray"],
        LITRE,
        "268.25",
        "0",
    ),
    stocked(
        "Interior",
        "PNT-PRM",
        "Primer",
        &["acrylic", "concrete"],
        LITRE,
        "212.75",
        "18.50",
    ),
    stocked(
        "Exterior",
        "PNT-ELA",
        "Elastomeric paint",
        &["white", "terracotta", "cream"],
        LITRE,
        "395.00",
        "12.50",
    ),
    stocked(
        "Exterior",
        "PNT-ROF",
        "Roof paint",
        &["red", "green", "blue"],
        LITRE,
        "310.00",
        "0",
    ),
    stocked(
        "Supplies",
        "PNT-BRS",
        "Paint brush",
        &["1 in", "2 in", "3 in", "4 in"],
        BOX_12,
        "35.00",
        "18.00",
    ),
    stocked(
        "Supplies",
        "PNT-ROL",
        "Paint roller",
        &["4 in", "7 in", "9 in"],
        PCS,
        "95.00",
        "40.00",
    ),
    stocked("Supplies", "PNT-TRY", "Paint tray", &[], PCS, "85.00", "0"),
    stocked(
        "Supplies",
        "PNT-MSK",
        "Masking tape",
        &["1 in", "2 in"],
        PCS,
        "42.50",
        "30.00",
    ),
    stocked("Supplies", "PNT-THN", "Paint thinner", &[], LITRE, "118.0000", "0"),
    stocked("Cement", "BLD-PTC", "Portland cement", &[], SACK, "5.6250", "0"),
    stocked("Cement", "BLD-MSC", "Masonry cement", &[], SACK, "5.1500", "0"),
    stocked("Cement", "BLD-TAD", "Tile adhesive", &[], SACK, "9.8750", "0"),
    stocked("Cement", "BLD-GRT", "Tile grout", &["white", "gray"], KG, "62.50", "0"),
    stocked("Aggregates", "BLD-SND", "Washed sand", &[], SACK, "1.2500", "0"),
    stocked(
        "Aggregates",
        "BLD-GRV",
        "Gravel",
        &["3/4 in", "3/8 in"],
        SACK,
        "1.4250",
        "0.1000",
    ),
    stocked("Aggregates", "BLD-CRS", "Crushed stone", &[], SACK, "1.6000", "0"),
    stocked(
        "Steel",
        "STL-DBR",
        "Deformed bar",
        &["10 mm", "12 mm", "16 mm", "20 mm"],
        PCS,
        "185.00",
        "95.00",
    ),
    stocked(
        "Steel",
        "STL-ANG",
        "Angle bar",
        &["1 in", "1.5 in", "2 in"],
        PCS,
        "420.00",
        "160.00",
    ),
    stocked("Steel", "STL-GIW", "GI tie wire #16", &[], KG, "95.50", "0"),
    stocked(
        "Wood & boards",
        "WOD-PLY",
        "Plywood",
        &["1/4 in", "1/2 in", "3/4 in"],
        PCS,
        "395.00",
        "320.00",
    ),
    stocked(
        "Wood & boards",
        "WOD-MPL",
        "Marine plywood",
        &["1/2 in", "3/4 in"],
        PCS,
        "1250.00",
        "450.00",
    ),
    stocked(
        "Wood & boards",
        "WOD-GYP",
        "Gypsum board",
        &["9 mm", "12 mm"],
        PCS,
        "485.00",
        "95.00",
    ),
    stocked(
        "Wood & boards",
        "WOD-CCL",
        "Coco lumber",
        &["2x2", "2x3", "2x4"],
        PCS,
        "42.00",
        "21.00",
    ),
    stocked(
        "Pipes & fittings",
        "PLB-PVC",
        "PVC pipe",
        &["1/2 in", "3/4 in", "1 in", "2 in", "4 in"],
        PCS,
        "125.00",
        "85.00",
    ),
    stocked(
        "Pipes & fittings",
        "PLB-ELB",
        "PVC elbow",
        &["1/2 in", "3/4 in", "1 in", "2 in", "4 in"],
        BOX_12,
        "12.50",
        "9.75",
    ),
    stocked(
        "Pipes & fittings",
        "PLB-TEE",
        "PVC tee",
        &["1/2 in", "3/4 in", "1 in"],
        BOX_12,
        "15.25",
        "6.50",
    ),
    stocked("Pipes & fittings", "PLB-TFL", "Teflon tape", &[], BOX_12, "18.00", "0"),
    stocked(
        "Fixtures",
        "PLB-FCT",
        "Faucet",
        &["lavatory", "kitchen", "garden"],
        PCS,
        "650.00",
        "-150.00",
    ),
    stocked("Fixtures", "PLB-SHW", "Shower head", &[], PCS, "780.00", "0"),
    stocked("Fixtures", "PLB-WCL", "Water closet", &[], PCS, "6850.00", "0"),
    stocked("Fixtures", "PLB-LAV", "Lavatory sink", &[], PCS, "2450.00", "0"),
    stocked("Fixtures", "PLB-FDR", "Floor drain", &["4 in"], PCS, "185.00", "0"),
    service(
        "Delivery",
        "SVC-DLV",
        "Delivery",
        &["within the city", "outside the city", "same day"],
        "350.00",
    ),
    service("Labour", "SVC-CUT", "Cutting service", &["plywood", "steel"], "75.00"),
    service(
        "Labour",
        "SVC-INS",
        "Installation labour",
        &["electrical", "plumbing", "tiles"],
        "850.00",
    ),
    service("Labour", "SVC-MIX", "Paint mixing", &[], "50.00"),
    Family {
        category: None,
        code: "MSC-KIT",
        name: "Assorted fasteners kit",
        variants: &[],
        unit: "pcs",
        purchase_unit: "pcs",
        price: "499.00",
        step: "0",
        service: false,
    },
];

/// The shared catalog and each company's settings. Fixed lists (no faker), so every seed gives
/// the same catalog: Alpha owns two thirds of it and Beta the rest; most products have a shared
/// price, and the rest a price in Alpha only. Alpha keeps costs and reorder levels; Beta keeps
/// costs for about two thirds, prices a few higher of its own and hides a few. Each product takes
/// its owner's next automatic SKU (`P2600001`, one counter for both companies' default prefix),
/// so the next product created in the app carries on the series. Returns each product's family
/// part code ("FAS-BLT-002"), by product id, for the supplier codes.
async fn catalog(alpha: &Company, beta: &Company) -> laravel::Result<HashMap<i64, String>> {
    let mut units: BTreeMap<String, Unit> = Unit::query()
        .get()
        .await?
        .into_iter()
        .map(|unit| (unit.name.clone(), unit))
        .collect();
    for (unit_category_id, name, factor) in UNITS {
        let unit = create!(Unit {
            unit_category_id: *unit_category_id,
            name: *name,
            factor: decimal(factor),
        })
        .await?;
        units.insert(name.to_string(), unit);
    }

    let mut categories: BTreeMap<&str, i64> = BTreeMap::new();
    for (parent, children) in CATEGORIES {
        let top = create!(Category { name: *parent }).await?;
        for child in *children {
            let category = create!(Category {
                parent_id: Some(top.id),
                name: *child,
            })
            .await?;
            categories.insert(child, category.id);
        }
    }

    let mut part_codes = HashMap::new();
    let mut index = 0;
    for family in FAMILIES {
        let names: Vec<String> = if family.variants.is_empty() {
            vec![family.name.to_owned()]
        } else {
            family
                .variants
                .iter()
                .map(|variant| format!("{} {variant}", family.name))
                .collect()
        };
        for (position, name) in names.into_iter().enumerate() {
            index += 1;
            let stock_unit = &units[family.unit];
            let purchase_unit = &units[family.purchase_unit];
            let price = decimal(family.price) + decimal(family.step) * Decimal::from(position);
            let owner = if index % 3 == 0 { beta } else { alpha };
            let shared_price = index % 10 != 0;
            let product = create!(Product::factory() {
                owner_company: owner,
                sale_price: shared_price.then(|| price.clone()),
                price_currency: shared_price.then(|| owner.currency.clone()),
                name: name,
                sku: numbering::next_sku(owner).await?,
                barcode: (index % 3 == 0).then(|| format!("480{:010}", 1_000_000 + index)),
                category_id: family.category.map(|category| categories[category]),
                product_type: if family.service { ProductType::Service } else { ProductType::Stocked },
                unit_category_id: stock_unit.unit_category_id,
                stock_unit_id: stock_unit.id,
                purchase_unit_id: purchase_unit.id,
                description: (index % 4 == 0).then(|| format!("{} for everyday jobs.", family.name)),
                active: index % 19 != 7,
            })
            .await?;
            part_codes.insert(product.id, format!("{}-{:03}", family.code, position + 1));

            let cost = if family.service {
                decimal("0")
            } else {
                up_to_4_places(&price * decimal("0.65"))
            };
            create!(CompanyProduct {
                company_id: alpha.id,
                product_id: product.id,
                unit_category_id: product.unit_category_id,
                average_cost: cost.clone(),
                sale_price: (!shared_price).then(|| price.clone()),
                reorder_level: (!family.service && index % 4 == 1).then(|| Decimal::from(10 + index % 7 * 5)),
            })
            .await?;

            if index % 3 != 2 {
                create!(CompanyProduct {
                    company_id: beta.id,
                    product_id: product.id,
                    unit_category_id: product.unit_category_id,
                    active: index % 29 != 4,
                    average_cost: up_to_4_places(&cost * decimal("1.02")),
                    sale_price: (index % 11 == 3).then(|| up_to_4_places(&price * decimal("1.05"))),
                    purchase_unit_id: (family.unit == "pcs" && family.purchase_unit != "pcs").then_some(Unit::PCS),
                })
                .await?;
            }
        }
    }

    Ok(part_codes)
}

/// Alpha's stock: the main location "WH/Stock" plus Shelf A, Shelf B and Returns. For most
/// Stocked products: two or three receipts at different costs into WH/Stock, then a few
/// transfers to the shelves and Returns and a few adjustments (Damaged, Stock count). About one in
/// four products without a reorder level stays at 0, and the first one with a reorder level is
/// received below it (the others end well above theirs). `settings` are Alpha's, by product, as
/// the catalog left them.
async fn stock_alpha(alpha: &Company, main: &Location, settings: &HashMap<i64, CompanyProduct>) -> laravel::Result<()> {
    use AdjustmentReason::{Damaged, StockCount};

    let [shelf_a, shelf_b, returns] = audit::transaction(async || {
        let mut created = Vec::new();
        for name in ["Shelf A", "Shelf B", "Returns"] {
            created.push(
                create!(Location {
                    company_id: alpha.id,
                    warehouse_id: main.warehouse_id,
                    name: name,
                })
                .await?
                .id,
            );
        }
        Ok(created)
    })
    .await?
    .try_into()
    .expect("three locations");
    let main = main.id;

    let mut moves = Vec::new();
    let mut below_reorder_level = false;
    for (index, product) in stocked_products().await?.into_iter().enumerate() {
        let settings = &settings[&product.id];
        let cost = settings.average_cost.clone();
        let id = product.id;
        moves.extend(match settings.reorder_level {
            None if index % 4 == 3 => continue,
            Some(_) if !below_reorder_level => {
                below_reorder_level = true;
                vec![
                    NewMove::receipt(id, main, units(2), Some(cost.clone())),
                    NewMove::receipt(id, main, units(3), Some(costed(&cost, "1.08"))),
                ]
            }
            _ => {
                let mut lines = vec![
                    NewMove::receipt(id, main, units(40 + index % 6 * 10), Some(cost.clone())),
                    NewMove::receipt(id, main, units(20 + index % 4 * 5), Some(costed(&cost, "1.08"))),
                ];
                if index % 3 == 0 {
                    let cheaper = costed(&cost, "0.95");
                    lines.push(NewMove::receipt(id, main, units(15), Some(cheaper)));
                }
                match index % 3 {
                    0 => lines.push(NewMove::transfer(id, main, shelf_a, units(10))),
                    1 => lines.push(NewMove::transfer(id, main, shelf_b, units(8))),
                    _ => {}
                }
                if index % 7 == 2 {
                    lines.push(NewMove::transfer(id, main, returns, units(2)));
                    lines.push(NewMove::adjust_out(id, returns, units(1), Damaged));
                }
                if index % 5 == 1 {
                    lines.push(NewMove::adjust_out(id, main, units(2), Damaged));
                }
                if index % 6 == 2 {
                    lines.push(NewMove::adjust_out(id, main, units(1), StockCount));
                }
                if index % 9 == 4 {
                    lines.push(NewMove::adjust_in(id, main, units(3), StockCount));
                }
                lines
            }
        });
    }
    stock::apply(alpha, moves).await?;
    Ok(())
}

/// Beta's stock: its main warehouse plus "North" (`NW`) with its own "Stock". For most Stocked
/// products: receipts at different costs into both warehouses, some sent from WH to NW, and a
/// few adjustments, at about Alpha's costs. Every fifth product stays at 0. Beta's first move of
/// a product it has no settings for creates them, as in the app. `alpha_settings` are Alpha's, by
/// product, as the catalog left them.
async fn stock_beta(
    beta: &Company,
    main: &Location,
    alpha_settings: &HashMap<i64, CompanyProduct>,
) -> laravel::Result<()> {
    use AdjustmentReason::{Damaged, StockCount};

    let north = audit::transaction(async || {
        let warehouse = create!(Warehouse {
            company_id: beta.id,
            name: "North",
            code: "NW",
        })
        .await?;
        create!(Location {
            company_id: beta.id,
            warehouse_id: warehouse.id,
            name: Location::MAIN_NAME,
        })
        .await
    })
    .await?
    .id;
    let main = main.id;

    let mut all = Vec::new();
    for (index, product) in stocked_products().await?.into_iter().enumerate() {
        if index % 5 == 2 {
            continue;
        }
        let cost = costed(&alpha_settings[&product.id].average_cost, "1.02");
        let id = product.id;
        let mut moves = vec![
            NewMove::receipt(id, main, units(30 + index % 5 * 10), Some(cost.clone())),
            NewMove::receipt(id, north, units(10 + index % 3 * 5), Some(costed(&cost, "1.10"))),
        ];
        if index % 4 == 0 {
            moves.push(NewMove::receipt(id, main, units(12), Some(costed(&cost, "0.97"))));
        }
        if index % 3 == 0 {
            moves.push(NewMove::transfer(id, main, north, units(5)));
        }
        if index % 7 == 3 {
            moves.push(NewMove::adjust_out(id, north, units(1), Damaged));
        }
        if index % 8 == 1 {
            moves.push(NewMove::adjust_in(id, main, units(2), StockCount));
        }
        all.extend(moves);
    }
    stock::apply(beta, all).await?;
    Ok(())
}

/// Every Stocked product, in id order (archived ones too: they still hold stock).
async fn stocked_products() -> laravel::Result<Vec<Product>> {
    Product::query()
        .filter(Product::product_type.eq(ProductType::Stocked))
        .order_by(Product::id)
        .get()
        .await
}

/// A whole quantity in the stock unit.
fn units(quantity: usize) -> Decimal {
    Decimal::from(quantity)
}

/// `cost` × `factor`, rounded half up to 4 decimals like the cost columns.
fn costed(cost: &Decimal, factor: &str) -> Decimal {
    up_to_4_places(cost * decimal(factor))
}

/// Every seventh product (about 20) gets a generated picture, run through the image optimizer as
/// an upload's job would; the rest show the placeholder. Old seeded folders go first, so reseeding
/// leaves no orphans. The pictures are made several at a time (CPU work, files only); the products
/// are then saved one by one.
async fn product_images() -> laravel::Result<()> {
    storage::delete_directory("products").await?;
    let products = Product::query().order_by(Product::id).get().await?;
    let pictured: Vec<(usize, Product)> = products
        .into_iter()
        .enumerate()
        .filter(|(index, _)| index % 7 == 3)
        .collect();

    let picks: Vec<(usize, i64)> = pictured.iter().map(|(index, product)| (*index, product.id)).collect();
    let versions: Vec<String> = stream::iter(picks)
        .map(|(index, product_id)| async move {
            let version = laravel::str::uuid().to_string();
            let folder = Product::image_folder(product_id, &version);
            let original = format!("{folder}/original.png");
            storage::put(&original, task::spawn_blocking(move || picture(index)).await?).await?;
            images::optimize(&original, &folder, &ImageSize::ALL.map(ImageSize::pixels)).await?;
            storage::delete(&original).await?;
            Ok::<String, laravel::Error>(version)
        })
        .buffered(8)
        .try_collect()
        .await?;

    for ((_, mut product), version) in pictured.into_iter().zip(versions) {
        update!(product {
            image_version: Some(version)
        })
        .await?;
    }
    Ok(())
}

/// A photo and a small PDF on notes of Alpha's products by dana (who edits products there), through
/// the attachments engine, the photo optimized right away as an upload's job would. Every
/// company's attachment folder goes first, so reseeding leaves no orphans.
async fn attachments(alpha: &Company, dana: &User) -> laravel::Result<()> {
    let companies: Vec<String> = storage::directories("companies")?.try_collect().await?;
    for company in companies {
        storage::delete_directory(&format!("{company}/attachments")).await?;
    }
    let named = async |name: &str| -> laravel::Result<Target> {
        Ok(Target::Product(
            Product::query().filter(Product::name.eq(name)).first_or_fail().await?,
        ))
    };
    let bolt = named("Hex bolt M8").await?;
    let nut = named("Hex nut M8").await?;

    let photo = task::spawn_blocking(shelf_photo).await?;
    attachments::store_generated(
        dana,
        alpha,
        &bolt,
        "Photo of the shelf after the count.",
        vec![("shelf-count.jpg".to_owned(), photo)],
    )
    .await?;
    attachments::store_generated(
        dana,
        alpha,
        &nut,
        "",
        vec![("hex-nut-m8-spec-sheet.pdf".to_owned(), spec_sheet())],
    )
    .await?;
    Ok(())
}

/// An 800×600 JPEG: a shelf-like pattern of boxes over a gradient.
fn shelf_photo() -> Vec<u8> {
    const WIDTH: u32 = 800;
    const HEIGHT: u32 = 600;
    let image = RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
        if y % 150 < 8 {
            return Rgb([90, 70, 50]);
        }
        if (x / 100 + y / 150) % 2 == 0 && x % 100 > 10 && y % 150 > 30 {
            return Rgb([196, 160, 110]);
        }
        let t = (y * 255 / HEIGHT) as u8;
        Rgb([220 - t / 4, 225 - t / 4, 230 - t / 5])
    });
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image)
        .write_to(&mut bytes, ImageFormat::Jpeg)
        .expect("a generated JPEG");
    bytes.into_inner()
}

/// A one-page PDF with one line of text, with a correct cross-reference table so viewers open it
/// without repairing it.
fn spec_sheet() -> Vec<u8> {
    let text = "BT /F1 18 Tf 72 720 Td (Hex nut M8 - spec sheet) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_owned(),
        format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
    }
    let xref = pdf.len();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for offset in offsets {
        table.push_str(&format!("{offset:010} 00000 n \n"));
    }
    table.push_str(&format!(
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objects.len() + 1
    ));
    pdf.extend_from_slice(table.as_bytes());
    pdf
}

/// A 512 px PNG (the largest size, so only the small one is resized): a two-colour gradient with a disc, its colours picked from `seed`.
fn picture(seed: usize) -> Vec<u8> {
    const SIZE: u32 = 512;
    const PALETTE: [[u8; 3]; 6] = [
        [37, 99, 235],
        [22, 163, 74],
        [217, 119, 6],
        [220, 38, 38],
        [124, 58, 237],
        [8, 145, 178],
    ];
    let [r, g, b] = PALETTE[seed % PALETTE.len()];
    let [r2, g2, b2] = PALETTE[(seed / PALETTE.len() + seed + 1) % PALETTE.len()];
    let centre = (SIZE / 2) as i64;
    let radius = (SIZE / 4 + (seed as u32 % 5) * 12) as i64;
    let image = RgbImage::from_fn(SIZE, SIZE, |x, y| {
        let (dx, dy) = (x as i64 - centre, y as i64 - centre);
        if dx * dx + dy * dy < radius * radius {
            return Rgb([250, 250, 250]);
        }
        let t = (x + y) * 255 / (2 * SIZE);
        let mix = |from: u8, to: u8| ((from as u32 * (255 - t) + to as u32 * t) / 255) as u8;
        Rgb([mix(r, r2), mix(g, g2), mix(b, b2)])
    });
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image)
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("a generated PNG");
    bytes.into_inner()
}

fn decimal(text: &str) -> Decimal {
    text.parse().expect("a decimal in the seed lists")
}

/// Prices and costs keep 4 decimals, like their columns, rounded half up.
fn up_to_4_places(value: Decimal) -> Decimal {
    round_half_up(&value, 4)
}

/// What a seeded contact is to the companies.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Customer,
    Supplier,
    Both,
}

/// A seeded contact: name, role, email, phone and address.
type Contact = (
    &'static str,
    Role,
    Option<&'static str>,
    Option<&'static str>,
    Option<&'static str>,
);

/// 16 suppliers, 20 customers and 4 that are both, with fixed names (no faker).
const CONTACTS: &[Contact] = &[
    (
        "Apex Steel Corporation",
        Role::Supplier,
        Some("sales@apexsteel.test"),
        Some("+63 2 8812 3400"),
        Some("12 Industrial Ave\nValenzuela City, Metro Manila"),
    ),
    (
        "Bolt & Nut Trading",
        Role::Supplier,
        Some("orders@boltandnut.test"),
        Some("+63 2 8721 5566"),
        Some("88 Rizal Ave\nSta. Cruz, Manila"),
    ),
    (
        "Cebu Cement Supply",
        Role::Supplier,
        Some("info@cebucement.test"),
        Some("+63 32 255 7788"),
        Some("4 Pier Road\nMandaue City, Cebu"),
    ),
    (
        "Delta Wire & Cable",
        Role::Supplier,
        Some("sales@deltawire.test"),
        Some("+63 2 8634 1122"),
        None,
    ),
    (
        "Everbright Lighting",
        Role::Supplier,
        Some("hello@everbright.test"),
        None,
        Some("221 Shaw Blvd\nMandaluyong City"),
    ),
    (
        "Fortress Locks Inc.",
        Role::Supplier,
        Some("orders@fortresslocks.test"),
        Some("+63 2 8456 7890"),
        None,
    ),
    (
        "Golden Paints Manufacturing",
        Role::Supplier,
        Some("trade@goldenpaints.test"),
        Some("+63 2 8990 1234"),
        Some("KM 21 East Service Road\nMuntinlupa City"),
    ),
    (
        "Harbor Aggregates",
        Role::Supplier,
        Some("dispatch@harboragg.test"),
        Some("+63 917 555 0101"),
        None,
    ),
    (
        "Island Timber Co.",
        Role::Supplier,
        None,
        Some("+63 82 234 5678"),
        Some("Lanang Industrial Park\nDavao City"),
    ),
    (
        "Jade Plumbing Wholesale",
        Role::Supplier,
        Some("sales@jadeplumbing.test"),
        Some("+63 2 8345 6789"),
        None,
    ),
    (
        "Kingsway Tools",
        Role::Supplier,
        Some("orders@kingswaytools.test"),
        None,
        None,
    ),
    (
        "Luzon Hardware Distributors",
        Role::Supplier,
        Some("ap@luzonhardware.test"),
        Some("+63 45 963 2211"),
        Some("MacArthur Highway\nSan Fernando, Pampanga"),
    ),
    (
        "Metro Fasteners",
        Role::Supplier,
        Some("hello@metrofasteners.test"),
        Some("+63 2 8567 8901"),
        None,
    ),
    (
        "Northern Electrical Supply",
        Role::Supplier,
        Some("sales@northernelectrical.test"),
        None,
        Some("Session Road\nBaguio City"),
    ),
    (
        "Orient Pipes & Fittings",
        Role::Supplier,
        Some("orders@orientpipes.test"),
        Some("+63 2 8678 9012"),
        None,
    ),
    ("Pacific Sealants", Role::Supplier, None, Some("+63 2 8789 0123"), None),
    (
        "Acme Builders",
        Role::Customer,
        Some("purchasing@acmebuilders.test"),
        Some("+63 2 8111 2222"),
        Some("5th Ave, Bonifacio Global City\nTaguig City"),
    ),
    (
        "Bayview Condominium Corp.",
        Role::Customer,
        Some("admin@bayviewcondo.test"),
        Some("+63 2 8222 3333"),
        Some("2200 Roxas Blvd\nPasay City"),
    ),
    (
        "Casa Verde Homes",
        Role::Customer,
        Some("projects@casaverde.test"),
        None,
        None,
    ),
    (
        "Dela Cruz Construction",
        Role::Customer,
        Some("dcc@delacruzconstruction.test"),
        Some("+63 918 222 3344"),
        Some("Brgy. San Isidro\nAntipolo City, Rizal"),
    ),
    (
        "Eastwood Property Management",
        Role::Customer,
        Some("maintenance@eastwoodpm.test"),
        Some("+63 2 8555 6666"),
        None,
    ),
    (
        "Filipinas Hotel Group",
        Role::Customer,
        Some("engineering@filipinashotels.test"),
        None,
        Some("Ayala Ave\nMakati City"),
    ),
    (
        "Greenfield Schools",
        Role::Customer,
        Some("facilities@greenfield.test"),
        Some("+63 2 8777 8888"),
        None,
    ),
    (
        "Highland Resorts",
        Role::Customer,
        Some("ops@highlandresorts.test"),
        Some("+63 917 777 0202"),
        Some("Km 5 Tagaytay-Nasugbu Road\nTagaytay City"),
    ),
    (
        "Iloilo Builders Depot",
        Role::Customer,
        Some("orders@iloilobuilders.test"),
        Some("+63 33 320 4455"),
        None,
    ),
    (
        "Juan Santos",
        Role::Customer,
        Some("juan.santos@mail.test"),
        Some("+63 919 123 4567"),
        Some("Blk 4 Lot 12, Villa Rosa\nCainta, Rizal"),
    ),
    (
        "Kalayaan Hospital",
        Role::Customer,
        Some("procurement@kalayaanhospital.test"),
        Some("+63 2 8999 0000"),
        None,
    ),
    (
        "Laguna Agri Farms",
        Role::Customer,
        None,
        Some("+63 49 545 6677"),
        Some("Brgy. Mayondon\nLos Baños, Laguna"),
    ),
    (
        "Mabuhay Restaurants Inc.",
        Role::Customer,
        Some("facilities@mabuhayresto.test"),
        None,
        None,
    ),
    (
        "Northpoint Mall",
        Role::Customer,
        Some("tenant.services@northpoint.test"),
        Some("+63 2 8343 4545"),
        Some("North Ave\nQuezon City"),
    ),
    (
        "Oasis Water Refilling",
        Role::Customer,
        None,
        Some("+63 916 888 9900"),
        None,
    ),
    (
        "Pinnacle Realty",
        Role::Customer,
        Some("admin@pinnaclerealty.test"),
        Some("+63 2 8454 5656"),
        None,
    ),
    (
        "Quezon City Hall",
        Role::Customer,
        Some("gso@quezoncity.test"),
        Some("+63 2 8988 4242"),
        Some("Elliptical Road\nDiliman, Quezon City"),
    ),
    (
        "Riverside Clinic",
        Role::Customer,
        Some("clinic@riverside.test"),
        None,
        None,
    ),
    (
        "Sunrise Bakery",
        Role::Customer,
        Some("orders@sunrisebakery.test"),
        Some("+63 915 333 4455"),
        None,
    ),
    (
        "Tanza Fishing Supply",
        Role::Customer,
        Some("tanzafishing@mail.test"),
        Some("+63 46 437 8899"),
        Some("Poblacion\nTanza, Cavite"),
    ),
    (
        "Unified Hardware Co-op",
        Role::Both,
        Some("coop@unifiedhardware.test"),
        Some("+63 2 8131 2424"),
        Some("Libertad St\nMandaluyong City"),
    ),
    (
        "Visayas Builders Mart",
        Role::Both,
        Some("trade@visayasbuilders.test"),
        Some("+63 32 412 3535"),
        None,
    ),
    (
        "Westside Electric",
        Role::Both,
        Some("sales@westsideelectric.test"),
        None,
        Some("MacArthur Highway\nMalolos, Bulacan"),
    ),
    (
        "Yellowstone Trading",
        Role::Both,
        Some("yellowstone.trading@mail.test"),
        Some("+63 917 464 5757"),
        None,
    ),
];

/// The shared descriptions a few seeded contacts have, by name.
const CONTACT_DESCRIPTIONS: &[(&str, &str)] = &[
    (
        "Apex Steel Corporation",
        "Main steel supplier. Mill certificates come with every delivery.",
    ),
    ("Bolt & Nut Trading", "Family-run; best prices on bulk fasteners."),
    (
        "Cebu Cement Supply",
        "Supplies the Visayas sites. Prices change every quarter.",
    ),
];

/// The shared contacts and each company's settings. Fixed lists (no faker): Alpha owns two
/// thirds and Beta the rest; two are archived. Alpha gives most of them payment terms and a few
/// notes; Beta gives terms to about a third and hides one.
async fn contacts(alpha: &Company, beta: &Company) -> laravel::Result<()> {
    for (index, (name, role, email, phone, address)) in CONTACTS.iter().enumerate() {
        let description = CONTACT_DESCRIPTIONS
            .iter()
            .find(|(named, _)| named == name)
            .map(|(_, description)| *description);
        let partner = create!(Partner {
            name: *name,
            email: email.map(Partner::normalize_email),
            phone: *phone,
            address: *address,
            description: description,
            is_customer: *role != Role::Supplier,
            is_supplier: *role != Role::Customer,
            active: !matches!(index, 13 | 30),
            owner_company_id: if index % 3 == 2 { beta.id } else { alpha.id },
        })
        .await?;

        if index % 5 != 4 {
            create!(CompanyPartner {
                company_id: alpha.id,
                partner_id: partner.id,
                // Due at once is NULL, never 0.
                customer_payment_days: [None, Some(15), Some(30), Some(45)][index % 4].filter(|_| partner.is_customer),
                supplier_payment_days: partner.is_supplier.then(|| [30, 60, 15][index % 3]),
                notes: (index % 9 == 2).then_some("Call before delivering; the gate closes at 5 pm."),
            })
            .await?;
        }
        let hidden_in_beta = index == 7;
        if index % 3 == 0 || hidden_in_beta {
            create!(CompanyPartner {
                company_id: beta.id,
                partner_id: partner.id,
                active: !hidden_in_beta,
                customer_payment_days: partner.is_customer.then_some(30),
                supplier_payment_days: (partner.is_supplier && !hidden_in_beta).then_some(45),
                notes: (index == 3).then_some("Ships from Cebu; allow a week."),
            })
            .await?;
        }
    }
    Ok(())
}

/// Supplier prices for most active Stocked products (none for every sixth): one from a supplier
/// per product, a second from another supplier for every fourth, priced from Alpha's average cost
/// per purchase unit. Every fifteenth is in USD (about 56 pesos to the dollar), so the "fills
/// unit and code but not the price" case has data; every fourth belongs to Beta. Every second
/// has a supplier code, the supplier's initials and the family part code ("ACM-FAS-BLT-002").
async fn supplier_prices(
    alpha: &Company,
    beta: &Company,
    alpha_settings: &HashMap<i64, CompanyProduct>,
    part_codes: &HashMap<i64, String>,
) -> laravel::Result<()> {
    let suppliers = active_suppliers().await?;
    let units: HashMap<i64, Unit> = Unit::query()
        .get()
        .await?
        .into_iter()
        .map(|unit| (unit.id, unit))
        .collect();
    let products = Product::query()
        .filter(Product::product_type.eq(ProductType::Stocked) & Product::active.eq(true))
        .order_by(Product::id)
        .get()
        .await?;

    for (index, product) in products.iter().enumerate().filter(|(index, _)| index % 6 != 5) {
        let cost = alpha_settings
            .get(&product.id)
            .map_or_else(|| decimal("10"), |row| row.average_cost.clone());
        let per_unit = &cost * &units[&product.purchase_unit_id].factor / &units[&product.stock_unit_id].factor;
        let picks = if index % 4 == 0 && suppliers.len() > 1 { 2 } else { 1 };
        for pick in 0..picks {
            let supplier = &suppliers[supplier_pick(index, pick, suppliers.len())];
            let in_usd = pick == 0 && index % 15 == 7;
            let price = if in_usd {
                up_to_4_places(&per_unit / decimal("56"))
            } else {
                up_to_4_places(&per_unit * decimal(["0.95", "1.03"][pick]))
            };
            create!(SupplierPrice {
                supplier_id: supplier.id,
                product_id: product.id,
                unit_category_id: product.unit_category_id,
                owner_company_id: if index % 4 == 3 { beta.id } else { alpha.id },
                supplier_code: (index % 2 == 0).then(|| format!(
                    "{}-{}",
                    supplier_code(&supplier.name),
                    part_codes[&product.id]
                )),
                unit_id: product.purchase_unit_id,
                price: price,
                currency: if in_usd { "USD" } else { "PHP" },
                min_quantity: (index % 5 == 1).then(|| Decimal::from(10)),
                lead_time_days: (index % 7 != 3).then_some([3, 5, 7, 10, 14][index % 5]),
            })
            .await?;
        }
    }
    Ok(())
}

/// Which supplier a product's `pick`th price comes from: the second is five further on, or the
/// next one when that wraps around to the first (the unique `(supplier, product, currency)`
/// index refuses two from one supplier).
fn supplier_pick(index: usize, pick: usize, count: usize) -> usize {
    let first = index % count;
    if pick == 0 {
        return first;
    }
    let second = (index + 5) % count;
    if second == first { (first + 1) % count } else { second }
}

/// The active suppliers, in id order.
async fn active_suppliers() -> laravel::Result<Vec<Partner>> {
    Partner::query()
        .filter(Partner::is_supplier.eq(true) & Partner::active.eq(true))
        .order_by(Partner::id)
        .get()
        .await
}

/// The capitals of a supplier's name, for its product codes: "Apex Steel Corporation" is "ASC".
fn supplier_code(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .filter(char::is_ascii_uppercase)
        .collect()
}

/// `count` draft purchase orders in the company, created by `buyer`, each from a supplier with
/// supplier prices: its first few products, filled in as a new line would be
/// (`purchasing::line_defaults`), with the expected date from their lead times.
async fn draft_purchase_orders(company: &Company, buyer: &User, count: usize) -> laravel::Result<Vec<PurchaseOrder>> {
    // As the PO page's pickers offer them: active, and not hidden in this company.
    let suppliers: Vec<Partner> = Partner::query()
        .filter(Partner::is_supplier.eq(true) & Partner::active.eq(true) & !Partner::hidden_in(company.id))
        .order_by(Partner::id)
        .get()
        .await?;
    let mut drafted = 0;
    let mut orders = Vec::with_capacity(count);
    for supplier in &suppliers {
        if drafted == count {
            break;
        }
        let priced: Vec<i64> = SupplierPrice::query()
            .filter(SupplierPrice::supplier_id.eq(supplier.id) & SupplierPrice::currency.eq(company.currency.clone()))
            .pluck(SupplierPrice::product_id)
            .await?;
        let product_ids: Vec<i64> = Product::query()
            .filter(Product::id.is_in(priced) & Product::active.eq(true) & !Product::hidden_in(company.id))
            .order_by(Product::id)
            .limit(2 + drafted as u64)
            .pluck(Product::id)
            .await?;
        if product_ids.len() < 2 {
            continue;
        }
        let products = Product::query()
            .filter(Product::id.is_in(product_ids.clone()))
            .order_by(Product::id)
            .get()
            .await?;
        let quantity = |position: usize| Decimal::from(5 * (position + 1) + drafted * 3);
        let notes = (drafted == 0).then_some("Deliver to the back gate before 3 pm.");
        let order = seed_order(company, buyer, supplier, &products, quantity, PoState::Draft, notes).await?;
        orders.push(order);
        drafted += 1;
    }
    Ok(orders)
}

/// Lets the company's Purchase: User approve purchase orders up to `limit` (Alpha: dana, 50,000.00).
/// Written straight to the rows, like the rest of the seed, so it leaves no history.
async fn users_approve_up_to(company: &Company, limit: &str) -> laravel::Result<()> {
    let mut users = Group::query()
        .filter(Group::company_id.eq(company.id) & Group::key.eq("purchase_user"))
        .first_or_fail()
        .await?;
    create!(GroupPermission {
        group_id: users.id,
        permission: Permission::PurchaseOrdersApprove.name(),
    })
    .await?;
    update!(users {
        po_approval_limit: Some(decimal(limit))
    })
    .await?;
    Ok(())
}

/// Alpha's POs in each approval state, all created by dana: the first two stay drafts, then one
/// waits for approval (with the eligible approvers' notifications), one is approved by ana, one
/// was refused by ana back to draft with its reason (and dana's notification), and one is
/// cancelled. The rows are written directly, without history, like the rest of the seed; who
/// may approve and why come from `approvals`.
async fn approval_states(alpha: &Company, ana: &User, dana: &User, orders: &[PurchaseOrder]) -> laravel::Result<()> {
    let [_, _, waiting, approved, refused, cancelled] = orders else {
        return Ok(());
    };
    let now = laravel::now().timestamp();
    let approval = async |order: &PurchaseOrder, state: ApprovalState, note: Option<&str>| {
        let amount = order.amount().await?;
        let reasons = approvals::reasons(dana, alpha, order, &amount, None).await?;
        let decided = state != ApprovalState::Open;
        create!(Approval {
            company_id: alpha.id,
            record_type: RecordType::PurchaseOrder,
            record_id: order.id,
            reasons: Json(reasons),
            amount: amount,
            requested_by: Some(dana.id),
            requested_at: now,
            request_note: (state == ApprovalState::Open)
                .then_some("Prices go up next month; ordering now saves about 8%."),
            state: state,
            decided_by: decided.then_some(ana.id),
            decided_at: decided.then_some(now),
            decision_note: note,
        })
        .await
    };

    let request = approval(waiting, ApprovalState::Open, None).await?;
    let mut order = waiting.clone();
    update!(order {
        state: PoState::ToApprove,
        approval_id: Some(request.id),
    })
    .await?;
    let target = Target::PurchaseOrder(order.clone());
    for approver in approvals::eligible_approvers(alpha, &order, &request.amount, Some(dana.id)).await? {
        notifications::send(
            Some(dana),
            approver.id,
            alpha,
            NotificationKind::ApprovalRequested,
            &target,
            NotificationData {
                number: Some(order.number.clone()),
                amount: Some(request.amount.with_scale(2).to_string()),
                ..NotificationData::default()
            },
        )
        .await?;
    }

    let decision = approval(approved, ApprovalState::Approved, None).await?;
    let mut order = approved.clone();
    update!(order {
        state: PoState::Approved,
        approval_id: Some(decision.id),
        approved_at: Some(now),
    })
    .await?;

    let reason = "Price too high: ask for last quarter's price first.";
    let decision = approval(refused, ApprovalState::Refused, Some(reason)).await?;
    let mut order = refused.clone();
    update!(order {
        approval_id: Some(decision.id)
    })
    .await?;
    notifications::send(
        Some(ana),
        dana.id,
        alpha,
        NotificationKind::ApprovalDecided,
        &Target::PurchaseOrder(order.clone()),
        NotificationData {
            number: Some(order.number.clone()),
            reason: Some(reason.to_owned()),
            decision: Some(ApprovalState::Refused.key().to_owned()),
            ..NotificationData::default()
        },
    )
    .await?;

    let mut order = cancelled.clone();
    update!(order {
        state: PoState::Cancelled,
        cancelled_by: Some(dana.id),
        cancelled_at: Some(now),
        cancel_reason: Some("Ordered from another supplier."),
    })
    .await?;
    Ok(())
}

/// Receiving through the engine (Sprint 15): Alpha's 2% over-receipt tolerance, then four
/// approved Alpha POs by dana, received by ana: one partially received in two receipts, one
/// received, one closed with No backorder and one late with nothing received; and one Beta PO by
/// ben with one receipt. Their lines are products the company already stocks and keeps no reorder
/// level for, so the stock examples stay as they were. The engine writes their `po.received` and
/// `po.closed` entries (the PO's own changes stay unlogged in the seed), and the receipts and
/// moves name the receiver.
async fn receiving_examples(
    alpha: &Company,
    beta: &Company,
    (ana, dana): (&User, &User),
    (ben, admin): (&User, &User),
) -> laravel::Result<()> {
    use laravel::prelude::{Dates, ToSpan};

    let mut tolerant = alpha.clone();
    update!(tolerant {
        receipt_tolerance: decimal("2")
    })
    .await?;
    let today = numbering::company_today(alpha);

    let [partial, received, closed, mut late] =
        <[PurchaseOrder; 4]>::try_from(approved_purchase_orders(alpha, (dana, ana), &[2, 2, 2, 2]).await?)
            .map_err(|_| laravel::Error::msg("Alpha's receiving examples need four approved purchase orders."))?;
    audit::act_as(ana);
    receive_lines(alpha, &partial, |line, index| {
        (index == 0).then(|| half(&line.quantity))
    })
    .await?;
    receive_lines(alpha, &partial, |line, index| {
        (index == 0)
            .then(|| quarter(&line.quantity))
            .or_else(|| Some(line.quantity.clone()))
    })
    .await?;
    receive_lines(alpha, &received, |line, _| Some(line.quantity.clone())).await?;
    receive_lines(alpha, &closed, |line, index| {
        (index == 0)
            .then(|| half(&line.quantity))
            .or_else(|| Some(line.quantity.clone()))
    })
    .await?;
    crate::receiving::close_backorder(alpha, closed.id).await?;
    update!(late {
        expected_date: Some(today.minus(3_i64.days()))
    })
    .await?;

    for order in approved_purchase_orders(beta, (ben, admin), &[2]).await? {
        audit::act_as(ben);
        receive_lines(beta, &order, |line, index| (index == 0).then(|| line.quantity.clone())).await?;
    }
    audit::act_as_system();
    Ok(())
}

/// Half a quantity, in whole units (at least 1).
fn half(quantity: &Decimal) -> Decimal {
    let half = (quantity / &Decimal::from(2)).with_scale(0);
    if half.is_zero() { Decimal::from(1) } else { half }
}

/// A quarter of a quantity, in whole units (at least 1).
fn quarter(quantity: &Decimal) -> Decimal {
    let quarter = (quantity / &Decimal::from(4)).with_scale(0);
    if quarter.is_zero() { Decimal::from(1) } else { quarter }
}

/// Receives `quantity(line, index)` of each of the PO's lines (None skips it) into the company's
/// main location, through the receiving engine, as a freshly opened Receive page would.
async fn receive_lines(
    company: &Company,
    order: &PurchaseOrder,
    quantity: impl Fn(&PurchaseOrderLine, usize) -> Option<Decimal>,
) -> laravel::Result<()> {
    let lines = PurchaseOrderLine::query()
        .filter(PurchaseOrderLine::purchase_order_id.eq(order.id))
        .order_by(PurchaseOrderLine::position)
        .get()
        .await?;
    let input = crate::receiving::ReceiveInput {
        location_id: Location::main_of(company.id).await?.id,
        supplier_reference: Some(format!("DR-{}", 7700 + order.id)),
        notes: None,
        lines: lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| Some((line.id, quantity(line, index)?)))
            .collect(),
    };
    let seen = lines
        .iter()
        .map(|line| (line.id, line.received_quantity.clone()))
        .collect();
    crate::receiving::receive_from_page(company, order.id, input, &seen).await?;
    Ok(())
}

/// Approved purchase orders in the company by `buyer`, approved by `approver` (with an Approved
/// approval row, as Sprint 14's seeded approved PO has), one per entry of `sizes` with that many
/// lines, each from another supplier with prices in the company's currency, for products the
/// company stocks without a reorder level. Fails when too few suppliers qualify, so a broken seed
/// shows.
async fn approved_purchase_orders(
    company: &Company,
    (buyer, approver): (&User, &User),
    sizes: &[usize],
) -> laravel::Result<Vec<PurchaseOrder>> {
    let suppliers: Vec<Partner> = Partner::query()
        .filter(Partner::is_supplier.eq(true) & Partner::active.eq(true) & !Partner::hidden_in(company.id))
        .order_by(Partner::id.desc())
        .get()
        .await?;
    let on_hand: Vec<i64> = StockLevel::query()
        .filter(StockLevel::company_id.eq(company.id) & StockLevel::quantity.gt(Decimal::default()))
        .pluck(StockLevel::product_id)
        .await?;
    let stocked: Vec<i64> = CompanyProduct::query()
        .filter(
            CompanyProduct::company_id.eq(company.id)
                & CompanyProduct::reorder_level.is_null()
                & CompanyProduct::product_id.is_in(on_hand),
        )
        .pluck(CompanyProduct::product_id)
        .await?;
    let mut orders = Vec::with_capacity(sizes.len());
    for supplier in &suppliers {
        let Some(&size) = sizes.get(orders.len()) else {
            break;
        };
        let priced: Vec<i64> = SupplierPrice::query()
            .filter(SupplierPrice::supplier_id.eq(supplier.id) & SupplierPrice::currency.eq(company.currency.clone()))
            .pluck(SupplierPrice::product_id)
            .await?;
        let products = Product::query()
            .filter(
                Product::id.is_in(priced)
                    & Product::id.is_in(stocked.clone())
                    & Product::product_type.eq(ProductType::Stocked)
                    & Product::active.eq(true)
                    & !Product::hidden_in(company.id),
            )
            .order_by(Product::id)
            .limit(size as u64)
            .get()
            .await?;
        if products.len() < size {
            continue;
        }
        let made = orders.len();
        let quantity = |position: usize| Decimal::from(8 * (position + 1) + made * 4);
        let mut order = seed_order(company, buyer, supplier, &products, quantity, PoState::Approved, None).await?;

        let amount = order.amount().await?;
        let reasons = approvals::reasons(buyer, company, &order, &amount, None).await?;
        let now = laravel::now().timestamp();
        let decision = create!(Approval {
            company_id: company.id,
            record_type: RecordType::PurchaseOrder,
            record_id: order.id,
            reasons: Json(reasons),
            amount: amount,
            requested_by: Some(buyer.id),
            requested_at: now,
            state: ApprovalState::Approved,
            decided_by: Some(approver.id),
            decided_at: Some(now),
        })
        .await?;
        update!(order {
            approval_id: Some(decision.id)
        })
        .await?;
        orders.push(order);
    }
    if orders.len() < sizes.len() {
        return Err(laravel::Error::msg(format!(
            "{} has suppliers for {} of the {} approved purchase orders to seed.",
            company.name,
            orders.len(),
            sizes.len()
        )));
    }
    Ok(orders)
}

/// One seeded purchase order from `supplier` for `products`, filled in as new lines would be
/// (`purchasing::line_defaults`), `quantity(position)` of each, with the expected date from their
/// lead times; created by `buyer` in `state` (an approved one also gets `approved_at`).
async fn seed_order(
    company: &Company,
    buyer: &User,
    supplier: &Partner,
    products: &[Product],
    quantity: impl Fn(usize) -> Decimal,
    state: PoState,
    notes: Option<&str>,
) -> laravel::Result<PurchaseOrder> {
    let mut lines = Vec::with_capacity(products.len());
    for (position, product) in products.iter().enumerate() {
        let defaults = purchasing::line_defaults(company, supplier.id, product).await?;
        let unit = Unit::find_or_fail(defaults.unit_id).await?;
        let unit_price = defaults.unit_price.clone().unwrap_or_else(|| decimal("100"));
        lines.push((product, defaults, unit, quantity(position), unit_price));
    }
    let totals = purchasing::totals(lines.iter().map(|(_, _, _, quantity, price)| (quantity, price)));
    let product_ids: Vec<i64> = products.iter().map(|product| product.id).collect();
    let expected_date = purchasing::expected_date(company, supplier.id, &product_ids).await?;
    let approved_at = (state == PoState::Approved).then(|| laravel::now().timestamp());

    audit::transaction(async || {
        let number = numbering::next(company, PurchaseOrder::NUMBER_CODE).await?;
        let order = create!(PurchaseOrder {
            company_id: company.id,
            number: number,
            supplier_id: supplier.id,
            state: state,
            expected_date: expected_date,
            notes: notes,
            untaxed_total: totals.untaxed_total.clone(),
            total: totals.total.clone(),
            created_by: Some(buyer.id),
            approved_at: approved_at,
        })
        .await?;
        for (position, ((product, defaults, unit, quantity, unit_price), line_total)) in
            lines.iter().zip(&totals.lines).enumerate()
        {
            create!(PurchaseOrderLine {
                company_id: company.id,
                purchase_order_id: order.id,
                position: position as i32,
                product_id: product.id,
                unit_category_id: product.unit_category_id,
                description: product.name.clone(),
                supplier_code: defaults.supplier_code.clone(),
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

/// A few notes on Alpha's products, one mentioning ana (with her unread notification), so the
/// timeline and the bell have something to show.
async fn notes(alpha: &Company, ana: &User, carl: &User, dana: &User) -> laravel::Result<()> {
    let named = async |name: &str| -> laravel::Result<Target> {
        Ok(Target::Product(
            Product::query().filter(Product::name.eq(name)).first_or_fail().await?,
        ))
    };
    let bolt = named("Hex bolt M8").await?;
    let nut = named("Hex nut M8").await?;

    notes::post(
        dana,
        alpha,
        &bolt,
        "Counted the shelf this morning: two boxes are short.\nCan you check the last delivery?",
        &[ana.id],
    )
    .await?;
    notes::post(
        carl,
        alpha,
        &bolt,
        "A customer asked for these in stainless steel.",
        &[],
    )
    .await?;
    notes::post(
        ana,
        alpha,
        &nut,
        "Keep these next to the M8 bolts; they sell together.",
        &[],
    )
    .await?;
    Ok(())
}
