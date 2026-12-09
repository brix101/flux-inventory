import { Link } from '@inertiajs/react';
import { ChevronLeftIcon, ChevronRightIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { Button } from '@/components/ui/button';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { pageButtons, pageRange } from '@/lib/list-query';
import type { NumberedPage } from '@/types/list';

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
                nativeButton={!prev}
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
                nativeButton={!next}
                render={next ? <Link href={next} preserveState /> : undefined}
            >
                Next
                <ChevronRightIcon />
            </Button>
        </nav>
    );
}

/** The page sizes the server accepts (`per_page`); anything else gives 50. */
export const PAGE_SIZES = [25, 50, 100] as const;

interface PageNumbersProps {
    /** A counting paginator from the server (`paginate`). */
    page: NumberedPage<unknown>;
    /** Called with 25, 50 or 100; the list visits itself with `per_page`, which goes back to page 1. */
    onPerPage: (perPage: number) => void;
}

/**
 * "1–50 of 1,240", Previous, page numbers ("1 2 … 9 10 11 … 24 25") and Next, and the page size.
 * Every button is an Inertia link built from the link's page and URL; the framework's HTML labels
 * are never rendered. Nothing shows on an empty list.
 */
export function PageNumbers({ page, onPerPage }: PageNumbersProps) {
    const range = pageRange(page);
    if (page.total === 0) return null;

    return (
        <nav
            aria-label="Pagination"
            className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 text-sm text-muted-foreground"
        >
            <span aria-live="polite">{range}</span>
            {page.last_page > 1 && (
                <div className="flex flex-wrap items-center gap-1">
                    <Button
                        variant="outline"
                        size="sm"
                        disabled={!page.prev_page_url}
                        nativeButton={!page.prev_page_url}
                        render={page.prev_page_url ? <Link href={page.prev_page_url} preserveState /> : undefined}
                    >
                        <ChevronLeftIcon />
                        Previous
                    </Button>
                    {pageButtons(page.links).map((button) =>
                        button.type === 'gap' ? (
                            <span key={button.key} className="px-1.5" aria-hidden="true">
                                …
                            </span>
                        ) : (
                            <Button
                                key={button.page}
                                variant={button.active ? 'secondary' : 'ghost'}
                                size="sm"
                                className="min-w-8"
                                aria-label={`Page ${button.page}`}
                                aria-current={button.active ? 'page' : undefined}
                                nativeButton={false}
                                render={<Link href={button.url} preserveState />}
                            >
                                {button.page}
                            </Button>
                        ),
                    )}
                    <Button
                        variant="outline"
                        size="sm"
                        disabled={!page.next_page_url}
                        nativeButton={!page.next_page_url}
                        render={page.next_page_url ? <Link href={page.next_page_url} preserveState /> : undefined}
                    >
                        Next
                        <ChevronRightIcon />
                    </Button>
                </div>
            )}
            <label className="flex items-center gap-2">
                Rows per page
                <NativeSelect
                    size="sm"
                    value={String(page.per_page)}
                    onChange={(event) => onPerPage(Number(event.target.value))}
                >
                    {PAGE_SIZES.map((size) => (
                        <NativeSelectOption key={size} value={size}>
                            {size}
                        </NativeSelectOption>
                    ))}
                </NativeSelect>
            </label>
        </nav>
    );
}
