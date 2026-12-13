import { describe, expect, it } from 'vite-plus/test';

import {
    notAppliedNote,
    pricelistPickerOptions,
    shownSettingsFields,
    unavailableReason,
    unshownError,
    withoutHiddenPricelist,
} from './customer-pricelist';

const wholesale = { id: 1, name: 'Wholesale', active: true, currency: 'PHP' };

describe('unavailableReason', () => {
    it('is null for an active pricelist in the company currency', () => {
        expect(unavailableReason(wholesale, 'PHP')).toBeNull();
    });

    it('names an archived pricelist first', () => {
        expect(unavailableReason({ ...wholesale, active: false, currency: 'USD' }, 'PHP')).toBe('Archived');
    });

    it('names another currency', () => {
        expect(unavailableReason({ ...wholesale, currency: 'USD' }, 'PHP')).toBe('In USD');
    });
});

describe('pricelistPickerOptions', () => {
    const offered = [
        { id: 1, name: 'Wholesale' },
        { id: 2, name: 'Retail' },
    ];

    it('keeps the server order and adds nothing when the chosen one is offered', () => {
        expect(pricelistPickerOptions(offered, wholesale, 'PHP')).toEqual([
            { value: 1, label: 'Wholesale' },
            { value: 2, label: 'Retail' },
        ]);
    });

    it('lists the offers alone without a chosen pricelist', () => {
        expect(pricelistPickerOptions(offered, null, 'PHP')).toHaveLength(2);
    });

    it('adds an archived chosen pricelist at the end, saying why', () => {
        const archived = { id: 9, name: 'Old deals', active: false, currency: 'PHP' };
        expect(pricelistPickerOptions(offered, archived, 'PHP').at(-1)).toEqual({
            value: 9,
            label: 'Old deals',
            description: 'Archived',
        });
    });

    it('adds a still-valid chosen pricelist without a reason for someone offered nothing', () => {
        expect(pricelistPickerOptions([], wholesale, 'PHP')).toEqual([{ value: 1, label: 'Wholesale' }]);
    });
});

describe('notAppliedNote', () => {
    it('is null while the pricelist applies', () => {
        expect(notAppliedNote(wholesale, 'Beta', 'PHP')).toBeNull();
    });

    it('says an archived pricelist leaves the company prices', () => {
        expect(notAppliedNote({ ...wholesale, active: false }, 'Beta', 'PHP')).toBe(
            "Wholesale is archived, so Beta's own prices apply.",
        );
    });

    it('says a pricelist in another currency leaves the company prices', () => {
        expect(notAppliedNote({ ...wholesale, currency: 'USD' }, 'Beta', 'PHP')).toBe(
            "Wholesale is in USD, so Beta's own prices apply.",
        );
    });
});

describe('shownSettingsFields', () => {
    it('shows the customer fields only on a customer', () => {
        expect(shownSettingsFields({ isCustomer: true, isSupplier: false })).toEqual([
            'customer_payment_days',
            'pricelist_id',
            'notes',
        ]);
        expect(shownSettingsFields({ isCustomer: false, isSupplier: true })).toEqual([
            'supplier_payment_days',
            'notes',
        ]);
    });

    it('shows nothing without a contact', () => {
        expect(shownSettingsFields(null)).toEqual([]);
    });
});

describe('unshownError', () => {
    const supplierOnly = shownSettingsFields({ isCustomer: false, isSupplier: true });

    it('is null when every error sits on a shown field', () => {
        expect(unshownError({ notes: 'Too long.' }, supplierOnly)).toBeNull();
    });

    it('gives a hidden pricelist error for a toast', () => {
        expect(
            unshownError(
                { notes: 'Too long.', pricelist_id: "Apex isn't a customer, so it has no pricelist." },
                supplierOnly,
            ),
        ).toBe("Apex isn't a customer, so it has no pricelist.");
    });

    it('gives a refusal with no field', () => {
        expect(unshownError({ message: 'This action is unauthorized.' }, supplierOnly)).toBe(
            'This action is unauthorized.',
        );
    });
});

describe('withoutHiddenPricelist', () => {
    const latest: { notes: string; pricelist_id: number | null } = { notes: 'Saved', pricelist_id: null };

    it('drops a pricelist edit once the contact is no customer', () => {
        expect(withoutHiddenPricelist({ notes: 'Typed', pricelist_id: 4 }, latest, false)).toEqual({
            notes: 'Typed',
            pricelist_id: null,
        });
    });

    it('keeps the edit on a customer', () => {
        const typed = { notes: 'Typed', pricelist_id: 4 };
        expect(withoutHiddenPricelist(typed, latest, true)).toBe(typed);
    });
});
