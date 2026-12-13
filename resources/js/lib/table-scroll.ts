/** A list table's scroll area, as the browser measures it. */
export interface ScrollBox {
    scrollLeft: number;
    scrollWidth: number;
    clientWidth: number;
}

/** Whether there is more of the table to the left or right, so a scroll shadow shows on that side. */
export function scrollEdges({ scrollLeft, scrollWidth, clientWidth }: ScrollBox) {
    // Zoomed pages report fractional positions: allow a pixel either way.
    return { left: scrollLeft > 1, right: scrollLeft + clientWidth < scrollWidth - 1 };
}

/** Whether the pinned link column has reached its place at the left edge (other columns slide under it). */
export function isStuck(scrollLeft: number, linkLeft: number, pinLeft: number) {
    return scrollLeft > 1 && linkLeft <= pinLeft + 1;
}

/** Room kept below the table for the pagination and the page's bottom padding. */
export const TABLE_BOTTOM_ROOM = 88;
/** The least a table gets, so a tall toolbar on a phone still leaves rows to read (the page scrolls instead). */
export const TABLE_MIN_HEIGHT = 288;

/**
 * The table's own scroll height: the rest of the viewport below where the table starts in the
 * page, so its sideways scrollbar and the pagination stay on screen. `bottomMargin` is the space
 * under the page's content box (the inset sidebar layout's 8px margin from `md` up).
 */
export function tableMaxHeight(viewportHeight: number, top: number, bottomMargin = 0) {
    return Math.max(TABLE_MIN_HEIGHT, Math.floor(viewportHeight - top - TABLE_BOTTOM_ROOM - bottomMargin));
}

export interface Viewport {
    width: number;
    height: number;
}

/** A height change smaller than this, at the same width, is a phone's address bar showing or hiding. */
export const VIEWPORT_JITTER = 120;

/**
 * The viewport the table's height is based on: a phone's address bar sliding in and out (a small
 * height-only change) keeps the previous one, so the table doesn't jump while the page scrolls.
 */
export function stableViewport(previous: Viewport | null, current: Viewport): Viewport {
    if (previous && previous.width === current.width && Math.abs(previous.height - current.height) < VIEWPORT_JITTER) {
        return previous;
    }
    return current;
}
