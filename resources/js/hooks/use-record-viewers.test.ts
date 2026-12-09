import { describe, expect, it } from 'vite-plus/test';

import { recordViewersUrl } from './use-record-viewers';

describe('recordViewersUrl', () => {
    it('names the record by type and id in the company', () => {
        expect(recordViewersUrl('alpha', 'product', 12)).toBe('/alpha/record-viewers?type=product&id=12');
        expect(recordViewersUrl('beta', 'partner', 7)).toBe('/beta/record-viewers?type=partner&id=7');
    });
});
