import { useLayoutEffect, useState } from 'react';

import { isStuck, scrollEdges, stableViewport, tableMaxHeight, type Viewport } from '@/lib/table-scroll';

/** What the list table draws from its scroll area's measurements. */
export interface TableScroll {
    /** More of the table to the left / right: a scroll shadow shows on that side. */
    left: boolean;
    right: boolean;
    /** The pinned link column sits at the left edge with columns sliding under it. */
    stuck: boolean;
    /** The width of the pinned checkbox column, where the link column pins. */
    pinLeft: number;
    maxHeight: number | null;
    headerHeight: number;
    /** Classic (non-overlay) scrollbars take room inside the scroll area; shadows sit beside them. */
    scrollbarRight: number;
    scrollbarBottom: number;
}

const INITIAL: TableScroll = {
    left: false,
    right: false,
    stuck: false,
    pinLeft: 0,
    maxHeight: null,
    headerHeight: 0,
    scrollbarRight: 0,
    scrollbarBottom: 0,
};

function same(a: TableScroll, b: TableScroll) {
    return (Object.keys(a) as (keyof TableScroll)[]).every((key) => a[key] === b[key]);
}

/**
 * Measures the list table's scroll area on scroll, on resize and whenever the table or the page
 * above it changes size (the column chooser, new rows, filter chips). Pass the ref callback to the
 * scroll area; it marks its pinned cells with `data-pin="select"` and `data-pin="link"`.
 */
export function useTableScroll(): [(element: HTMLDivElement | null) => void, TableScroll] {
    const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
    const [scroll, setScroll] = useState<TableScroll>(INITIAL);

    useLayoutEffect(() => {
        if (!scroller) return;
        let viewport: Viewport | null = null;
        let frame = 0;
        // The inset layout's rounded content box keeps a margin below it (none on phones).
        const inset = scroller.closest<HTMLElement>('[data-slot="sidebar-inset"]');

        const measure = () => {
            frame = 0;
            viewport = stableViewport(viewport, { width: window.innerWidth, height: window.innerHeight });
            const box = scroller.getBoundingClientRect();
            const select = scroller.querySelector<HTMLElement>('thead [data-pin="select"]');
            const link = scroller.querySelector<HTMLElement>('thead [data-pin="link"]');
            const pinLeft = select?.getBoundingClientRect().width ?? 0;
            const linkLeft = link ? link.getBoundingClientRect().left - box.left : 0;
            const next: TableScroll = {
                ...scrollEdges(scroller),
                stuck: link !== null && isStuck(scroller.scrollLeft, linkLeft, pinLeft),
                pinLeft,
                maxHeight: tableMaxHeight(
                    viewport.height,
                    box.top + window.scrollY,
                    inset ? parseFloat(window.getComputedStyle(inset).marginBottom) || 0 : 0,
                ),
                headerHeight: scroller.querySelector('thead')?.offsetHeight ?? 0,
                scrollbarRight: scroller.offsetWidth - scroller.clientWidth,
                scrollbarBottom: scroller.offsetHeight - scroller.clientHeight,
            };
            setScroll((previous) => (same(previous, next) ? previous : next));
        };

        // Scrolling fires faster than frames: measure once per frame.
        const onScroll = () => {
            if (frame === 0) frame = window.requestAnimationFrame(measure);
        };

        measure();
        scroller.addEventListener('scroll', onScroll, { passive: true });
        window.addEventListener('resize', measure);
        const observer = new ResizeObserver(measure);
        observer.observe(scroller);
        const table = scroller.querySelector('table');
        if (table) observer.observe(table);
        // The toolbar above (filter chips, the bulk bar) moves where the table starts.
        observer.observe(document.body);
        return () => {
            scroller.removeEventListener('scroll', onScroll);
            if (frame !== 0) window.cancelAnimationFrame(frame);
            window.removeEventListener('resize', measure);
            observer.disconnect();
        };
    }, [scroller]);

    return [setScroller, scroll];
}
