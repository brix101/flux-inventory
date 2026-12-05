import { describe, expect, it } from 'vite-plus/test';

import { flashToasts } from './flash';

describe('flashToasts', () => {
    it('shows `toast` as a success and `error` as an error, both at once', () => {
        expect(flashToasts({ toast: 'Group saved.', error: 'Could not send.' })).toEqual([
            { kind: 'success', message: 'Group saved.' },
            { kind: 'error', message: 'Could not send.' },
        ]);
    });

    it('shows nothing for empty, missing or non-text flash data', () => {
        expect(flashToasts({})).toEqual([]);
        expect(flashToasts(undefined)).toEqual([]);
        expect(flashToasts({ toast: '', error: 42, other: 'x' })).toEqual([]);
    });
});
