import { describe, expect, it } from 'vite-plus/test';

import type { DocumentNumbering } from '../types/settings';
import {
    changedDocumentRows,
    documentRows,
    keepRowEdits,
    nextNumberGoesBack,
    prefixClash,
    rowPreview,
    type DocumentRows,
} from './document-numbers';

const TODAY = '2026-06-01';

const numbering = (code: string, label: string, nextNumber = 1): DocumentNumbering => ({
    code,
    label,
    prefix: `${code}{yy}`,
    padding: 5,
    nextNumber,
    next: `${code}26${String(nextNumber).padStart(5, '0')}`,
});

const NUMBERINGS = [
    numbering('PO', 'Purchase orders', 12),
    numbering('REQ', 'Requisitions'),
    numbering('QT', 'Quotations'),
];

describe('documentRows', () => {
    it('keys the rows by code, numbers as text', () => {
        expect(documentRows(NUMBERINGS.slice(0, 1))).toEqual({
            PO: { prefix: 'PO{yy}', padding: '5', next_number: '12' },
        });
    });
});

describe('changedDocumentRows', () => {
    const baseline = documentRows(NUMBERINGS);

    it('is null when nothing changed', () => {
        expect(changedDocumentRows(baseline, baseline)).toBeNull();
    });

    it('sends only changed rows with only their changed fields', () => {
        const rows: DocumentRows = {
            ...baseline,
            PO: { ...baseline.PO, prefix: 'PO/{yy}/', padding: '4' },
            QT: { ...baseline.QT, next_number: '40' },
        };
        expect(changedDocumentRows(rows, baseline)).toEqual({
            PO: { prefix: 'PO/{yy}/', padding: 4 },
            QT: { next_number: 40 },
        });
    });

    it('sends odd input as typed and an emptied next number as null', () => {
        const rows: DocumentRows = {
            ...baseline,
            PO: { ...baseline.PO, padding: '4.5', next_number: '  ' },
        };
        expect(changedDocumentRows(rows, baseline)).toEqual({ PO: { padding: '4.5', next_number: null } });
    });

    it('never sends a code the baseline lacks', () => {
        const rows: DocumentRows = { ...baseline, XYZ: { prefix: 'X-', padding: '5', next_number: '1' } };
        expect(changedDocumentRows(rows, baseline)).toBeNull();
    });
});

describe('keepRowEdits', () => {
    it('takes the server values for untouched fields and keeps edits made during the save', () => {
        const sent: DocumentRows = {
            PO: { prefix: 'PO/{yy}/', padding: '5', next_number: '12' },
            REQ: { prefix: 'REQ{yy}', padding: '5', next_number: '1' },
        };
        const current: DocumentRows = {
            PO: sent.PO,
            REQ: { ...sent.REQ, padding: '6' },
        };
        const latest: DocumentRows = {
            PO: { prefix: 'PO/{yy}/', padding: '5', next_number: '1' },
            REQ: { prefix: 'REQ{yy}', padding: '5', next_number: '3' },
        };
        expect(keepRowEdits(current, sent, latest)).toEqual({
            PO: { prefix: 'PO/{yy}/', padding: '5', next_number: '1' },
            REQ: { prefix: 'REQ{yy}', padding: '6', next_number: '3' },
        });
    });
});

describe('prefixClash', () => {
    const baseline = documentRows(NUMBERINGS);

    it('names the first type a changed prefix could read like', () => {
        const rows = { ...baseline, REQ: { ...baseline.REQ, prefix: 'PO{yy}' } };
        expect(prefixClash('REQ', rows, baseline, NUMBERINGS, TODAY)).toBe('Already used by Purchase orders.');
    });

    it('counts a prefix followed only by digits, either way round, ignoring case', () => {
        const rows = {
            ...baseline,
            PO: { ...baseline.PO, prefix: 'X-' },
            QT: { ...baseline.QT, prefix: 'X-{yy}' },
        };
        expect(prefixClash('QT', rows, baseline, NUMBERINGS, TODAY)).toBe('Already used by Purchase orders.');
        expect(prefixClash('PO', rows, baseline, NUMBERINGS, TODAY)).toBe('Already used by Quotations.');
    });

    it('checks against what the other rows hold now', () => {
        const rows = {
            ...baseline,
            PO: { ...baseline.PO, prefix: 'P-' },
            REQ: { ...baseline.REQ, prefix: 'PO{yy}' },
        };
        expect(prefixClash('REQ', rows, baseline, NUMBERINGS, TODAY)).toBeNull();
    });

    it('says nothing for an unchanged or refused prefix, or one that only shares a start', () => {
        expect(prefixClash('PO', baseline, baseline, NUMBERINGS, TODAY)).toBeNull();
        const refused = { ...baseline, REQ: { ...baseline.REQ, prefix: 'po{yy}' } };
        expect(prefixClash('REQ', refused, baseline, NUMBERINGS, TODAY)).toBeNull();
        const apart = { ...baseline, REQ: { ...baseline.REQ, prefix: 'PO-{yy}' } };
        expect(prefixClash('REQ', apart, baseline, NUMBERINGS, TODAY)).toBeNull();
    });
});

describe('nextNumberGoesBack', () => {
    const po = NUMBERINGS[0];
    const row = (next_number: string, prefix = 'PO{yy}', padding = '5') => ({ prefix, padding, next_number });

    it('refuses a number below the saved one for the same prefix, in the server words', () => {
        expect(nextNumberGoesBack(row('5'), po, TODAY)).toBe('PO2600011 may already be used. Pick 12 or more.');
        expect(nextNumberGoesBack(row('5', 'PO{yy}', '3'), po, TODAY)).toBe(
            'PO26011 may already be used. Pick 12 or more.',
        );
    });

    it('allows the saved number or more, and another prefix it can not check', () => {
        expect(nextNumberGoesBack(row('12'), po, TODAY)).toBeNull();
        expect(nextNumberGoesBack(row('500'), po, TODAY)).toBeNull();
        expect(nextNumberGoesBack(row('5', 'PO/{yy}/'), po, TODAY)).toBeNull();
    });

    it('leaves refused input to the field checks', () => {
        expect(nextNumberGoesBack(row('0'), po, TODAY)).toBeNull();
        expect(nextNumberGoesBack(row('5', 'po'), po, TODAY)).toBeNull();
        expect(nextNumberGoesBack(row('5', 'PO{yy}', '11'), po, TODAY)).toBeNull();
    });
});

describe('rowPreview', () => {
    const baseline = documentRows(NUMBERINGS);
    const preview = (rows: DocumentRows, code = 'REQ') => rowPreview(code, rows, baseline, NUMBERINGS, TODAY);

    it('shows the next number or the format of a new series', () => {
        expect(preview(baseline, 'PO')).toBe('Next: PO2600012');
        expect(preview({ ...baseline, REQ: { ...baseline.REQ, prefix: 'RQ/{yy}/' } })).toBe('Format: RQ/26/00001');
    });

    it('shows a dash while the prefix clashes with another type', () => {
        expect(preview({ ...baseline, REQ: { ...baseline.REQ, prefix: 'PO{yy}' } })).toBe('—');
    });

    it('shows a dash while the next number goes back', () => {
        expect(preview({ ...baseline, PO: { ...baseline.PO, next_number: '11' } }, 'PO')).toBe('—');
        expect(preview({ ...baseline, PO: { ...baseline.PO, next_number: '12' } }, 'PO')).toBe('Next: PO2600012');
    });
});
