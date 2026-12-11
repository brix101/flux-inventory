import { describe, expect, it } from 'vite-plus/test';

import { approvalError, approvalHeadline, approvalNoteLength, approvalReasonsLine, approversUrl } from './approvals';
import type { Approval } from '@/types/purchasing';

const overLimit = { code: 'over_limit', text: 'Over your limit of 50,000.00' };
const own = { code: 'own_document', text: 'Your own purchase order' };

function approval(changes: Partial<Approval> = {}): Approval {
    return {
        id: 3,
        state: 'open',
        reasons: [overLimit, own],
        amount: '75000.00',
        requestedBy: 'Dana Lim',
        requestedAt: '2026-12-11T08:00:00Z',
        requestNote: null,
        approver: null,
        decidedBy: null,
        decidedAt: null,
        decisionNote: null,
        ...changes,
    };
}

describe('approvalReasonsLine', () => {
    it('joins the reasons as the server worded them', () => {
        expect(
            approvalReasonsLine(
                approval({
                    reasons: [
                        { code: 'over_limit', text: 'Over Dana Lim’s limit' },
                        { code: 'own_document', text: 'Dana Lim’s own purchase order' },
                    ],
                }),
            ),
        ).toBe('Over Dana Lim’s limit · Dana Lim’s own purchase order');
        expect(approvalReasonsLine(approval({ reasons: [] }))).toBe('');
    });
});

describe('approvalHeadline', () => {
    it('names the step and who took it', () => {
        expect(approvalHeadline(null, false)).toBeNull();
        expect(approvalHeadline(approval(), true)).toBe('Waiting for approval');
        expect(approvalHeadline(approval(), false)).toBe('Dana Lim asks for approval');
        expect(approvalHeadline(approval({ state: 'approved', decidedBy: 'Ben Cruz' }), false)).toBe(
            'Approved by Ben Cruz',
        );
        expect(approvalHeadline(approval({ state: 'refused', decidedBy: 'Ben Cruz' }), true)).toBe(
            'Refused by Ben Cruz',
        );
        expect(approvalHeadline(approval({ state: 'withdrawn' }), true)).toBeNull();
    });
});

describe('approval helpers', () => {
    it('counts characters after trimming, as the server does', () => {
        expect(approvalNoteLength('  Price too high  ')).toBe(14);
        expect(approvalNoteLength('👍')).toBe(1);
    });

    it('builds the approvers URL', () => {
        expect(approversUrl('alpha', 'purchase_order', 12)).toBe('/alpha/approvers?type=purchase_order&id=12');
    });

    it('explains outright refusals', () => {
        expect(approvalError(403)).toContain('Reload');
        expect(approvalError(0)).toContain('connection');
    });
});
