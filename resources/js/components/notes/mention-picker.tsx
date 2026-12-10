import { type RefObject, useLayoutEffect, useState } from 'react';
import { createPortal } from 'react-dom';

import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import type { RecordViewer } from '@/types/notes';

interface Props {
    /** The note's textarea, which the picker sits under (or over, near the bottom of the window). */
    anchor: RefObject<HTMLTextAreaElement | null>;
    listId: string;
    loading: boolean;
    failed: boolean;
    matches: RecordViewer[];
    highlighted: RecordViewer | undefined;
    companyName: string;
    onChoose: (viewer: RecordViewer) => void;
    onHighlight: (index: number) => void;
}

/** Room the picker wants below the note before it opens above it instead. */
const ROOM_BELOW = 240;
const GAP = 4;

/** Where the picker goes: fixed to the window, so a card's `overflow-hidden` never clips it. */
function placeUnder(anchor: HTMLElement): React.CSSProperties {
    const rect = anchor.getBoundingClientRect();
    const below = window.innerHeight - rect.bottom;
    const above = below < ROOM_BELOW && rect.top > below;
    return {
        position: 'fixed',
        left: rect.left,
        width: rect.width,
        ...(above ? { bottom: window.innerHeight - rect.top + GAP } : { top: rect.bottom + GAP }),
    };
}

/**
 * The `@` picker: this company's people who can view the record, as a listbox the textarea drives
 * (`aria-activedescendant`); the focus never leaves the note. Rendered in a portal and kept next to
 * the note while the page or a scroll box scrolls. Mount it only while open (never on the server).
 */
export function MentionPicker({
    anchor,
    listId,
    loading,
    failed,
    matches,
    highlighted,
    companyName,
    onChoose,
    onHighlight,
}: Props) {
    const [style, setStyle] = useState<React.CSSProperties | null>(null);

    useLayoutEffect(() => {
        const place = () => {
            if (anchor.current) setStyle(placeUnder(anchor.current));
        };
        place();
        window.addEventListener('scroll', place, { capture: true, passive: true });
        window.addEventListener('resize', place);
        return () => {
            window.removeEventListener('scroll', place, { capture: true });
            window.removeEventListener('resize', place);
        };
    }, [anchor]);

    if (style === null) return null;

    return createPortal(
        <div
            style={style}
            className="z-50 max-h-60 overflow-y-auto rounded-lg bg-popover p-1 text-sm text-popover-foreground shadow-md ring-1 ring-foreground/10"
            // Keeps the focus (and the caret) in the note while picking with the mouse.
            onMouseDown={(event) => event.preventDefault()}
        >
            {loading && (
                <p className="flex items-center gap-2 px-2 py-1.5 text-muted-foreground">
                    <Spinner className="size-3.5" aria-hidden="true" /> Loading people…
                </p>
            )}
            {failed && <p className="px-2 py-1.5 text-destructive">The people couldn’t be loaded. Try again.</p>}
            {!loading && !failed && matches.length === 0 && (
                <p className="px-2 py-1.5 text-muted-foreground">Nobody by that name can see this in {companyName}.</p>
            )}
            {matches.length > 0 && (
                <ul id={listId} role="listbox" aria-label="People who can see this record">
                    {matches.map((viewer, index) => (
                        <li
                            key={viewer.id}
                            id={`${listId}-${viewer.id}`}
                            role="option"
                            aria-selected={viewer === highlighted}
                            className={cn(
                                'cursor-default rounded-md px-2 py-1.5',
                                viewer === highlighted && 'bg-accent text-accent-foreground',
                            )}
                            onClick={() => onChoose(viewer)}
                            onMouseMove={() => onHighlight(index)}
                        >
                            {viewer.name}
                        </li>
                    ))}
                </ul>
            )}
        </div>,
        document.body,
    );
}
