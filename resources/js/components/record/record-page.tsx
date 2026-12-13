import type { ReactNode } from 'react';

import { cn } from '@/lib/utils';

/** A record page's cards get more room than the default card: 24 px sides and top, 16 px on phones. */
export const RECORD_CARD = '[--card-spacing:--spacing(4)] sm:[--card-spacing:--spacing(6)]';
export const RECORD_CARD_HEADER = 'gap-1.5';

interface Props {
    /** The `RecordHeader`. */
    header: ReactNode;
    /**
     * The History panel (Notes join it in Sprint 12, attachments in Sprint 15). It sits beside the
     * form from 1024 px (`lg`, 320 px wide, 380 px from `2xl`); below that it drops under the form at
     * full width. Wide content such as a purchase order's lines scrolls sideways in its own box.
     */
    aside?: ReactNode;
    children: ReactNode;
}

/** The layout of every record: header on top, the form in the middle and the aside on the right from `lg`. */
export function RecordPage({ header, aside, children }: Props) {
    return (
        <div className="flex flex-col gap-4">
            {header}
            <div
                className={cn(
                    'grid items-start gap-4',
                    aside && 'lg:grid-cols-[minmax(0,1fr)_320px] 2xl:grid-cols-[minmax(0,1fr)_380px]',
                )}
            >
                <div className="flex min-w-0 flex-col gap-4">{children}</div>
                {aside && <aside className="flex min-w-0 flex-col gap-4">{aside}</aside>}
            </div>
        </div>
    );
}
