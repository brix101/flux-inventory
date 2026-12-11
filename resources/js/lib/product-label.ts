import type { RecordOption } from '@/lib/record-search';

/**
 * A product named Odoo style: `[P2600012] Hex bolt M8`, or the name alone without a SKU. The PO
 * page's saved lines get the same label from the server (`product_label` in `purchase_orders.rs`).
 */
export function productLabel(name: string, sku?: string | null): string {
    const code = sku?.trim();
    return code ? `[${code}] ${name}` : name;
}

/** A product search result (`label` the name, `description` the SKU) as one `[SKU] Name` line. */
export function productOption(option: RecordOption): RecordOption {
    return { value: option.value, label: productLabel(option.label, option.description) };
}
