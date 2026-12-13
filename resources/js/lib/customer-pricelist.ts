import type { RecordOption } from '@/lib/record-search';
import type { ChosenPricelist } from '@/types/contacts';
import type { PricelistOption } from '@/types/pricelists';

/**
 * Why the customer's pricelist can't be picked again here ("Archived", "In USD"), or `null` when it
 * still can. Kept on the customer until someone changes it.
 */
export function unavailableReason(chosen: ChosenPricelist, companyCurrency: string): string | null {
    if (!chosen.active) return 'Archived';
    if (chosen.currency !== companyCurrency) return `In ${chosen.currency}`;
    return null;
}

/**
 * The picker's options: the pricelists the server offers, plus the customer's own when the server
 * leaves it out (archived since, or the user may not edit it), marked with why, so its name keeps
 * showing.
 */
export function pricelistPickerOptions(
    options: PricelistOption[],
    chosen: ChosenPricelist | null,
    companyCurrency: string,
): RecordOption[] {
    const offered: RecordOption[] = options.map((option) => ({ value: option.id, label: option.name }));
    if (!chosen || options.some((option) => option.id === chosen.id)) return offered;
    const reason = unavailableReason(chosen, companyCurrency);
    return [...offered, { value: chosen.id, label: chosen.name, ...(reason ? { description: reason } : {}) }];
}

/**
 * Why the customer's stored pricelist gives no prices here ("Wholesale is archived, so Beta's own
 * prices apply."), or `null` when it does. The price lookup skips an archived pricelist and one in
 * another currency.
 */
export function notAppliedNote(chosen: ChosenPricelist, companyName: string, companyCurrency: string): string | null {
    const reason = !chosen.active
        ? 'is archived'
        : chosen.currency !== companyCurrency
          ? `is in ${chosen.currency}`
          : null;
    return reason && `${chosen.name} ${reason}, so ${companyName}'s own prices apply.`;
}

/** The fields the company settings card shows for a contact with these roles. */
export function shownSettingsFields(roles: { isCustomer: boolean; isSupplier: boolean } | null): string[] {
    if (!roles) return [];
    return [
        ...(roles.isCustomer ? ['customer_payment_days', 'pricelist_id'] : []),
        ...(roles.isSupplier ? ['supplier_payment_days'] : []),
        'notes',
    ];
}

/**
 * The first error with no field on the card to sit next to (a refusal, or a field the card hides
 * now), for a toast; `null` when every error shows on its field.
 */
export function unshownError(errors: Record<string, string>, shown: string[]): string | null {
    const field = Object.keys(errors).find((key) => !shown.includes(key));
    return field === undefined ? null : errors[field];
}

/**
 * The settings form after a contact save that took the customer role away: the card hides the
 * pricelist, so an edit to it is dropped (the server would refuse it on every later save, with no
 * field to show it on) and the server's value comes back.
 */
export function withoutHiddenPricelist<T extends { pricelist_id: number | null }>(
    data: T,
    latest: T,
    isCustomer: boolean,
): T {
    return isCustomer || data.pricelist_id === latest.pricelist_id
        ? data
        : { ...data, pricelist_id: latest.pricelist_id };
}
