import { Fragment, memo } from 'react';

import { noteSegments } from '@/lib/notes';
import type { Mention } from '@/types/notes';

/**
 * A note's plain text: line breaks kept, the people it names highlighted, web links opening in a
 * new tab. Built from React text and `<a>` elements only, so nothing in a note is read as HTML. A
 * link reads left to right whatever text surrounds it (`dir="ltr"` isolates it from bidi
 * reordering), shows its real address on hover, and a disguised one shows its parsed address.
 */
export const NoteText = memo(function NoteText({ body, mentions }: { body: string; mentions: Mention[] }) {
    return (
        <p className="break-words whitespace-pre-wrap">
            {noteSegments(body, mentions).map((segment, index) => {
                switch (segment.kind) {
                    case 'mention':
                        return (
                            <span key={index} className="rounded bg-primary/10 px-0.5 font-medium text-primary">
                                {segment.text}
                            </span>
                        );
                    case 'link':
                        return (
                            <a
                                key={index}
                                href={segment.href}
                                title={segment.href}
                                dir="ltr"
                                target="_blank"
                                rel="noopener noreferrer"
                                className="text-primary underline underline-offset-2 hover:no-underline"
                            >
                                {segment.label}
                            </a>
                        );
                    default:
                        return <Fragment key={index}>{segment.text}</Fragment>;
                }
            })}
        </p>
    );
});
