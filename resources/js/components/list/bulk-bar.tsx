import { XIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { Button } from '@/components/ui/button';

interface Props {
    count: number;
    onClear: () => void;
    /** The bulk actions, such as "Add to group". */
    children: ReactNode;
}

/** "2 selected [actions]" above a table; selection covers the current page only. */
export function BulkBar({ count, onClear, children }: Props) {
    if (count === 0) return null;

    return (
        <div
            role="toolbar"
            aria-label="Bulk actions"
            className="flex flex-wrap items-center gap-2 rounded-lg border bg-muted/50 p-2 text-sm"
        >
            <Button variant="ghost" size="icon-sm" aria-label="Clear selection" onClick={onClear}>
                <XIcon />
            </Button>
            <span className="pr-1 font-medium">{count} selected</span>
            {children}
        </div>
    );
}
