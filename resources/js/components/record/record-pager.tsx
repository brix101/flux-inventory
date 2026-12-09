import { Deferred, Link, usePage } from '@inertiajs/react';
import { ChevronLeftIcon, ChevronRightIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import { backToListUrl, formatCount } from '@/lib/list-query';
import type { Neighbours } from '@/types/list';

type PagerProps = { neighbours?: Neighbours | null };

/** The query string of the page's URL (`?search=bolt&page=2`), or `''`: the list the record came from. */
function useListSearch(): string {
    const { url } = usePage();
    const start = url.indexOf('?');

    return start === -1 ? '' : url.slice(start);
}

/**
 * The list a record page came from, filters included, on the page holding the record once the arrows
 * have loaded (the URL's page until then, or when there are none). For `AppLayout`'s `listHref`.
 */
export function useBackToList(path: string): string {
    const search = useListSearch();
    const { neighbours } = usePage<PagerProps>().props;

    return backToListUrl(path, search, neighbours?.page);
}

interface Props {
    /** The list's path, like `/alpha/products`: the arrows open `{path}/{id}` with the same list query. */
    path: string;
}

/**
 * `‹ 3 / 150 ›` at the right of a record header: the previous and next record of the list it was opened
 * from (the server's deferred `neighbours` prop). Nothing shows when there are none: the record left the
 * list, or the list is too long.
 */
export function RecordPager({ path }: Props) {
    return (
        <Deferred data="neighbours" fallback={<Skeleton className="h-7 w-28" />} rescue={null}>
            <Arrows path={path} />
        </Deferred>
    );
}

function Arrows({ path }: Props) {
    const search = useListSearch();
    const { neighbours } = usePage<PagerProps>().props;
    if (!neighbours) return null;

    const href = (id: number) => `${path}/${id}${search}`;

    return (
        <nav aria-label="Records in this list" className="flex items-center gap-1">
            <Arrow id={neighbours.previousId} href={href} label="Previous record">
                <ChevronLeftIcon />
            </Arrow>
            <span className="min-w-14 text-center text-sm text-muted-foreground tabular-nums">
                {formatCount(neighbours.position)} / {formatCount(neighbours.total)}
            </span>
            <Arrow id={neighbours.nextId} href={href} label="Next record">
                <ChevronRightIcon />
            </Arrow>
        </nav>
    );
}

function Arrow({
    id,
    href,
    label,
    children,
}: {
    id: number | null;
    href: (id: number) => string;
    label: string;
    children: ReactNode;
}) {
    if (id === null) {
        return (
            <Button variant="outline" size="icon-sm" disabled aria-label={label}>
                {children}
            </Button>
        );
    }

    return (
        <Button
            variant="outline"
            size="icon-sm"
            nativeButton={false}
            render={<Link href={href(id)} aria-label={label} title={label} />}
        >
            {children}
        </Button>
    );
}
