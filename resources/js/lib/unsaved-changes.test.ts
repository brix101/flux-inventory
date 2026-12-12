import { describe, expect, it } from 'vite-plus/test';

import {
    answeringGuard,
    cameBackExpired,
    homeEntry,
    isLeavingVisit,
    isLogoutVisit,
    landsOn,
    offersSave,
    reissue,
    shouldLeave,
    stepTo,
    type Guard,
    type VisitShape,
} from './unsaved-changes';

function visit(changes: Partial<VisitShape> = {}): VisitShape {
    return {
        id: 'visit-1',
        url: new URL('http://localhost/ALP/products?page=2'),
        method: 'get',
        prefetch: false,
        async: false,
        only: [],
        except: [],
        reset: [],
        completed: false,
        cancelled: false,
        interrupted: false,
        ...changes,
    };
}

describe('isLeavingVisit', () => {
    it('holds a plain GET to another page', () => {
        expect(isLeavingVisit(visit())).toBe(true);
    });

    it('lets saves and other posts through', () => {
        for (const method of ['post', 'put', 'patch', 'delete']) {
            expect(isLeavingVisit(visit({ method }))).toBe(false);
        }
    });

    it('lets partial reloads through: deferred props, the arrows neighbours, a reset', () => {
        expect(isLeavingVisit(visit({ only: ['neighbours'] }))).toBe(false);
        expect(isLeavingVisit(visit({ except: ['history'] }))).toBe(false);
        expect(isLeavingVisit(visit({ reset: ['lines'] }))).toBe(false);
    });

    it('holds Log out, and no other post', () => {
        expect(isLeavingVisit(visit({ method: 'post', url: new URL('http://localhost/logout') }))).toBe(true);
        expect(isLeavingVisit(visit({ method: 'post', url: new URL('http://localhost/ALP/notes') }))).toBe(false);
        expect(isLeavingVisit(visit({ method: 'post', url: new URL('http://localhost/ALP/logout') }))).toBe(false);
    });

    it('lets prefetches and async side requests through', () => {
        expect(isLeavingVisit(visit({ prefetch: true }))).toBe(false);
        expect(isLeavingVisit(visit({ async: true }))).toBe(false);
    });
});

describe('reissue', () => {
    it('sends the same URL with every option, without the old visit bookkeeping', () => {
        const held = {
            ...visit({ cancelled: true }),
            preserveScroll: true,
            replace: false,
            headers: { 'X-Test': '1' },
            data: {},
        };

        const { href, options } = reissue(held);

        expect(href).toBe('http://localhost/ALP/products?page=2');
        expect(options).toEqual({
            method: 'get',
            prefetch: false,
            async: false,
            only: [],
            except: [],
            reset: [],
            preserveScroll: true,
            replace: false,
            headers: { 'X-Test': '1' },
            data: {},
        });
        expect(options).not.toHaveProperty('id');
        expect(options).not.toHaveProperty('url');
        expect(options).not.toHaveProperty('cancelled');
    });
});

describe('answeringGuard', () => {
    const plain: Guard = {};
    const saving: Guard = { save: async () => true };

    it('is null when nothing is unsaved', () => {
        expect(answeringGuard([])).toBeNull();
    });

    it('prefers the guard that can save, whatever the order', () => {
        expect(answeringGuard([plain, saving])).toBe(saving);
        expect(answeringGuard([saving, plain])).toBe(saving);
    });

    it('falls back to a guard without a Save', () => {
        expect(answeringGuard([plain])).toBe(plain);
    });
});

describe('stepTo', () => {
    it('steps back or forward to the wanted entry', () => {
        expect(stepTo(3, 4)).toBe(-1);
        expect(stepTo(1, 4)).toBe(-3);
        expect(stepTo(5, 4)).toBe(1);
    });

    it('is null when the entry is gone or already current', () => {
        expect(stepTo(null, 4)).toBeNull();
        expect(stepTo(4, 4)).toBeNull();
    });
});

describe('isLogoutVisit', () => {
    it('is the post to /logout only', () => {
        expect(isLogoutVisit({ method: 'post', url: new URL('http://localhost/logout') })).toBe(true);
        expect(isLogoutVisit({ method: 'get', url: new URL('http://localhost/logout') })).toBe(false);
        expect(isLogoutVisit({ method: 'delete', url: new URL('http://localhost/logout') })).toBe(false);
        expect(isLogoutVisit({ method: 'post', url: new URL('http://localhost/logout/other') })).toBe(false);
    });
});

describe('shouldLeave', () => {
    const saving = (result: boolean) => async () => result;

    it('keeps the page on Stay, without saving', async () => {
        let called = false;
        const save = async () => {
            called = true;
            return true;
        };
        expect(await shouldLeave('stay', save)).toBe(false);
        expect(called).toBe(false);
    });

    it('leaves on Discard, without saving', async () => {
        let called = false;
        const save = async () => {
            called = true;
            return true;
        };
        expect(await shouldLeave('discard', save)).toBe(true);
        expect(await shouldLeave('discard')).toBe(true);
        expect(called).toBe(false);
    });

    it('leaves on Save only once it saved', async () => {
        expect(await shouldLeave('save', saving(true))).toBe(true);
        expect(await shouldLeave('save', saving(false))).toBe(false);
    });

    it('stays on Save when there is no Save to run', async () => {
        expect(await shouldLeave('save')).toBe(false);
    });
});

describe('offersSave', () => {
    it('offers Save when the page has one and can run it now', () => {
        expect(offersSave({ save: async () => true })).toBe(true);
        expect(offersSave({ save: async () => true, canSaveNow: () => true })).toBe(true);
    });

    it('offers none while another step runs, or without a Save', () => {
        expect(offersSave({ save: async () => true, canSaveNow: () => false })).toBe(false);
        expect(offersSave({})).toBe(false);
        expect(offersSave({ canSaveNow: () => true })).toBe(false);
    });
});

describe('cameBackExpired', () => {
    it('is the page sent back with the expired-session notice', () => {
        expect(cameBackExpired({ status: 'This page expired. Please try again.' })).toBe(true);
    });

    it('is not a page without a notice', () => {
        expect(cameBackExpired({})).toBe(false);
        expect(cameBackExpired({ status: null })).toBe(false);
        expect(cameBackExpired({ status: '' })).toBe(false);
    });
});

describe('landsOn', () => {
    it('matches the step on the entry it aims at', () => {
        expect(landsOn({ key: 'a', undo: true }, 'a')).toBe(true);
        expect(landsOn({ key: 'a', undo: false }, 'a')).toBe(true);
    });

    it('is not a match on another entry, without a step or without an entry', () => {
        expect(landsOn({ key: 'a', undo: true }, 'b')).toBe(false);
        expect(landsOn(null, 'a')).toBe(false);
        expect(landsOn({ key: 'a', undo: true }, null)).toBe(false);
    });
});

describe('homeEntry', () => {
    it('is the entry just left when no undo is on its way', () => {
        expect(homeEntry(null, 'left')).toBe('left');
        expect(homeEntry(null, null)).toBeNull();
    });

    it('is the undo target when a second Back came first', () => {
        expect(homeEntry({ key: 'page', undo: true }, 'left')).toBe('page');
    });

    it('ignores a traversal after Save or Discard: that is not the page', () => {
        expect(homeEntry({ key: 'wanted', undo: false }, 'left')).toBe('left');
    });
});
