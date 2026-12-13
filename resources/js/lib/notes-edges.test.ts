import { describe as group, expect, it } from 'vite-plus/test';

import type { HistoryEntry } from '@/types';
import type { Mention, Note } from '@/types/notes';

import {
    isBlankNote,
    linkAt,
    matchingViewers,
    mentionedIds,
    mergeTimeline,
    noteCameBack,
    noteLength,
    noteSegments,
    type NoteSegment,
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

/** Invisible characters by code point, so a formatter can't turn them into raw text. */
const ch = (...codes: number[]) => String.fromCodePoint(...codes);
const BIDI_CONTROL = new RegExp('[\\u202A-\\u202E\\u2066-\\u2069]');
const joined = (segments: NoteSegment[]) => segments.map((segment) => segment.text).join('');
const links = (body: string) => noteSegments(body, []).filter((segment) => segment.kind === 'link');

group('noteSegments: links that must never be links', () => {
    it('never links another scheme, whatever its case or disguise', () => {
        for (const body of [
            'JaVaScRiPt:alert(1)',
            'javascript://https://a.test',
            ' javascript:alert(1)',
            'jav\tascript:alert(1)',
            'data:text/html;base64,PHNjcmlwdD4=',
            'vbscript:msgbox(1)',
            'file:///etc/passwd',
            'blob:https://a.test/uuid',
            'httpx://a.test',
            'http:/a.test',
            'http:a.test',
            'https:\\\\a.test',
            '//a.test/path',
            'mailto:ana@a.test',
        ]) {
            for (const segment of links(body)) {
                const url = new URL(segment.href);
                expect(['http:', 'https:'], body).toContain(url.protocol);
                expect(url.hostname, body).not.toBe('');
            }
        }
        expect(noteSegments('JaVaScRiPt:alert(1)', [])).toEqual([{ kind: 'text', text: 'JaVaScRiPt:alert(1)' }]);
    });

    it('never links an address without a host', () => {
        for (const body of ['http://', 'https://', 'http://.', 'http://?', 'http://#', 'https:///', 'http://:80']) {
            for (const segment of links(body)) {
                expect(new URL(segment.href).hostname, body).not.toBe('');
            }
        }
        expect(links('http://')).toEqual([]);
        expect(links('https://?x')).toEqual([]);
    });

    it('links only the web address inside a javascript: text, never the whole', () => {
        const segments = noteSegments('javascript:fetch("https://a.test")', []);
        expect(segments.filter((segment) => segment.kind === 'link')).toEqual([
            { kind: 'link', text: 'https://a.test', href: 'https://a.test/', label: 'https://a.test' },
        ]);
        expect(joined(segments)).toBe('javascript:fetch("https://a.test")');
    });

    it('keeps markup around a link as text', () => {
        const body = '<a href="javascript:alert(1)">https://a.test/x</a><img src=x onerror=alert(1)>';
        const segments = noteSegments(body, []);
        expect(joined(segments)).toBe(body);
        expect(segments.filter((segment) => segment.kind === 'link')).toEqual([
            { kind: 'link', text: 'https://a.test/x', href: 'https://a.test/x', label: 'https://a.test/x' },
        ]);
    });

    it('sends a link with credentials to its real host and never shows the decoy host first', () => {
        const link = linkAt('https://good.test@evil.test/x', 0);
        expect(link?.text).toBe('https://good.test@evil.test/x');
        expect(new URL(link!.href).hostname).toBe('evil.test');
        // A "disguised" address shows its parsed form; with a user name that still reads
        // "https://good.test@evil.test/x", so the label must not start with the decoy.
        expect(link?.label.startsWith('https://good.test')).toBe(false);
    });

    it('shows an IDN host in its punycode form', () => {
        const link = linkAt(`https://${ch(0x430)}pple.test/`, 0);
        expect(link?.text).toBe(`https://${ch(0x430)}pple.test/`);
        expect(link?.href.startsWith('https://xn--')).toBe(true);
        expect(link?.label).toBe(link?.href);
    });

    it('never links an address with bidi controls in its host', () => {
        for (const body of [`https://evil${ch(0x202e)}.test`, `https://${ch(0x202e)}tset.live`]) {
            for (const segment of links(body)) {
                expect(BIDI_CONTROL.test(segment.href), body).toBe(false);
            }
        }
    });

    it('always links to what the shown text parses to', () => {
        for (const body of [
            'https://a.test/(x)',
            'HTTP://A.TEST',
            'https://a.test/%2e%2e/x',
            'https://a.test/\\evil',
            'http://evil.test\\@good.test',
            'https://a.test:443/x?y=1#z',
            'https://[::1]:8080/x',
            'https://xn--pple-43d.test',
        ]) {
            for (const segment of links(body)) {
                if (segment.kind === 'link') expect(new URL(segment.text).href, body).toBe(segment.href);
            }
        }
    });
});

group('noteSegments: where a link ends', () => {
    it('handles nested and unbalanced brackets', () => {
        expect(links('(see https://a.test/wiki/A_(b_(c)))')).toEqual([
            {
                kind: 'link',
                text: 'https://a.test/wiki/A_(b_(c))',
                href: 'https://a.test/wiki/A_(b_(c))',
                label: 'https://a.test/wiki/A_(b_(c))',
            },
        ]);
        expect(links('[https://a.test/x]')).toEqual([
            { kind: 'link', text: 'https://a.test/x', href: 'https://a.test/x', label: 'https://a.test/x' },
        ]);
        expect(links('https://a.test/x)).')).toEqual([
            { kind: 'link', text: 'https://a.test/x', href: 'https://a.test/x', label: 'https://a.test/x' },
        ]);
        expect(links('https://a.test/x?q=(1).')).toEqual([
            {
                kind: 'link',
                text: 'https://a.test/x?q=(1)',
                href: 'https://a.test/x?q=(1)',
                label: 'https://a.test/x?q=(1)',
            },
        ]);
    });

    it('takes two links side by side apart only at a space', () => {
        expect(links('https://a.test https://b.test.').map((link) => link.text)).toEqual([
            'https://a.test',
            'https://b.test',
        ]);
    });

    it('keeps a mention and a link next to each other apart', () => {
        const ana: Mention = { id: 1, name: 'Ana Reyes' };
        expect(noteSegments('@Ana Reyes: https://a.test/x.', [ana])).toEqual([
            { kind: 'mention', text: '@Ana Reyes', id: 1 },
            { kind: 'text', text: ': ' },
            { kind: 'link', text: 'https://a.test/x', href: 'https://a.test/x', label: 'https://a.test/x' },
            { kind: 'text', text: '.' },
        ]);
        expect(noteSegments('https://a.test/x @Ana Reyes', [ana])).toEqual([
            { kind: 'link', text: 'https://a.test/x', href: 'https://a.test/x', label: 'https://a.test/x' },
            { kind: 'text', text: ' ' },
            { kind: 'mention', text: '@Ana Reyes', id: 1 },
        ]);
    });

    it('handles a very long address and worst-case text quickly', () => {
        const long = `https://a.test/${'x'.repeat(4_980)}`;
        expect(links(long)).toEqual([{ kind: 'link', text: long, href: long, label: long }]);

        const started = performance.now();
        for (const body of [
            `https://a.test/${')'.repeat(4_980)}`,
            `https://a.test/${').'.repeat(2_490)}`,
            `https://a.test/${'.'.repeat(4_980)}x`,
            'http://'.repeat(714),
            'h'.repeat(5_000),
            '@'.repeat(5_000),
        ]) {
            expect(joined(noteSegments(body, [{ id: 1, name: 'Ana' }]))).toBe(body);
        }
        // Only a catastrophic slowdown fails: a 5,000-character run of `)` alone takes ~0.5 s (quadratic).
        expect(performance.now() - started).toBeLessThan(5_000);
    });
});

group('noteSegments: text is never lost', () => {
    it('gives back every character of the note, in order', () => {
        const people: Mention[] = [
            { id: 1, name: 'Ana' },
            { id: 2, name: 'Ana Reyes' },
            { id: 3, name: 'J. (Jay) O’Neil [ops] $1 ^.*+?' },
            { id: 4, name: '😀 Emoji' },
            { id: 5, name: 'José' },
        ];
        for (const body of [
            '@Ana Reyes and @Ana and @Anabel',
            '@J. (Jay) O’Neil [ops] $1 ^.*+? ok',
            `😀@😀 Emoji😀 https://a.test/😀 e${ch(0x301)} @José`,
            '\r\n\t@\n@ @@Ana',
            'email ana@Ana Reyes.test',
            '',
        ]) {
            expect(joined(noteSegments(body, people)), body).toBe(body);
        }
    });

    it('highlights names with pattern characters literally, never as patterns', () => {
        const jay: Mention = { id: 3, name: 'J. (Jay) O’Neil [ops] $1 ^.*+?' };
        expect(noteSegments('@J. (Jay) O’Neil [ops] $1 ^.*+?', [jay])).toEqual([
            { kind: 'mention', text: '@J. (Jay) O’Neil [ops] $1 ^.*+?', id: 3 },
        ]);
        expect(noteSegments('@JX (Jay) O’Neil [ops] $1 ^.*+?', [jay])).toEqual([
            { kind: 'text', text: '@JX (Jay) O’Neil [ops] $1 ^.*+?' },
        ]);
    });

    it('prefers the longest of names that contain each other, in any order given', () => {
        const people: Mention[] = [
            { id: 1, name: 'Ana' },
            { id: 3, name: 'Ana Reyes Jr.' },
            { id: 2, name: 'Ana Reyes' },
        ];
        expect(noteSegments('@Ana Reyes Jr. @Ana Reyes @Ana', people).filter((s) => s.kind === 'mention')).toEqual([
            { kind: 'mention', text: '@Ana Reyes Jr.', id: 3 },
            { kind: 'mention', text: '@Ana Reyes', id: 2 },
            { kind: 'mention', text: '@Ana', id: 1 },
        ]);
    });
});

group('mentionedIds', () => {
    it('sends only the people the note highlights', () => {
        // Ana was picked, then her "@Ana " removed; "@Ana Reyes" alone names Ana Reyes, not Ana.
        const picked: Mention[] = [
            { id: 1, name: 'Ana' },
            { id: 2, name: 'Ana Reyes' },
        ];
        const body = '@Ana Reyes please look';
        const highlighted = noteSegments(body, picked).flatMap((segment) =>
            segment.kind === 'mention' ? [segment.id] : [],
        );
        expect(highlighted).toEqual([2]);
        expect(mentionedIds(body, picked)).toEqual(highlighted);
    });
});

group('matchingViewers', () => {
    it('matches names with pattern characters literally', () => {
        const viewers = [
            { id: 1, name: 'C++ Team' },
            { id: 2, name: '(Ops) Desk' },
            { id: 3, name: 'Ana' },
        ];
        expect(matchingViewers(viewers, 'c++')).toEqual([viewers[0]]);
        expect(matchingViewers(viewers, '(op')).toEqual([viewers[1]]);
        expect(matchingViewers(viewers, '.*')).toEqual([]);
    });
});

group('character counting matches the server', () => {
    it('counts emoji, combining marks and flags as the server counts characters', () => {
        expect(noteLength('😀'.repeat(5_000))).toBe(5_000);
        // é as e + combining acute: two characters on the server too.
        expect(noteLength(`e${ch(0x301)}`)).toBe(2);
        // A flag is two regional indicators; a family emoji is joined by zero-width joiners.
        expect(noteLength('🇵🇭')).toBe(2);
        expect(noteLength(ch(0x1f468, 0x200d, 0x1f469, 0x200d, 0x1f467))).toBe(5);
        // A lone surrogate is one character to the browser; it never reaches the server as one.
        expect(noteLength(String.fromCharCode(0xd83d))).toBe(1);
    });

    it('trims the same characters the server trims', () => {
        // Rust's `trim` drops U+0085 (next line) but not U+FEFF (byte order mark); JS's `trim` does the
        // opposite. The count must be the server's, or a note at the limit is refused or blocked.
        expect(noteLength(ch(0xfeff) + 'a'.repeat(4))).toBe(5);
        expect(noteLength(ch(0x85) + 'a'.repeat(4))).toBe(4);
    });

    it('treats as blank exactly what the server treats as blank', () => {
        for (const text of [ch(0x85), ch(0x3000), ch(0xa0, 0x2028, 0x2029), ch(0x200b, 0x2060, 0xfeff)]) {
            expect(isBlankNote(text), JSON.stringify(text)).toBe(true);
        }
        for (const text of [ch(0xad), '.', ch(0x180e)]) {
            expect(isBlankNote(text), JSON.stringify(text)).toBe(false);
        }
    });
});

group('noteCameBack', () => {
    it('recognises the note the server saved after trimming as the server trims', () => {
        // The server keeps a leading U+FEFF and drops a leading U+0085.
        const saved = (body: string): Note => ({ ...note(7, '2026-12-10T03:00:00Z'), body });
        expect(noteCameBack([saved(`${ch(0xfeff)}Look`)], 6, `${ch(0xfeff)}Look`)).toBe(true);
        expect(noteCameBack([saved('Look')], 6, `${ch(0x85)}Look`)).toBe(true);
    });
});

group('mergeTimeline: ties and formats', () => {
    it('puts a note first when its time equals a change time written with more digits', () => {
        const items = mergeTimeline([change(9, '2026-12-10T03:00:00.123456Z')], [note(1, '2026-12-10T03:00:00.123Z')]);
        expect(items.map((item) => item.kind)).toEqual(['note', 'change']);
    });

    it('orders many items at the same moment: notes by id, then changes by id', () => {
        const at = '2026-12-10T03:00:00Z';
        const items = mergeTimeline([change(1, at), change(3, at)], [note(2, at), note(5, at)]);
        expect(items.map((item) => `${item.kind}-${item.kind === 'note' ? item.note.id : item.entry.id}`)).toEqual([
            'note-5',
            'note-2',
            'change-3',
            'change-1',
        ]);
    });

    it('compares times with offsets by the moment, not the text', () => {
        const items = mergeTimeline([change(1, '2026-12-10T11:00:00+08:00')], [note(1, '2026-12-10T03:30:00Z')]);
        expect(items.map((item) => item.kind)).toEqual(['note', 'change']);
    });

    it('does not change the lists it is given', () => {
        const history = [change(1, '2026-12-10T01:00:00Z'), change(2, '2026-12-10T02:00:00Z')];
        const notes = [note(1, '2026-12-10T03:00:00Z')];
        mergeTimeline(history, notes);
        expect(history.map((entry) => entry.id)).toEqual([1, 2]);
        expect(notes).toHaveLength(1);
    });
});
