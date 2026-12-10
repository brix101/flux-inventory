import { useForm } from '@inertiajs/react';
import { useId, useRef, useState } from 'react';
import { toast } from 'sonner';

import { Button } from '@/components/ui/button';
import { FieldError } from '@/components/ui/field';
import { MentionPicker } from '@/components/notes/mention-picker';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { useCompany } from '@/hooks/use-company';
import { useRecordViewers } from '@/hooks/use-record-viewers';
import {
    insertMention,
    isBlankNote,
    matchingViewers,
    mentionedIds,
    type MentionQuery,
    mentionQueryAt,
    newestNoteId,
    noteCameBack,
    NOTE_COUNT_FROM,
    NOTE_MAX_CHARS,
    noteLength,
    notePostError,
} from '@/lib/notes';
import { cn } from '@/lib/utils';
import type { Mention, Note, NoteRecordType, RecordViewer } from '@/types/notes';

/** The picker shows at most this many people; typing more of a name narrows it. */
const PICKER_SIZE = 8;

interface Props {
    type: NoteRecordType;
    id: number;
    /** The page's notes as loaded, to tell whether the posted note came back. */
    notes?: Note[];
    /** The record's Save is running: wait for it (read-only) instead of posting meanwhile. */
    saving?: boolean;
}

interface NoteData {
    type: NoteRecordType;
    id: number;
    body: string;
    mentions: number[];
}

/**
 * Log note, at the top of a record's History: plain text, line breaks kept, and `@` to mention one
 * of this company's people who can view the record (they get a notification). Ctrl/⌘+Enter posts.
 * After posting, only the page's notes reload, so the record's forms keep what is being typed. The
 * post is an async visit, so it and the record's Save never cancel each other.
 */
export function NoteBox({ type, id, notes, saving = false }: Props) {
    const company = useCompany();
    const form = useForm<NoteData>({ type, id, body: '', mentions: [] });
    const textarea = useRef<HTMLTextAreaElement>(null);
    const listId = useId();
    const errorId = useId();
    // Who can view the record loads the first time the box gets focus, not on every page view.
    const [wantViewers, setWantViewers] = useState(false);
    const { viewers, loading, failed } = useRecordViewers(type, id, wantViewers);
    const [picked, setPicked] = useState<Mention[]>([]);
    const [query, setQuery] = useState<MentionQuery | null>(null);
    // Escape closes the picker for this `@` until another one is typed.
    const [dismissed, setDismissed] = useState<number | null>(null);
    const [active, setActive] = useState(0);

    const matches = query ? matchingViewers(viewers, query.query).slice(0, PICKER_SIZE) : [];
    // A name with a space that matches nobody is just text that follows a mention.
    const open = query !== null && (loading || failed || matches.length > 0 || !query.query.includes(' '));
    const highlighted = open ? matches[Math.min(active, matches.length - 1)] : undefined;

    const length = noteLength(form.data.body);
    const tooLong = length > NOTE_MAX_CHARS;
    const blank = isBlankNote(form.data.body);
    const error = form.errors.body ?? form.errors.mentions ?? form.errors.type ?? form.errors.id;
    const busy = form.processing || saving;

    const follow = (text: string, caret: number | null) => {
        const found = caret === null ? null : mentionQueryAt(text, caret);
        if (found && found.start === dismissed) {
            setQuery(null);
            return;
        }
        if (found?.query !== query?.query || found?.start !== query?.start) setActive(0);
        setQuery(found);
        if (found) setDismissed(null);
    };

    const followCaret = () => {
        const element = textarea.current;
        if (!element) return;
        follow(element.value, element.selectionStart === element.selectionEnd ? element.selectionStart : null);
    };

    const choose = (viewer: RecordViewer) => {
        const element = textarea.current;
        if (!element || !query) return;
        const result = insertMention(form.data.body, element.selectionStart, query, viewer.name);
        form.setData('body', result.text);
        setPicked((people) => [...people, { id: viewer.id, name: viewer.name }]);
        setQuery(null);
        requestAnimationFrame(() => {
            element.focus();
            element.setSelectionRange(result.caret, result.caret);
        });
    };

    const submit = (event?: React.FormEvent) => {
        event?.preventDefault();
        if (blank || tooLong || busy) return;

        const sent = form.data.body;
        const before = newestNoteId(notes);
        const mentions = mentionedIds(sent, picked);
        form.transform((data) => ({ ...data, mentions }));
        let refused = false;
        const refuse = (message: string) => {
            refused = true;
            toast.error(message);
            return false;
        };
        form.post(`/${company.code}/notes`, {
            // A sync visit would cancel the record's Save, or be cancelled by it after the server
            // saved the note (and a note can't be deleted).
            async: true,
            preserveScroll: true,
            // The record page's own forms have fields too: this one's errors come back under its name.
            errorBag: 'note',
            // Only the timeline changes; the page's forms keep what is being typed in them.
            // `status` carries the notice of an expired session (sent back without saving anything).
            only: ['notes', 'status'],
            onHttpException: (response) => refuse(notePostError(response.status)),
            onNetworkError: () => refuse(notePostError(0)),
            onSuccess: (page) => {
                if (refused) return;
                if (!noteCameBack(page.props.notes, before, sent)) {
                    const status = page.props.status;
                    toast.error(typeof status === 'string' && status !== '' ? status : notePostError(0));
                    return;
                }
                form.reset('body');
                form.clearErrors();
                setPicked([]);
                setQuery(null);
            },
        });
    };

    const onKeyDown = (event: React.KeyboardEvent<HTMLTextAreaElement>) => {
        // An input method is composing (Japanese, Chinese, ...): its Enter and arrows are its own.
        if (event.nativeEvent.isComposing || event.keyCode === 229) return;
        if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
            event.preventDefault();
            submit();
            return;
        }
        if (!open) return;
        if (event.key === 'Escape') {
            event.preventDefault();
            event.stopPropagation();
            setDismissed(query?.start ?? null);
            setQuery(null);
        } else if (matches.length > 0 && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
            event.preventDefault();
            const step = event.key === 'ArrowDown' ? 1 : -1;
            setActive((current) => (Math.min(current, matches.length - 1) + step + matches.length) % matches.length);
        } else if (highlighted && (event.key === 'Enter' || event.key === 'Tab')) {
            event.preventDefault();
            choose(highlighted);
        }
    };

    return (
        <form onSubmit={submit} className="flex flex-col gap-2" aria-label="Log note">
            <div className="relative">
                <Textarea
                    ref={textarea}
                    value={form.data.body}
                    placeholder="Log a note… Type @ to mention someone."
                    aria-label="Note"
                    aria-invalid={!!error || tooLong || undefined}
                    aria-describedby={error ? errorId : undefined}
                    aria-autocomplete="list"
                    aria-controls={open && matches.length > 0 ? listId : undefined}
                    aria-activedescendant={highlighted ? `${listId}-${highlighted.id}` : undefined}
                    className="max-h-64 min-h-16 resize-none"
                    readOnly={busy}
                    onFocus={() => setWantViewers(true)}
                    onChange={(event) => {
                        form.setData('body', event.target.value);
                        follow(event.target.value, event.target.selectionStart);
                    }}
                    onKeyDown={onKeyDown}
                    onKeyUp={(event) => {
                        if (
                            event.key === 'ArrowLeft' ||
                            event.key === 'ArrowRight' ||
                            event.key === 'Home' ||
                            event.key === 'End'
                        ) {
                            followCaret();
                        }
                    }}
                    onClick={followCaret}
                    onBlur={() => setQuery(null)}
                />
                {open && (
                    <MentionPicker
                        anchor={textarea}
                        listId={listId}
                        loading={loading}
                        failed={failed}
                        matches={matches}
                        highlighted={highlighted}
                        companyName={company.name}
                        onChoose={choose}
                        onHighlight={setActive}
                    />
                )}
                <span role="status" className="sr-only">
                    {open ? pickerStatus(loading, failed, matches, highlighted) : ''}
                </span>
            </div>
            <FieldError id={errorId}>{error}</FieldError>
            <span role="status" className="sr-only">
                {tooLong ? `Over the limit of ${NOTE_MAX_CHARS.toLocaleString()} characters.` : ''}
            </span>
            <div className="flex items-center justify-end gap-3">
                {length >= NOTE_COUNT_FROM && (
                    <span
                        className={cn('text-xs tabular-nums', tooLong ? 'text-destructive' : 'text-muted-foreground')}
                    >
                        {length.toLocaleString()} / {NOTE_MAX_CHARS.toLocaleString()}
                    </span>
                )}
                <Button type="submit" size="sm" disabled={blank || tooLong || busy} aria-busy={form.processing}>
                    {form.processing && <Spinner data-icon="inline-start" />}
                    Log note
                </Button>
            </div>
        </form>
    );
}

/** What a screen reader hears while the picker is open: how many people, how to pick, and who is highlighted. */
function pickerStatus(
    loading: boolean,
    failed: boolean,
    matches: RecordViewer[],
    highlighted: RecordViewer | undefined,
): string {
    if (loading) return 'Loading people…';
    if (failed) return 'The people couldn’t be loaded.';
    if (matches.length === 0) return 'Nobody by that name can see this.';
    const people = matches.length === 1 ? '1 person' : `${matches.length} people`;
    return `${people}. Up and down to choose, Enter to insert. ${highlighted?.name ?? ''}`.trim();
}
