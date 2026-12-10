import type { ReactNode } from 'react';

import { cn } from '@/lib/utils';

interface Props {
    /** The `RecordHeader`. */
    header: ReactNode;
    /** The History panel (Notes join it in Sprint 12, attachments in Sprint 15). It drops below the form on narrow screens. */
    aside?: ReactNode;
    children: ReactNode;
}

/** The layout of every record: header on top, the form in the middle and the aside on the right on wide screens. */
export function RecordPage({ header, aside, children }: Props) {
    return (
        <div className="flex flex-col gap-4">
            {header}
            <div className={cn('grid items-start gap-4', aside && 'lg:grid-cols-[1fr_380px]')}>
                <div className="flex min-w-0 flex-col gap-4">{children}</div>
                {aside && <aside className="flex min-w-0 flex-col gap-4">{aside}</aside>}
            </div>
        </div>
    );
}
