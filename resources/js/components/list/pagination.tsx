import { Link } from '@inertiajs/react';
import { ChevronLeftIcon, ChevronRightIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { buttonVariants } from '@/components/ui/button';
import { NativeSelect, NativeSelectOption } from '@/components/ui/native-select';
import { pageButtons, pageRange } from '@/lib/list-query';
import { cn } from '@/lib/utils';
import type { NumberedPage } from '@/types/list';

interface Props {
    prev: string | null;
    next: string | null;
    /** Shown between the buttons, such as "1–50" or "Newest first". */
    label?: ReactNode;
}

interface PageLinkProps {
    /** No URL: there is no such page, so it shows disabled and isn't a link. */
    href: string | null;
    variant?: 'outline' | 'secondary' | 'ghost';
    className?: string;
    'aria-label'?: string;
    'aria-current'?: 'page';
    children: ReactNode;
}

/** An Inertia link to another page of the list, styled as a button (paging is navigation, so it stays a link). */
function PageLink({ href, variant = 'outline', className, children, ...aria }: PageLinkProps) {
    const classes = cn(buttonVariants({ variant, size: 'sm' }), className);
    if (href === null) {
        return (
            <span aria-disabled="true" className={cn(classes, 'pointer-events-none opacity-50')} {...aria}>
                {children}
            </span>
        );
    }
    return (
        <Link href={href} preserveState className={classes} {...aria}>
            {children}
        </Link>
    );
}

/** Previous/Next as Inertia links styled like buttons, so paging stays client-side and keeps the filters. */
export function Pagination({ prev, next, label }: Props) {
    if (!prev && !next) return null;

    return (
        <nav aria-label="Pagination" className="flex items-center justify-between gap-2 text-sm text-muted-foreground">
            <PageLink href={prev}>
                <ChevronLeftIcon />
                Previous
            </PageLink>
            {label && <span className="tabular-nums">{label}</span>}
            <PageLink href={next}>
                Next
                <ChevronRightIcon />
            </PageLink>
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
            <span aria-live="polite" className="tabular-nums">
                {range}
            </span>
            {page.last_page > 1 && (
                <div className="flex flex-wrap items-center gap-1">
                    <PageLink href={page.prev_page_url}>
                        <ChevronLeftIcon />
                        Previous
                    </PageLink>
                    {pageButtons(page.links).map((button) =>
                        button.type === 'gap' ? (
                            <span key={button.key} className="px-1.5" aria-hidden="true">
                                …
                            </span>
                        ) : (
                            <PageLink
                                key={button.page}
                                href={button.url}
                                variant={button.active ? 'secondary' : 'ghost'}
                                className="min-w-8 tabular-nums"
                                aria-label={`Page ${button.page}`}
                                aria-current={button.active ? 'page' : undefined}
                            >
                                {button.page}
                            </PageLink>
                        ),
                    )}
                    <PageLink href={page.next_page_url}>
                        Next
                        <ChevronRightIcon />
                    </PageLink>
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
