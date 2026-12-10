import type { HistoryEntry } from '@/types';
import type { Mention, Note, RecordViewer } from '@/types/notes';

/** The most characters a note may have (`notes::MAX_BODY_CHARS`), counted as the server does. */
export const NOTE_MAX_CHARS = 5_000;

/** The count shows once a note gets this long. */
export const NOTE_COUNT_FROM = 4_000;

/** The most people one note may mention (`notes::MAX_MENTIONS`). */
export const NOTE_MAX_MENTIONS = 20;

/** The most notes a record page shows (`notes::LIST_LIMIT`). */
export const NOTES_LIMIT = 200;

/**
 * How many characters the server counts in a note: Unicode characters of the trimmed text, so an
 * emoji is one (a browser's `maxLength` would count it as two UTF-16 units).
 */
export function noteLength(text: string): number {
    return Array.from(serverTrim(text)).length;
}

const EDGE_SPACE = /^\p{White_Space}+|\p{White_Space}+$/gu;

/**
 * The text trimmed as the server trims it (Rust's `str::trim`, Unicode White_Space): unlike
 * JavaScript's `trim`, it drops U+0085 and keeps U+FEFF.
 */
export function serverTrim(text: string): string {
    return text.replace(EDGE_SPACE, '');
}

/** White space as the server reads it (Unicode White_Space) and the zero-width characters U+200B–U+200D, U+2060 and U+FEFF. */
const BLANK = new RegExp('^[\\p{White_Space}\\u200B-\\u200D\\u2060\\uFEFF]*$', 'u');

/** Spaces, line breaks and zero-width characters only (as `notes::is_blank`): nothing to post. */
export function isBlankNote(text: string): boolean {
    return BLANK.test(text);
}

/** One line of a record's timeline: a note or a change, newest first. */
export type TimelineItem = { kind: 'note'; note: Note } | { kind: 'change'; entry: HistoryEntry };

export function itemTime(item: TimelineItem): string {
    return item.kind === 'note' ? item.note.createdAt : item.entry.createdAt;
}

/**
 * Notes and changes in one list, newest first. A note and a change at the same moment show the note
 * first (it was written about what is there), and within each kind the higher id first.
 */
export function mergeTimeline(history: HistoryEntry[], notes: Note[]): TimelineItem[] {
    const items: TimelineItem[] = [
        ...notes.map((note): TimelineItem => ({ kind: 'note', note })),
        ...history.map((entry): TimelineItem => ({ kind: 'change', entry })),
    ];

    return items.sort((a, b) => {
        const byTime = Date.parse(itemTime(b)) - Date.parse(itemTime(a));
        if (byTime !== 0) return byTime;
        if (a.kind !== b.kind) return a.kind === 'note' ? -1 : 1;
        const id = (item: TimelineItem) => (item.kind === 'note' ? item.note.id : item.entry.id);
        return id(b) - id(a);
    });
}

/** A piece of a note's text as shown: plain text (line breaks kept), a mention or a web link. */
export type NoteSegment =
    | { kind: 'text'; text: string }
    | { kind: 'mention'; text: string; id: number }
    | { kind: 'link'; text: string; href: string; label: string };

const LINK_START = /https?:\/\//iy;
/** Where a link stops: white space, quotes and angle brackets never belong to one. */
const LINK_BODY = /[^\s<>"]+/y;
/** Punctuation that ends a sentence rather than a link. */
const TRAILING = ".,;:!?'*_";

/**
 * The `http:`/`https:` link starting at `index`, or `null`. Trailing punctuation and a closing
 * bracket without its opening one stay text. Parsed with `URL`, so only a well-formed web address
 * becomes a link, and `href` is the parsed one (never another scheme).
 */
export function linkAt(text: string, index: number): { text: string; href: string; label: string } | null {
    LINK_START.lastIndex = index;
    if (!LINK_START.test(text)) return null;
    LINK_BODY.lastIndex = index;
    const match = LINK_BODY.exec(text);
    if (!match) return null;

    const candidate = withoutTrailing(match[0]);

    try {
        const url = new URL(candidate);
        if ((url.protocol !== 'http:' && url.protocol !== 'https:') || url.hostname === '') return null;
        const hidden = disguised(url);
        // A user name before the host only disguises where the link goes: it is never sent.
        url.username = '';
        url.password = '';
        return { text: candidate, href: url.href, label: hidden ? url.href : candidate };
    } catch {
        return null;
    }
}

/**
 * An address that may not read as where it goes: a punycode host ("xn--", which can look like a
 * familiar name) or a user name before the host ("https://bank.test@evil.test"). Such a link
 * shows its parsed address, without the user name, instead of the text as typed.
 */
function disguised(url: URL): boolean {
    return (
        url.username !== '' || url.password !== '' || url.hostname.split('.').some((part) => part.startsWith('xn--'))
    );
}

/**
 * The link without what ends the sentence around it: trailing punctuation, and a `)` or `]` that
 * closes a bracket opened before the link ("(see https://a.test)"). One pass from the end, so a
 * long run of brackets stays fast.
 */
function withoutTrailing(text: string): string {
    const open: Record<string, number> = { ')': 0, ']': 0 };
    const close: Record<string, number> = { ')': 0, ']': 0 };
    for (const char of text) {
        if (char === '(') open[')'] += 1;
        else if (char === '[') open[']'] += 1;
        else if (char === ')' || char === ']') close[char] += 1;
    }
    let end = text.length;
    while (end > 0) {
        const char = text[end - 1];
        if (TRAILING.includes(char)) {
            end -= 1;
        } else if ((char === ')' || char === ']') && close[char] > open[char]) {
            close[char] -= 1;
            end -= 1;
        } else {
            break;
        }
    }
    return text.slice(0, end);
}

/**
 * A note's text split into plain text, its mentions ("@Ana Reyes", for the people the note names;
 * typing a name alone is not a mention) and web links. Rendered as React text and `<a>` elements,
 * never as HTML.
 */
export function noteSegments(body: string, mentions: Mention[]): NoteSegment[] {
    // The longest name first, so "@Ana Reyes" wins over "@Ana".
    const names = [...mentions].sort((a, b) => b.name.length - a.name.length);
    const segments: NoteSegment[] = [];
    let text = '';
    const flush = () => {
        if (text !== '') segments.push({ kind: 'text', text });
        text = '';
    };

    let index = 0;
    while (index < body.length) {
        if (body[index] === '@') {
            const mention = names.find((person) => namedAt(body, index, person.name));
            if (mention) {
                flush();
                segments.push({ kind: 'mention', text: `@${mention.name}`, id: mention.id });
                index += mention.name.length + 1;
                continue;
            }
        }
        if (body[index] === 'h' || body[index] === 'H') {
            const link = linkAt(body, index);
            if (link) {
                flush();
                segments.push({ kind: 'link', ...link });
                index += link.text.length;
                continue;
            }
        }
        text += body[index];
        index += 1;
    }
    flush();

    return segments;
}

/** Letters, digits and `_` continue a name, so "@Ana" is not "@Anabel" and "@Ana Reyes" not "@Ana Reyesx". */
const NAME_CHAR = /[\p{L}\p{N}\p{M}_]/u;

/** Whether "@name" starts at `index` (the `@`) and the name ends there, not inside a longer word. */
export function namedAt(text: string, index: number, name: string): boolean {
    if (name === '' || text[index] !== '@' || !text.startsWith(name, index + 1)) return false;
    const next = text.slice(index + 1 + name.length).codePointAt(0);
    return next === undefined || !NAME_CHAR.test(String.fromCodePoint(next));
}

/** The `@` being typed at the caret: where it is and the name typed after it so far. */
export interface MentionQuery {
    /** The index of the `@`. */
    start: number;
    query: string;
}

/** A name being typed after `@` is at most this long; longer, the picker closes. */
const MAX_QUERY = 40;

/**
 * The mention being typed just before `caret`: an `@` at the start or after a space, bracket or
 * line break, followed by up to 40 characters with no line break and no second `@`. `null` when
 * the caret isn't in one.
 */
export function mentionQueryAt(text: string, caret: number): MentionQuery | null {
    const before = text.slice(0, caret);
    const start = before.lastIndexOf('@');
    if (start < 0) return null;
    const query = before.slice(start + 1);
    if (query.length > MAX_QUERY || /[\n@]/.test(query) || query.startsWith(' ')) return null;
    const previous = start === 0 ? '' : before[start - 1];
    if (previous !== '' && !/[\s([{"']/.test(previous)) return null;
    return { start, query };
}

/**
 * The viewers whose name matches what was typed after `@`, in their order: any word of the name
 * starting with it, or the whole name; case and accents ignored.
 */
export function matchingViewers(viewers: RecordViewer[], query: string): RecordViewer[] {
    const wanted = fold(query.trim());
    if (wanted === '') return viewers;
    return viewers.filter((viewer) => {
        const name = fold(viewer.name);
        return name.startsWith(wanted) || name.split(/\s+/).some((word) => word.startsWith(wanted));
    });
}

function fold(text: string): string {
    return text.normalize('NFD').replace(/\p{M}/gu, '').toLocaleLowerCase();
}

/** The text with the `@query` at `mention` replaced by "@Name ", and where the caret goes after it. */
export function insertMention(
    text: string,
    caret: number,
    mention: MentionQuery,
    name: string,
): { text: string; caret: number } {
    const inserted = `@${name} `;
    const after = text.slice(caret).replace(/^ /, '');
    return {
        text: text.slice(0, mention.start) + inserted + after,
        caret: mention.start + inserted.length,
    };
}

/**
 * The ids to send with a note: each person picked who is still named in the text (read as the
 * timeline will highlight it, the longest name first), once, in the order picked. A mention deleted
 * from the text before posting is no mention.
 */
export function mentionedIds(body: string, picked: Mention[]): number[] {
    const named = new Set(
        noteSegments(body, picked).flatMap((segment) => (segment.kind === 'mention' ? [segment.id] : [])),
    );
    const ids: number[] = [];
    for (const person of picked) {
        if (named.has(person.id) && !ids.includes(person.id)) ids.push(person.id);
    }
    return ids;
}

/**
 * The toast when the server refuses a note outright (no field to show it next to). An expired
 * session (419) never reaches here: the server sends Inertia visits back with a `status` notice,
 * which the note box shows instead.
 */
export function notePostError(status: number): string {
    switch (status) {
        case 429:
            return 'You have posted many notes in the last minute. Wait a moment and try again.';
        case 403:
            return 'You can no longer see this record, so you can’t add notes to it.';
        case 404:
            return 'This record no longer exists.';
        default:
            return 'The note couldn’t be posted. Try again.';
    }
}

/** The highest note id on the page (0 when none, or not loaded yet). */
export function newestNoteId(notes: Note[] | undefined): number {
    return (notes ?? []).reduce((highest, note) => Math.max(highest, note.id), 0);
}

/**
 * Whether the page's notes after posting hold the note just sent: newer than `afterId`, with the
 * text sent (as the server trims it). A visit that ends without it (an expired session sends the
 * page back without saving anything) must keep the text in the box.
 */
export function noteCameBack(notes: unknown, afterId: number, sent: string): boolean {
    if (!Array.isArray(notes)) return false;
    const body = serverTrim(sent);
    return (notes as Note[]).some((note) => note.kind === 'note' && note.id > afterId && note.body === body);
}
