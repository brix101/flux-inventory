use laravel::db::AnyTransaction;

/// Automatic SKUs (Sprint 13): every company gives new products a SKU from a prefix pattern
/// (`P{yy}`) and a number of digits; there is no switch (decided 2026-12-10). Existing and
/// new companies start with `P{yy}` and 5 digits (the column defaults, written out so this
/// migration never changes; `numbering::DEFAULT_SKU_PREFIX` names it and a test keeps them equal),
/// so they all share the P series (`P2600001`) until an administrator changes a prefix.
///
/// The counters are shared: one row per filled-in prefix, stored lowercase like the SKU's unique
/// index compares, so two companies whose patterns fill in the same prefix count on together and
/// never clash.
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("companies", |table| {
            table.string("sku_prefix").length(20).default("P{yy}");
            table.small_integer("sku_padding").default(5);
        })
        .await?;

    // The same rules as `numbering::check_prefix_pattern`: capitals, digits, `- / . _` and the
    // placeholders, ending with a letter, one of `- / . _` or a placeholder, never a typed digit;
    // `{month}` only together with `{year}` or `{yy}`.
    for statement in [
        "alter table companies add constraint companies_sku_prefix_check \
         check (sku_prefix ~ '^([A-Z0-9/._-]|\\{year\\}|\\{yy\\}|\\{month\\})*([A-Z/._-]|\\{year\\}|\\{yy\\}|\\{month\\})$' \
                and (strpos(sku_prefix, '{month}') = 0 \
                     or strpos(sku_prefix, '{year}') > 0 or strpos(sku_prefix, '{yy}') > 0))",
        "alter table companies add constraint companies_sku_padding_check \
         check (sku_padding between 1 and 10)",
    ] {
        tx.query(statement).statement().await?;
    }

    tx.schema()
        .create("sku_sequences", |table| {
            table.id();
            table.string("prefix").length(32).unique();
            table.big_integer("next_number").default(1);
            table.timestamps();
        })
        .await?;

    for statement in [
        "alter table sku_sequences add constraint sku_sequences_prefix_check check (prefix = lower(prefix))",
        "alter table sku_sequences add constraint sku_sequences_next_number_check check (next_number >= 1)",
    ] {
        tx.query(statement).statement().await?;
    }

    Ok(())
}
