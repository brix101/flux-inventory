import { Link } from '@inertiajs/react';
import { ChevronLeftIcon, ChevronRightIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { Button } from '@/components/ui/button';

interface Props {
    prev: string | null;
    next: string | null;
    /** Shown between the buttons, such as "1–50" or "Newest first". */
    label?: ReactNode;
}

/** Previous/Next buttons wrapping Inertia links, so paging stays client-side and keeps the filters. */
export function Pagination({ prev, next, label }: Props) {
    if (!prev && !next) return null;

    return (
        <nav aria-label="Pagination" className="flex items-center justify-between gap-2 text-sm text-muted-foreground">
            <Button
                variant="outline"
                size="sm"
                disabled={!prev}
                render={prev ? <Link href={prev} preserveState /> : undefined}
            >
                <ChevronLeftIcon />
                Previous
            </Button>
            {label && <span>{label}</span>}
            <Button
                variant="outline"
                size="sm"
                disabled={!next}
                render={next ? <Link href={next} preserveState /> : undefined}
            >
                Next
                <ChevronRightIcon />
            </Button>
        </nav>
    );
}
