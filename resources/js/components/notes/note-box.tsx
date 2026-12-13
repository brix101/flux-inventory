import { useForm, usePage, usePoll } from '@inertiajs/react';
import { FileTextIcon, ImageIcon, PaperclipIcon, XIcon } from 'lucide-react';
import { useId, useRef, useState } from 'react';
import { toast } from 'sonner';

import { Button } from '@/components/ui/button';
import { FieldError } from '@/components/ui/field';
import { MentionPicker } from '@/components/notes/mention-picker';
import { Spinner } from '@/components/ui/spinner';
import { Textarea } from '@/components/ui/textarea';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { useCompany } from '@/hooks/use-company';
import { useRecordViewers } from '@/hooks/use-record-viewers';
import {
    ATTACHMENT_ACCEPT,
    ATTACHMENT_HINT,
    attachmentPostError,
    attachmentsCameBack,
    fileErrors,
    formatFileSize,
    keepPolling,
    pickFiles,
    POLL_EVERY_MS,
} from '@/lib/attachments';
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
    serverTrim,
} from '@/lib/notes';
import { cn } from '@/lib/utils';
import type { Mention, Note, NotePageProps, NoteRecordType, RecordViewer } from '@/types/notes';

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
 * Those who may attach files (the page's `canAttach`) get a paperclip and can drop files on the box;
 * a note with files goes to `/attachments` (it may have no text), one without to `/notes`. After
 * posting, only the page's notes reload, so the record's forms keep what is being typed. The post
 * is an async visit, so it and the record's Save never cancel each other. While an image is
 * processing, the notes reload every 2 seconds until its preview is there, for about 2 minutes at
 * most (`keepPolling`); a new upload starts the count again.
 */
export function NoteBox({ type, id, notes, saving = false }: Props) {
    const company = useCompany();
    const canAttach = usePage<NotePageProps>().props.canAttach === true;
    const form = useForm<NoteData>({ type, id, body: '', mentions: [] });
    const textarea = useRef<HTMLTextAreaElement>(null);
    const fileInput = useRef<HTMLInputElement>(null);
    const listId = useId();
    const errorId = useId();
    const attachHintId = useId();
    const [files, setFiles] = useState<File[]>([]);
    const [refused, setRefused] = useState<string[]>([]);
    const [dragging, setDragging] = useState(false);
    // Reloads since the page loaded or the last upload, so a stuck job doesn't poll forever.
    const [polls, setPolls] = useState(0);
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
    const errors = form.errors as Record<string, string | undefined>;
    const error =
        errors.body ??
        errors.mentions ??
        errors.type ??
        errors.id ??
        errors.record_type ??
        errors.record_id ??
        errors.files;
    const perFile = fileErrors(errors);
    const busy = form.processing || saving;
    const empty = blank && files.length === 0;
    const uploading = form.processing && files.length > 0;
    const percent = form.progress?.percentage;

    const addFiles = (added: File[]) => {
        if (added.length === 0) return;
        const result = pickFiles(files, added);
        setFiles(result.files);
        setRefused(result.refused);
        clearFileErrors();
    };

    const dropFile = (index: number) => {
        setFiles((current) => current.filter((_, at) => at !== index));
        setRefused([]);
        clearFileErrors();
    };

    // The server's `files.{i}` errors name positions, which change once the list does.
    const clearFileErrors = () => {
        const keys = Object.keys(errors).filter((key) => key === 'files' || key.startsWith('files.'));
        if (keys.length > 0) form.clearErrors(...(keys as (keyof NoteData)[]));
    };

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
        if (empty || tooLong || busy) return;

        const sent = form.data.body;
        const before = newestNoteId(notes);
        const mentions = mentionedIds(sent, picked);
        const sending = files;
        const withFiles = sending.length > 0;
        // Files with no text: the note is only its files.
        const body = blank ? '' : sent;
        form.transform((data) =>
            withFiles
                ? { record_type: data.type, record_id: data.id, body, mentions, files: sending }
                : { ...data, mentions },
        );
        let failed = false;
        const refuse = (message: string) => {
            failed = true;
            toast.error(message);
            return false;
        };
        const postError = withFiles ? attachmentPostError : notePostError;
        form.post(withFiles ? `/${company.code}/attachments` : `/${company.code}/notes`, {
            // A sync visit would cancel the record's Save, or be cancelled by it after the server
            // saved the note (and a note can't be deleted).
            async: true,
            preserveScroll: true,
            // The record page's own forms have fields too: this one's errors come back under its name.
            errorBag: 'note',
            // Only the timeline changes; the page's forms keep what is being typed in them.
            // `status` carries the notice of an expired session (sent back without saving anything).
            only: ['notes', 'status'],
            forceFormData: withFiles,
            onHttpException: (response) => refuse(postError(response.status)),
            onNetworkError: () => refuse(postError(0)),
            onSuccess: (page) => {
                if (failed) return;
                const cameBack = withFiles
                    ? attachmentsCameBack(page.props.notes, before, serverTrim(body), sending.length)
                    : noteCameBack(page.props.notes, before, sent);
                if (!cameBack) {
                    const status = page.props.status;
                    toast.error(typeof status === 'string' && status !== '' ? status : postError(0));
                    return;
                }
                if (withFiles) setPolls(0);
                form.reset('body');
                form.clearErrors();
                setPicked([]);
                setQuery(null);
                setFiles([]);
                setRefused([]);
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

    const acceptsDrop = canAttach && !busy;
    const isFileDrag = (event: React.DragEvent) => event.dataTransfer.types.includes('Files');

    return (
        <form
            onSubmit={submit}
            className="flex flex-col gap-2"
            aria-label="Log note"
            // A file dragged over the box never reaches the browser, which would open it and leave
            // the page; only a box that takes files now (paperclip shown, nothing running) adds them.
            onDragOver={(event) => {
                if (!isFileDrag(event)) return;
                event.preventDefault();
                event.dataTransfer.dropEffect = acceptsDrop ? 'copy' : 'none';
                setDragging(acceptsDrop);
            }}
            onDragLeave={(event) => {
                if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDragging(false);
            }}
            onDrop={(event) => {
                if (!isFileDrag(event)) return;
                event.preventDefault();
                setDragging(false);
                if (acceptsDrop) addFiles(Array.from(event.dataTransfer.files));
            }}
        >
            {keepPolling(notes, polls) && <PollWhileProcessing onPoll={() => setPolls((count) => count + 1)} />}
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
                    className={cn('max-h-64 min-h-16 resize-none', dragging && 'border-dashed border-ring bg-muted/50')}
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
                {dragging && (
                    <div className="pointer-events-none absolute inset-0 flex items-center justify-center rounded-md border border-dashed border-ring bg-background/90 text-sm text-muted-foreground">
                        Drop files to attach
                    </div>
                )}
            </div>
            {files.length > 0 && (
                <ul className="flex flex-col gap-1" aria-label="Files to attach">
                    {files.map((file, index) => (
                        <li key={`${file.name}-${file.size}-${file.lastModified}`} className="flex flex-col gap-1">
                            <FileChip
                                file={file}
                                invalid={perFile.has(index)}
                                disabled={busy}
                                onRemove={() => dropFile(index)}
                            />
                            {perFile.has(index) && <FieldError>{perFile.get(index)}</FieldError>}
                        </li>
                    ))}
                </ul>
            )}
            {refused.length > 0 && (
                <FieldError>
                    {refused.map((message, index) => (
                        <span key={index} className="block">
                            {message}
                        </span>
                    ))}
                </FieldError>
            )}
            {uploading && (
                <div className="flex items-center gap-2 text-xs text-muted-foreground">
                    <div
                        role="progressbar"
                        aria-label="Uploading files"
                        aria-valuemin={0}
                        aria-valuemax={100}
                        aria-valuenow={percent}
                        className="h-1 flex-1 overflow-hidden rounded-full bg-muted"
                    >
                        <div
                            className="h-full bg-primary transition-[width] duration-150"
                            style={{ width: `${percent ?? 0}%` }}
                        />
                    </div>
                    <span className="tabular-nums">{percent === undefined ? 'Uploading…' : `${percent}%`}</span>
                </div>
            )}
            <FieldError id={errorId}>{error}</FieldError>
            <span role="status" className="sr-only">
                {tooLong ? `Over the limit of ${NOTE_MAX_CHARS.toLocaleString()} characters.` : ''}
            </span>
            <div className="flex items-center justify-end gap-3">
                {canAttach && (
                    <>
                        <input
                            ref={fileInput}
                            type="file"
                            multiple
                            accept={ATTACHMENT_ACCEPT}
                            className="sr-only"
                            tabIndex={-1}
                            aria-hidden="true"
                            onChange={(event) => {
                                const chosen = Array.from(event.target.files ?? []);
                                // Cleared so choosing the same file again (after removing it) still adds it.
                                event.target.value = '';
                                addFiles(chosen);
                            }}
                        />
                        <Tooltip>
                            <TooltipTrigger
                                render={
                                    <Button
                                        type="button"
                                        variant="ghost"
                                        size="icon-sm"
                                        className="mr-auto aria-disabled:opacity-50 aria-disabled:hover:bg-transparent"
                                        disabled={busy}
                                        focusableWhenDisabled
                                        onClick={() => fileInput.current?.click()}
                                        aria-label="Attach files"
                                        aria-describedby={attachHintId}
                                    />
                                }
                            >
                                <PaperclipIcon />
                            </TooltipTrigger>
                            <TooltipContent className="flex-col items-start gap-0.5">
                                <span>Attach files</span>
                                <span className="text-background/70">{ATTACHMENT_HINT}</span>
                            </TooltipContent>
                        </Tooltip>
                        {/* Base UI tooltips aren't read out, so the limits reach screen readers here. */}
                        <span id={attachHintId} className="sr-only">
                            {ATTACHMENT_HINT}
                        </span>
                    </>
                )}
                {length >= NOTE_COUNT_FROM && (
                    <span
                        className={cn('text-xs tabular-nums', tooLong ? 'text-destructive' : 'text-muted-foreground')}
                    >
                        {length.toLocaleString()} / {NOTE_MAX_CHARS.toLocaleString()}
                    </span>
                )}
                <Button type="submit" size="sm" disabled={empty || tooLong || busy} aria-busy={form.processing}>
                    {form.processing && <Spinner data-icon="inline-start" />}
                    Log note
                </Button>
            </div>
        </form>
    );
}

/** Reloads the page's notes every 2 seconds while an image is processing; unmounting stops it. */
function PollWhileProcessing({ onPoll }: { onPoll: () => void }) {
    // Read on each reload, so the latest `onPoll` counts it.
    usePoll(POLL_EVERY_MS, () => ({ only: ['notes'], onStart: onPoll }));
    return null;
}

/** A picked file waiting to be posted: icon, name, size and × to take it off. */
function FileChip({
    file,
    invalid,
    disabled,
    onRemove,
}: {
    file: File;
    invalid: boolean;
    disabled: boolean;
    onRemove: () => void;
}) {
    const Icon = file.type === 'application/pdf' || file.name.toLowerCase().endsWith('.pdf') ? FileTextIcon : ImageIcon;

    return (
        <div
            className={cn(
                'flex h-8 items-center gap-2 rounded-md border pr-1 pl-2 text-sm',
                invalid && 'border-destructive',
            )}
        >
            <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
            <span className="min-w-0 flex-1 truncate">{file.name}</span>
            <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{formatFileSize(file.size)}</span>
            <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                disabled={disabled}
                onClick={onRemove}
                aria-label={`Remove ${file.name}`}
            >
                <XIcon />
            </Button>
        </div>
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
