import { describe, expect, it } from 'vite-plus/test';

import type { RequisitionListFilters } from '@/types/requisitions';

import { clearedRequisitionFilters, REQUISITION_STATE_DOTS, requisitionListFiltered } from './requisition-list';

const none: RequisitionListFilters = {
    search: null,
    state: null,
    product: null,
    from: null,
    to: null,
    to_approve: null,
    waiting_for_me: null,
    sort: null,
    group_by: null,
    per_page: null,
};

describe('requisitionListFiltered', () => {
    it('is false with no filter, whatever the sort, Group by and page size', () => {
        expect(requisitionListFiltered(none)).toBe(false);
        expect(requisitionListFiltered({ ...none, sort: '-needed', group_by: 'state', per_page: 25 })).toBe(false);
        expect(requisitionListFiltered({ ...none, search: '' })).toBe(false);
    });

    it('is true with any filter or a search', () => {
        expect(requisitionListFiltered({ ...none, search: 'REQ26' })).toBe(true);
        expect(requisitionListFiltered({ ...none, state: 'approved' })).toBe(true);
        expect(requisitionListFiltered({ ...none, product: 7 })).toBe(true);
        expect(requisitionListFiltered({ ...none, from: '2026-12-01' })).toBe(true);
        expect(requisitionListFiltered({ ...none, to: '2026-12-31' })).toBe(true);
        expect(requisitionListFiltered({ ...none, to_approve: '1' })).toBe(true);
        expect(requisitionListFiltered({ ...none, waiting_for_me: '1' })).toBe(true);
    });
});

describe('clearedRequisitionFilters', () => {
    it('empties every filter and leaves the sort, Group by and page size alone', () => {
        const cleared = clearedRequisitionFilters();

        expect(cleared).toEqual({
            search: null,
            state: null,
            product: null,
            from: null,
            to: null,
            to_approve: null,
            waiting_for_me: null,
        });
        expect(Object.keys(cleared)).not.toContain('sort');
        expect(Object.keys(cleared)).not.toContain('group_by');
        expect(Object.keys(cleared)).not.toContain('per_page');
    });
});

describe('REQUISITION_STATE_DOTS', () => {
    it('gives every state a dot', () => {
        expect(Object.keys(REQUISITION_STATE_DOTS).sort()).toEqual([
            'approved',
            'cancelled',
            'draft',
            'ordered',
            'to_approve',
        ]);
    });
});
