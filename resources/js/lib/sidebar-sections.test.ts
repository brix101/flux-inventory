import { describe, expect, it } from 'vite-plus/test';

import { rememberSection, sectionStartsOpen, sectionStorageKey, storedSection } from './sidebar-sections';

describe('sectionStartsOpen', () => {
    it('opens every section by default', () => {
        expect(sectionStartsOpen(null, false)).toBe(true);
        expect(sectionStartsOpen(null, true)).toBe(true);
    });

    it('keeps a section the user closed closed', () => {
        expect(sectionStartsOpen('0', false)).toBe(false);
    });

    it('keeps a section the user opened open', () => {
        expect(sectionStartsOpen('1', false)).toBe(true);
    });

    it('always opens the section holding the current page', () => {
        expect(sectionStartsOpen('0', true)).toBe(true);
    });

    it('treats an unknown stored value as open', () => {
        expect(sectionStartsOpen('yes', false)).toBe(true);
    });
});

describe('sectionStorageKey', () => {
    it('is per app key', () => {
        expect(sectionStorageKey('inventory')).toBe('sidebar:open:inventory');
    });
});

describe('without a window', () => {
    it('reads nothing and writes nothing', () => {
        expect(storedSection('inventory')).toBeNull();
        expect(() => rememberSection('inventory', false)).not.toThrow();
    });
});
