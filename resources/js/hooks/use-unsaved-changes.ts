import type { PendingVisit } from '@inertiajs/core';
import { router } from '@inertiajs/react';
import { useEffect, useRef, useSyncExternalStore } from 'react';

import {
    answeringGuard,
    homeEntry,
    isLeavingVisit,
    landsOn,
    offersSave,
    reissue,
    shouldLeave,
    stepTo,
    type AwaitedStep,
    type Guard,
    type LeaveChoice,
} from '@/lib/unsaved-changes';

export type { LeaveChoice } from '@/lib/unsaved-changes';

export interface UnsavedChangesOptions {
    /** The page's Save, for the dialog's Save: resolves `true` only once it saved. */
    save?: () => Promise<boolean>;
    /** Back to what was loaded, run on Discard before the page is left. */
    discard?: () => void;
    /** False while the page can't save (another step is running): the dialog offers no Save. */
    canSaveNow?: boolean;
}

/**
 * Warns before leaving a page with unsaved changes. An Inertia visit to another page (a link, the
 * sidebar, the record arrows, ⌘K, Log out) and the browser's Back and Forward are held while
 * `UnsavedChangesDialog` asks: Save (when `save` is given; leaves only if it saved), Discard or
 * Stay. Closing or reloading the tab gets the browser's own prompt. Saves, partial reloads,
 * prefetches and `async` side posts go through. `useRecordSave` calls it for every record page.
 */
export function useUnsavedChanges(isDirty: boolean, options: UnsavedChangesOptions = {}) {
    const latest = useRef(options);
    useEffect(() => {
        latest.current = options;
    });
    const canSave = options.save !== undefined;
    const canSaveNow = options.canSaveNow ?? true;
    const registered = useRef<Guard | null>(null);

    useEffect(() => {
        if (!isDirty) return;
        listenForLeaving();
        const guard: Guard = {
            discard: () => latest.current.discard?.(),
            canSaveNow: () => latest.current.canSaveNow ?? true,
        };
        if (canSave) guard.save = () => latest.current.save?.() ?? Promise.resolve(false);
        registered.current = guard;
        const remove = addGuard(guard);
        return () => {
            registered.current = null;
            remove();
        };
    }, [isDirty, canSave]);

    // The dialog may be open when the page's other step starts or ends: its Save follows.
    useEffect(() => {
        if (registered.current) refreshShown(registered.current);
    }, [canSaveNow]);
}

/** What the dialog shows; `open` turns false on an answer while the rest stays for the closing animation. */
export interface LeaveRequest {
    open: boolean;
    canSave: boolean;
    /** Where the focus was when the dialog opened, for Stay. */
    focus: HTMLElement | null;
}

/** The dialog's state, for `UnsavedChangesDialog`. */
export function useLeaveRequest(): LeaveRequest {
    return useSyncExternalStore(
        subscribe,
        () => shown,
        () => closed,
    );
}

/**
 * The dialog's answer (`shouldLeave`): Stay keeps the page; Discard resets the page's forms and
 * leaves; Save leaves once the save went through. While the dialog's Save runs, other leaving
 * visits are held without asking again.
 */
export async function answerLeave(choice: LeaveChoice) {
    const current = pending;
    if (!current || answering) return;
    setPending(null);
    const { guard } = current;
    answering = true;
    let leave: boolean;
    try {
        const save = guard.save;
        leave = await shouldLeave(choice, save && offersSave(guard) ? save : undefined);
        if (leave && choice === 'discard') guard.discard?.();
    } finally {
        answering = false;
    }
    if (leave) proceed(current.leave);
}

/** A Back or Forward that was undone: the history entry the user wanted. */
interface Traversal {
    key: string;
    url: string | null;
}

type Leave = { visit: PendingVisit } | { traversal: Traversal };

interface Pending {
    guard: Guard;
    leave: Leave;
}

const closed: LeaveRequest = { open: false, canSave: false, focus: null };
let shown = closed;
let pending: Pending | null = null;
const subscribers = new Set<() => void>();

function subscribe(listener: () => void) {
    subscribers.add(listener);
    return () => subscribers.delete(listener);
}

function notify() {
    subscribers.forEach((listener) => listener());
}

function setPending(next: Pending | null) {
    pending = next;
    shown = next
        ? {
              open: true,
              canSave: offersSave(next.guard),
              focus: document.activeElement instanceof HTMLElement ? document.activeElement : null,
          }
        : { ...shown, open: false };
    notify();
}

function refreshShown(guard: Guard) {
    if (pending?.guard !== guard) return;
    const canSave = offersSave(guard);
    if (canSave === shown.canSave) return;
    shown = { ...shown, canSave };
    notify();
}

const dirtyGuards = new Set<Guard>();

function addGuard(guard: Guard) {
    dirtyGuards.add(guard);
    if (dirtyGuards.size === 1) window.addEventListener('beforeunload', onBeforeUnload);

    return () => {
        dirtyGuards.delete(guard);
        if (dirtyGuards.size === 0) window.removeEventListener('beforeunload', onBeforeUnload);
        if (pending?.guard === guard) setPending(null);
    };
}

/** Set while a held visit or traversal goes on after Save or Discard: the page is leaving on purpose. */
let leaving = false;
/** The held visit sent again, while it runs: its `finish` ends `leaving` (cancelled or done). */
let leavingVisitId: string | null = null;
/** The next `before` event is the held visit sent again. */
let letNextVisitThrough = false;
/** The dialog's Save is running: leaving visits wait without a second dialog. */
let answering = false;
/** The step the guard sent through history, until the popstate that lands on its entry. */
let awaited: AwaitedStep | null = null;
/** The entry a Back or Forward left, from the Navigation API (which fires before popstate). */
let traversedFrom: HistoryEntryLike | null = null;

function onBeforeUnload(event: BeforeUnloadEvent) {
    if (!leaving) event.preventDefault();
}

function onBefore(event: CustomEvent<{ visit: PendingVisit }>) {
    const visit = event.detail.visit;
    if (letNextVisitThrough) {
        letNextVisitThrough = false;
        leavingVisitId = visit.id;
        return;
    }
    if (!isLeavingVisit(visit)) return;
    if (answering) {
        event.preventDefault();
        return;
    }
    const guard = answeringGuard(dirtyGuards);
    if (!guard) return;
    event.preventDefault();
    if (!pending) setPending({ guard, leave: { visit } });
}

/**
 * Back and Forward: the browser has already moved, so the guard goes back to the page's entry
 * (before Inertia swaps the page, which would drop the edits) and asks. It runs before Inertia's
 * own popstate listener because it listens in the capture phase. It needs the Navigation API to
 * know which entry the page is on; without it, Back and Forward leave as before.
 */
function onPopstate(event: PopStateEvent) {
    const left = traversedFrom;
    traversedFrom = null;
    const landed = navigationApi()?.currentEntry ?? null;
    const step = awaited;
    awaited = null;
    if (landsOn(step, landed?.key ?? null)) {
        if (step.undo) event.stopImmediatePropagation();
        return;
    }
    // A state without a page is a change of the URL's hash, which Inertia leaves alone too.
    if (!landed || !(event.state as { page?: unknown } | null)?.page) return;
    const home = homeEntry(step, left?.key ?? null);
    const guard = answeringGuard(dirtyGuards);
    if (home === null || (!guard && !answering)) return;
    const back = stepTo(entryIndex(home), landed.index);
    if (back === null) return;

    event.stopImmediatePropagation();
    awaited = { key: home, undo: true };
    traverse(home, back);
    if (guard && !pending && !answering) {
        setPending({ guard, leave: { traversal: { key: landed.key, url: landed.url } } });
    }
}

function proceed(leave: Leave) {
    leaving = true;
    if ('visit' in leave) {
        const { href, options } = reissue(leave.visit);
        visitThrough(() => router.visit(href, options));
        return;
    }
    const navigation = navigationApi();
    const now = navigation?.currentEntry;
    const index = entryIndex(leave.traversal.key);
    const step = now ? stepTo(index, now.index) : null;
    if (step !== null) {
        awaited = { key: leave.traversal.key, undo: false };
        traverse(leave.traversal.key, step, () => {
            leaving = false;
        });
    } else if (leave.traversal.url) {
        const url = leave.traversal.url;
        visitThrough(() => router.visit(url));
    } else {
        leaving = false;
    }
}

function visitThrough(send: () => void) {
    letNextVisitThrough = true;
    try {
        send();
    } catch (error) {
        leaving = false;
        leavingVisitId = null;
        throw error;
    } finally {
        letNextVisitThrough = false;
    }
}

/**
 * To the entry by key, so a second Back pressed before the first undo landed still ends on the
 * page's entry (`history.go` counts from wherever the history is when it runs).
 */
function traverse(key: string, step: number, failed?: () => void) {
    const navigation = navigationApi();
    if (!navigation?.traverseTo) {
        window.history.go(step);
        return;
    }
    const result = navigation.traverseTo(key);
    result.committed.catch(() => failed?.());
    result.finished.catch(() => undefined);
}

function entryIndex(key: string): number | null {
    return (
        navigationApi()
            ?.entries()
            .find((entry) => entry.key === key)?.index ?? null
    );
}

interface HistoryEntryLike {
    key: string;
    index: number;
    url: string | null;
}

interface NavigationLike extends EventTarget {
    currentEntry: HistoryEntryLike | null;
    entries(): HistoryEntryLike[];
    traverseTo?(key: string): { committed: Promise<unknown>; finished: Promise<unknown> };
}

interface EntryChange extends Event {
    navigationType: 'push' | 'replace' | 'reload' | 'traverse' | null;
    from: HistoryEntryLike;
}

/** The Navigation API (not yet in TypeScript's DOM types); missing in older browsers. */
function navigationApi(): NavigationLike | undefined {
    return (window as unknown as { navigation?: NavigationLike }).navigation;
}

let listening = false;

/**
 * The page-wide listeners, idle while nothing is unsaved. `app.tsx` also adds them before Inertia
 * starts, as a fallback: the popstate listener is in the capture phase, so it runs before
 * Inertia's in any case.
 */
export function listenForLeaving() {
    if (listening) return;
    listening = true;
    router.on('before', onBefore);
    // The page changed: leaving is over.
    router.on('navigate', () => {
        leaving = false;
        leavingVisitId = null;
    });
    // The held visit sent again ended without a new page (cancelled, or an error page).
    router.on('finish', (event) => {
        if (event.detail.visit.id !== leavingVisitId) return;
        leaving = false;
        leavingVisitId = null;
    });
    window.addEventListener('popstate', onPopstate, true);
    navigationApi()?.addEventListener('currententrychange', (event) => {
        const change = event as EntryChange;
        traversedFrom = change.navigationType === 'traverse' ? change.from : null;
    });
}
