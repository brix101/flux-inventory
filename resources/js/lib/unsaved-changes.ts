/**
 * The pure parts of the unsaved-changes guard (`hooks/use-unsaved-changes.ts`): which Inertia
 * visits leave the page, how a held visit is sent again, which page guard answers the dialog, and
 * whether the dialog's answer goes on to where the user was going.
 */

/** The fields of Inertia's pending visit (the `before` event's `visit`) the guard reads. */
export interface VisitShape {
    id: string;
    url: URL;
    method: string;
    prefetch: boolean;
    async: boolean;
    only: string[];
    except: string[];
    reset: string[];
    completed: boolean;
    cancelled: boolean;
    interrupted: boolean;
}

/** Log out (the user menu's `router.post('/logout')`): the one post that leaves the page. */
export function isLogoutVisit(visit: Pick<VisitShape, 'method' | 'url'>): boolean {
    return visit.method === 'post' && visit.url.pathname === '/logout';
}

/**
 * A visit that opens another page: a plain GET, or Log out. Saves and other posts, partial reloads
 * (deferred props, the record arrows' neighbours), prefetches and `async: true` side requests stay
 * on it.
 */
export function isLeavingVisit(visit: VisitShape): boolean {
    if (isLogoutVisit(visit)) return true;
    const partialReload = visit.only.length > 0 || visit.except.length > 0 || visit.reset.length > 0;
    return visit.method === 'get' && !visit.prefetch && !visit.async && !partialReload;
}

/**
 * The same visit again, after Save or Discard: its URL (a GET's data is already in its query) and
 * the options it was made with, without the bookkeeping Inertia gives each new visit. Only options:
 * the visit's own callbacks (`onSuccess` and the like) aren't part of it, so they aren't kept.
 */
export function reissue<V extends VisitShape>(visit: V) {
    const { id: _id, url, completed: _completed, cancelled: _cancelled, interrupted: _interrupted, ...options } = visit;
    return { href: url.href, options };
}

/** A page's part in the guard: it has unsaved changes, and maybe a Save the dialog can run. */
export interface Guard {
    save?: () => Promise<boolean>;
    /** Back to what was loaded, before the page is left on Discard. */
    discard?: () => void;
    /** False while the page can't save (another step is running): the dialog offers no Save. */
    canSaveNow?: () => boolean;
}

/**
 * The guard the dialog speaks for, among those with unsaved changes: the first that can save (the
 * record's one Save), else any. `null` when nothing on the page is unsaved.
 */
export function answeringGuard<G extends Guard>(dirty: Iterable<G>): G | null {
    let first: G | null = null;
    for (const guard of dirty) {
        if (guard.save) return guard;
        first ??= guard;
    }
    return first;
}

/** The dialog offers Save: the page has one and can run it now. */
export function offersSave(guard: Guard): boolean {
    return guard.save !== undefined && (guard.canSaveNow?.() ?? true);
}

export type LeaveChoice = 'save' | 'discard' | 'stay';

/**
 * Whether the page goes on to where the user was going: Stay keeps it, Discard leaves, Save leaves
 * only once it saved (refused, cancelled or no Save to run keeps the page).
 */
export async function shouldLeave(choice: LeaveChoice, save?: () => Promise<boolean>): Promise<boolean> {
    if (choice === 'stay') return false;
    if (choice === 'discard') return true;
    return save ? (await save()) === true : false;
}

/**
 * A page that came back with the expired-session notice (`status`, `app.rs`): the 419 was sent back
 * to the page without saving, though Inertia reports it as a success. `submitPart` refuses it.
 */
export function cameBackExpired(props: Record<string, unknown> | undefined): boolean {
    return typeof props?.status === 'string' && props.status !== '';
}

/**
 * The step to the entry the user wanted (by its index, found by key) from where the history is now.
 * `null` when the entry is gone (a Create pushed a new entry, which drops the forward ones) or it's
 * the current one: then the page visits its URL instead.
 */
export function stepTo(targetIndex: number | null, currentIndex: number): number | null {
    if (targetIndex === null || targetIndex === currentIndex) return null;
    return targetIndex - currentIndex;
}

/**
 * A history step the guard made itself, awaited on the entry it aims at (by key): the undo of a
 * Back or Forward (`undo`, nobody handles it), or the wanted traversal after Save or Discard
 * (Inertia handles it).
 */
export interface AwaitedStep {
    key: string;
    undo: boolean;
}

/** The popstate is the awaited step landing: the browser is now on the entry it aimed at. */
export function landsOn(step: AwaitedStep | null, currentKey: string | null): step is AwaitedStep {
    return step !== null && currentKey !== null && step.key === currentKey;
}

/**
 * The entry the page with unsaved changes is on: the one an undo still on its way aims at (another
 * Back came first, so the entry just left isn't the page's), else the one just left.
 */
export function homeEntry(undoingTo: AwaitedStep | null, leftKey: string | null): string | null {
    return undoingTo?.undo ? undoingTo.key : leftKey;
}
