import { describe, expect, it } from 'vite-plus/test';

import { answeringGuard, isLeavingVisit, reissue, stepTo, type Guard, type VisitShape } from './unsaved-changes';

function visit(changes: Partial<VisitShape> = {}): VisitShape {
    return {
        id: 'visit-7',
        url: new URL('http://localhost/ALP/products/12/edit'),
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

describe('isLeavingVisit edges', () => {
    it('treats empty only, except and reset as a full visit', () => {
        expect(isLeavingVisit(visit({ only: [], except: [], reset: [] }))).toBe(true);
    });

    it('lets every write through, whatever its other options', () => {
        for (const method of ['post', 'put', 'patch', 'delete']) {
            expect(isLeavingVisit(visit({ method }))).toBe(false);
            expect(isLeavingVisit(visit({ method, only: ['notes'] }))).toBe(false);
            expect(isLeavingVisit(visit({ method, async: true }))).toBe(false);
        }
    });

    it('lets a partial reload through even when only one of the lists is set', () => {
        expect(isLeavingVisit(visit({ only: ['neighbours'], except: [], reset: [] }))).toBe(false);
        expect(isLeavingVisit(visit({ only: [], except: ['history'], reset: [] }))).toBe(false);
        expect(isLeavingVisit(visit({ only: [], except: [], reset: ['lines'] }))).toBe(false);
    });

    it('lets an async GET and a prefetch through even without a partial reload', () => {
        expect(isLeavingVisit(visit({ async: true, prefetch: true }))).toBe(false);
        expect(isLeavingVisit(visit({ async: true }))).toBe(false);
        expect(isLeavingVisit(visit({ prefetch: true }))).toBe(false);
    });

    it('holds a GET that keeps state or scroll: it still opens a page', () => {
        const kept = { ...visit(), preserveState: true, preserveScroll: true };
        expect(isLeavingVisit(kept)).toBe(true);
    });

    it('holds a GET to the same page or a hash on it: the page is fetched and swapped again', () => {
        expect(isLeavingVisit(visit({ url: new URL('http://localhost/ALP/products/12/edit') }))).toBe(true);
        expect(isLeavingVisit(visit({ url: new URL('http://localhost/ALP/products/12/edit#notes') }))).toBe(true);
    });

    it('ignores the visit bookkeeping', () => {
        expect(isLeavingVisit(visit({ cancelled: true, completed: true, interrupted: true }))).toBe(true);
    });
});

describe('reissue edges', () => {
    it('keeps the query string and the hash in the URL', () => {
        const { href } = reissue(visit({ url: new URL('http://localhost/ALP/products?search=bolt&page=2#top') }));
        expect(href).toBe('http://localhost/ALP/products?search=bolt&page=2#top');
    });

    it('keeps a hash-only URL as it is', () => {
        const { href } = reissue(visit({ url: new URL('http://localhost/ALP/products/12/edit#notes') }));
        expect(href).toBe('http://localhost/ALP/products/12/edit#notes');
    });

    it('passes a GET data object through untouched (Inertia already put it in the URL)', () => {
        const held = { ...visit(), data: { page: 2 } };
        expect(reissue(held).options.data).toEqual({ page: 2 });
    });

    it('keeps options Inertia may hold as functions or nulls', () => {
        const preserveState = () => true;
        const held = { ...visit(), preserveState, component: null, errorBag: '', fresh: false };
        const { options } = reissue(held);
        expect(options.preserveState).toBe(preserveState);
        expect(options).toHaveProperty('component', null);
        expect(options).toHaveProperty('errorBag', '');
    });

    it('drops every piece of bookkeeping, finished or not', () => {
        const { options } = reissue(visit({ completed: true, interrupted: true, cancelled: true }));
        for (const key of ['id', 'url', 'completed', 'cancelled', 'interrupted']) {
            expect(options).not.toHaveProperty(key);
        }
    });

    it('leaves the held visit as it was', () => {
        const held = { ...visit(), headers: { 'X-Test': '1' } };
        const before = { ...held };
        reissue(held);
        expect(held).toEqual(before);
        expect(held.id).toBe('visit-7');
    });

    it('sends again a visit that is still a leaving one', () => {
        const held = visit();
        const { href, options } = reissue(held);
        expect(isLeavingVisit({ ...held, ...options, url: new URL(href) })).toBe(true);
    });
});

describe('answeringGuard edges', () => {
    it('reads the live Set the hook keeps, in insertion order', () => {
        const first: Guard = {};
        const second: Guard = {};
        expect(answeringGuard(new Set([first, second]))).toBe(first);
    });

    it('takes the first of several guards that can save', () => {
        const a: Guard = { save: async () => true };
        const b: Guard = { save: async () => false };
        expect(answeringGuard([{}, a, b])).toBe(a);
    });

    it('finds a Save behind plain guards (the PO page registers both)', () => {
        const plain: Guard = {};
        const saving: Guard = { save: async () => true };
        expect(answeringGuard(new Set([plain, plain, saving]))).toBe(saving);
    });

    it('is null for an empty Set', () => {
        expect(answeringGuard(new Set<Guard>())).toBeNull();
    });

    it('reads a one-shot iterable once', () => {
        const saving: Guard = { save: async () => true };
        function* guards() {
            yield {} as Guard;
            yield saving;
        }
        expect(answeringGuard(guards())).toBe(saving);
    });
});

describe('stepTo edges', () => {
    it('is null when the wanted entry is gone, wherever the page is', () => {
        expect(stepTo(null, 0)).toBeNull();
        expect(stepTo(null, 50)).toBeNull();
    });

    it('is null at the first entry when it is already current', () => {
        expect(stepTo(0, 0)).toBeNull();
    });

    it('steps to the first entry from far away, and far forward', () => {
        expect(stepTo(0, 49)).toBe(-49);
        expect(stepTo(49, 0)).toBe(49);
    });

    it('never returns 0 (history.go(0) would reload the page)', () => {
        for (let index = 0; index < 5; index++) {
            expect(stepTo(index, index)).not.toBe(0);
        }
    });
});
