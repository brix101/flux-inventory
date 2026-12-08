import { describe, expect, it } from 'vite-plus/test';

import { hasQueryFlag, withoutQueryParam } from './query-flag';

describe('hasQueryFlag', () => {
    it('is true only when the parameter is 1', () => {
        expect(hasQueryFlag('/alpha/settings/users?invite=1', 'invite')).toBe(true);
        expect(hasQueryFlag('/alpha/settings/users?search=ana&invite=1', 'invite')).toBe(true);
        expect(hasQueryFlag('/alpha/settings/users?invite=0', 'invite')).toBe(false);
        expect(hasQueryFlag('/alpha/settings/users', 'invite')).toBe(false);
        expect(hasQueryFlag('/alpha/settings/users#invite=1', 'invite')).toBe(false);
    });
});

describe('withoutQueryParam', () => {
    it('drops only the named parameter', () => {
        expect(withoutQueryParam('/alpha/settings/users?invite=1', 'invite')).toBe('/alpha/settings/users');
        expect(withoutQueryParam('/alpha/settings/users?search=ana&invite=1&page=2', 'invite')).toBe(
            '/alpha/settings/users?search=ana&page=2',
        );
        expect(withoutQueryParam('/alpha/settings/users?invite=1#top', 'invite')).toBe('/alpha/settings/users#top');
        expect(withoutQueryParam('/alpha/settings/users', 'invite')).toBe('/alpha/settings/users');
    });
});

describe('hasQueryFlag edge cases (tester)', () => {
    it('reads the flag among other parameters, before a hash, and percent-encoded', () => {
        expect(hasQueryFlag('/alpha/settings/users?invite=1#top', 'invite')).toBe(true);
        expect(hasQueryFlag('/alpha/settings/users?page=2&invite=1&sort=name', 'invite')).toBe(true);
        expect(hasQueryFlag('/alpha/settings/users?%69nvite=%31', 'invite')).toBe(true);
        expect(hasQueryFlag('http://localhost:8000/alpha/settings/users?invite=1', 'invite')).toBe(true);
    });

    it('is false for other values, other names and a bare key', () => {
        for (const query of ['invite', 'invite=', 'invite=true', 'invite=01', 'invite=1%20', 'INVITE=1', 'inviter=1']) {
            expect(hasQueryFlag(`/alpha/settings/users?${query}`, 'invite')).toBe(false);
        }
        expect(hasQueryFlag('/alpha/settings/users#x?invite=1', 'invite')).toBe(false);
        expect(hasQueryFlag('', 'invite')).toBe(false);
    });

    it('reads the first of a repeated parameter', () => {
        expect(hasQueryFlag('/u?invite=1&invite=0', 'invite')).toBe(true);
        expect(hasQueryFlag('/u?invite=0&invite=1', 'invite')).toBe(false);
    });
});

describe('withoutQueryParam edge cases (tester)', () => {
    const params = (url: string) => [...new URLSearchParams(url.split('#')[0].split('?')[1] ?? '')];

    it('drops every copy of the parameter and keeps the others in order', () => {
        expect(withoutQueryParam('/u?a=1&invite=1&b=2&invite=1&c=3', 'invite')).toBe('/u?a=1&b=2&c=3');
        expect(withoutQueryParam('/u?invite=0', 'invite')).toBe('/u');
        expect(withoutQueryParam('/u?invite', 'invite')).toBe('/u');
    });

    it('keeps parameters whose name only starts with it', () => {
        expect(withoutQueryParam('/u?inviter=1&invite=1', 'invite')).toBe('/u?inviter=1');
    });

    it('drops a percent-encoded name too', () => {
        expect(withoutQueryParam('/u?%69nvite=1&a=1', 'invite')).toBe('/u?a=1');
    });

    it('keeps encoded values and brackets meaning the same', () => {
        const url = '/u?search=ana%20reyes&filter%5Bgroup%5D=3&q=a%26b&invite=1';
        const result = withoutQueryParam(url, 'invite');

        expect(params(result)).toEqual([
            ['search', 'ana reyes'],
            ['filter[group]', '3'],
            ['q', 'a&b'],
        ]);
    });

    it('keeps the hash, even one holding a question mark or the name', () => {
        expect(withoutQueryParam('/u?invite=1#a?invite=1', 'invite')).toBe('/u#a?invite=1');
        expect(withoutQueryParam('/u?invite=1#', 'invite')).toBe('/u#');
        expect(withoutQueryParam('/u#top', 'invite')).toBe('/u#top');
    });

    it('drops an empty query left behind and keeps an absolute URL absolute', () => {
        expect(withoutQueryParam('/u?', 'invite')).toBe('/u');
        expect(withoutQueryParam('http://localhost:8000/alpha/settings/users?invite=1', 'invite')).toBe(
            'http://localhost:8000/alpha/settings/users',
        );
    });

    it('turns the flagged URL into one hasQueryFlag no longer sees', () => {
        for (const url of ['/u?invite=1', '/u?a=1&invite=1#x', '/u?invite=1&invite=1']) {
            expect(hasQueryFlag(withoutQueryParam(url, 'invite'), 'invite')).toBe(false);
        }
    });
});
