import { describe, expect, it } from 'vite-plus/test';

import { CHECK_MESSAGE_MAX_CHARS, checkMessageLength, checkRequestError } from './check-requests';

describe('checkMessageLength', () => {
    it('counts characters after trimming, like the server', () => {
        expect(checkMessageLength('  Count it \n')).toBe(8);
        expect(checkMessageLength('')).toBe(0);
        expect(checkMessageLength('   ')).toBe(0);
    });

    it('counts an emoji once, not as two UTF-16 units', () => {
        const emoji = '🔩'.repeat(CHECK_MESSAGE_MAX_CHARS);
        expect(emoji.length).toBe(1000);
        expect(checkMessageLength(emoji)).toBe(CHECK_MESSAGE_MAX_CHARS);
    });
});

describe('checkRequestError', () => {
    it('explains each refusal', () => {
        expect(checkRequestError(429)).toMatch(/minute/);
        expect(checkRequestError(403)).toMatch(/no longer see/);
        expect(checkRequestError(404)).toMatch(/no longer exists/);
        expect(checkRequestError(0)).toMatch(/connection/);
        expect(checkRequestError(500)).toBe('The request couldn’t be sent. Try again.');
    });
});
