import { describe as group, expect, it } from 'vite-plus/test';

import type { HistoryEntry } from '@/types';
import type { Note } from '@/types/notes';

import {
    insertMention,
    isBlankNote,
    linkAt,
    matchingViewers,
    mentionedIds,
    mentionQueryAt,
    mergeTimeline,
    namedAt,
    newestNoteId,
    noteCameBack,
    noteLength,
    notePostError,
    noteSegments,
    serverTrim,
} from './notes';

function change(id: number, createdAt: string): HistoryEntry {
    return {
        id,
        event: 'updated',
        userName: 'Ana Reyes',
        recordType: 'product',
        recordLabel: 'Bolt',
        changes: [],
        createdAt,
    };
}

function note(id: number, createdAt: string): Note {
    return { id, kind: 'note', body: 'Look', mentions: [], userName: 'Dana Lim', createdAt, attachments: [] };
}

const ana = { id: 1, name: 'Ana Reyes' };
const anabel = { id: 2, name: 'Ana' };

group('mergeTimeline', () => {
    it('puts notes and changes together, newest first', () => {
        const items = mergeTimeline(
            [change(10, '2026-12-08T10:00:00Z'), change(9, '2026-12-08T08:00:00Z')],
            [note(3, '2026-12-08T11:00:00Z'), note(2, '2026-12-08T09:00:00Z'), note(1, '2026-12-07T09:00:00Z')],
        );
        expect(items.map((item) => (item.kind === 'note' ? `n${item.note.id}` : `c${item.entry.id}`))).toEqual([
            'n3',
            'c10',
            'n2',
            'c9',
            'n1',
        ]);
    });

    it('shows the note first at the same moment, then the higher id', () => {
        const at = '2026-12-08T10:00:00.123456Z';
        const items = mergeTimeline([change(4, at), change(5, at)], [note(7, at), note(8, at)]);
        expect(items.map((item) => (item.kind === 'note' ? `n${item.note.id}` : `c${item.entry.id}`))).toEqual([
            'n8',
            'n7',
            'c5',
            'c4',
        ]);
    });

    it('works with either list empty', () => {
        expect(mergeTimeline([], [])).toEqual([]);
        expect(mergeTimeline([change(1, '2026-12-08T10:00:00Z')], [])).toHaveLength(1);
        expect(mergeTimeline([], [note(1, '2026-12-08T10:00:00Z')])).toHaveLength(1);
    });
});

group('noteSegments', () => {
    it('highlights the people the note names, the longest name first', () => {
        expect(noteSegments('@Ana Reyes and @Ana, look', [anabel, ana])).toEqual([
            { kind: 'mention', text: '@Ana Reyes', id: 1 },
            { kind: 'text', text: ' and ' },
            { kind: 'mention', text: '@Ana', id: 2 },
            { kind: 'text', text: ', look' },
        ]);
    });

    it('leaves a typed name alone when the note does not name that person', () => {
        expect(noteSegments('@Ben look', [ana])).toEqual([{ kind: 'text', text: '@Ben look' }]);
        expect(noteSegments('email ana@example.com', [])).toEqual([{ kind: 'text', text: 'email ana@example.com' }]);
    });

    it('keeps line breaks in the text', () => {
        expect(noteSegments('one\ntwo', [])).toEqual([{ kind: 'text', text: 'one\ntwo' }]);
    });

    it('makes web links clickable, without the sentence punctuation', () => {
        expect(noteSegments('See https://acme.test/po?id=1. Thanks', [])).toEqual([
            { kind: 'text', text: 'See ' },
            {
                kind: 'link',
                text: 'https://acme.test/po?id=1',
                href: 'https://acme.test/po?id=1',
                label: 'https://acme.test/po?id=1',
            },
            { kind: 'text', text: '. Thanks' },
        ]);
        expect(noteSegments('(see http://a.test/x)', [])).toEqual([
            { kind: 'text', text: '(see ' },
            { kind: 'link', text: 'http://a.test/x', href: 'http://a.test/x', label: 'http://a.test/x' },
            { kind: 'text', text: ')' },
        ]);
        expect(noteSegments('https://en.wikipedia.org/wiki/Bolt_(fastener)', [])).toEqual([
            {
                kind: 'link',
                text: 'https://en.wikipedia.org/wiki/Bolt_(fastener)',
                href: 'https://en.wikipedia.org/wiki/Bolt_(fastener)',
                label: 'https://en.wikipedia.org/wiki/Bolt_(fastener)',
            },
        ]);
    });

    it('never links other schemes or broken addresses, and never renders markup', () => {
        for (const body of [
            'javascript:alert(1)',
            'data:text/html,<b>x</b>',
            'ftp://files.test/a',
            'https://',
            'http:// spaced.test',
            '<a href="https://x.test">x</a>',
        ]) {
            const segments = noteSegments(body, []);
            expect(segments.some((segment) => segment.kind === 'link' && !segment.href.startsWith('http'))).toBe(false);
        }
        expect(noteSegments('javascript:alert(1)', [])).toEqual([{ kind: 'text', text: 'javascript:alert(1)' }]);
        expect(noteSegments('<b>bold</b>', [])).toEqual([{ kind: 'text', text: '<b>bold</b>' }]);
        expect(noteSegments('https://', [])).toEqual([{ kind: 'text', text: 'https://' }]);
    });

    it('stops a link at quotes and angle brackets', () => {
        expect(noteSegments('<https://a.test/x>', [])).toEqual([
            { kind: 'text', text: '<' },
            { kind: 'link', text: 'https://a.test/x', href: 'https://a.test/x', label: 'https://a.test/x' },
            { kind: 'text', text: '>' },
        ]);
    });
});

group('linkAt', () => {
    it('accepts upper-case schemes and gives the parsed address', () => {
        expect(linkAt('HTTPS://Acme.TEST/a', 0)).toEqual({
            text: 'HTTPS://Acme.TEST/a',
            href: 'https://acme.test/a',
            label: 'HTTPS://Acme.TEST/a',
        });
    });

    it('is null where no link starts', () => {
        expect(linkAt('see https://a.test', 0)).toBeNull();
        expect(linkAt('see https://a.test', 4)).toEqual({
            text: 'https://a.test',
            href: 'https://a.test/',
            label: 'https://a.test',
        });
    });
});

group('mentionQueryAt', () => {
    it('finds the name being typed after @', () => {
        expect(mentionQueryAt('Hi @An', 6)).toEqual({ start: 3, query: 'An' });
        expect(mentionQueryAt('@', 1)).toEqual({ start: 0, query: '' });
        expect(mentionQueryAt('Hi @Ana R', 9)).toEqual({ start: 3, query: 'Ana R' });
        expect(mentionQueryAt('line\n(@An', 9)).toEqual({ start: 6, query: 'An' });
    });

    it('is null outside a mention', () => {
        expect(mentionQueryAt('Hello', 5)).toBeNull();
        expect(mentionQueryAt('ana@example', 11)).toBeNull();
        expect(mentionQueryAt('@Ana\nnext', 9)).toBeNull();
        expect(mentionQueryAt('@ Ana', 5)).toBeNull();
        expect(mentionQueryAt(`@${'a'.repeat(41)}`, 42)).toBeNull();
    });
});

group('matchingViewers', () => {
    const viewers = [ana, { id: 3, name: 'Ben Ócampo' }, { id: 4, name: 'Dana Lim' }];

    it('matches any word of the name, ignoring case and accents', () => {
        expect(matchingViewers(viewers, '').map((viewer) => viewer.id)).toEqual([1, 3, 4]);
        expect(matchingViewers(viewers, 'oca').map((viewer) => viewer.id)).toEqual([3]);
        expect(matchingViewers(viewers, 'ana r').map((viewer) => viewer.id)).toEqual([1]);
        expect(matchingViewers(viewers, 'lim').map((viewer) => viewer.id)).toEqual([4]);
        expect(matchingViewers(viewers, 'zed')).toEqual([]);
    });
});

group('insertMention', () => {
    it('replaces the typed @name with the full one and a space', () => {
        expect(insertMention('Hi @an please', 6, { start: 3, query: 'an' }, 'Ana Reyes')).toEqual({
            text: 'Hi @Ana Reyes please',
            caret: 14,
        });
        expect(insertMention('@', 1, { start: 0, query: '' }, 'Ana Reyes')).toEqual({ text: '@Ana Reyes ', caret: 11 });
    });
});

group('mentionedIds', () => {
    it('sends each picked person still named in the text, once', () => {
        expect(mentionedIds('@Ana Reyes and @Ana Reyes', [ana, ana])).toEqual([1]);
        expect(mentionedIds('no one', [ana])).toEqual([]);
        expect(mentionedIds('@Ana here', [ana, anabel])).toEqual([2]);
    });
});

group('noteLength', () => {
    it('counts characters as the server does, after trimming', () => {
        expect(noteLength('  hi  ')).toBe(2);
        expect(noteLength('😀😀')).toBe(2);
        expect('😀😀'.length).toBe(4);
    });
});

group('isBlankNote', () => {
    it('treats spaces, line breaks and zero-width characters as nothing', () => {
        expect(isBlankNote(' \n\t​﻿')).toBe(true);
        expect(isBlankNote('')).toBe(true);
        expect(isBlankNote(' a ')).toBe(false);
    });
});

group('notePostError', () => {
    it('says what went wrong for each refusal', () => {
        expect(notePostError(429)).toMatch(/many notes/);
        expect(notePostError(403)).toMatch(/no longer see/);
        expect(notePostError(404)).toMatch(/no longer exists/);
        expect(notePostError(500)).toBe('The note couldn’t be posted. Try again.');
        expect(notePostError(0)).toBe('The note couldn’t be posted. Try again.');
    });
});

group('disguised links', () => {
    it('drop a user name that hides the real host, from the address and the text', () => {
        expect(linkAt('https://bank.test@evil.test/login', 0)).toEqual({
            text: 'https://bank.test@evil.test/login',
            href: 'https://evil.test/login',
            label: 'https://evil.test/login',
        });
        expect(linkAt('https://bank.test:pw@evil.test/', 0)?.label).toBe('https://evil.test/');
    });

    it('show the punycode address of a look-alike host', () => {
        // "аpple.test" with a Cyrillic а.
        const link = linkAt('https://\u0430pple.test/x', 0);
        expect(link?.href).toBe('https://xn--pple-43d.test/x');
        expect(link?.label).toBe('https://xn--pple-43d.test/x');
        expect(linkAt('https://xn--pple-43d.test/x', 0)?.label).toBe('https://xn--pple-43d.test/x');
    });

    it('keep the text as typed for an ordinary address', () => {
        expect(linkAt('https://Acme.test/A', 0)?.label).toBe('https://Acme.test/A');
    });
});

group('mention boundaries', () => {
    it('needs the name to end where the mention ends', () => {
        expect(namedAt('@Ana Reyesx', 0, 'Ana Reyes')).toBe(false);
        expect(namedAt('@Anabel', 0, 'Ana')).toBe(false);
        expect(namedAt('@Ana_1', 0, 'Ana')).toBe(false);
        expect(namedAt('@Ana, hi', 0, 'Ana')).toBe(true);
        expect(namedAt('@Ana', 0, 'Ana')).toBe(true);
        expect(namedAt('x@Ana', 1, 'Ana')).toBe(true);
        expect(namedAt('@Ana', 0, '')).toBe(false);
    });

    it('does not highlight a longer word or send its person', () => {
        expect(noteSegments('@Ana Reyesx', [ana])).toEqual([{ kind: 'text', text: '@Ana Reyesx' }]);
        expect(noteSegments('@Anabel @Ana Reyes.', [anabel, ana])).toEqual([
            { kind: 'text', text: '@Anabel ' },
            { kind: 'mention', text: '@Ana Reyes', id: 1 },
            { kind: 'text', text: '.' },
        ]);
        expect(mentionedIds('@Ana Reyesx', [ana])).toEqual([]);
        // "@Ana Reyes" names Ana Reyes, not Ana; "@Anabel" names nobody.
        expect(mentionedIds('@Anabel and @Ana Reyes', [anabel, ana])).toEqual([1]);
    });
});

group('noteCameBack', () => {
    const posted = { ...note(12, '2026-12-08T10:00:00Z'), body: 'Two boxes short.' };

    it('finds the new note with the text sent', () => {
        expect(noteCameBack([posted], 11, '  Two boxes short.\n')).toBe(true);
    });

    it('is false when nothing new came back (an expired session)', () => {
        expect(noteCameBack([posted], 12, 'Two boxes short.')).toBe(false);
        expect(noteCameBack([posted], 11, 'Something else')).toBe(false);
        expect(noteCameBack(undefined, 0, 'Two boxes short.')).toBe(false);
        expect(noteCameBack([{ ...posted, kind: 'check_request' }], 11, 'Two boxes short.')).toBe(false);
    });

    it('starts from the newest note on the page', () => {
        expect(newestNoteId(undefined)).toBe(0);
        expect(newestNoteId([note(3, 'x'), note(9, 'x'), note(5, 'x')])).toBe(9);
    });
});

group('serverTrim', () => {
    it('trims as Rust does: U+0085 goes, U+FEFF stays', () => {
        expect(serverTrim('\u0085 a \u3000')).toBe('a');
        expect(serverTrim('\uFEFFa')).toBe('\uFEFFa');
        expect(noteLength('\uFEFFabcd')).toBe(5);
        expect(isBlankNote('\u0085\u3000')).toBe(true);
        expect(isBlankNote('\u180E')).toBe(false);
    });
});
