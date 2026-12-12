import type { InertiaFormProps } from '@inertiajs/react';

import { cameBackExpired } from './unsaved-changes';

/**
 * The one Save of a record page, which saves its parts (the shared record, then this company's
 * settings) one request after the other. `hooks/use-record-save.ts` runs it.
 */

/** How one part's save ended: sent and accepted, refused (errors, 403), or never sent (confirm cancelled). */
export type SaveResult = 'saved' | 'refused' | 'cancelled';

export interface SaveStep {
    /** The form differs from what was loaded or last saved. */
    dirty: boolean;
    /** The user may edit this part; a read-only part is never sent. */
    editable: boolean;
    /** Sent even when clean: the Create of a new record, which shows the missing fields. */
    always?: boolean;
}

/** The parts Save sends, in page order: the editable ones that changed (or are always sent). */
export function saveSteps<T extends SaveStep>(parts: T[]): T[] {
    return parts.filter((part) => part.editable && (part.dirty || part.always === true));
}

/**
 * Runs each save after the previous one finished, and stops at the first that wasn't saved: a
 * refused or cancelled shared save never sends the settings. `'saved'` when every step was.
 */
export async function runInOrder(steps: (() => Promise<SaveResult>)[]): Promise<SaveResult> {
    for (const step of steps) {
        const result = await step();
        if (result !== 'saved') return result;
    }
    return 'saved';
}

/** The visit options of `form.put`/`form.post`. */
export type SubmitOptions = NonNullable<Parameters<InertiaFormProps<Record<string, never>>['put']>[1]>;

/** The form being sent, so an expired save can keep its defaults (Inertia would set them to the data). */
export type SentForm = Pick<InertiaFormProps<any>, 'setDefaults'>;

/**
 * Wraps `form.put`/`form.post` (which return nothing) in a Promise settled when the visit finishes,
 * so the next part starts only then. A 403 or 500 page, a network failure and an expired session
 * count as refused, and the part's own `onSuccess` doesn't run for them (Inertia calls it after
 * rendering the error page, and for the page an expired session is sent back to). Pass the `form`
 * so an expired save leaves it dirty: Inertia otherwise takes the sent data as its new defaults.
 */
export function submitPart(
    send: (options: SubmitOptions) => void,
    options: SubmitOptions = {},
    form?: SentForm,
): Promise<SaveResult> {
    return new Promise((resolve) => {
        let result: SaveResult | null = null;
        send({
            ...options,
            onHttpException: (response) => {
                result = 'refused';
                return options.onHttpException?.(response);
            },
            onNetworkError: (error) => {
                result = 'refused';
                return options.onNetworkError?.(error);
            },
            onError: (errors) => {
                result ??= 'refused';
                return options.onError?.(errors);
            },
            onCancel: () => {
                result ??= 'cancelled';
                return options.onCancel?.();
            },
            onSuccess: (page) => {
                if (result !== null) return;
                // An expired session (419) comes back as the page again, with a notice and nothing
                // saved: the part's own `onSuccess` would mark the edits as saved.
                if (cameBackExpired(page.props as Record<string, unknown> | undefined)) {
                    result = 'refused';
                    // Setting no field still counts as setting them, so the form stays dirty.
                    form?.setDefaults({});
                    return;
                }
                result = 'saved';
                return options.onSuccess?.(page);
            },
            onFinish: (visit) => {
                options.onFinish?.(visit);
                // A visit that ended some other way (a full reload after a new deploy) stops the save.
                resolve(result ?? 'cancelled');
            },
        });
    });
}

/** How a one-part record page sends its form: Create posts to the list, Save puts to the record. */
export interface OnePartRequest {
    method: 'post' | 'put';
    url: string;
    /** Save stays on the record, so it keeps the scroll; Create opens the new record at the top. */
    preserveScroll: boolean;
}

/** The request of a one-part record page; `updateUrl` is `null` on a new record. */
export function onePartRequest(createUrl: string, updateUrl: string | null): OnePartRequest {
    return updateUrl === null
        ? { method: 'post', url: createUrl, preserveScroll: false }
        : { method: 'put', url: updateUrl, preserveScroll: true };
}

/** The fields of `data` that differ from `baseline`: a form sends only what the user changed. */
export function changedFields<T extends object>(data: T, baseline: T): Partial<T> {
    return Object.fromEntries(
        Object.entries(data).filter(([field, value]) => value !== baseline[field as keyof T]),
    ) as Partial<T>;
}

/**
 * The form after the server answered: every field the user hasn't touched since `baseline` (what
 * the form was built from, or sent) takes the server's `latest` value; edits are kept.
 */
export function keepEdits<T extends object>(current: T, baseline: T, latest: T): T {
    const next = { ...current };
    for (const field of Object.keys(latest) as (keyof T)[]) {
        if (current[field] === baseline[field]) next[field] = latest[field];
    }
    return next;
}

type KeyPress = Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'metaKey' | 'shiftKey' | 'altKey'>;

/**
 * Ctrl+S or ⌘+S, in either letter case, or the S key on a non-Latin layout.
 * The browser's own save dialog is stopped for every one of these, held-down repeats included.
 */
export function isSaveKey(event: KeyPress): boolean {
    // Some keydowns (Chrome autofill) carry no key at all.
    const key = typeof event.key === 'string' ? event.key : '';
    // The physical key only on layouts that type no Latin letter: on Colemak or Dvorak it types r
    // or o, and Ctrl+R or Ctrl+O must keep their meaning.
    const letter = /^[a-z]$/i.test(key) ? key.toLowerCase() === 's' : event.code === 'KeyS';
    return letter && (event.ctrlKey || event.metaKey) && !event.shiftKey && !event.altKey;
}

/** A save key press that should run Save: not a key held down, not while an input method is composing. */
export function isSaveShortcut(event: KeyPress & Pick<KeyboardEvent, 'repeat' | 'isComposing'>): boolean {
    return isSaveKey(event) && !event.repeat && !event.isComposing;
}
