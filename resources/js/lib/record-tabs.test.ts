import { describe, expect, it } from 'vite-plus/test';

import { changedAmong, fieldsExcept, firstTabWithErrors, hasFieldErrors, shownTab } from './record-tabs';

const tabs = [
    { value: 'details', invalid: false },
    { value: 'settings', invalid: false },
];

describe('shownTab', () => {
    it('starts on the first tab', () => {
        expect(shownTab(tabs, null)).toBe('details');
    });

    it('keeps the chosen tab', () => {
        expect(shownTab(tabs, 'settings')).toBe('settings');
    });

    it('falls back to the first tab when the chosen one is gone', () => {
        expect(shownTab([{ value: 'details' }], 'settings')).toBe('details');
    });

    it('has nothing to show without tabs', () => {
        expect(shownTab([], 'settings')).toBeNull();
    });
});

describe('firstTabWithErrors', () => {
    it('is null when no part has errors', () => {
        expect(firstTabWithErrors(tabs)).toBeNull();
    });

    it('picks the first tab with errors in page order', () => {
        expect(
            firstTabWithErrors([
                { value: 'details', invalid: true },
                { value: 'settings', invalid: true },
            ]),
        ).toBe('details');
        expect(
            firstTabWithErrors([
                { value: 'details', invalid: false },
                { value: 'settings', invalid: true },
            ]),
        ).toBe('settings');
    });
});

describe('hasFieldErrors', () => {
    const fields = ['name', 'notes'];

    it('counts errors on the given fields', () => {
        expect(hasFieldErrors({ notes: 'Too long.' }, fields)).toBe(true);
    });

    it('ignores errors on other fields and those with no field', () => {
        expect(hasFieldErrors({ sku: 'Taken.' }, fields)).toBe(false);
        expect(hasFieldErrors({ settings: 'This action is unauthorized.' }, fields)).toBe(false);
    });

    it('ignores empty messages', () => {
        expect(hasFieldErrors({ name: '' }, fields)).toBe(false);
        expect(hasFieldErrors({}, fields)).toBe(false);
    });
});

describe('changedAmong', () => {
    const baseline = { name: 'Bolt', type: 'stocked', notes: '' };

    it('is true when one of the fields changed', () => {
        expect(changedAmong({ ...baseline, type: 'service' }, baseline, ['type', 'notes'])).toBe(true);
    });

    it('ignores changes to other fields', () => {
        expect(changedAmong({ ...baseline, name: 'Nut' }, baseline, ['type', 'notes'])).toBe(false);
    });
});

describe('fieldsExcept', () => {
    it('leaves out the fields shown above the tabs', () => {
        expect(fieldsExcept({ sku: '', name: '', type: '', notes: '' }, ['sku', 'name'])).toEqual(['type', 'notes']);
    });
});
